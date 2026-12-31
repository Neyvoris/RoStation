//! First steps of running the client library's own code: its constructors, on a thread of their own.
//!
//! Nothing in the library is changed. When it does something the PS4 refuses, the thread stops,
//! the log gets the place, and the picture goes on.
use crate::{client, net::Locked, orbis::{self, log}, system};
use alloc::{format, string::String};
use android_loader::{Image};
use core::{ffi::{c_int, c_void}, fmt::Write, ptr, sync::atomic::{AtomicU32, AtomicUsize, Ordering::*}};

static STATUS: Locked<String> = Locked::new(String::new());
/// 0 not started, 1 running, 2 finished, 3 stopped by an error.
static STATE: AtomicU32 = AtomicU32::new(0);
static STEP: AtomicUsize = AtomicUsize::new(0);
static MAIN: AtomicUsize = AtomicUsize::new(0);
static LIBRARY: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
const PROGRESS: &core::ffi::CStr = c"/data/rostation/start.txt";

extern "C" {
    fn scePthreadSelf() -> *mut c_void;
    fn sceKernelOpen(p: *const core::ffi::c_char, f: c_int, m: u32) -> c_int;
    fn sceKernelWrite(fd: c_int, p: *const c_void, n: usize) -> isize;
    fn sceKernelLseek(fd: c_int, at: i64, from: c_int) -> i64;
    fn sceKernelClose(fd: c_int) -> c_int;
    fn pthread_attr_init(a: *mut usize) -> i32;
    fn pthread_attr_setstacksize(a: *mut usize, n: usize) -> i32;
    fn pthread_detach(t: usize) -> i32;
}
crate::late::late! { Kernel; "sigaction" fn k_sigaction(s: c_int, new: *const Action, old: *mut Action) -> c_int; }
#[repr(C)] struct Action { handler: usize, flags: c_int, mask: [u32; 4] }

// The Java side: third_party/android_java and native/java_glue.cpp.
extern "C" {
    fn rs_java_environment(files: *const core::ffi::c_char, version: *const core::ffi::c_char);
    fn rs_exceptions_work() -> c_int;
    fn cordial_jni_create_vm() -> *mut c_void;
    fn cordial_jni_call_onload(f: usize, err: *mut core::ffi::c_char, n: usize) -> c_int;
}
/// Steps after the constructors.
const JAVA: usize = 1 << 20;
const ON_LOAD: usize = JAVA + 1;
const CLIENT: usize = JAVA + 2;
struct Place;
impl core::fmt::Display for Place {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match STEP.load(Relaxed) { JAVA => f.write_str("the start of the Java side"), ON_LOAD => f.write_str("JNI_OnLoad"), CLIENT => f.write_str(&client::step_name()), n => write!(f, "constructor {n}") }
    }
}

pub fn status() -> String {
    match STATE.load(SeqCst) {
        0 => "not started: press R1".into(),
        1 => format!("{Place} is running"),
        _ => match client::screen() { Some(n) => format!("Roblox runs; its screen \"{n}\" is ready"), None => STATUS.with(|s| s.clone()) },
    }
}
pub fn began() -> bool { STATE.load(SeqCst) != 0 }
/// The client's code crashed or refused to start.
pub fn broken() -> bool { STATE.load(SeqCst) == 3 }
#[cfg(feature = "no-gpu-selftest")]
pub fn over() -> bool { STATE.load(SeqCst) > 1 }
fn end(state: u32, s: String) { log(&format!("Roblox code: {s}")); STATUS.with(|t| *t = s); STATE.store(state, SeqCst) }

/// Says where the previous run died, when even the handler below had no chance to.
pub fn report_last() {
    let Some(b) = orbis::read_file::<64>(PROGRESS) else { return };
    log(&format!("Roblox code: the previous run ended inside {}", String::from_utf8_lossy(&b).trim()));
    orbis::remove_file(PROGRESS);
}

/// A line of text without the heap: the crash may have happened inside it.
struct Line { b: [u8; 1024], n: usize }
impl Write for Line { fn write_str(&mut self, s: &str) -> core::fmt::Result { for c in s.bytes() { if self.n < 1024 { self.b[self.n] = c; self.n += 1 } } Ok(()) } }
/// SA_SIGINFO and SA_RESTART: a waiting call goes on afterwards.
pub fn handle(s: c_int, f: usize) -> c_int { unsafe { k_sigaction(s, &Action { handler: f, flags: 0x42, mask: [0; 4] }, ptr::null_mut()) } }
/// Offset inside the client library.
pub fn inside(a: usize) -> Option<usize> { let o = a.wrapping_sub(LIBRARY[0].load(Relaxed)); (o < LIBRARY[1].load(Relaxed)).then_some(o) }

