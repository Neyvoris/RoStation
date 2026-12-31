//! RoStation probe: the first program that runs on the console.
//!
//! It shows a GPU-rendered scene, reads the DualShock 4 and, on request, checks whether an
//! ordinary homebrew process may execute an Android library. It does not run Roblox.
#![no_std]
extern crate alloc;
mod audio;
mod bionic;
mod client;
mod files;
mod pad;
mod profile;
mod gl;
#[cfg_attr(feature = "no-gpu-selftest", allow(dead_code))]
mod late;
mod launch;
mod memory;
mod net;
mod account;
mod netstat;
mod orbis;
mod screen;
mod settings;
mod start;
mod system;
mod text;
mod threads;
mod update;
use alloc::{ffi::CString, format, string::String, vec::Vec};
use android_loader::{Image, Memory, Prot};
use android_runtime::{input::*, Activity, Platform};
use core::fmt::Write;
use font8x8::UnicodeFonts;
use orbis::log;

#[global_allocator]
static ALLOC: orbis::Alloc = orbis::Alloc;

#[panic_handler]
fn panic(i: &core::panic::PanicInfo) -> ! {
    log(&format!("PANIC {i}"));
    loop { orbis::sleep_us(1_000_000) }
}

/// The prebuilt `core` refers to this name. Panics abort here, so nothing ever unwinds into it.
#[no_mangle]
extern "C" fn rust_eh_personality() -> ! { panic!("unwinding is not supported") }

static GUEST: &[u8] = include_bytes!(concat!(env!("ROSTATION_GEN"), "/libhello_android.so"));

fn cpu_features() -> String {
    use core::arch::x86_64::__cpuid;
    let (f1, f7) = (__cpuid(1), core::arch::x86_64::__cpuid_count(7, 0));
    let mut s = String::new();
    for (name, on) in [("sse4.1", f1.ecx >> 19 & 1), ("sse4.2", f1.ecx >> 20 & 1), ("popcnt", f1.ecx >> 23 & 1),
        ("avx", f1.ecx >> 28 & 1), ("f16c", f1.ecx >> 29 & 1), ("bmi1", f7.ebx >> 3 & 1), ("avx2", f7.ebx >> 5 & 1)] {
        let _ = write!(s, "{name}={on} ");
    }
    s
}

/// Can this process run code that was not part of its executable? The whole Android layer
/// depends on the answer, so each step is logged before it is tried. The first and the last
/// page of the block are called.
fn exec_test(len: usize) -> Result<(), String> {
    let mut m = orbis::Mem;
    let p = m.map(len).map_err(|e| format!("mmap {e:#x}"))?;
    let run = || unsafe {
        let pages = [p, p.add(len - 0x4000)];
        for c in pages { c.copy_from_nonoverlapping([0xB8, 0x2A, 0, 0, 0, 0xC3].as_ptr(), 6) } // mov eax, 42; ret
        log(&format!("exec test: mprotect(R+X), {} KiB", len >> 10));
        orbis::Mem.protect(p, len, Prot::RX).map_err(|e| format!("mprotect R+X {e:#x}"))?;
        log("exec test: calling the pages (if this is the last line, execution was refused)");
        for c in pages {
            let r = core::mem::transmute::<*mut u8, extern "C" fn() -> i32>(c)();
            if r != 42 { return Err(format!("returned {r}")) }
        }
        Ok(())
    };
    let r = run();
    unsafe { m.unmap(p, len) }
    r
}

/// Largest block, in MiB, that can hold library code. The Roblox engine is one very large library.
fn exec_limit() -> String {
    let mut best = String::from("none");
    for mib in [64usize, 128, 256, 384] {
        match exec_test(mib << 20) {
            Ok(()) => best = format!("{mib} MiB OK"),
            Err(e) => return format!("{best}, {mib} MiB: {e}"),
        }
    }
    best
}

