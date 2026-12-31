//! OpenGL ES 2 subset provided by PS4GL_GNM (third_party/ps4gl_gnm), which drives the GPU.
#![allow(non_snake_case)]
use alloc::string::String;
use core::ffi::{c_char, c_void};

macro_rules! gl { ($(fn $n:ident($($a:ident: $t:ty),*) $(-> $r:ty)?;)*) => {
    extern "C" { $(pub fn $n($($a: $t),*) $(-> $r)?;)* }
} }
gl! {
    fn ps4glInit(pool: usize) -> i32;
    fn ps4glSwapBuffers();
    fn ps4glResetState();
    fn ps4glWithoutGpu();
    fn ps4glReport(out: *mut c_char, cap: i32);
    fn ps4glGrab(bgr: *mut u8);
    fn ps4glSetLogCallback(f: extern "C" fn(*const c_char));
    fn ps4glGetProcAddress(n: *const c_char) -> *mut c_void;
    fn glGetError() -> u32;
    fn glViewport(x: i32, y: i32, w: i32, h: i32);
    fn glClearColor(r: f32, g: f32, b: f32, a: f32);
    fn glClear(m: u32);
    fn glEnable(c: u32);
    fn glDisable(c: u32);
    fn glBlendFunc(s: u32, d: u32);
    fn glCreateShader(t: u32) -> u32;
    fn glShaderSource(s: u32, n: i32, t: *const *const c_char, l: *const i32);
    fn glCompileShader(s: u32);
    fn glGetShaderiv(s: u32, n: u32, v: *mut i32);
    fn glGetShaderInfoLog(s: u32, n: i32, l: *mut i32, t: *mut u8);
    fn glUniform4fv(l: i32, n: i32, v: *const f32);
    fn glUniform3f(l: i32, a: f32, b: f32, c: f32);
    fn glUniform1f(l: i32, v: f32);
    fn glShaderBinary(n: i32, s: *const u32, f: u32, d: *const c_void, l: i32);
    fn glCreateProgram() -> u32;
    fn glAttachShader(p: u32, s: u32);
    fn glLinkProgram(p: u32);
    fn glGetProgramiv(p: u32, n: u32, v: *mut i32);
    fn glUseProgram(p: u32);
    fn glGetAttribLocation(p: u32, n: *const c_char) -> i32;
    fn glGetUniformLocation(p: u32, n: *const c_char) -> i32;
    fn glUniformMatrix4fv(l: i32, n: i32, t: u8, v: *const f32);
    fn glUniform4f(l: i32, a: f32, b: f32, c: f32, d: f32);
    fn glUniform1i(l: i32, v: i32);
    fn glGenBuffers(n: i32, b: *mut u32);
    fn glBindBuffer(t: u32, b: u32);
    fn glBufferData(t: u32, n: isize, d: *const c_void, u: u32);
    fn glEnableVertexAttribArray(i: u32);
    fn glDisableVertexAttribArray(i: u32);
    fn glVertexAttribPointer(i: u32, n: i32, t: u32, norm: u8, stride: i32, p: *const c_void);
    fn glGenTextures(n: i32, t: *mut u32);
    fn glActiveTexture(t: u32);
    fn glBindTexture(t: u32, x: u32);
    fn glTexParameteri(t: u32, n: u32, v: i32);
    fn glTexImage2D(t: u32, l: i32, i: i32, w: i32, h: i32, b: i32, f: u32, ty: u32, d: *const c_void);
    fn glTexSubImage2D(t: u32, l: i32, x: i32, y: i32, w: i32, h: i32, f: u32, ty: u32, d: *const c_void);
    fn glDrawArrays(m: u32, f: i32, n: i32);
    fn ps4glCreateOffscreen(w: i32, h: i32) -> *mut c_void;
    fn ps4glDrawTo(p: *mut c_void) -> i32;
    fn glGenFramebuffers(n: i32, f: *mut u32);
    fn glDeleteFramebuffers(n: i32, f: *const u32);
    fn glBindFramebuffer(t: u32, f: u32);
    fn glFramebufferTexture2D(t: u32, a: u32, k: u32, x: u32, l: i32);
    fn glGenRenderbuffers(n: i32, f: *mut u32);
    fn glDeleteRenderbuffers(n: i32, f: *const u32);
    fn glBindRenderbuffer(t: u32, r: u32);
    fn glRenderbufferStorage(t: u32, f: u32, w: i32, h: i32);
    fn glFramebufferRenderbuffer(t: u32, a: u32, k: u32, r: u32);
    fn glCheckFramebufferStatus(t: u32) -> u32;
    fn glDeleteTextures(n: i32, t: *const u32);
    fn glGetString(n: u32) -> *const c_char;
    fn glTexStorage2D(t: u32, levels: i32, f: u32, w: i32, h: i32);
    fn glTexStorage3D(t: u32, levels: i32, f: u32, w: i32, h: i32, d: i32);
    fn glTexSubImage3D(t: u32, l: i32, x: i32, y: i32, z: i32, w: i32, h: i32, d: i32, f: u32, ty: u32, p: *const c_void);
    fn glGenerateMipmap(t: u32);
    fn glFramebufferTextureLayer(t: u32, a: u32, x: u32, l: i32, layer: i32);
    fn glDrawBuffers(n: i32, b: *const u32);
    fn glReadBuffer(b: u32);
    fn glClearBufferfv(b: u32, i: i32, v: *const f32);
    fn glDrawElementsInstanced(m: u32, n: i32, t: u32, i: *const c_void, k: i32);
    fn glDrawArraysInstanced(m: u32, f: i32, n: i32, k: i32);
    fn glBindBufferRange(t: u32, i: u32, b: u32, at: isize, n: isize);
    fn glGetUniformBlockIndex(p: u32, n: *const c_char) -> u32;
    fn glUniformBlockBinding(p: u32, i: u32, b: u32);
    fn glMapBufferRange(t: u32, at: isize, n: isize, f: u32) -> *mut c_void;
    fn glUnmapBuffer(t: u32) -> u8;
    fn glBufferSubData(t: u32, at: isize, n: isize, v: *const c_void);
    fn glFenceSync(c: u32, f: u32) -> *mut c_void;
    fn glClientWaitSync(s: *mut c_void, f: u32, t: u64) -> u32;
    fn glDeleteSync(s: *mut c_void);
    fn glDeleteBuffers(n: i32, t: *const u32);
    fn glDeleteProgram(p: u32);
    fn glScissor(x: i32, y: i32, w: i32, h: i32);
    fn glColorMask(r: u8, g: u8, b: u8, a: u8);
    fn glClearStencil(v: i32);
    fn glStencilFunc(f: u32, r: i32, m: u32);
    fn glStencilMask(m: u32);
    fn glStencilOp(f: u32, z: u32, p: u32);
    fn glReadPixels(x: i32, y: i32, w: i32, h: i32, f: u32, t: u32, p: *mut c_void);
    fn glCopyTexSubImage2D(t: u32, l: i32, xo: i32, yo: i32, x: i32, y: i32, w: i32, h: i32);
    fn glCompressedTexSubImage2D(t: u32, l: i32, x: i32, y: i32, w: i32, h: i32, f: u32, n: i32, d: *const c_void);
}

