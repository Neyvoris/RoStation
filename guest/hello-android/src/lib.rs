//! A small Android app (a `NativeActivity`), compiled for x86_64-linux-android.
//! It knows nothing about the PS4: a square follows the left stick, the A button (Cross)
//! changes its colour. It draws with glScissor + glClear, so it needs no shaders.
#![no_std]
#![allow(non_snake_case)]
use core::{ffi::{c_char, c_void}, ptr, sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering::*}};

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { loop {} }

#[repr(C)] struct Callbacks { f: [*const c_void; 16] }
#[repr(C)] pub struct Activity { callbacks: *mut Callbacks }

#[link(name = "log")] extern "C" { fn __android_log_write(p: i32, tag: *const c_char, text: *const c_char) -> i32; }
#[link(name = "c")] extern "C" {
    fn pthread_create(t: *mut usize, a: *const c_void, f: extern "C" fn(*mut c_void) -> *mut c_void, d: *mut c_void) -> i32;
    fn pthread_join(t: usize, r: *mut *mut c_void) -> i32;
}
#[link(name = "android")] extern "C" {
    fn ANativeWindow_getWidth(w: *mut c_void) -> i32;
    fn ANativeWindow_getHeight(w: *mut c_void) -> i32;
    fn ALooper_prepare(o: i32) -> *mut c_void;
    fn ALooper_pollOnce(ms: i32, fd: *mut i32, ev: *mut i32, d: *mut *mut c_void) -> i32;
    fn AInputQueue_attachLooper(q: *mut c_void, l: *mut c_void, id: i32, cb: *const c_void, d: *mut c_void);
    fn AInputQueue_detachLooper(q: *mut c_void);
    fn AInputQueue_getEvent(q: *mut c_void, e: *mut *mut c_void) -> i32;
    fn AInputQueue_preDispatchEvent(q: *mut c_void, e: *mut c_void) -> i32;
    fn AInputQueue_finishEvent(q: *mut c_void, e: *mut c_void, h: i32);
    fn AInputEvent_getType(e: *const c_void) -> i32;
    fn AKeyEvent_getAction(e: *const c_void) -> i32;
    fn AKeyEvent_getKeyCode(e: *const c_void) -> i32;
    fn AMotionEvent_getAxisValue(e: *const c_void, a: i32, p: usize) -> f32;
}
#[link(name = "EGL")] extern "C" {
    fn eglGetDisplay(d: *mut c_void) -> *mut c_void;
    fn eglInitialize(d: *mut c_void, a: *mut i32, b: *mut i32) -> u32;
    fn eglChooseConfig(d: *mut c_void, a: *const i32, c: *mut *mut c_void, n: i32, out: *mut i32) -> u32;
    fn eglCreateWindowSurface(d: *mut c_void, c: *mut c_void, w: *mut c_void, a: *const i32) -> *mut c_void;
    fn eglCreateContext(d: *mut c_void, c: *mut c_void, s: *mut c_void, a: *const i32) -> *mut c_void;
    fn eglMakeCurrent(d: *mut c_void, a: *mut c_void, b: *mut c_void, c: *mut c_void) -> u32;
    fn eglSwapBuffers(d: *mut c_void, s: *mut c_void) -> u32;
}
#[link(name = "GLESv2")] extern "C" {
    fn glClear(m: u32); fn glClearColor(r: f32, g: f32, b: f32, a: f32);
    fn glEnable(c: u32); fn glDisable(c: u32); fn glScissor(x: i32, y: i32, w: i32, h: i32);
}

static WINDOW: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static INPUT: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static RUN: AtomicBool = AtomicBool::new(false);
static THREAD: AtomicUsize = AtomicUsize::new(0);

fn log(s: &'static [u8]) { unsafe { __android_log_write(4, c"hello-android".as_ptr(), s.as_ptr() as _); } }

extern "C" fn render(_: *mut c_void) -> *mut c_void {
    unsafe {
        let win = WINDOW.load(Acquire);
        let (w, h) = (ANativeWindow_getWidth(win), ANativeWindow_getHeight(win));
        let d = eglGetDisplay(ptr::null_mut());
        let (mut cfg, mut n) = (ptr::null_mut(), 0);
        eglInitialize(d, ptr::null_mut(), ptr::null_mut());
        eglChooseConfig(d, [0x3040, 4, 0x3038].as_ptr(), &mut cfg, 1, &mut n);
        let s = eglCreateWindowSurface(d, cfg, win, ptr::null());
        let c = eglCreateContext(d, cfg, ptr::null_mut(), [0x3098, 2, 0x3038].as_ptr());
        if c.is_null() || eglMakeCurrent(d, s, s, c) == 0 { log(b"EGL failed\0"); return ptr::null_mut(); }
        let q = INPUT.load(Acquire);
        AInputQueue_attachLooper(q, ALooper_prepare(1), 2, ptr::null(), ptr::null_mut());
        log(b"rendering\0");
        let (mut x, mut y, mut ax, mut ay, mut on) = (w as f32 / 2.0, h as f32 / 2.0, 0.0, 0.0, false);
        while RUN.load(Acquire) {
            while ALooper_pollOnce(0, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) == 2 {
                let mut e = ptr::null_mut();
                while AInputQueue_getEvent(q, &mut e) >= 0 {
                    if AInputQueue_preDispatchEvent(q, e) != 0 { continue; }
                    if AInputEvent_getType(e) == 1 {
                        if AKeyEvent_getAction(e) == 0 && AKeyEvent_getKeyCode(e) == 96 { on = !on; }
                    } else { ax = AMotionEvent_getAxisValue(e, 0, 0); ay = AMotionEvent_getAxisValue(e, 1, 0); }
                    AInputQueue_finishEvent(q, e, 1);
                }
            }
            x = (x + ax * 12.0).clamp(60.0, w as f32 - 60.0);
            y = (y - ay * 12.0).clamp(60.0, h as f32 - 60.0);
            glDisable(0x0C11);
            glClearColor(0.06, 0.12, 0.10, 1.0);
            glClear(0x4000);
            glEnable(0x0C11);
            glScissor(x as i32 - 60, y as i32 - 60, 120, 120);
            if on { glClearColor(1.0, 0.6, 0.1, 1.0) } else { glClearColor(0.24, 0.86, 0.52, 1.0) }
            glClear(0x4000);
            eglSwapBuffers(d, s);
        }
        glDisable(0x0C11);
        AInputQueue_detachLooper(q);
        log(b"stopped\0");
    }
    ptr::null_mut()
}

extern "C" fn window_created(_: *mut Activity, w: *mut c_void) {
    WINDOW.store(w, Release);
    RUN.store(true, Release);
    let mut t = 0;
    if unsafe { pthread_create(&mut t, ptr::null(), render, ptr::null_mut()) } == 0 { THREAD.store(t, Release) } else { log(b"pthread_create failed\0") }
}
extern "C" fn window_destroyed(_: *mut Activity, _: *mut c_void) {
    RUN.store(false, Release);
    let t = THREAD.swap(0, AcqRel);
    if t != 0 { unsafe { pthread_join(t, ptr::null_mut()); } }
}
extern "C" fn input_created(_: *mut Activity, q: *mut c_void) { INPUT.store(q, Release) }

#[no_mangle]
pub unsafe extern "C" fn ANativeActivity_onCreate(a: *mut Activity, _s: *mut c_void, _n: usize) {
    let cb = &mut (*(*a).callbacks).f;
    cb[7] = window_created as *const c_void;
    cb[10] = window_destroyed as *const c_void;
    cb[11] = input_created as *const c_void;
    log(b"onCreate\0");
}