/// Android x86-64 code reads its stack-protector value from fs:0x28 on every thread. The PS4
/// owns that register, so the slot must be readable and must not change while a function runs.
fn canary_test() -> String {
    extern "C" fn probe(out: *mut u8) -> *mut u8 {
        let read = || unsafe { let v: u64; core::arch::asm!("mov {}, fs:[0x28]", out(reg) v, options(nostack, readonly)); v };
        let first = read();
        let mut changed = 0u64;
        for _ in 0..200 { orbis::sleep_us(500); if read() != first { changed += 1 } }
        unsafe { *out.cast::<[u64; 2]>() = [first, changed] }
        core::ptr::null_mut()
    }
    log("fs:0x28 test (if this is the last line, the slot is not readable)");
    let (mut a, mut b, mut t) = ([0u64; 2], [0u64; 2], 0);
    probe((&raw mut a).cast());
    if unsafe { pthread_create(&mut t, core::ptr::null(), probe, (&raw mut b).cast()) } != 0 { return "no second thread".into() }
    unsafe { pthread_join(t, core::ptr::null_mut()) };
    log(&format!("fs:0x28 main {:#x}, thread {:#x}", a[0], b[0]));
    match a[1] + b[1] { 0 => "readable, stable".into(), n => format!("changed {n} times") }
}

extern "C" {
    fn pthread_create(t: *mut usize, a: *const u8, f: extern "C" fn(*mut u8) -> *mut u8, d: *mut u8) -> i32;
    fn pthread_join(t: usize, r: *mut *mut u8) -> i32;
}

/// System functions outside the Android runtime crate: the C library and OpenGL. OpenGL names are
/// listed one by one, because PS4GL also has entries that do nothing.
fn symbol(name: &str) -> Option<usize> {
    bionic::symbol(name).or_else(|| {
        if !name.starts_with("gl") { return None }
        let p = unsafe { gl::ps4glGetProcAddress(CString::new(name).ok()?.as_ptr()) } as usize;
        (p != 0).then_some(p)
    })
}

fn start_guest() -> Result<Activity, String> {
    let img = Image::parse(GUEST).map_err(|e| format!("{e:?}"))?;
    let lib = unsafe { img.load(&mut orbis::Mem, &|n| android_runtime::resolve(n)) }.map_err(|e| format!("{e:?}"))?;
    let entry = lib.symbol("ANativeActivity_onCreate").ok_or("no ANativeActivity_onCreate")?;
    log(&format!("Android library mapped at {:p}, {} KiB", lib.base, lib.span / 1024));
    unsafe { lib.init(); Ok(Activity::start(entry, c"/data/rostation")) }
}

/// Does the unmodified client library fit into this process? It is read, mapped and relocated,
/// then removed again. None of its code runs, its constructors included.
fn client_test() -> Result<String, String> {
    use core::cell::RefCell;
    extern "C" fn absent() -> ! { log("a missing function was called"); loop { orbis::sleep_us(1_000_000) } }
    let t0 = orbis::now_us();
    let tests = bionic::selftest().map_err(|n| format!("C library check failed: {n}"))?;
    log(&format!("C library: {tests} checks passed, {} functions passed on", bionic::PASSED_ON));
    let tests = threads::selftest().map_err(|n| format!("thread check failed: {n}"))?;
    log(&format!("threads and locks: {tests} checks passed"));
    let tests = memory::selftest().map_err(|n| format!("memory check failed: {n}"))?;
    log(&format!("memory: {tests} checks passed"));
    let tests = files::selftest().map_err(|n| format!("file check failed: {n}"))?;
    log(&format!("files: {tests} checks passed"));
    let tests = android_runtime::ndk::selftest().map_err(|n| format!("Android library check failed: {n}"))?;
    log(&format!("Android libraries: {tests} checks passed"));
    let tests = text::selftest().map_err(|n| format!("text check failed: {n}"))? + system::selftest().map_err(|n| format!("system check failed: {n}"))?;
    log(&format!("text and system: {tests} checks passed"));
    log("client library: reading");
    let (file, n, len) = orbis::map_file(c"/data/rostation/client/libroblox.so")?;
    let t1 = orbis::now_us();
    let r = (|| {
        let img = Image::parse(unsafe { core::slice::from_raw_parts(file, n) }).map_err(|e| format!("{e:?}"))?;
        let imports = img.imports().map_err(|e| format!("{e:?}"))?;
        let missing = RefCell::new(Vec::<String>::new());
        for s in &imports { if !s.weak && !android_runtime::provides(&s.name) && symbol(&s.name).is_none() { missing.borrow_mut().push(s.name.clone()) } }
        log(&format!("client library: {} MiB, {} imports, {} not provided yet", n >> 20, imports.len(), missing.borrow().len()));
        log("client library: mapping (if this is the last line, it did not fit)");
        let lib = unsafe { img.load(&mut orbis::Mem, &|n| android_runtime::resolve(n).or(Some(absent as *const () as usize))) }.map_err(|e| format!("{e:?}"))?;
        let t2 = orbis::now_us();
        // Read one byte of every page: all of it must be there.
        let sum = (0..lib.span).step_by(0x4000).fold(0u32, |a, i| a.wrapping_add(unsafe { lib.base.add(i).read_volatile() } as u32));
        log(&format!("client library: mapped at {:p}, page checksum {sum:#x}, flexible free {:?} MiB", lib.base, orbis::flexible_memory().map(|n| n >> 20)));
        system::set_library(lib.base as usize, lib.span);
        let headers = system::headers_test();
        system::set_library(0, 0);
        log(&format!("client library: program headers for the unwinder {headers:?}"));
        let s = format!("{} MiB mapped, {} relocations, read {} ms, load {} ms; {} of {} functions missing, not started",
            lib.span >> 20, lib.relocations, (t1 - t0) / 1000, (t2 - t1) / 1000, missing.borrow().len(), imports.len());
        unsafe { orbis::Mem.unmap(lib.base, lib.span) }
        Ok(s)
    })();
    unsafe { orbis::Mem.unmap(file, len) }
    network_test();
    r
}