const ARRAY: u32 = 0x8892;
const TEX2D: u32 = 0x0DE1;
const FLOAT: u32 = 0x1406;
const RGBA: u32 = 0x1908;
const STATIC: u32 = 0x88E4;

unsafe fn program(vs: &[u8], fs: &[u8]) -> Result<u32, &'static str> {
    let p = glCreateProgram();
    for (kind, code) in [(0x8B31, vs), (0x8B30, fs)] {
        let s = glCreateShader(kind);
        glShaderBinary(1, &s, 0, code.as_ptr().cast(), code.len() as i32);
        glAttachShader(p, s);
    }
    glLinkProgram(p);
    let mut ok = 0;
    glGetProgramiv(p, 0x8B82, &mut ok);
    if ok == 0 { Err("shader program did not link") } else { Ok(p) }
}

pub const LIVE_VS: &core::ffi::CStr = match core::ffi::CStr::from_bytes_with_nul(concat!(include_str!("../shaders/live.vert"), "\0").as_bytes()) { Ok(s) => s, Err(_) => panic!() };
pub const LIVE_FS: &core::ffi::CStr = match core::ffi::CStr::from_bytes_with_nul(concat!(include_str!("../shaders/live.frag"), "\0").as_bytes()) { Ok(s) => s, Err(_) => panic!() };

fn text(b: &[u8]) -> String { String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).into_owned() }

/// Runs only the compiler: code size and checksum. The same text must give the same checksum
/// on a PC and on the console.
#[cfg(feature = "no-gpu-selftest")]
pub fn compile_check(vertex: bool, src: &core::ffi::CStr) -> Result<(i32, u32), String> {
    extern "C" { fn rs_compile_check(vertex: i32, src: *const c_char, sum: *mut u32, log: *mut u8, cap: i32) -> i32; }
    let (mut sum, mut log) = (0, [0u8; 1024]);
    match unsafe { rs_compile_check(vertex as i32, src.as_ptr(), &mut sum, log.as_mut_ptr(), 1024) } {
        0 => Err(text(&log)),
        n => Ok((n, sum)),
    }
}

/// The way Android games make shaders: text in, compiled by the driver at run time.
unsafe fn program_from_text(vs: &core::ffi::CStr, fs: &core::ffi::CStr) -> Result<u32, String> {
    let p = glCreateProgram();
    for (kind, src) in [(0x8B31, vs), (0x8B30, fs)] {
        let s = glCreateShader(kind);
        glShaderSource(s, 1, &src.as_ptr(), core::ptr::null());
        glCompileShader(s);
        let mut ok = 0;
        glGetShaderiv(s, 0x8B81, &mut ok);
        if ok == 0 {
            let mut log = [0u8; 1024];
            glGetShaderInfoLog(s, 1024, core::ptr::null_mut(), log.as_mut_ptr());
            return Err(text(&log));
        }
        glAttachShader(p, s);
    }
    glLinkProgram(p);
    let mut ok = 0;
    glGetProgramiv(p, 0x8B82, &mut ok);
    if ok == 0 { Err("program did not link".into()) } else { Ok(p) }
}

unsafe fn texture(w: usize, f: impl Fn(usize, usize) -> u32) -> u32 {
    let px: alloc::vec::Vec<u32> = (0..w * w).map(|i| f(i % w, i / w)).collect();
    let mut t = 0;
    glGenTextures(1, &mut t);
    glBindTexture(TEX2D, t);
    for (k, x) in [(0x2801, 0x2601), (0x2800, 0x2601), (0x2802, 0x2901), (0x2803, 0x2901)] { glTexParameteri(TEX2D, k, x); }
    glTexImage2D(TEX2D, 0, RGBA as i32, w as i32, w as i32, 0, RGBA, 0x1401, px.as_ptr().cast());
    t
}

/// The same 200 cubes, drawn with shaders that the console itself compiled from text.
pub struct Live { program: u32, vb: u32, tex: [u32; 2], place: i32, time: i32, view: i32, light: i32 }
impl Live {
    /// # Safety
    /// Same thread as `Scene::new`.
    pub unsafe fn new() -> Result<Self, String> {
        let program = program_from_text(LIVE_VS, LIVE_FS)?;
        // Eight copies of the cube: the shader picks the place by vertex number.
        let one = cube_mesh();
        let mut v = alloc::vec::Vec::with_capacity(one.len() * 8);
        for _ in 0..8 { v.extend_from_slice(&one) }
        let vb = buffer(&v);
        // A frame with see-through holes (tests discard) and a fine checker.
        let albedo = texture(64, |x, y| if x / 8 == 0 || x / 8 == 7 || y / 8 == 0 || y / 8 == 7 { 0xFFFF_FFFF }
            else if (24..40).contains(&x) && (24..40).contains(&y) { 0 } else { 0xFFC0_C0C0 });
        let detail = texture(32, |x, y| if (x / 16 + y / 16) % 2 == 0 { 0xFFFF_FFFF } else { 0xFF90_9090 });
        let u = |n: &core::ffi::CStr| glGetUniformLocation(program, n.as_ptr());
        let l = Live { program, vb, tex: [albedo, detail], place: u(c"u_place"), time: u(c"u_time"), view: u(c"u_viewProj"), light: u(c"u_light") };
        glUseProgram(program);
        glUniform1i(u(c"u_albedo"), 0);
        glUniform1i(u(c"u_detail"), 1);
        if l.place < 0 || l.time < 0 || l.view < 0 || l.light < 0 { return Err("a uniform is missing".into()) }
        match glGetError() { 0 => Ok(l), e => Err(alloc::format!("OpenGL error {e:#x}")) }
    }