/// The registers are a FreeBSD `mcontext`, 64 bytes into the context on the PS4.
unsafe extern "C" fn fault(s: c_int, info: *const u8, context: *const u64) {
    let r = |i: usize| *context.add(8 + i) as usize;
    let (ip, sp) = (r(20), r(23));
    let mut l = Line { b: [0; 1024], n: 0 };
    let _ = write!(l, "{:>10} ms  Roblox code: signal {s} at {ip:#x}", orbis::now_us() / 1000);
    if let Some(o) = inside(ip) { let _ = write!(l, " (libroblox+{o:#x})"); }
    let _ = write!(l, ", address {:#x}, {}\n    rax {:#x} rbx {:#x} rcx {:#x} rdx {:#x} rsi {:#x} rdi {:#x} rbp {:#x} rsp {sp:#x}\n    r8 {:#x} r9 {:#x} r10 {:#x} r11 {:#x} r12 {:#x} r13 {:#x} r14 {:#x} r15 {:#x}\n    called from",
        info.add(24).cast::<u64>().read(), Place, r(7), r(8), r(4), r(3), r(2), r(1), r(9), r(5), r(6), r(10), r(11), r(12), r(13), r(14), r(15));
    // Not a real stack walk: words on the stack that point into the library.
    if sp % 8 == 0 && sp > 0x10000 {
        let mut n = 0;
        for i in 0..512 { if n == 12 || (sp + i * 8) & 0x3fff == 0 && i > 0 { break } if let Some(o) = inside(*(sp as *const usize).add(i)) { let _ = write!(l, " +{o:#x}"); n += 1 } }
    }
    let _ = l.write_str("\n");
    let fd = sceKernelOpen(c"/data/rostation/log.txt".as_ptr(), 9, 0);
    if fd >= 0 { sceKernelWrite(fd, l.b.as_ptr().cast(), l.n); sceKernelClose(fd); }
    if scePthreadSelf() as usize == MAIN.load(Relaxed) {
        // The picture cannot go on: end the usual way.
        k_sigaction(s, &Action { handler: 0, flags: 0, mask: [0; 4] }, ptr::null_mut());
        return
    }
    orbis::remove_file(PROGRESS);
    STATUS.with(|t| { t.clear(); let _ = write!(t, "stopped by signal {s} in {Place}, see the log"); });
    STATE.store(3, SeqCst);
    loop { orbis::sleep_us(1_000_000) }
}

