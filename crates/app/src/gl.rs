//! OpenGL ES 2 subset provided by PS4GL_GNM (third_party/ps4gl_gnm), which drives the GPU.
#![allow(non_snake_case)]
use core::ffi::{c_char, c_void};

macro_rules! gl { ($(fn $n:ident($($a:ident: $t:ty),*) $(-> $r:ty)?;)*) => {
    extern "C" { $(pub fn $n($($a: $t),*) $(-> $r)?;)* }
} }
gl! {
    fn ps4glInit(pool: usize) -> i32;
    fn ps4glSwapBuffers();
    fn ps4glGetProcAddress(n: *const c_char) -> *mut c_void;
    fn glGetError() -> u32;
    fn glViewport(x: i32, y: i32, w: i32, h: i32);
    fn glClearColor(r: f32, g: f32, b: f32, a: f32);
    fn glClear(m: u32);
    fn glEnable(c: u32);
    fn glDisable(c: u32);
    fn glBlendFunc(s: u32, d: u32);
    fn glCreateShader(t: u32) -> u32;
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
    fn glVertexAttribPointer(i: u32, n: i32, t: u32, norm: u8, stride: i32, p: *const c_void);
    fn glGenTextures(n: i32, t: *mut u32);
    fn glActiveTexture(t: u32);
    fn glBindTexture(t: u32, x: u32);
    fn glTexParameteri(t: u32, n: u32, v: i32);
    fn glTexImage2D(t: u32, l: i32, i: i32, w: i32, h: i32, b: i32, f: u32, ty: u32, d: *const c_void);
    fn glTexSubImage2D(t: u32, l: i32, x: i32, y: i32, w: i32, h: i32, f: u32, ty: u32, d: *const c_void);
    fn glDrawArrays(m: u32, f: i32, n: i32);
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
        // Six faces, two triangles each: position + normal.
        let mut v = alloc::vec::Vec::with_capacity(36 * 6);
        for axis in 0..3 {
            for s in [1.0f32, -1.0] {
                for (a, b) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    let (mut p, mut n) = ([0.0f32; 3], [0.0f32; 3]);
                    p[axis] = s; p[(axis + 1) % 3] = a * s; p[(axis + 2) % 3] = b;
                    n[axis] = s;
                    v.extend_from_slice(&p); v.extend_from_slice(&n);
                }
            }
        }
        let cube_vb = buffer(&v);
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
    pub unsafe fn draw(&self, yaw: f32, pitch: f32, dist: f32) {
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
        glUseProgram(self.cube);
        glBindBuffer(ARRAY, self.cube_vb);
        attribs(self.cube, 24, &[(c"a_pos", 3, 0), (c"a_normal", 3, 12)]);
        let (mvp, color) = (glGetUniformLocation(self.cube, c"u_mvp".as_ptr()), glGetUniformLocation(self.cube, c"u_color".as_ptr()));
        for i in 0..CUBES {
            let (x, y, z) = ((i % 10) as f32 - 4.5, (i / 100) as f32 * 3.0 - 1.5, (i / 10 % 10) as f32 - 4.5);
            let model = [0.9, 0.0, 0.0, 0.0, 0.0, 0.9, 0.0, 0.0, 0.0, 0.0, 0.9, 0.0, x * 3.0, y, z * 3.0, 1.0];
            glUniformMatrix4fv(mvp, 1, 0, mul(&view, &model).as_ptr());
            glUniform4f(color, 0.3 + (i % 10) as f32 * 0.07, 0.35 + (i / 10 % 10) as f32 * 0.06, 0.9 - (i % 7) as f32 * 0.08, 1.0);
            glDrawArrays(4, 0, 36);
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