    unsafe fn draw(&self, view: &M4, time: f32) {
        glUseProgram(self.program);
        glBindBuffer(ARRAY, self.vb);
        attribs(self.program, 32, &[(c"a_pos", 3, 0), (c"a_normal", 3, 12), (c"a_uv", 2, 24)]);
        for i in 0..2 { glActiveTexture(0x84C0 + i as u32); glBindTexture(TEX2D, self.tex[i]); }
        glUniformMatrix4fv(self.view, 1, 0, view.as_ptr());
        glUniform1f(self.time, time);
        glUniform3f(self.light, 0.37, 0.84, 0.40);
        for batch in 0..CUBES / 8 {
            let mut p = [0f32; 32];
            for k in 0..8 {
                let at = place(batch * 8 + k);
                p[k * 4..k * 4 + 3].copy_from_slice(&at);
                p[k * 4 + 3] = 0.9;
            }
            glUniform4fv(self.place, 8, p.as_ptr());
            glDrawArrays(4, 0, 36 * 8);
        }
        for l in 0..3 { glDisableVertexAttribArray(l) }
    }
}

fn place(i: usize) -> [f32; 3] { [((i % 10) as f32 - 4.5) * 3.0, (i / 100) as f32 * 3.0 - 1.5, ((i / 10 % 10) as f32 - 4.5) * 3.0] }

/// Six faces, two triangles each: position, normal, texture coordinate.
fn cube_mesh() -> alloc::vec::Vec<f32> {
    let mut v = alloc::vec::Vec::with_capacity(36 * 8);
    for axis in 0..3 {
        for s in [1.0f32, -1.0] {
            for (a, b) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let (mut p, mut n) = ([0.0f32; 3], [0.0f32; 3]);
                p[axis] = s; p[(axis + 1) % 3] = a * s; p[(axis + 2) % 3] = b;
                n[axis] = s;
                v.extend_from_slice(&p); v.extend_from_slice(&n); v.extend_from_slice(&[(a + 1.0) / 2.0, (b + 1.0) / 2.0]);
            }
        }
    }
    v
}

unsafe fn attribs(p: u32, stride: usize, list: &[(&core::ffi::CStr, i32, usize)]) {
    for &(name, n, off) in list {
        let l = glGetAttribLocation(p, name.as_ptr());
        if l >= 0 {
            glEnableVertexAttribArray(l as u32);
            glVertexAttribPointer(l as u32, n, FLOAT, 0, stride as i32, off as _);
        }
    }
}

unsafe fn buffer(v: &[f32]) -> u32 {
    let mut b = 0;
    glGenBuffers(1, &mut b);
    glBindBuffer(ARRAY, b);
    glBufferData(ARRAY, core::mem::size_of_val(v) as isize, v.as_ptr().cast(), STATIC);
    b
}

type M4 = [f32; 16];
fn mul(a: &M4, b: &M4) -> M4 {
    core::array::from_fn(|i| (0..4).map(|k| a[k * 4 + i % 4] * b[i / 4 * 4 + k]).sum())
}
extern "C" { fn sinf(x: f32) -> f32; fn cosf(x: f32) -> f32; }

pub const HUD_W: usize = 512;
pub const HUD_H: usize = 256;

/// Test scene: `CUBES` lit cubes with real depth testing, plus the text panel.
pub struct Scene { cube: u32, cube_vb: u32, hud: u32, hud_vb: u32, hud_tex: u32 }
pub const CUBES: usize = 200;

impl Scene {
    /// # Safety
    /// `ps4glInit` must have succeeded on this thread.
    pub unsafe fn new() -> Result<Self, &'static str> {
        macro_rules! sb { ($n:literal) => { include_bytes!(concat!(env!("ROSTATION_GEN"), "/", $n, ".sb")) } }
        let cube = program(sb!("cube.vert"), sb!("cube.frag"))?;
        let hud = program(sb!("hud.vert"), sb!("hud.frag"))?;
        let cube_vb = buffer(&cube_mesh());
        // Panel in the upper left corner, texels doubled: x, y, u, v.
        let (r, b) = (-1.0 + 2.0 * 1024.0 / 1920.0, 1.0 - 2.0 * 512.0 / 1080.0);
        let hud_vb = buffer(&[-1.0, b, 0.0, 1.0, r, b, 1.0, 1.0, r, 1.0, 1.0, 0.0, -1.0, b, 0.0, 1.0, r, 1.0, 1.0, 0.0, -1.0, 1.0, 0.0, 0.0]);
        let mut hud_tex = 0;
        glGenTextures(1, &mut hud_tex);
        glBindTexture(TEX2D, hud_tex);
        for (k, x) in [(0x2801, 0x2600), (0x2800, 0x2600), (0x2802, 0x812F), (0x2803, 0x812F)] { glTexParameteri(TEX2D, k, x); }
        glTexImage2D(TEX2D, 0, RGBA as i32, HUD_W as i32, HUD_H as i32, 0, RGBA, 0x1401, core::ptr::null());
        match glGetError() { 0 => Ok(Scene { cube, cube_vb, hud, hud_vb, hud_tex }), _ => Err("OpenGL error while creating the scene") }
    }

    /// # Safety
    /// `px` holds `HUD_W * HUD_H` pixels; same thread as `new`.
    pub unsafe fn set_text(&self, px: &[u32]) {
        assert_eq!(px.len(), HUD_W * HUD_H);
        glBindTexture(TEX2D, self.hud_tex);
        glTexSubImage2D(TEX2D, 0, 0, 0, HUD_W as i32, HUD_H as i32, RGBA, 0x1401, px.as_ptr().cast());
    }

    /// # Safety
    /// Same thread as `new`.
    pub unsafe fn draw(&self, live: Option<(&Live, f32)>, yaw: f32, pitch: f32, dist: f32) {
        glDisable(0x0C11); // scissor
        glDisable(0x0BE2); // blend
        glEnable(0x0B71);  // depth test
        glDisable(0x0B44); // culling
        glViewport(0, 0, 1920, 1080);
        glClearColor(0.04, 0.06, 0.10, 1.0);
        glClear(0x4100);
        let (sy, cy, sx, cx) = (sinf(yaw), cosf(yaw), sinf(pitch), cosf(pitch));
        let ry = [cy, 0.0, -sy, 0.0, 0.0, 1.0, 0.0, 0.0, sy, 0.0, cy, 0.0, 0.0, 0.0, 0.0, 1.0];
        let rx = [1.0, 0.0, 0.0, 0.0, 0.0, cx, sx, 0.0, 0.0, -sx, cx, 0.0, 0.0, 0.0, 0.0, 1.0];
        let (near, far, f) = (0.1f32, 200.0f32, 1.8f32);
        let proj = [f * 9.0 / 16.0, 0.0, 0.0, 0.0, 0.0, f, 0.0, 0.0, 0.0, 0.0, (far + near) / (near - far), -1.0, 0.0, 0.0, 2.0 * far * near / (near - far), 0.0];
        let back = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -dist, 1.0];
        let view = mul(&proj, &mul(&back, &mul(&rx, &ry)));
        if let Some((l, time)) = live { l.draw(&view, time) } else {
        glUseProgram(self.cube);
        glBindBuffer(ARRAY, self.cube_vb);
        attribs(self.cube, 32, &[(c"a_pos", 3, 0), (c"a_normal", 3, 12)]);
        let (mvp, color) = (glGetUniformLocation(self.cube, c"u_mvp".as_ptr()), glGetUniformLocation(self.cube, c"u_color".as_ptr()));
        for i in 0..CUBES {
            let [x, y, z] = place(i);
            let model = [0.9, 0.0, 0.0, 0.0, 0.0, 0.9, 0.0, 0.0, 0.0, 0.0, 0.9, 0.0, x, y, z, 1.0];
            glUniformMatrix4fv(mvp, 1, 0, mul(&view, &model).as_ptr());
            glUniform4f(color, 0.3 + (i % 10) as f32 * 0.07, 0.35 + (i / 10 % 10) as f32 * 0.06, 0.9 - (i % 7) as f32 * 0.08, 1.0);
            glDrawArrays(4, 0, 36);
        }
        }
        glDisable(0x0B71);
        glEnable(0x0BE2);
        glBlendFunc(0x0302, 0x0303);
        glUseProgram(self.hud);
        glBindBuffer(ARRAY, self.hud_vb);
        attribs(self.hud, 16, &[(c"a_pos", 2, 0), (c"a_uv", 2, 8)]);
        glActiveTexture(0x84C0);
        glBindTexture(TEX2D, self.hud_tex);
        glUniform1i(glGetUniformLocation(self.hud, c"u_tex".as_ptr()), 0);
        glDrawArrays(4, 0, 6);
    }
}

