//! The part of the Android NDK that a simple `NativeActivity` needs: liblog, libandroid
//! (activity, window, looper, input queue) and EGL. GLES and libc come from the platform.
//!
//! There is no Java here: `vm` and `env` are null and no JNI function is offered. A library
//! that imports anything missing fails to load with the list of names.
#![no_std]
extern crate alloc;
pub mod input;
pub mod ndk;
use alloc::{boxed::Box, string::String};
use core::{ffi::{c_char, c_void, CStr}, ptr, sync::atomic::{AtomicI32, AtomicPtr, Ordering::*}};
use input::*;

/// Services of the host platform.
pub struct Platform {
    pub log: fn(&str),
    pub sleep_us: fn(u32),
    /// Present the frame that was drawn.
    pub swap: fn(),
    /// Makes a picture of this size beside the screen for OpenGL to draw into, 0 when it cannot.
    pub offscreen: fn(i32, i32) -> usize,
    /// Drawing goes to this picture now, 0 is the screen.
    pub draw_to: fn(usize),
    /// The calling thread is about to draw on the screen.
    pub claim: fn(),
    /// libc, GLES and other platform symbols.
    pub symbol: fn(&str) -> Option<usize>,
    pub width: i32,
    pub height: i32,
}

static PLATFORM: AtomicPtr<Platform> = AtomicPtr::new(ptr::null_mut());
fn platform() -> &'static Platform {
    let p = PLATFORM.load(Acquire);
    assert!(!p.is_null(), "android-runtime used before install()");
    unsafe { &*p }
}
pub fn install(p: Platform) { PLATFORM.store(Box::into_raw(Box::new(p)), Release); }

type Act = *mut ANativeActivity;
type Cb = Option<unsafe extern "C" fn(Act)>;
type CbPtr = Option<unsafe extern "C" fn(Act, *mut c_void)>;

/// Layout of `ANativeActivityCallbacks` in <android/native_activity.h>.
#[repr(C)]
#[derive(Default)]
pub struct Callbacks {
    pub on_start: Cb, pub on_resume: Cb,
    pub on_save_instance_state: Option<unsafe extern "C" fn(Act, *mut usize) -> *mut c_void>,
    pub on_pause: Cb, pub on_stop: Cb, pub on_destroy: Cb,
    pub on_window_focus_changed: Option<unsafe extern "C" fn(Act, i32)>,
    pub on_native_window_created: CbPtr, pub on_native_window_resized: CbPtr,
    pub on_native_window_redraw_needed: CbPtr, pub on_native_window_destroyed: CbPtr,
    pub on_input_queue_created: CbPtr, pub on_input_queue_destroyed: CbPtr,
    pub on_content_rect_changed: CbPtr, pub on_configuration_changed: Cb, pub on_low_memory: Cb,
}

/// Layout of `ANativeActivity` in <android/native_activity.h>.
#[repr(C)]
pub struct ANativeActivity {
    pub callbacks: *mut Callbacks, pub vm: *mut c_void, pub env: *mut c_void, pub clazz: *mut c_void,
    pub internal_data_path: *const c_char, pub external_data_path: *const c_char, pub sdk_version: i32,
    pub instance: *mut c_void, pub asset_manager: *mut c_void, pub obb_path: *const c_char,
}

type OnCreate = unsafe extern "C" fn(Act, *mut c_void, usize);

/// Drives the lifecycle of one native activity.
pub struct Activity { raw: *mut ANativeActivity, finished: bool }

impl Activity {
    /// # Safety
    /// `on_create` must be the library's `ANativeActivity_onCreate`.
    pub unsafe fn start(on_create: *const u8, data_path: &'static CStr) -> Self {
        QUEUE.reset();
        let raw = Box::into_raw(Box::new(ANativeActivity {
            callbacks: Box::into_raw(Box::default()), vm: ptr::null_mut(), env: ptr::null_mut(), clazz: ptr::null_mut(),
            internal_data_path: data_path.as_ptr(), external_data_path: data_path.as_ptr(), sdk_version: 26,
            instance: ptr::null_mut(), asset_manager: ptr::null_mut(), obb_path: data_path.as_ptr(),
        }));
        core::mem::transmute::<*const u8, OnCreate>(on_create)(raw, ptr::null_mut(), 0);
        let cb = &*(*raw).callbacks;
        if let Some(f) = cb.on_start { f(raw) }
        if let Some(f) = cb.on_resume { f(raw) }
        if let Some(f) = cb.on_input_queue_created { f(raw, QUEUE.handle()) }
        if let Some(f) = cb.on_native_window_created { f(raw, window()) }
        if let Some(f) = cb.on_window_focus_changed { f(raw, 1) }
        Activity { raw, finished: false }
    }
    /// Sends the shutdown callbacks. The window callback returns once the app stopped drawing.
    pub fn stop(&mut self) {
        if core::mem::replace(&mut self.finished, true) { return; }
        unsafe {
            let (raw, cb) = (self.raw, &*(*self.raw).callbacks);
            if let Some(f) = cb.on_window_focus_changed { f(raw, 0) }
            if let Some(f) = cb.on_pause { f(raw) }
            if let Some(f) = cb.on_native_window_destroyed { f(raw, window()) }
            if let Some(f) = cb.on_input_queue_destroyed { f(raw, QUEUE.handle()) }
            if let Some(f) = cb.on_stop { f(raw) }
            if let Some(f) = cb.on_destroy { f(raw) }
        }
    }
}
impl Drop for Activity { fn drop(&mut self) { self.stop() } }

