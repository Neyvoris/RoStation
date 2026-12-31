//! A small Android app (a `NativeActivity`), compiled for x86_64-linux-android.
//! It knows nothing about the PS4: a square follows the left stick, the A button (Cross)
//! changes its colour. The square is glScissor + glClear and needs no shaders. The cube is drawn
//! with shaders that the app gives to the driver as text, the way games do.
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
    fn glViewport(x: i32, y: i32, w: i32, h: i32);
    fn glCreateShader(t: u32) -> u32;
    fn glShaderSource(s: u32, n: i32, t: *const *const c_char, l: *const i32);
    fn glCompileShader(s: u32);
    fn glGetShaderiv(s: u32, n: u32, v: *mut i32);
    fn glGetShaderInfoLog(s: u32, n: i32, l: *mut i32, t: *mut c_char);
    fn glCreateProgram() -> u32;
    fn glAttachShader(p: u32, s: u32);
    fn glLinkProgram(p: u32);
    fn glGetProgramiv(p: u32, n: u32, v: *mut i32);
    fn glUseProgram(p: u32);
    fn glGetUniformLocation(p: u32, n: *const c_char) -> i32;
    fn glGetAttribLocation(p: u32, n: *const c_char) -> i32;
    fn glUniform4f(l: i32, a: f32, b: f32, c: f32, d: f32);
    fn glGenBuffers(n: i32, b: *mut u32);
    fn glBindBuffer(t: u32, b: u32);
    fn glBufferData(t: u32, n: isize, d: *const c_void, u: u32);
    fn glVertexAttribPointer(i: u32, n: i32, t: u32, norm: u8, stride: i32, p: *const c_void);
    fn glEnableVertexAttribArray(i: u32);
    fn glDisableVertexAttribArray(i: u32);
    fn glDrawArrays(m: u32, f: i32, n: i32);
}

static WINDOW: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static INPUT: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static RUN: AtomicBool = AtomicBool::new(false);
static THREAD: AtomicUsize = AtomicUsize::new(0);

fn log(s: &'static [u8]) { unsafe { __android_log_write(4, c"hello-android".as_ptr(), s.as_ptr() as _); } }

struct Cube { program: u32, buffer: u32, pos: u32, normal: u32, view: i32, color: i32 }
impl Cube {
    /// `None` when the driver cannot compile shaders; the reason goes to the log.
    unsafe fn new() -> Option<Self> {
        let program = glCreateProgram();
        for (kind, text) in [(0x8B31, concat!(include_str!("cube.vert"), "\0")), (0x8B30, concat!(include_str!("cube.frag"), "\0"))] {
            let s = glCreateShader(kind);
            glShaderSource(s, 1, [text.as_ptr() as *const c_char].as_ptr(), ptr::null());
            glCompileShader(s);
            let mut ok = 0;
            glGetShaderiv(s, 0x8B81, &mut ok);
            if ok == 0 {
                let mut why = [0 as c_char; 512];
                glGetShaderInfoLog(s, 511, ptr::null_mut(), why.as_mut_ptr());
                log(b"no cube, the shader did not compile:\0");
                __android_log_write(6, c"hello-android".as_ptr(), why.as_ptr());
                return None;
            }
            glAttachShader(program, s);
        }
        glLinkProgram(program);
        let mut ok = 0;
        glGetProgramiv(program, 0x8B82, &mut ok);
        let (pos, normal) = (glGetAttribLocation(program, c"a_pos".as_ptr()), glGetAttribLocation(program, c"a_normal".as_ptr()));
        if ok == 0 || pos < 0 || normal < 0 { log(b"no cube, the program did not link\0"); return None; }
        let (mut v, mut i) = ([0f32; 36 * 6], 0);
        for axis in 0..3 {
            for s in [1.0f32, -1.0] {
                for (a, b) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    v[i + axis] = s; v[i + (axis + 1) % 3] = a; v[i + (axis + 2) % 3] = b;
                    v[i + 3 + axis] = s;
                    i += 6;
                }
            }
        }
        let mut buffer = 0;
        glGenBuffers(1, &mut buffer);
        glBindBuffer(0x8892, buffer);
        glBufferData(0x8892, core::mem::size_of_val(&v) as isize, v.as_ptr().cast(), 0x88E4);
        log(b"cube ready, shaders compiled from text\0");
        Some(Cube { program, buffer, pos: pos as u32, normal: normal as u32,
            view: glGetUniformLocation(program, c"u_view".as_ptr()), color: glGetUniformLocation(program, c"u_color".as_ptr()) })
    }
    unsafe fn draw(&self, view: [f32; 4], c: [f32; 3]) {
        glEnable(0x0B71);
        glUseProgram(self.program);
        glBindBuffer(0x8892, self.buffer);
        glEnableVertexAttribArray(self.pos);
        glEnableVertexAttribArray(self.normal);
        glVertexAttribPointer(self.pos, 3, 0x1406, 0, 24, ptr::null());
        glVertexAttribPointer(self.normal, 3, 0x1406, 0, 24, 12 as _);
        glUniform4f(self.view, view[0], view[1], view[2], view[3]);
        glUniform4f(self.color, c[0], c[1], c[2], 1.0);
        glDrawArrays(4, 0, 36);
        glDisableVertexAttribArray(self.pos);
        glDisableVertexAttribArray(self.normal);
        glDisable(0x0B71);
    }
}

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
        glViewport(0, 0, w, h);
        glDisable(0x0BE2);
        glDisable(0x0B44);
        let cube = Cube::new();
        log(b"rendering\0");
        let mut time = 0.0f32;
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
            glClear(0x4100);
            time += 1.0 / 60.0;
            let color = if on { [1.0, 0.6, 0.1] } else { [0.24, 0.86, 0.52] };
            if let Some(c) = &cube { c.draw([time, w as f32 / h as f32, ax, ay], color) }
            glEnable(0x0C11);
            glScissor(x as i32 - 60, y as i32 - 60, 120, 120);
            glClearColor(color[0], color[1], color[2], 1.0);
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