/// Draws small pictures that need the newer functions and reads them back. Every step is logged
/// first: if the graphics chip stops, the log names the step.
/// # Safety
/// Same thread as `Scene::new`.
pub unsafe fn check() -> Result<usize, String> {
    use crate::orbis::log;
    const FB: u32 = 0x8D40;
    const N: i32 = 64;
    const VS: &core::ffi::CStr = c"#version 300 es\nin vec2 a_pos;\nvoid main() { gl_Position = vec4(a_pos, 0.0, 1.0); }\n";
    const FS: &core::ffi::CStr = c"#version 300 es\nprecision highp float;\nuniform vec4 u_color;\nout vec4 o;\nvoid main() { o = u_color; }\n";
    let program = program_from_text(VS, FS)?;
    let vb = buffer(&[-1.0, -1.0, 3.0, -1.0, -1.0, 3.0]);
    let (mut fb, mut rb) = (0, 0);
    let tex = [texture(N as usize, |_, _| 0), texture(N as usize, |_, _| 0)];
    glGenFramebuffers(1, &mut fb);
    glGenRenderbuffers(1, &mut rb);
    glBindRenderbuffer(0x8D41, rb);
    glRenderbufferStorage(0x8D41, 0x88F0, N, N);
    glBindFramebuffer(FB, fb);
    glFramebufferTexture2D(FB, 0x8CE0, TEX2D, tex[0], 0);
    glFramebufferRenderbuffer(FB, 0x821A, 0x8D41, rb);
    for c in [0x0B71, 0x0BE2, 0x0B44, 0x0C11, 0x0B90] { glDisable(c) }
    glColorMask(1, 1, 1, 1);
    glViewport(0, 0, N, N);
    let color = glGetUniformLocation(program, c"u_color".as_ptr());
    // Fills a rectangle through the shader, so depth and stencil tests apply.
    let fill = |x, y, w, h, c: [f32; 4]| {
        glUseProgram(program);
        glBindBuffer(ARRAY, vb);
        attribs(program, 8, &[(c"a_pos", 2, 0)]);
        glUniform4f(color, c[0], c[1], c[2], c[3]);
        glEnable(0x0C11);
        glScissor(x, y, w, h);
        glDrawArrays(4, 0, 3);
        glDisable(0x0C11);
    };
    let read = |x, y| { let mut p = [0u8; 4]; glReadPixels(x, y, 1, 1, RGBA, 0x1401, p.as_mut_ptr().cast()); p };
    const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
    const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
    const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
    let (r, g, b, black) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [0, 0, 0, 255]);
    let mut n = 0;
    let result = (|| {
        macro_rules! want { ($name:literal, $got:expr, $right:expr) => {
            let (got, right) = ($got, $right);
            if got != right { return Err(alloc::format!("{}: {got:?} instead of {right:?}, OpenGL error {:#x}", $name, glGetError())) }
            n += 1;
        } }
        glGetError();
        log("graphics step: clear");
        glClearColor(0.0, 0.0, 0.0, 1.0);
        glClearStencil(0);
        glStencilMask(0xff);
        glClear(0x4500);
        want!("clear", (glCheckFramebufferStatus(FB), read(5, 5)), (0x8CD5, black));
        log("graphics step: stencil write");
        glEnable(0x0B90);
        glColorMask(0, 0, 0, 0);
        glStencilFunc(0x0207, 5, 0xff);
        glStencilOp(0x1E00, 0x1E00, 0x1E01);
        fill(0, 0, N / 2, N, RED);
        glStencilOp(0x1E00, 0x1E00, 0x1E02); // one more in the lower half
        fill(0, 0, N, N / 2, RED);
        glColorMask(1, 1, 1, 1);
        glStencilOp(0x1E00, 0x1E00, 0x1E00);
        log("graphics step: stencil test");
        glStencilFunc(0x0202, 5, 0xff);
        fill(0, 0, N, N, RED);
        want!("stencil is 5", [read(5, 60), read(60, 60), read(5, 5), read(60, 5)], [r, black, black, black]);
        glStencilFunc(0x0202, 6, 0xff);
        fill(0, 0, N, N, GREEN);
        want!("stencil is 6", [read(5, 60), read(60, 60), read(5, 5), read(60, 5)], [r, black, g, black]);
        glStencilFunc(0x0202, 1, 0x3);
        fill(0, 0, N, N, BLUE);
        want!("stencil with a mask", [read(5, 60), read(60, 60), read(5, 5), read(60, 5)], [b, black, g, b]);
        log("graphics step: stencil clear");
        glClearStencil(9);
        glClear(0x400);
        glStencilFunc(0x0202, 9, 0xff);
        fill(0, 0, N, N, RED);
        want!("stencil after a clear", [read(5, 60), read(60, 5)], [r, r]);
        glDisable(0x0B90);

        log("graphics step: copy to a texture");
        fill(0, 0, 16, 16, GREEN);
        glBindTexture(TEX2D, tex[1]);
        glCopyTexSubImage2D(TEX2D, 0, 32, 8, 8, 8, 16, 16); // green up to 16, red after it
        glFramebufferTexture2D(FB, 0x8CE0, TEX2D, tex[1], 0);
        want!("glCopyTexSubImage2D", [read(33, 9), read(39, 15), read(41, 9), read(47, 23), read(31, 9), read(48, 9)], [g, g, r, r, [0; 4], [0; 4]]);
        log("graphics step: compressed texture");
        let block = [0x00u8, 0xF8, 0, 0, 0, 0, 0, 0]; // DXT1, all pixels red
        glCompressedTexSubImage2D(TEX2D, 0, 8, 40, 4, 4, 0x83F1, 8, block.as_ptr().cast());
        want!("glCompressedTexSubImage2D", [read(8, 40), read(11, 43), read(12, 40), read(8, 44)], [r, r, [0; 4], [0; 4]]);

        log("graphics step: offscreen surface");
        glBindFramebuffer(FB, 0);
        // One picture for all runs: nothing removes it.
        static PICTURE: core::sync::atomic::AtomicPtr<c_void> = core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());
        if PICTURE.load(core::sync::atomic::Ordering::Relaxed).is_null() { PICTURE.store(ps4glCreateOffscreen(N, N), core::sync::atomic::Ordering::Relaxed) }
        let p = PICTURE.load(core::sync::atomic::Ordering::Relaxed);
        want!("offscreen surface", !p.is_null() && ps4glDrawTo(p) == 1, true);
        glClearColor(0.0, 0.0, 1.0, 1.0);
        glClear(0x4100);
        fill(0, 0, 8, 8, GREEN);
        want!("drawing offscreen", [read(4, 4), read(20, 20)], [g, b]);
        want!("OpenGL errors", glGetError(), 0);
        Ok(())
    })();
    ps4glDrawTo(core::ptr::null_mut());
    glBindFramebuffer(FB, 0);
    glDisable(0x0B90);
    glColorMask(1, 1, 1, 1);
    glDeleteFramebuffers(1, &fb);
    glDeleteRenderbuffers(1, &rb);
    glDeleteTextures(2, tex.as_ptr());
    glDeleteBuffers(1, &vb);
    glDeleteProgram(program);
    result.map(|_| n)
}