static WINDOW: u8 = 0;
fn window() -> *mut c_void { &WINDOW as *const u8 as *mut c_void }

unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() { String::from("(null)") } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
}

pub unsafe extern "C" fn log_write(_prio: i32, tag: *const c_char, text: *const c_char) -> i32 {
    (platform().log)(&alloc::format!("[android] {}: {}", cstr(tag), cstr(text)));
    1
}
extern "C" fn win_width(_w: *mut c_void) -> i32 { platform().width }
extern "C" fn win_height(_w: *mut c_void) -> i32 { platform().height }
extern "C" fn win_format(_w: *mut c_void) -> i32 { 1 } // RGBA_8888
extern "C" fn win_set_geometry(_w: *mut c_void, w: i32, h: i32, _f: i32) -> i32 {
    // The output size is fixed: accept only "keep the size" or the real size.
    if (w == 0 && h == 0) || (w == platform().width && h == platform().height) { 0 } else { -22 }
}
extern "C" fn win_ref(_w: *mut c_void) {}

// EGL: one display, one config, one surface, one context.
const EGL_BAD_ATTRIBUTE: i32 = 0x3004;
static EGL_ERROR: AtomicI32 = AtomicI32::new(0x3000);
const ONE: *mut c_void = 1 as *mut c_void;
extern "C" fn egl_get_display(_n: *mut c_void) -> *mut c_void { ONE }
unsafe extern "C" fn egl_initialize(_d: *mut c_void, major: *mut i32, minor: *mut i32) -> u32 {
    if !major.is_null() { *major = 1 }
    if !minor.is_null() { *minor = 4 }
    1
}
unsafe extern "C" fn egl_choose_config(_d: *mut c_void, _a: *const i32, out: *mut *mut c_void, size: i32, n: *mut i32) -> u32 {
    if !out.is_null() && size > 0 { *out = ONE }
    if !n.is_null() { *n = 1 }
    1
}
unsafe extern "C" fn egl_config_attrib(_d: *mut c_void, _c: *mut c_void, a: i32, v: *mut i32) -> u32 {
    *v = match a {
        0x3020 => 32,           // BUFFER_SIZE
        0x3021..=0x3024 => 8,   // ALPHA, BLUE, GREEN, RED
        0x3025 => 32,           // DEPTH_SIZE
        0x3026 => 8,            // STENCIL_SIZE
        0x3031 | 0x3032 => 0,   // SAMPLES, SAMPLE_BUFFERS
        0x302E => 1,            // NATIVE_VISUAL_ID: RGBA_8888
        0x3033 => 5,            // SURFACE_TYPE: window, pbuffer
        0x3040 => 0x44,         // RENDERABLE_TYPE: ES2, ES3
        _ => { EGL_ERROR.store(EGL_BAD_ATTRIBUTE, Relaxed); return 0 }
    };
    1
}
extern "C" fn egl_create_surface(_d: *mut c_void, _c: *mut c_void, _w: *mut c_void, _a: *const i32) -> *mut c_void { ONE }
unsafe extern "C" fn egl_create_context(_d: *mut c_void, _c: *mut c_void, _s: *mut c_void, mut a: *const i32) -> *mut c_void {
    // ES 2 and 3.0 exist on this platform: refuse a newer context instead of pretending.
    while !a.is_null() && *a != 0x3038 {
        if *a == 0x3098 && !(2..=3).contains(&*a.add(1)) || *a == 0x30FB && *a.add(1) != 0 { EGL_ERROR.store(EGL_BAD_ATTRIBUTE, Relaxed); return ptr::null_mut() }
        a = a.add(2);
    }
    ONE
}
static CONTEXT: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
/// An offscreen surface. Its address is the EGLSurface; the window's is `ONE`.
struct Pbuffer { w: i32, h: i32, picture: usize }
static SURFACE: AtomicPtr<c_void> = AtomicPtr::new(ONE);
unsafe extern "C" fn egl_create_pbuffer(_d: *mut c_void, _c: *mut c_void, mut a: *const i32) -> *mut c_void {
    let (mut w, mut h) = (0, 0);
    while !a.is_null() && *a != 0x3038 {
        match *a { 0x3057 => w = *a.add(1), 0x3056 => h = *a.add(1), _ => {} }
        a = a.add(2);
    }
    let picture = if w > 0 && h > 0 { (platform().offscreen)(w, h) } else { 0 };
    if picture == 0 { EGL_ERROR.store(if w > 0 && h > 0 { 0x3003 } else { EGL_BAD_ATTRIBUTE }, Relaxed); return ptr::null_mut() } // BAD_ALLOC
    Box::into_raw(Box::new(Pbuffer { w, h, picture })).cast()
}
unsafe extern "C" fn egl_make_current(_d: *mut c_void, draw: *mut c_void, _read: *mut c_void, c: *mut c_void) -> u32 {
    CONTEXT.store(c, Release);
    if draw == ONE { (platform().claim)() }
    if !draw.is_null() && SURFACE.swap(draw, AcqRel) != draw { (platform().draw_to)(if draw == ONE { 0 } else { (*draw.cast::<Pbuffer>()).picture }) }
    1
}
/// One drawing thread is supported, so the context is not kept per thread.
extern "C" fn egl_current_context() -> *mut c_void { CONTEXT.load(Acquire) }
unsafe extern "C" fn egl_query_surface(_d: *mut c_void, s: *mut c_void, a: i32, v: *mut i32) -> u32 {
    let (w, h) = if s == ONE { (platform().width, platform().height) } else { let p = &*s.cast::<Pbuffer>(); (p.w, p.h) };
    *v = match a { 0x3057 => w, 0x3056 => h, _ => { EGL_ERROR.store(EGL_BAD_ATTRIBUTE, Relaxed); return 0 } };
    1
}
/// An offscreen surface has nothing to show.
extern "C" fn egl_swap(_d: *mut c_void, s: *mut c_void) -> u32 { if s == ONE { (platform().swap)() } 1 }
/// The display is always vsynced, so only an interval of 1 is accepted.
extern "C" fn egl_swap_interval(_d: *mut c_void, i: i32) -> u32 { (i == 1) as u32 }
extern "C" fn egl_two(_d: *mut c_void, _x: *mut c_void) -> u32 { 1 }
extern "C" fn egl_terminate(_d: *mut c_void) -> u32 { 1 }
extern "C" fn egl_error() -> i32 { EGL_ERROR.swap(0x3000, Relaxed) }
unsafe extern "C" fn egl_proc(name: *const c_char) -> usize {
    let n = cstr(name);
    resolve(&n).unwrap_or_else(|| { (platform().log)(&alloc::format!("eglGetProcAddress: {n} is not here")); 0 })
}