/// The network checks, last and on a thread of their own: a call that never returns must not stop
/// the picture. Every step is logged before it runs, so the log names the one that failed.
fn network_test() {
    use core::sync::atomic::{AtomicU8, Ordering::SeqCst};
    static STATE: AtomicU8 = AtomicU8::new(0); // 1 running, 2 finished
    extern "C" fn run(_: *mut u8) -> *mut u8 {
        audio::check();
        match net::selftest() { Ok(n) => log(&format!("network: {n} checks passed")), Err(e) => log(&format!("network check failed: {e}")) }
        log(&format!("network, numbers of these checks: {}", netstat::report()));
        log(&format!("network: {}", net::dns_test()));
        STATE.store(2, SeqCst);
        core::ptr::null_mut()
    }
    extern "C" { fn pthread_attr_init(a: *mut usize) -> i32; fn pthread_attr_setstacksize(a: *mut usize, n: usize) -> i32; fn pthread_detach(t: usize) -> i32; }
    if STATE.swap(1, SeqCst) == 1 { log("network check: the earlier one is still running"); return }
    unsafe {
        let (mut at, mut t) = (0usize, 0usize);
        pthread_attr_init(&mut at);
        pthread_attr_setstacksize(&mut at, 1 << 20);
        if pthread_create(&mut t, (&raw const at).cast(), run, core::ptr::null_mut()) != 0 { STATE.store(0, SeqCst); log("network check: no thread"); return }
        pthread_detach(t);
    }
    for _ in 0..150 { if STATE.load(SeqCst) == 2 { return } orbis::sleep_us(100_000) }
    log("network check: no end after 15 s, the last step above is stuck");
}

#[derive(Default)]
struct Frames { count: u32, sum: u64, worst: u64, slow: u32, last: u64, cpu: u64 }
impl Frames {
    fn tick(&mut self, now: u64, cpu: u64) {
        if self.last != 0 {
            let d = now - self.last;
            self.count += 1; self.sum += d; self.worst = self.worst.max(d); self.cpu += cpu;
            if d > 17_500 { self.slow += 1 }
        }
        self.last = now;
    }
    fn report(&mut self) -> String {
        let n = self.count.max(1) as u64;
        let s = format!("fps {:.1}  worst {:.1} ms  late {}/{}  cpu {:.2} ms", 1e6 * n as f32 / self.sum.max(1) as f32,
            self.worst as f32 / 1000.0, self.slow, self.count, self.cpu as f32 / n as f32 / 1000.0);
        *self = Frames { last: self.last, ..Default::default() };
        s
    }
}

fn render_text(px: &mut [u32], lines: &[String]) {
    px.fill(0xA000_0000);
    for (row, l) in lines.iter().take(gl::HUD_H / 10).enumerate() {
        for (col, c) in l.chars().take(gl::HUD_W / 8 - 1).enumerate() {
            let Some(g) = font8x8::BASIC_FONTS.get(c) else { continue };
            for (y, bits) in g.iter().enumerate() {
                for x in 0..8 { if bits >> x & 1 == 1 { px[(row * 10 + y + 4) * gl::HUD_W + col * 8 + x + 4] = 0xFFFF_FFFF } }
            }
        }
    }
}

