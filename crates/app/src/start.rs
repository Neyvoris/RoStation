//! First steps of running the client library's own code: its constructors, on a thread of their own.
//!
//! Nothing in the library is changed. When it does something the PS4 refuses, the thread stops,
//! the log gets the place, and the picture goes on.
use crate::{net::Locked, orbis::{self, log}, system};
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

pub fn status() -> String {
    match STATE.load(SeqCst) {
        0 => "not started: press R1".into(),
        1 => format!("constructor {} is running", STEP.load(Relaxed)),
        _ => STATUS.with(|s| s.clone()),
    }
}
#[cfg(feature = "no-gpu-selftest")]
pub fn over() -> bool { STATE.load(SeqCst) > 1 }
fn end(state: u32, s: String) { log(&format!("Roblox code: {s}")); STATUS.with(|t| *t = s); STATE.store(state, SeqCst) }

/// Says where the previous run died, when even the handler below had no chance to.
pub fn report_last() {
    let Some(b) = orbis::read_file::<64>(PROGRESS) else { return };
    log(&format!("Roblox code: the previous run ended inside constructor {}", String::from_utf8_lossy(&b).trim()));
    orbis::remove_file(PROGRESS);
}

/// A line of text without the heap: the crash may have happened inside it.
struct Line { b: [u8; 1024], n: usize }
impl Write for Line { fn write_str(&mut self, s: &str) -> core::fmt::Result { for c in s.bytes() { if self.n < 1024 { self.b[self.n] = c; self.n += 1 } } Ok(()) } }
/// Offset inside the client library.
fn inside(a: usize) -> Option<usize> { let o = a.wrapping_sub(LIBRARY[0].load(Relaxed)); (o < LIBRARY[1].load(Relaxed)).then_some(o) }

/// The registers are a FreeBSD `mcontext`, 64 bytes into the context on the PS4.
unsafe extern "C" fn fault(s: c_int, info: *const u8, context: *const u64) {
    let r = |i: usize| *context.add(8 + i) as usize;
    let (ip, sp) = (r(20), r(23));
    let mut l = Line { b: [0; 1024], n: 0 };
    let _ = write!(l, "{:>10} ms  Roblox code: signal {s} at {ip:#x}", orbis::now_us() / 1000);
    if let Some(o) = inside(ip) { let _ = write!(l, " (libroblox+{o:#x})"); }
    let _ = write!(l, ", address {:#x}, constructor {}\n    rax {:#x} rbx {:#x} rcx {:#x} rdx {:#x} rsi {:#x} rdi {:#x} rbp {:#x} rsp {sp:#x}\n    r8 {:#x} r9 {:#x} r10 {:#x} r11 {:#x} r12 {:#x} r13 {:#x} r14 {:#x} r15 {:#x}\n    called from",
        info.add(24).cast::<u64>().read(), STEP.load(Relaxed), r(7), r(8), r(4), r(3), r(2), r(1), r(9), r(5), r(6), r(10), r(11), r(12), r(13), r(14), r(15));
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
    STATUS.with(|t| { t.clear(); let _ = write!(t, "stopped by signal {s} in constructor {}, see the log", STEP.load(Relaxed)); });
    STATE.store(3, SeqCst);
    loop { orbis::sleep_us(1_000_000) }
}

extern "C" fn run(_: *mut u8) -> *mut u8 {
    if let Err(e) = unsafe { work() } { end(3, e) }
    ptr::null_mut()
}
unsafe fn work() -> Result<(), String> {
    let (file, n, len) = orbis::map_file(c"/data/rostation/client/libroblox.so")?;
    let lib = (|| {
        let img = Image::parse(core::slice::from_raw_parts(file, n)).map_err(|e| format!("{e:?}"))?;
        img.load(&mut orbis::Mem, &|n| android_runtime::resolve(n)).map_err(|e| format!("{e:?}"))
    })();
    orbis::Mem.unmap(file, len);
    let lib = lib?;
    system::set_library(lib.base as usize, lib.span);
    LIBRARY[0].store(lib.base as usize, SeqCst);
    LIBRARY[1].store(lib.span, SeqCst);
    let list = lib.constructors();
    log(&format!("Roblox code: library at {:p}, {} constructors, flexible free {:?} MiB", lib.base, list.len(), orbis::flexible_memory().map(|n| n >> 20)));
    for s in [4, 5, 8, 10, 11, 12] {
        // SA_SIGINFO and SA_NODEFER.
        if k_sigaction(s, &Action { handler: fault as *const () as usize, flags: 0x50, mask: [0; 4] }, ptr::null_mut()) < 0 { log(&format!("signal {s} cannot be caught")) }
    }
    let fd = sceKernelOpen(PROGRESS.as_ptr(), 0x601, 0o777);
    let t = orbis::now_us();
    for (i, f) in list.iter().enumerate() {
        STEP.store(i, SeqCst);
        if fd >= 0 {
            let mut l = Line { b: [0; 1024], n: 0 };
            let _ = write!(l, "{i:>5} at libroblox+{:#010x}\n", f - lib.base as usize);
            sceKernelLseek(fd, 0, 0);
            sceKernelWrite(fd, l.b.as_ptr().cast(), l.n);
        }
        core::mem::transmute::<usize, extern "C" fn(c_int, usize, usize)>(*f)(0, 0, 0);
        if i % 500 == 0 { log(&format!("Roblox code: constructor {i} done")) }
    }
    if fd >= 0 { sceKernelClose(fd); }
    orbis::remove_file(PROGRESS);
    let entry = lib.symbol("JNI_OnLoad").is_some();
    end(2, format!("all {} constructors ran in {} ms, flexible free {:?} MiB; JNI_OnLoad {}", list.len(), (orbis::now_us() - t) / 1000, orbis::flexible_memory().map(|n| n >> 20), if entry { "is there, not called yet" } else { "not found" }));
    core::mem::forget(lib);
    Ok(())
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