pub(crate) fn sleep_us(us: u32) { (platform().sleep_us)(us) }

macro_rules! table { ($($n:literal => $f:expr),* $(,)?) => {
    /// Names answered by this crate itself.
    pub const NAMES: &[&str] = &[$($n),*];
    fn own(name: &str) -> Option<usize> { match name { $($n => Some($f as *const () as usize),)* _ => None } }
} }
table! {
    "__android_log_write" => log_write,
    "ANativeWindow_getWidth" => win_width, "ANativeWindow_getHeight" => win_height,
    "ANativeWindow_getFormat" => win_format, "ANativeWindow_setBuffersGeometry" => win_set_geometry,
    "ANativeWindow_acquire" => win_ref, "ANativeWindow_release" => win_ref,
    "AInputQueue_attachLooper" => queue_attach, "AInputQueue_detachLooper" => queue_detach,
    "AInputQueue_hasEvents" => queue_has, "AInputQueue_getEvent" => queue_get,
    "AInputQueue_preDispatchEvent" => queue_predispatch, "AInputQueue_finishEvent" => queue_finish,
    "AInputEvent_getType" => ev_type, "AInputEvent_getSource" => ev_source, "AInputEvent_getDeviceId" => ev_device,
    "AKeyEvent_getAction" => key_action, "AKeyEvent_getKeyCode" => key_code, "AKeyEvent_getRepeatCount" => key_repeat,
    "AMotionEvent_getAction" => motion_action, "AMotionEvent_getAxisValue" => motion_axis,
    "AMotionEvent_getPointerCount" => motion_pointers,
    "eglGetDisplay" => egl_get_display, "eglInitialize" => egl_initialize, "eglChooseConfig" => egl_choose_config,
    "eglGetConfigAttrib" => egl_config_attrib, "eglCreateWindowSurface" => egl_create_surface,
    "eglCreatePbufferSurface" => egl_create_pbuffer, "eglCreateContext" => egl_create_context, "eglMakeCurrent" => egl_make_current, "eglQuerySurface" => egl_query_surface,
    "eglSwapBuffers" => egl_swap, "eglSwapInterval" => egl_swap_interval, "eglDestroySurface" => egl_two,
    "eglDestroyContext" => egl_two, "eglTerminate" => egl_terminate, "eglGetError" => egl_error,
    "eglGetProcAddress" => egl_proc, "eglGetCurrentContext" => egl_current_context,
}

/// Whether this crate itself answers for the name.
pub fn provides(name: &str) -> bool { NAMES.contains(&name) || ndk::NAMES.contains(&name) }

/// Address of an Android system symbol, or `None` if it is not supported.
pub fn resolve(name: &str) -> Option<usize> { own(name).or_else(|| ndk::own(name)).or_else(|| (platform().symbol)(name)) }