extern "C" fn gl_log(t: *const core::ffi::c_char) { log(&unsafe { core::ffi::CStr::from_ptr(t) }.to_string_lossy()) }

fn pad_of(d: &orbis::PadData) -> Pad { Pad { buttons: d.buttons, left: d.left, right: d.right, l2: d.l2, r2: d.r2 } }

/// The features Roblox needs from the graphics driver, checked right before it starts.
fn es3() {
    let (passed, wrong) = unsafe { gl::check_es3() };
    log(&format!("graphics for Roblox: {passed} checks passed, {} failed", wrong.len()));
    for w in wrong { log(&format!("graphics check failed: {w}")) }
}

/// Runs `f` on a thread with an 8 MiB stack and waits for it.
#[cfg(feature = "no-gpu-selftest")]
fn big_stack(f: extern "C" fn(*mut u8) -> *mut u8, arg: *mut u8) {
    extern "C" { fn pthread_attr_init(a: *mut usize) -> i32; fn pthread_attr_setstacksize(a: *mut usize, n: usize) -> i32; }
    unsafe {
        let (mut at, mut t) = (0usize, 0usize);
        pthread_attr_init(&mut at);
        pthread_attr_setstacksize(&mut at, 8 << 20);
        if pthread_create(&mut t, (&raw const at).cast(), f, arg) == 0 { pthread_join(t, core::ptr::null_mut()); }
    }
}