extern "C" fn run(_: *mut u8) -> *mut u8 {
    if let Err(e) = unsafe { work() } { end(3, e) }
    ptr::null_mut()
}
/// A line of a fixed length, so that a shorter one leaves nothing of the previous.
unsafe fn progress(fd: c_int, at: usize) {
    let mut l = Line { b: [0; 1024], n: 0 };
    let _ = write!(l, "{} at libroblox+{at:#010x}          \n", Place);
    sceKernelLseek(fd, 0, 0);
    sceKernelWrite(fd, l.b.as_ptr().cast(), l.n);
}
unsafe fn work() -> Result<(), String> {
    let (file, n, len) = orbis::map_file(c"/data/rostation/client/libroblox.so")?;
    let lib = (|| {
        let img = Image::parse(core::slice::from_raw_parts(file, n)).map_err(|e| format!("{e:?}"))?;
        img.load(&mut orbis::Mem, &|n| android_runtime::resolve(n)).map_err(|e| format!("{e:?}"))
    })();
    let version = client::version(core::slice::from_raw_parts(file, n));
    orbis::Mem.unmap(file, len);
    let lib = lib?;
    system::set_library(lib.base as usize, lib.span);
    LIBRARY[0].store(lib.base as usize, SeqCst);
    LIBRARY[1].store(lib.span, SeqCst);
    match crate::memory::check_mapped_files() {
        Ok(n) => log(&format!("mapped files: {n} checks passed")),
        Err(e) => log(&format!("mapped files: check failed: {e}")),
    }
    client::prepare();
    let list = lib.constructors();
    log(&format!("Roblox code: library at {:p}, {} constructors, flexible free {:?} MiB", lib.base, list.len(), orbis::flexible_memory().map(|n| n >> 20)));
    for s in [4, 5, 8, 10, 11, 12] {
        // SA_SIGINFO and SA_NODEFER.
        if k_sigaction(s, &Action { handler: fault as *const () as usize, flags: 0x50, mask: [0; 4] }, ptr::null_mut()) < 0 { log(&format!("signal {s} cannot be caught")) }
    }
    if !crate::profile::works(scePthreadSelf() as usize) { log("profile: no samples of threads here") }
    let fd = sceKernelOpen(PROGRESS.as_ptr(), 0x601, 0o777);
    let t = orbis::now_us();
    for (i, f) in list.iter().enumerate() {
        STEP.store(i, SeqCst);
        if fd >= 0 {
            progress(fd, f - lib.base as usize);
        }
        core::mem::transmute::<usize, extern "C" fn(c_int, usize, usize)>(*f)(0, 0, 0);
        if i % 500 == 0 { log(&format!("Roblox code: constructor {i} done")) }
    }
    let ran = format!("all {} constructors ran in {} ms", list.len(), (orbis::now_us() - t) / 1000);
    log(&format!("Roblox code: {ran}, flexible free {:?} MiB", orbis::flexible_memory().map(|n| n >> 20)));
    let r = java(&lib, fd, &version);
    if fd >= 0 { sceKernelClose(fd); }
    orbis::remove_file(PROGRESS);
    let mut launch = match r { Ok((s, l)) => { end(2, format!("{ran}; {s}")); Some(l) } Err(e) => { end(3, format!("{ran}; {e}")); None } };
    let mut pad = crate::pad::Pad::new(&lib);
    core::mem::forget(lib);
    // From here on this thread is the main thread of the Android application.
    if STATE.load(SeqCst) == 2 { for n in 0u32.. { client::pump(8); pad.step(); if let Some(l) = &mut launch { l.step(client::CONTENT, client::W, client::H) } if n % 250 == 0 { client::proc_files() } } }
    Ok(())
}

/// Android's `System.loadLibrary` ends with this call.
unsafe fn java(lib: &android_loader::Library, fd: c_int, version: &core::ffi::CStr) -> Result<(String, crate::launch::Launch), String> {
    let f = lib.symbol("JNI_OnLoad").ok_or("JNI_OnLoad not found")?;
    STEP.store(JAVA, SeqCst);
    if fd >= 0 { progress(fd, 0) }
    // A crash here would mean that the console does not find the tables for C++ exceptions.
    log(&format!("Roblox code: C++ exceptions {}", if rs_exceptions_work() == 1 { "work" } else { "do not work" }));
    rs_java_environment(c"/data/data/com.roblox.client/files".as_ptr(), version.as_ptr());
    if cordial_jni_create_vm().is_null() { return Err("the Java side did not start".into()) }
    log("Roblox code: the Java side is up, calling JNI_OnLoad");
    STEP.store(ON_LOAD, SeqCst);
    if fd >= 0 { progress(fd, f as usize - lib.base as usize) }
    let (t, mut e) = (orbis::now_us(), [0u8; 256]);
    let v = cordial_jni_call_onload(f as usize, e.as_mut_ptr().cast(), e.len());
    let ms = (orbis::now_us() - t) / 1000;
    if v < 0 { let n = e.iter().position(|c| *c == 0).unwrap_or(0); return Err(format!("JNI_OnLoad failed with {v}: {}", String::from_utf8_lossy(&e[..n]))) }
    let text = format!("JNI_OnLoad returned JNI {}.{} in {ms} ms", v >> 16, v & 0xffff);
    log(&format!("Roblox code: {text}"));
    STEP.store(CLIENT, SeqCst);
    if fd >= 0 { progress(fd, 0) }
    let (s, launch) = client::start(lib, version, true)?;
    Ok((format!("{text}; {s}"), launch))
}

/// Starts once; the library cannot be started a second time in one process.
pub fn begin() {
    if STATE.compare_exchange(0, 1, SeqCst, SeqCst).is_err() { return }
    unsafe {
        MAIN.store(scePthreadSelf() as usize, SeqCst);
        let (mut at, mut t) = (0usize, 0usize);
        pthread_attr_init(&mut at);
        pthread_attr_setstacksize(&mut at, 8 << 20);
        if crate::pthread_create(&mut t, (&raw const at).cast(), run, ptr::null_mut()) != 0 { end(3, "no thread".into()); return }
        pthread_detach(t);
    }
}