/// The OpenGL ES 3 features that Roblox uses and RoStation's own scene does not. Every result is
/// read back from the GPU. A wrong one does not stop the others: one run should tell everything.
/// # Safety
/// Same thread as the scene.
pub unsafe fn check_es3() -> (usize, alloc::vec::Vec<String>) {
    use alloc::{format, string::ToString, vec, vec::Vec};
    type C = [u8; 4];
    const FB: u32 = 0x8D40;
    const N: i32 = 32;
    const CUBE: u32 = 0x8513;
    const VOLUME: u32 = 0x806F;
    const LAYERS: u32 = 0x8C1A;
    const R: C = [255, 0, 0, 255];
    const G: C = [0, 255, 0, 255];
    const B: C = [0, 0, 255, 255];
    const W: C = [255; 4];
    const K: C = [0, 0, 0, 255];
    const VS: &core::ffi::CStr = c"#version 300 es\nin vec2 a_pos;\nout vec2 uv;\nvoid main() { uv = a_pos * 0.5 + 0.5; gl_Position = vec4(a_pos, 0.0, 1.0); }\n";
    let (mut passed, mut wrong) = (0, Vec::new());
    let vb = buffer(&[-1.0, -1.0, 3.0, -1.0, -1.0, 3.0]);
    let (mut fb, mut made) = (0, Vec::new());
    glGenFramebuffers(1, &mut fb);
    for c in [0x0B71, 0x0BE2, 0x0B44, 0x0C11, 0x0B90] { glDisable(c) }
    glColorMask(1, 1, 1, 1);
    glActiveTexture(0x84C0);
    let mut new = |kind: u32, nearest_mips: bool| {
        let mut t = 0;
        glGenTextures(1, &mut t);
        glBindTexture(kind, t);
        for (k, v) in [(0x2801, if nearest_mips { 0x2700 } else { 0x2600 }), (0x2800, 0x2600), (0x2802, 0x812F), (0x2803, 0x812F), (0x8072, 0x812F)] { glTexParameteri(kind, k, v) }
        made.push(t);
        t
    };
    let target = new(TEX2D, false);
    glTexStorage2D(TEX2D, 1, 0x8058, N, N);
    glBindFramebuffer(FB, fb);
    glFramebufferTexture2D(FB, 0x8CE0, TEX2D, target, 0);
    let read = |x, y| -> C { let mut p = [0u8; 4]; glReadPixels(x, y, 1, 1, RGBA, 0x1401, p.as_mut_ptr().cast()); p };
    let flat = |c: C, n: usize| -> Vec<C> { vec![c; n] };
    macro_rules! want { ($name:expr, $got:expr, $right:expr) => {{
        let (got, right) = ($got, $right);
        let e = glGetError();
        if got == right && e == 0 { passed += 1 } else { wrong.push(format!("{}: {got:?} instead of {right:?}, OpenGL error {e:#x}", $name)) }
    }} }
    // Draws the whole target with a fragment shader.
    let draw = |p: u32| {
        glUseProgram(p);
        glViewport(0, 0, N, N);
        glBindBuffer(ARRAY, vb);
        attribs(p, 8, &[(c"a_pos", 2, 0)]);
        glDrawArrays(4, 0, 3);
    };
    macro_rules! shade { ($name:expr, $src:expr, $with:expr, $run:expr) => { match program_from_text($with, $src) {
        Ok(p) => { #[allow(unused_mut)] let mut run = $run; run(p); glDeleteProgram(p) }
        Err(e) => wrong.push(format!("{}: {e}", $name)),
    } } }
    glGetError();

    crate::orbis::log("graphics step: uniform blocks");
    shade!("uniform blocks", c"#version 300 es\nprecision highp float;\nlayout(std140) uniform One { vec4 pad; vec4 a[2]; };\nlayout(std140) uniform Two { vec4 b; };\nuniform vec4 c;\nin vec2 uv;\nout vec4 o;\nvoid main() { o = a[1] + b + c; }\n", VS, |p| {
        let mut data = [0f32; 80];
        data[8] = 1.0; // One.a[1].r
        data[64 + 1] = 1.0; // Two.b.g, 256 bytes further
        let ub = buffer(&data);
        glBindBufferRange(0x8A11, 3, ub, 0, 48);
        glBindBufferRange(0x8A11, 5, ub, 256, 16);
        glUniformBlockBinding(p, glGetUniformBlockIndex(p, c"One".as_ptr()), 3);
        glUniformBlockBinding(p, glGetUniformBlockIndex(p, c"Two".as_ptr()), 5);
        glUseProgram(p);
        glUniform4f(glGetUniformLocation(p, c"c".as_ptr()), 0.0, 0.0, 0.0, 1.0);
        draw(p);
        want!("uniform blocks", read(9, 9), [255, 255, 0, 255]);
        // New values through a mapping, after a draw that used the old ones.
        glBindBuffer(0x8A11, ub);
        let m: *mut f32 = glMapBufferRange(0x8A11, 0, 48, 2).cast();
        if !m.is_null() { *m.add(8) = 0.0; *m.add(10) = 1.0; }
        glUnmapBuffer(0x8A11);
        glBindBufferRange(0x8A11, 3, ub, 0, 48);
        draw(p);
        want!("a mapped uniform block", read(9, 9), [0, 255, 255, 255]);
        glBindBuffer(0x8A11, 0);
        glDeleteBuffers(1, &ub);
    });

    crate::orbis::log("graphics step: mip levels");
    new(TEX2D, true);
    glTexStorage2D(TEX2D, 5, 0x8058, 16, 12);
    let colors = [R, G, B, W, [255, 255, 0, 255]];
    for (l, c) in colors.iter().enumerate() {
        let (w, h) = ((16 >> l).max(1), (12 >> l).max(1));
        glTexSubImage2D(TEX2D, l as i32, 0, 0, w, h, RGBA, 0x1401, flat(*c, (w * h) as usize).as_ptr().cast());
    }
    const LOD: &core::ffi::CStr = c"#version 300 es\nprecision highp float;\nuniform sampler2D t;\nuniform float l;\nin vec2 uv;\nout vec4 o;\nvoid main() { o = textureLod(t, uv, l); }\n";
    shade!("mip levels", LOD, VS, |p| {
        let got: Vec<C> = (0..5).map(|l| { glUseProgram(p); glUniform1f(glGetUniformLocation(p, c"l".as_ptr()), l as f32); draw(p); read(20, 20) }).collect();
        want!("mip levels", got, colors.to_vec());
        let auto = new(TEX2D, true);
        glTexStorage2D(TEX2D, 5, 0x8058, 16, 16);
        let half: Vec<C> = (0..256).map(|i| if i % 16 < 8 { R } else { G }).collect();
        glTexSubImage2D(TEX2D, 0, 0, 0, 16, 16, RGBA, 0x1401, half.as_ptr().cast());
        glGenerateMipmap(TEX2D);
        glBindTexture(TEX2D, auto);
        glUniform1f(glGetUniformLocation(p, c"l".as_ptr()), 3.0);
        draw(p);
        want!("glGenerateMipmap", [read(4, 4), read(28, 28)], [R, G]);
    });

    crate::orbis::log("graphics step: cube map");
    new(CUBE, true);
    glTexStorage2D(CUBE, 3, 0x8058, 4, 4);
    let sides = [R, G, B, W, [255, 255, 0, 255], [0, 255, 255, 255]];
    for l in 0..3 { for (f, c) in sides.iter().enumerate() {
        let c = if l == 1 { sides[5 - f] } else { *c };
        glTexSubImage2D(0x8515 + f as u32, l, 0, 0, 4 >> l, 4 >> l, RGBA, 0x1401, flat(c, 16).as_ptr().cast())
    } }
    shade!("cube map", c"#version 300 es\nprecision highp float;\nuniform samplerCube t;\nuniform vec4 d;\nin vec2 uv;\nout vec4 o;\nvoid main() { o = textureLod(t, d.xyz, d.w); }\n", VS, |p| {
        for l in 0..2 {
            let got: Vec<C> = (0..6).map(|f| {
                let mut d = [0.1, 0.2, 0.1, l as f32];
                d[f / 2] = if f % 2 == 0 { 1.0 } else { -1.0 };
                glUseProgram(p);
                glUniform4f(glGetUniformLocation(p, c"d".as_ptr()), d[0], d[1], d[2], d[3]);
                draw(p);
                read(3, 3)
            }).collect();
            let mut right = sides.to_vec();
            if l == 1 { right.reverse() }
            want!(format!("cube map, level {l}"), got, right);
        }
    });

    crate::orbis::log("graphics step: 3D texture and texture array");
    for (kind, name, src) in [
        (VOLUME, "3D texture", c"#version 300 es\nprecision highp float;\nuniform highp sampler3D t;\nuniform vec4 d;\nin vec2 uv;\nout vec4 o;\nvoid main() { o = textureLod(t, vec3(uv, (d.x + 0.5) / d.y), d.z); }\n"),
        (LAYERS, "texture array", c"#version 300 es\nprecision highp float;\nuniform highp sampler2DArray t;\nuniform vec4 d;\nin vec2 uv;\nout vec4 o;\nvoid main() { o = textureLod(t, vec3(uv, d.x), d.z); }\n"),
    ] {
        new(kind, true);
        glTexStorage3D(kind, 2, 0x8058, 8, 4, 4);
        let px: Vec<C> = (0..128).map(|i| sides[i / 32]).collect();
        glTexSubImage3D(kind, 0, 0, 0, 0, 8, 4, 4, RGBA, 0x1401, px.as_ptr().cast());
        let small = if kind == VOLUME { 2 } else { 4 };
        let px: Vec<C> = (0..8 * small as usize).map(|i| sides[5 - i / 8]).collect();
        glTexSubImage3D(kind, 1, 0, 0, 0, 4, 2, small, RGBA, 0x1401, px.as_ptr().cast());
        shade!(name, src, VS, |p| {
            let mut one = |z: i32, n: i32, l: i32| { glUseProgram(p); glUniform4f(glGetUniformLocation(p, c"d".as_ptr()), z as f32, n as f32, l as f32, 0.0); draw(p); read(20, 9) };
            let got: Vec<C> = (0..4).map(|z| one(z, 4, 0)).collect();
            let low: Vec<C> = (0..small).map(|z| one(z, small, 1)).collect();
            want!(name, got, sides[..4].to_vec());
            want!(format!("{name}, level 1"), low, (0..small as usize).map(|z| sides[5 - z]).collect::<Vec<C>>());
        });
    }

    crate::orbis::log("graphics step: drawing into levels and layers");
    let layers = new(LAYERS, true);
    glTexStorage3D(LAYERS, 2, 0x8058, 16, 16, 3);
    let one = |attach: &dyn Fn(), c: [f32; 4]| { attach(); glClearColor(c[0], c[1], c[2], c[3]); glClear(0x4000) };
    let to = |l, z| glFramebufferTextureLayer(FB, 0x8CE0, layers, l, z);
    one(&|| to(0, 0), [0.0, 0.0, 0.0, 1.0]);
    one(&|| to(0, 2), [1.0, 0.0, 0.0, 1.0]);
    one(&|| to(1, 1), [0.0, 1.0, 0.0, 1.0]);
    let got = [(0, 0), (0, 2), (1, 1)].map(|(l, z)| { to(l, z); read(3, 3) });
    want!("drawing into levels and layers", got, [K, R, G]);

    crate::orbis::log("graphics step: ETC2");
    {
        // One block of a single colour: opaque alpha, red 255, nothing else but the smallest step of the table.
        let t = new(TEX2D, false);
        glTexStorage2D(TEX2D, 1, 0x9278, 4, 4);
        glCompressedTexSubImage2D(TEX2D, 0, 0, 0, 4, 4, 0x9278, 16, [255u8, 0, 0, 0, 0, 0, 0, 0, 0xF8, 0, 0, 2, 0, 0, 0, 0].as_ptr().cast());
        glFramebufferTexture2D(FB, 0x8CE0, TEX2D, t, 0);
        want!("ETC2", read(2, 2), [255, 2, 2, 255]);
    }

    crate::orbis::log("graphics step: several colour targets");
    let two = [new(TEX2D, false), new(TEX2D, false)];
    for t in two { glBindTexture(TEX2D, t); glTexStorage2D(TEX2D, 1, 0x8058, N, N) }
    for (i, t) in two.iter().enumerate() { glFramebufferTexture2D(FB, 0x8CE0 + i as u32, TEX2D, *t, 0) }
    glDrawBuffers(2, [0x8CE0, 0x8CE1].as_ptr());
    glClearBufferfv(0x1800, 1, [0.0f32, 0.0, 1.0, 1.0].as_ptr());
    glReadBuffer(0x8CE1);
    want!("glClearBufferfv", (glCheckFramebufferStatus(FB), read(3, 3)), (0x8CD5, B));
    shade!("several colour targets", c"#version 300 es\nprecision highp float;\nin vec2 uv;\nlayout(location = 0) out vec4 a;\nlayout(location = 1) out vec4 b;\nvoid main() { a = vec4(1, 0, 0, 1); b = vec4(0, 1, 0, 1); }\n", VS, |p| {
        draw(p);
        let second = read(3, 3);
        glReadBuffer(0x8CE0);
        want!("several colour targets", [read(3, 3), second], [R, G]);
    });
    glReadBuffer(0x8CE0);
    glFramebufferTexture2D(FB, 0x8CE1, TEX2D, 0, 0);
    glDrawBuffers(1, [0x8CE0].as_ptr());
    glFramebufferTexture2D(FB, 0x8CE0, TEX2D, target, 0);

    crate::orbis::log("graphics step: instances");
    shade!("instances", c"#version 300 es\nprecision highp float;\nin vec4 c;\nout vec4 o;\nvoid main() { o = c; }\n",
        c"#version 300 es\nin vec2 a_pos;\nlayout(std140) uniform Each { vec4 a_c[3]; };\nout vec4 c;\nvoid main() { c = a_c[gl_InstanceID]; gl_Position = vec4((a_pos.x * 0.5 + 0.5) * 0.5 - 1.0 + float(gl_InstanceID) * 0.5, a_pos.y, 0.0, 1.0); }\n", |p| {
        glClearColor(0.0, 0.0, 0.0, 1.0);
        glClear(0x4000);
        glUseProgram(p);
        let quad = buffer(&[-1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0]);
        attribs(p, 8, &[(c"a_pos", 2, 0)]);
        let each = buffer(&[1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0]);
        glBindBufferRange(0x8A11, 0, each, 0, 48);
        glDrawArraysInstanced(5, 0, 4, 3);
        want!("instances", [read(4, 9), read(12, 9), read(20, 9), read(28, 9)], [R, G, B, K]);
        // The same with indices, as the client draws the parts of a game: 16 and 32 bits, not from the start.
        for (name, kind, words) in [("instances with 16-bit indices", 0x1403, &[0x0000_FFFFu32, 0x0002_0001, 0x0000_0003][..]), ("instances with 32-bit indices", 0x1405, &[9, 0, 1, 2, 2, 1, 3][..])] {
            glClear(0x4000);
            let mut ib = 0;
            glGenBuffers(1, &mut ib);
            glBindBuffer(0x8893, ib);
            glBufferData(0x8893, core::mem::size_of_val(words) as isize, words.as_ptr().cast(), STATIC);
            if kind == 0x1403 { glDrawElementsInstanced(5, 4, kind, 2 as *const c_void, 3) } else { glDrawElementsInstanced(4, 6, kind, 4 as *const c_void, 3) }
            want!(name, [read(4, 9), read(12, 9), read(20, 9), read(28, 9)], [R, G, B, K]);
            glDeleteBuffers(1, &ib);
        }
        glDeleteBuffers(2, [quad, each].as_ptr());
    });

    crate::orbis::log("graphics step: changing a buffer in use");
    shade!("changing a buffer in use", c"#version 300 es\nprecision highp float;\nin vec4 c;\nout vec4 o;\nvoid main() { o = c; }\n",
        c"#version 300 es\nin vec2 a_pos;\nin vec4 a_c;\nout vec4 c;\nvoid main() { c = a_c; gl_Position = vec4(a_pos, 0.0, 1.0); }\n", |p| {
        let mut v = [0.0f32; 64]; // four corners of 6 numbers, the rest stays as it is
        for (i, (x, y)) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)].into_iter().enumerate() { v[i * 6..][..6].copy_from_slice(&[x, y, 1.0, 0.0, 0.0, 1.0]) }
        let b = buffer(&v);
        glUseProgram(p);
        attribs(p, 24, &[(c"a_pos", 2, 0), (c"a_c", 4, 8)]);
        glClearColor(0.0, 0.0, 0.0, 1.0); glClear(0x4000);
        glEnable(0x0C11);
        glScissor(0, 0, 8, 32); glDrawArrays(5, 0, 4);
        for i in 0..4 { glBufferSubData(ARRAY, 8 + 24 * i, 16, [0.0f32, 1.0, 0.0, 1.0].as_ptr().cast()) }
        glScissor(8, 0, 8, 32); glDrawArrays(5, 0, 4);
        // Without a flag for it, the corners in the mapped range have to stay.
        let m: *mut f32 = glMapBufferRange(ARRAY, 4, 92, 2).cast();
        if !m.is_null() { for i in 0..4 { m.add(1 + 6 * i).copy_from([0.0f32, 0.0, 1.0, 1.0].as_ptr(), 4) } }
        glUnmapBuffer(ARRAY);
        glScissor(16, 0, 8, 32); glDrawArrays(5, 0, 4);
        for i in 0..4 {
            let m: *mut f32 = glMapBufferRange(ARRAY, 8 + 24 * i, 16, 2 | 4).cast();
            if !m.is_null() { m.copy_from([1.0f32, 0.0, 0.0, 1.0].as_ptr(), 4) }
            glUnmapBuffer(ARRAY);
        }
        glScissor(24, 0, 8, 32); glDrawArrays(5, 0, 4);
        glDisable(0x0C11);
        want!("changing a buffer in use", [read(4, 9), read(12, 9), read(20, 9), read(28, 9)], [R, G, B, R]);
        glBufferSubData(ARRAY, 200, 4, [5.0f32].as_ptr().cast());
        glDrawArrays(5, 0, 4);
        glBufferSubData(ARRAY, 204, 4, [6.0f32].as_ptr().cast());
        let m: *const f32 = glMapBufferRange(ARRAY, 0, 256, 1).cast();
        want!("reading a changed buffer", if m.is_null() { [0.0; 5] } else { [*m, *m.add(2), *m.add(50), *m.add(51), *m.add(52)] }, [-1.0, 1.0, 5.0, 6.0, 0.0]);
        glUnmapBuffer(ARRAY);
        glDeleteBuffers(1, &b);
    });

    crate::orbis::log("graphics step: changing a texture in use");
    let t = new(TEX2D, false);
    glTexStorage2D(TEX2D, 1, 0x8058, 8, 8);
    glTexSubImage2D(TEX2D, 0, 0, 0, 8, 8, RGBA, 0x1401, flat(R, 64).as_ptr().cast());
    shade!("changing a texture in use", c"#version 300 es\nprecision highp float;\nuniform sampler2D t;\nin vec2 uv;\nout vec4 o;\nvoid main() { o = texture(t, uv); }\n", VS, |p| {
        glBindTexture(TEX2D, t);
        glEnable(0x0C11);
        glScissor(0, 0, 16, 32); draw(p);
        glTexSubImage2D(TEX2D, 0, 4, 0, 4, 8, RGBA, 0x1401, flat(G, 32).as_ptr().cast());
        glScissor(16, 0, 16, 32); draw(p);
        glDisable(0x0C11);
        want!("changing a texture in use", [read(4, 9), read(12, 9), read(28, 9)], [R, R, G]);
        glScissor(0, 0, 16, 32); draw(p);
        want!("a texture after a change", [read(4, 9), read(28, 9)], [R, G]);
    });

    crate::orbis::log("graphics step: copying the picture into a texture");
    let copy = new(TEX2D, false);
    glTexStorage2D(TEX2D, 1, 0x8059, N, N); // RGB10_A2, as the client uses
    shade!("copying the picture into a texture", c"#version 300 es\nprecision highp float;\nuniform sampler2D t;\nin vec2 uv;\nout vec4 o;\nvoid main() { o = texture(t, uv); }\n", VS, |p| {
        glClearColor(0.0, 0.0, 1.0, 1.0); glClear(0x4000);
        glEnable(0x0C11); glScissor(0, 0, 8, 32); glClearColor(1.0, 0.0, 0.0, 1.0); glClear(0x4000); glDisable(0x0C11);
        glCopyTexSubImage2D(TEX2D, 0, 0, 0, 0, 0, N, N);
        glClearColor(0.0, 0.0, 0.0, 1.0); glClear(0x4000);
        glBindTexture(TEX2D, copy);
        draw(p);
        want!("copying the picture into a texture", [read(4, 9), read(20, 9)], [R, B]);
    });
    crate::orbis::log("graphics step: fence");
    let f = glFenceSync(0x9117, 0);
    want!("fence", { let r = glClientWaitSync(f, 1, 1_000_000_000); (r == 0x911A || r == 0x911C, read(3, 3)) }, (true, R));
    glDeleteSync(f);
    let version = core::ffi::CStr::from_ptr(glGetString(0x1F02)).to_string_lossy().to_string();
    if !version.contains("OpenGL ES 3") { wrong.push(version) }
    glBindFramebuffer(FB, 0);
    for k in [TEX2D, CUBE, VOLUME, LAYERS] { glBindTexture(k, 0) }
    glDeleteFramebuffers(1, &fb);
    glDeleteTextures(made.len() as i32, made.as_ptr());
    glDeleteBuffers(1, &vb);
    glUseProgram(0);
    (passed, wrong)
}
