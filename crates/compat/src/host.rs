//! Runs our Android sample on a Linux PC through the same loader and runtime as the console.
//! OpenGL calls are recorded, not drawn: this checks the Android layer, not graphics.
use android_loader::{Image, Memory, Prot};
use android_runtime::{input::*, Activity, Platform};
use std::sync::Mutex;

pub struct Mem;
impl Memory for Mem {
    fn map(&mut self, len: usize) -> Result<*mut u8, i32> {
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, 3, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) };
        if p == libc::MAP_FAILED { Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(-1)) } else { Ok(p.cast()) }
    }
    unsafe fn protect(&mut self, p: *mut u8, len: usize, prot: Prot) -> Result<(), i32> {
        let f = match prot { Prot::R => 1, Prot::RW => 3, Prot::RX => 5, Prot::RWX => 7 };
        if libc::mprotect(p.cast(), len, f) == 0 { Ok(()) } else { Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(-1)) }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect { pub color: [f32; 4], pub scissor: Option<[i32; 4]> }
#[derive(Default)]
struct Gl { color: [f32; 4], scissor: [i32; 4], on: bool, now: Vec<Rect>, last: Vec<Rect>, frames: usize }
static GL: Mutex<Gl> = Mutex::new(Gl { color: [0.0; 4], scissor: [0; 4], on: false, now: vec![], last: vec![], frames: 0 });
static LOG: Mutex<Vec<String>> = Mutex::new(vec![]);

extern "C" fn clear_color(r: f32, g: f32, b: f32, a: f32) { GL.lock().unwrap().color = [r, g, b, a] }
extern "C" fn clear(_m: u32) { let mut g = GL.lock().unwrap(); let r = Rect { color: g.color, scissor: g.on.then_some(g.scissor) }; g.now.push(r) }
extern "C" fn enable(c: u32) { if c == 0x0C11 { GL.lock().unwrap().on = true } }
extern "C" fn disable(c: u32) { if c == 0x0C11 { GL.lock().unwrap().on = false } }
extern "C" fn scissor(x: i32, y: i32, w: i32, h: i32) { GL.lock().unwrap().scissor = [x, y, w, h] }
extern "C" fn nothing() -> i32 { 0 }

fn symbol(n: &str) -> Option<usize> {
    Some(match n {
        "glClearColor" => clear_color as *const () as usize, "glClear" => clear as *const () as usize,
        "glEnable" => enable as *const () as usize, "glDisable" => disable as *const () as usize,
        "glScissor" => scissor as *const () as usize,
        // Shaders are not compiled here: the status stays 0 and the sample goes on without its cube.
        _ if n.starts_with("gl") => nothing as *const () as usize,
        "pthread_create" => libc::pthread_create as *const () as usize, "pthread_join" => libc::pthread_join as *const () as usize,
        "memcpy" => libc::memcpy as *const () as usize, "memset" => libc::memset as *const () as usize,
        "memmove" => libc::memmove as *const () as usize,
        _ => return None,
    })
}

/// Lets the sample draw at least `n` more frames and returns the last complete one.
fn frames(n: usize) -> Result<Vec<Rect>, String> {
    let goal = GL.lock().unwrap().frames + n;
    for _ in 0..5000 {
        { let g = GL.lock().unwrap(); if g.frames >= goal { return Ok(g.last.clone()) } }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    Err("the sample stopped drawing".into())
}

pub struct Outcome { pub log: Vec<String>, pub frames: usize }

/// Loads the sample, plays a short controller script and checks what it draws.
pub fn run(so: &[u8]) -> Result<Outcome, String> {
    android_runtime::install(Platform {
        claim: || {},
        offscreen: |_, _| 0, draw_to: |_| {},
        log: |s| LOG.lock().unwrap().push(s.into()),
        sleep_us: |us| std::thread::sleep(std::time::Duration::from_micros(us as u64)),
        swap: || {
            { let mut g = GL.lock().unwrap(); g.last = std::mem::take(&mut g.now); g.frames += 1; }
            std::thread::sleep(std::time::Duration::from_millis(1));
        },
        symbol, width: 1920, height: 1080,
    });
    let img = Image::parse(so).map_err(|e| format!("{e:?}"))?;
    let lib = unsafe { img.load(&mut Mem, &|n| android_runtime::resolve(n)) }.map_err(|e| format!("{e:?}"))?;
    let entry = lib.symbol("ANativeActivity_onCreate").ok_or("no ANativeActivity_onCreate")?;
    let mut act = unsafe { lib.init(); Activity::start(entry, c"/tmp") };

    let square = |f: &[Rect]| f.get(1).copied().ok_or_else(|| format!("unexpected frame {f:?}"));
    let first = square(&frames(3)?)?;
    let idle = Pad::default();
    let right = Pad { left: [255, 128], ..idle };
    idle.diff(&right, |e| assert!(QUEUE.push(e)));
    let moved = square(&frames(10)?)?;
    let press = Pad { buttons: CROSS, ..idle };
    right.diff(&press, |e| assert!(QUEUE.push(e)));
    let coloured = square(&frames(5)?)?;
    act.stop();
    let end = GL.lock().unwrap().frames;
    std::thread::sleep(std::time::Duration::from_millis(20));
    if GL.lock().unwrap().frames != end { return Err("the sample kept drawing after stop".into()) }

    let x = |r: &Rect| r.scissor.map(|s| s[0]).unwrap_or(-1);
    if x(&first) != 900 { return Err(format!("square should start in the centre: {first:?}")) }
    if x(&moved) <= x(&first) { return Err(format!("stick did not move the square: {first:?} -> {moved:?}")) }
    if coloured.color == first.color { return Err("Cross did not change the colour".into()) }
    Ok(Outcome { log: LOG.lock().unwrap().clone(), frames: end })
}