/// Emulator check of everything except graphics: shadPS4 cannot run PS4GL's shaders. OpenGL
/// calls are only counted here. Never part of the package.
#[cfg(feature = "no-gpu-selftest")]
fn selftest(pad: &Result<orbis::Controller, (&'static str, i32)>) -> ! {
    log(&format!("going back to a previous version: {}", update::selftest()));
    use core::sync::atomic::{AtomicI32, AtomicU32, Ordering::*};
    static FRAMES: AtomicU32 = AtomicU32::new(0);
    static X: AtomicI32 = AtomicI32::new(0);
    /// The client gets the real OpenGL driver, with everything but the GPU behind it.
    static REAL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
    extern "C" fn color(_: f32, _: f32, _: f32, _: f32) {}
    static DRAWS: AtomicU32 = AtomicU32::new(0);
    extern "C" fn nothing() -> i32 { 0 }
    extern "C" fn create(kind: u32) -> u32 { kind.max(1) } // the shader name carries its kind
    extern "C" fn draw(_: u32, _: i32, _: i32) { DRAWS.fetch_add(1, SeqCst); }
    // The sample's text goes through the real compiler, on a thread with a large stack.
    struct Job { vertex: bool, text: *const core::ffi::c_char, ok: bool }
    static COMPILED: AtomicU32 = AtomicU32::new(1);
    extern "C" fn work(j: *mut u8) -> *mut u8 {
        let j = unsafe { &mut *j.cast::<Job>() };
        let r = gl::compile_check(j.vertex, unsafe { core::ffi::CStr::from_ptr(j.text) });
        log(&format!("selftest: shader of the Android sample {r:x?}"));
        j.ok = r.is_ok();
        core::ptr::null_mut()
    }
    extern "C" fn source(s: u32, _: i32, t: *const *const core::ffi::c_char, _: *const i32) {
        let mut j = Job { vertex: s == 0x8B31, text: unsafe { *t }, ok: false };
        big_stack(work, (&raw mut j).cast());
        if !j.ok { COMPILED.store(0, SeqCst) }
    }
    extern "C" fn status(_: u32, _: u32, v: *mut i32) { unsafe { *v = COMPILED.load(SeqCst) as i32 } }
    extern "C" fn one(_: u32) {}
    extern "C" fn scissor(x: i32, _: i32, _: i32, _: i32) { X.store(x, SeqCst) }
    android_runtime::install(Platform {
        log, sleep_us: orbis::sleep_us, width: 1920, height: 1080,
        offscreen: |_, _| 0, draw_to: |_| {},
        claim: || {},
        swap: || { if REAL.load(SeqCst) { screen::swap(); orbis::sleep_us(16000); return } FRAMES.fetch_add(1, SeqCst); orbis::sleep_us(5000) },
        symbol: |n| match n {
            _ if REAL.load(SeqCst) => symbol(n),
            "glClearColor" => Some(color as *const () as usize),
            "glClear" | "glEnable" | "glDisable" => Some(one as *const () as usize),
            "glScissor" => Some(scissor as *const () as usize),
            "glCreateShader" | "glCreateProgram" => Some(create as *const () as usize),
            "glShaderSource" => Some(source as *const () as usize),
            "glGetShaderiv" | "glGetProgramiv" => Some(status as *const () as usize),
            "glDrawArrays" => Some(draw as *const () as usize),
            _ if n.starts_with("gl") => Some(nothing as *const () as usize),
            _ => symbol(n),
        },
    });
    log(&format!("selftest: pad open {}, read {}", pad.is_ok(), pad.as_ref().is_ok_and(|p| p.read().is_some())));
    log(&format!("selftest: code block {}; fs:0x28 {}", exec_limit(), canary_test()));
    extern "C" fn compile(_: *mut u8) -> *mut u8 {
        for (vertex, src) in [(true, gl::LIVE_VS), (false, gl::LIVE_FS), (true, gl::LIVE_VS)] {
            let t = orbis::now_us();
            let r = gl::compile_check(vertex, src);
            log(&format!("selftest: shader {r:x?} in {} us", orbis::now_us() - t));
        }
        core::ptr::null_mut()
    }
    big_stack(compile, core::ptr::null_mut());
    // All shaders of the client, when a file with them is there: 'V' or 'F', the text, a zero byte.
    extern "C" fn compile_all(_: *mut u8) -> *mut u8 {
        let Some(all) = orbis::read_all(c"/data/rostation/shaders-test.bin") else { return core::ptr::null_mut() };
        let (mut good, mut bad, mut worst, t0) = (0, 0, 0, orbis::now_us());
        for (i, s) in all.split_inclusive(|c| *c == 0).enumerate() {
            let Ok(text) = core::ffi::CStr::from_bytes_with_nul(&s[1..]) else { continue };
            let t = orbis::now_us();
            match gl::compile_check(s[0] == b'V', text) { Ok(_) => good += 1, Err(e) => { bad += 1; log(&format!("shader {i} {}: {}", s[0] as char, e.replace('\n', " | "))) } }
            worst = worst.max(orbis::now_us() - t);
        }
        log(&format!("selftest: client shaders: {good} compiled, {bad} refused, {} ms, the slowest {} ms", (orbis::now_us() - t0) / 1000, worst / 1000));
        core::ptr::null_mut()
    }
    if orbis::exists(c"/data/rostation/shaders-test.bin") { big_stack(compile_all, core::ptr::null_mut()); loop { orbis::sleep_us(1_000_000) } }
    log(&format!("selftest: client library {:?}", client_test()));
    unsafe { gl::ps4glSetLogCallback(gl_log); gl::ps4glWithoutGpu(); log(&format!("selftest: OpenGL driver {}", gl::ps4glInit(512 << 20))); }
    screen::no_scene();
    REAL.store(true, SeqCst);
    orbis::log_in_background();
    net::try_connection();
    es3(); // without a GPU only the errors tell something, not the colours
    start::begin();
    for _ in 0..200 { orbis::sleep_us(200_000); if start::over() { break } }
    // A controller that presses cross and moves the left stick.
    let mut p: orbis::PadData = unsafe { core::mem::zeroed() };
    (p.left, p.right) = ([128, 128], [128, 128]);
    for i in 0..200 { p.buttons = if i / 5 % 4 == 1 { 0x4000 } else { 0 }; p.left[1] = if i / 5 % 4 == 3 { 255 } else { 128 }; pad::store(Some(p)); orbis::sleep_us(100_000) }
    REAL.store(false, SeqCst);
    log(&format!("selftest: Roblox code: {}", start::status()));
    log(&format!("selftest: exec memory {:?}", exec_test(0x4000)));
    match start_guest() {
        Ok(mut a) => {
            orbis::sleep_us(200_000);
            let x0 = X.load(SeqCst);
            Pad::default().diff(&Pad { left: [255, 128], ..Pad::default() }, |e| { QUEUE.push(e); });
            orbis::sleep_us(200_000);
            let x1 = X.load(SeqCst);
            a.stop();
            log(&format!("selftest: Android sample {} frames, {} cubes, square x {x0} -> {x1}, stopped", FRAMES.load(SeqCst), DRAWS.load(SeqCst)));
        }
        Err(e) => log(&format!("selftest: Android sample failed: {e}")),
    }
    loop { orbis::sleep_us(1_000_000) }
}

#[no_mangle]
pub extern "C" fn main() -> i32 {
    orbis::log_start();
    let mut info: Vec<String> = Vec::new();
    info.push(format!("RoStation probe {}  (this is not Roblox)", env!("CARGO_PKG_VERSION")));
    info.push(format!("firmware {}  PS4 Pro mode: {}", orbis::firmware(), if orbis::is_pro() { "yes" } else { "no" }));
    info.push(format!("direct memory {} MiB, flexible free {:?} MiB", orbis::direct_memory() >> 20, orbis::flexible_memory().map(|n| n >> 20)));
    info.push(format!("cpu {}", cpu_features()));
    let pad = orbis::Controller::open();
    if let Err((f, e)) = &pad { info.push(format!("controller: {f} failed {e:#x}")); }
    for l in &info { log(l); }

    let mut held = 0;
    if let Ok(p) = &pad { for _ in 0..20 { orbis::sleep_us(5000); held |= p.read().map_or(0, |d| d.buttons) } }
    info.push(format!("update: {}", update::start_newest(held & 0x400 != 0, held & 0x200 != 0)));
    log(info.last().unwrap());

    start::report_last();

    #[cfg(feature = "no-gpu-selftest")]
    if true { selftest(&pad) }

    unsafe { gl::ps4glSetLogCallback(gl_log) }
    // The scene needs little; the rest is for the textures of Roblox.
    if unsafe { gl::ps4glInit(1 << 30) } != 1 {
        log("ps4glInit failed");
        loop { orbis::sleep_us(1_000_000) }
    }
    let scene = match unsafe { gl::Scene::new() } {
        Ok(s) => s,
        Err(e) => { log(e); loop { orbis::sleep_us(1_000_000) } }
    };
    log("GPU scene ready");
    android_runtime::install(Platform {
        log, sleep_us: orbis::sleep_us, swap: screen::swap, claim: screen::claim, symbol,
        offscreen: |w, h| unsafe { gl::ps4glCreateOffscreen(w, h) as usize }, draw_to: |p| unsafe { gl::ps4glDrawTo(p as *mut _); }, width: 1920, height: 1080,
    });

    let mut px = alloc::vec![0u32; gl::HUD_W * gl::HUD_H];
    let (mut prev, mut frames, mut n) = (Pad::default(), Frames::default(), 0u32);
    let mut drawn = 0u32;
    let (mut yaw, mut pitch, mut dist) = (0.6f32, 0.45f32, 38.0f32);
    let mut perf = String::from("measuring...");
    let mut android = String::from("not tested: press TRIANGLE");
    let mut gates: Vec<String> = Vec::new();
    let (mut live, mut live_on): (Option<gl::Live>, bool) = (None, false);
    let mut client = String::from("not tested: press CIRCLE");
    let mut shaders = String::from("not tested: press SQUARE");
    loop {
        screen::give(|| pad::store(pad.as_ref().ok().and_then(|p| p.read())));
        let t0 = orbis::now_us();
        // Read the controller as late as possible, right before the frame that uses it.
        let sample = pad.as_ref().ok().and_then(|p| p.read());
        let cur = sample.as_ref().map(pad_of).unwrap_or_default();
        let pressed = cur.buttons & !prev.buttons;
        prev = cur;
        let a = cur.axes();
        yaw += a[0] * 0.04 + 0.003;
        pitch = (pitch + a[1] * 0.03).clamp(-1.4, 1.4);
        dist = (dist + a[3] * 0.5).clamp(12.0, 90.0);

        // The tests share OpenGL and memory with Roblox: a second copy of its library does not fit.
        let pressed = if start::began() { 0 } else { pressed };
        if pressed & 0x8000 != 0 { // SQUARE
            if live.is_none() {
                log("SQUARE: compiling shaders from text (if this is the last line, the compiler crashed)");
                let t = orbis::now_us();
                match unsafe { gl::Live::new() } {
                    Ok(l) => {
                        shaders = format!("compiled here in {:.1} ms", (orbis::now_us() - t) as f32 / 1000.0);
                        live = Some(l);
                    }
                    Err(e) => shaders = format!("failed: {e}"),
                }
                log(&format!("shaders: {shaders}"));
            }
            live_on = !live_on && live.is_some();
            if live_on { log("drawing with the new shaders (if this is the last line, the GPU refused them)") }
            frames = Frames::default();
            n = 0;
        }
        if pressed & 0x2000 != 0 { // CIRCLE
            client = client_test().unwrap_or_else(|e| format!("failed: {e}"));
            match unsafe { gl::check() } { Ok(n) => log(&format!("graphics: {n} checks passed")), Err(e) => log(&format!("graphics check failed: {e}")) }
            log(&format!("client library: {client}"));
            frames = Frames::default();
            n = 0;
        }
        if pressed & 0x800 != 0 { if !start::began() { es3(); net::try_connection() } start::begin(); n = 0 } // R1
        if pressed & TRIANGLE != 0 {
            log(&format!("TRIANGLE: Android test, {}", frames.report()));
            android = match exec_test(0x4000).map_err(|e| format!("exec memory refused: {e}")).and_then(|_| {
                log("exec test passed");
                start_guest().map_err(|e| format!("Android library failed: {e}"))
            }) {
                Ok(mut act) => {
                    // The Android app draws from its own thread now; this one only feeds input.
                    let (mut last, start) = (Pad::default(), orbis::now_us());
                    loop {
                        let now = pad.as_ref().ok().and_then(|p| p.read()).as_ref().map(pad_of).unwrap_or_default();
                        if now.buttons & OPTIONS != 0 { break }
                        last.diff(&now, |e| { if !QUEUE.push(e) { log("input queue full, event dropped") } });
                        last = now;
                        orbis::sleep_us(1000);
                    }
                    act.stop();
                    format!("sample ran for {} s and stopped cleanly", (orbis::now_us() - start) / 1_000_000)
                }
                Err(e) => e,
            };
            log(&format!("Android test: {android}"));
            if gates.is_empty() {
                gates.push(format!("code block: {}", exec_limit()));
                log(&gates[0]);
                gates.push(format!("fs:0x28: {}", canary_test()));
                log(&gates[1]);
            }
            frames = Frames::default();
            n = 0;
        }

        if n % 30 == 0 {
            if n % 120 == 0 && n > 0 { perf = frames.report(); if n % 1200 == 0 || n == 120 { log(&format!("{perf}{}", if live_on { "  (new shaders)" } else { "" })) } }
            let mut l = info.clone();
            l.push(format!("GPU scene: {} cubes, 1920x1080", gl::CUBES));
            l.push(perf.clone());
            l.push(match &sample {
                Some(d) => format!("pad {:06x} L {:?} R {:?} L2 {} R2 {}", d.buttons, d.left, d.right, d.l2, d.r2),
                None => "pad: no input".into(),
            });
            l.push(format!("Shaders: {shaders}{}", if live_on { ", in use" } else { "" }));
            l.push(format!("Android: {android}"));
            // The panel is 63 characters wide.
            let c: Vec<char> = format!("Client library: {client}").chars().collect();
            l.extend(c.chunks(62).map(|c| c.iter().collect::<String>()));
            l.extend(format!("Roblox code: {}", start::status()).chars().collect::<Vec<char>>().chunks(62).map(|c| c.iter().collect::<String>()));
            l.extend(gates.iter().cloned());
            l.push(String::new());
            l.push("SQUARE: shaders compiled on the console, on and off".into());
            l.push("CIRCLE: load the Roblox client library, without starting it".into());
            l.push("R1: start Roblox".into());
            l.push("sticks: camera   TRIANGLE: Android library test".into());
            l.push("in the test: left stick, X changes colour, OPTIONS returns".into());
            l.push("log: /data/rostation/log.txt".into());
            render_text(&mut px, &l);
            unsafe { scene.set_text(&px) }
        }
        unsafe { scene.draw(live.as_ref().filter(|_| live_on).map(|l| (l, orbis::now_us() as f32 / 1e6)), yaw, pitch, dist) }
        if drawn == 30 { update::confirm(); log("running well") }
        drawn = drawn.saturating_add(1);
        let cpu = orbis::now_us() - t0;
        unsafe { gl::ps4glSwapBuffers() }
        frames.tick(orbis::now_us(), cpu);
        n = n.wrapping_add(1);
    }
}
