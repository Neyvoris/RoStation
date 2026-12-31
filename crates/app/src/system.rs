//! The rest of the Android system: signals, properties, libraries, `futex` and process calls.
//!
//! - Signal handlers are remembered and given back, and `raise` calls them. The PS4 does not deliver
//!   its own faults to them: a crash ends the program at once.
//! - There is one process. Starting another fails with the error Android gives when it is forbidden.
//! - System properties say what this is: a PlayStation 4. No Android device is imitated.
use crate::{memory, net::Locked, orbis, threads::{self, fail}};
use alloc::{borrow::ToOwned, format, string::String, vec::Vec};
use core::{ffi::{c_char, c_int, c_long, c_void, CStr}, ptr, sync::atomic::{AtomicU32, AtomicUsize, Ordering::*}};

type P = *mut c_void;
type S = *const c_char;
extern "C" {
    fn scePthreadSelf() -> P;
    fn scePthreadGetthreadid() -> c_int;
    #[link_name = "abort"] fn c_abort() -> !;
    #[link_name = "exit"] fn c_exit(c: c_int) -> !;
    fn sceKernelOpen(p: S, f: c_int, m: u32) -> c_int;
    fn sceKernelRead(fd: c_int, p: P, n: usize) -> isize;
    fn rs_android_assert(c: S, t: S, f: S, ...);
    fn rs_syslog(p: c_int, f: S, ...);
}
crate::late::late! { Kernel;
    "getpid" fn getpid() -> c_int;
    "getppid" fn getppid() -> c_int;
}
unsafe fn text(s: S) -> String { if s.is_null() { "(null)".into() } else { CStr::from_ptr(s).to_string_lossy().into_owned() } }

// Ending.
unsafe extern "C" fn abort() -> ! { orbis::log("Android code called abort"); orbis::log_flush(); c_abort() }
unsafe extern "C" fn exit(c: c_int) -> ! { orbis::log(&format!("Android code called exit({c})")); orbis::log_flush(); c_exit(c) }
#[no_mangle] unsafe extern "C" fn rs_abort_message(_s: S) -> ! { abort() }
unsafe extern "C" fn assert(file: S, line: c_int, what: S) -> ! { orbis::log(&format!("Android code: {}:{line}: assertion failed: {}", text(file), text(what))); abort() }
unsafe extern "C" fn set_abort_message(s: S) { orbis::log(&format!("Android code: abort message: {}", text(s))) }
unsafe extern "C" fn log_buf_write(_b: c_int, p: c_int, tag: S, s: S) -> c_int { android_runtime::log_write(p, tag, s) }
extern "C" fn nothing() {}

// Signals. An Android `sigaction` is 32 bytes: flags, handler, mask, restorer.
type Action = [u64; 4];
static ACTIONS: Locked<[Action; 65]> = Locked::new([[0; 4]; 65]);
static MASK: Locked<u64> = Locked::new(0);
static STACK: Locked<[u64; 3]> = Locked::new([0, 2, 0]); // disabled
unsafe extern "C" fn sigaction(s: c_int, new: *const Action, old: *mut Action) -> c_int {
    if !(1..=64).contains(&s) || s == 9 || s == 19 { return fail(22) }
    ACTIONS.with(|a| { let was = a[s as usize]; if !new.is_null() { a[s as usize] = *new } if !old.is_null() { *old = was } });
    0
}
unsafe extern "C" fn signal(s: c_int, h: u64) -> u64 { let mut old = [0; 4]; if sigaction(s, &[0x1000_0000, h, 0, 0], &mut old) < 0 { u64::MAX } else { old[1] } }
unsafe extern "C" fn raise(s: c_int) -> c_int {
    if !(1..=64).contains(&s) { return 22 }
    let a = ACTIONS.with(|a| a[s as usize]);
    match a[1] {
        1 => {}
        0 => { if !matches!(s, 17 | 18 | 23 | 28) { orbis::log(&format!("Android code raised signal {s}, which ends the program")); c_abort() } }
        h if a[0] & 4 != 0 => {
            let (mut info, mut context) = ([0u8; 128], [0u8; 1024]);
            info[..4].copy_from_slice(&s.to_le_bytes());
            info[8..12].copy_from_slice(&(-6i32).to_le_bytes());
            core::mem::transmute::<u64, extern "C" fn(c_int, *mut u8, *mut u8)>(h)(s, info.as_mut_ptr(), context.as_mut_ptr())
        }
        h => core::mem::transmute::<u64, extern "C" fn(c_int)>(h)(s),
    }
    0
}
unsafe extern "C" fn sigemptyset(s: *mut u64) -> c_int { *s = 0; 0 }
unsafe extern "C" fn sigfillset(s: *mut u64) -> c_int { *s = u64::MAX; 0 }
unsafe extern "C" fn sigmask(how: c_int, new: *const u64, old: *mut u64) -> c_int {
    MASK.with(|m| {
        let was = *m;
        if !new.is_null() { match how { 0 => *m |= *new, 1 => *m &= !*new, 2 => *m = *new, _ => return 22 } }
        if !old.is_null() { *old = was }
        0
    })
}
unsafe extern "C" fn sigaltstack(new: *const [u64; 3], old: *mut [u64; 3]) -> c_int { STACK.with(|s| { let was = *s; if !new.is_null() { *s = *new } if !old.is_null() { *old = was } }); 0 }

// Properties.
fn property(n: &str) -> Option<&'static str> {
    Some(match n {
        "ro.build.version.sdk" | "ro.product.first_api_level" => "33",
        "ro.build.version.release" => "13",
        "ro.product.manufacturer" | "ro.product.brand" => "Sony",
        "ro.product.model" | "ro.product.name" | "ro.product.device" => if orbis::is_pro() { "PlayStation 4 Pro" } else { "PlayStation 4" },
        "ro.product.cpu.abi" | "ro.product.cpu.abilist" | "ro.product.cpu.abilist64" => "x86_64",
        "ro.hardware" | "ro.board.platform" => "rostation",
        "ro.debuggable" => "0",
        _ => return None,
    })
}
unsafe extern "C" fn property_get(n: S, o: *mut u8) -> c_int {
    let name = text(n);
    let v = property(&name).unwrap_or_else(|| { orbis::log(&format!("Android code: property {name} is not set")); "" });
    ptr::copy_nonoverlapping(v.as_ptr(), o, v.len());
    *o.add(v.len()) = 0;
    v.len() as c_int
}

// Libraries.
static LOADED: Locked<[usize; 2]> = Locked::new([0, 0]);
/// The mapped client: start and size, zeros when it is gone.
pub fn set_library(base: usize, span: usize) { LOADED.with(|l| *l = [base, span]) }
const CLIENT: S = c"/data/app/lib/x86_64/libroblox.so".as_ptr();
#[repr(C)] struct PhdrInfo { base: usize, name: S, headers: usize, count: u16, adds: u64, subs: u64, tls: [usize; 2] }
/// The unwinder finds exception tables this way.
unsafe extern "C" fn dl_iterate_phdr(f: unsafe extern "C" fn(*mut PhdrInfo, usize, P) -> c_int, arg: P) -> c_int {
    let [base, _] = LOADED.with(|l| *l);
    if base == 0 { return 0 }
    let mut i = PhdrInfo { base, name: CLIENT, headers: base + *((base + 32) as *const usize), count: *((base + 56) as *const u16), adds: 1, subs: 0, tls: [0; 2] };
    f(&mut i, core::mem::size_of::<PhdrInfo>(), arg)
}
unsafe extern "C" fn dladdr(a: usize, o: *mut [usize; 4]) -> c_int {
    let [base, span] = LOADED.with(|l| *l);
    if base == 0 || a.wrapping_sub(base) >= span { return 0 }
    *o = [CLIENT as usize, base, 0, 0];
    1
}
static DL_ERROR: AtomicUsize = AtomicUsize::new(0);
/// Only the system libraries this layer stands for can be opened; all share one handle.
unsafe extern "C" fn dlopen(n: S, _f: c_int) -> P {
    if n.is_null() { return 1 as P }
    let name = text(n);
    let short = name.rsplit('/').next().unwrap_or("");
    if ["libc.so", "libm.so", "libdl.so", "liblog.so", "libandroid.so", "libEGL.so", "libGLESv2.so"].contains(&short) { return 1 as P }
    orbis::log(&format!("Android code: library {name} does not exist here"));
    DL_ERROR.store(c"library not found".as_ptr() as usize, Relaxed);
    ptr::null_mut()
}
unsafe extern "C" fn dlsym(_h: P, n: S) -> usize {
    let name = text(n);
    android_runtime::resolve(&name).unwrap_or_else(|| {
        orbis::log(&format!("Android code: function {name} does not exist here"));
        DL_ERROR.store(c"undefined symbol".as_ptr() as usize, Relaxed);
        0
    })
}
extern "C" fn dlclose(_h: P) -> c_int { 0 }
extern "C" fn dlerror() -> usize { DL_ERROR.swap(0, Relaxed) }

// Futexes: places to wait, chosen by address. A waker wakes the whole place, and callers check again.
/// `waiting` holds the addresses waited for, and only the owner of `m` touches it.
#[repr(C, align(8))] struct Place { m: [u32; 10], c: [u32; 12], waiting: Vec<usize> }
struct Places([core::cell::UnsafeCell<Place>; 1024]);
unsafe impl Sync for Places {}
static PLACES: Places = Places([const { core::cell::UnsafeCell::new(Place { m: [0; 10], c: [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], waiting: Vec::new() }) }; 1024]);
unsafe fn futex(a: *const AtomicU32, op: c_int, v: u32, t: *const [c_long; 2]) -> c_long {
    let p = PLACES.0[(a as usize >> 2).wrapping_mul(0x9e37_79b9) >> 7 & 1023].get();
    let waiting = &raw mut (*p).waiting;
    let (m, c): (P, P) = ((&raw mut (*p).m).cast(), (&raw mut (*p).c).cast());
    match op & 0x7f {
        0 | 9 => {
            let mut until = [0; 2];
            if !t.is_null() {
                crate::bionic::clock_gettime(1, &mut until);
                let mut left = [(*t)[0], (*t)[1]];
                if op & 0x7f == 9 { // a point in time
                    let mut now = until;
                    if op & 0x100 != 0 { crate::bionic::clock_gettime(0, &mut now); }
                    left = [left[0] - now[0], left[1] - now[1]];
                }
                let ns = (until[1] + left[1]) as i64;
                until = [until[0] + left[0] + ns.div_euclid(1_000_000_000), ns.rem_euclid(1_000_000_000)];
            }
            threads::mutex_lock(m);
            let e = if (*a).load(SeqCst) != v { 11 } else {
                (*waiting).push(a as usize);
                let e = if t.is_null() { threads::cond_wait(c, m) } else { threads::cond_timedwait(c, m, &until) };
                if let Some(i) = (*waiting).iter().position(|x| *x == a as usize) { (*waiting).swap_remove(i); }
                e
            };
            threads::mutex_unlock(m);
            if e == 0 { 0 } else { fail(e) as c_long }
        }
        1 | 10 => {
            threads::mutex_lock(m);
            let n = (*waiting).iter().filter(|x| **x == a as usize).count();
            if n > 0 { threads::cond_broadcast(c); }
            threads::mutex_unlock(m);
            n.min(v as usize) as c_long
        }
        _ => { orbis::log(&format!("Android code: futex operation {op} is not known here")); fail(38) as c_long }
    }
}
unsafe extern "C" fn syscall(n: c_long, a: usize, b: usize, c: usize, d: usize) -> c_long {
    match n {
        202 => futex(a as _, b as c_int, c as u32, d as _),
        186 => scePthreadGetthreadid() as c_long,
        39 => getpid() as c_long,
        318 => { random(a as _, b); b as c_long }
        324 => { core::sync::atomic::fence(SeqCst); 0 }
        _ => { orbis::log(&format!("Android code: system call {n} is not known here")); fail(38) as c_long }
    }
}

/// The system's own generator. Without it there is no safe way on.
unsafe extern "C" fn random(p: *mut u8, n: usize) {
    // Kept open: shadPS4 starts the same sequence again at every open.
    static FD: Locked<c_int> = Locked::new(-1);
    let fd = FD.with(|f| { if *f < 0 { *f = sceKernelOpen(c"/dev/urandom".as_ptr(), 0, 0) } *f });
    let mut got = 0;
    while fd >= 0 && got < n { let r = sceKernelRead(fd, p.add(got).cast(), n - got); if r <= 0 { break } got += r as usize; }
    if got < n { orbis::log(&format!("no random numbers, open gave {fd:#x}")); c_abort() }
}

unsafe extern "C" fn prctl(what: c_int, a: usize, _b: usize, _c: usize, _d: usize) -> c_int {
    match what {
        15 => { let n: Vec<u8> = CStr::from_ptr(a as S).to_bytes().iter().copied().take(15).chain([0]).collect(); threads::setname(scePthreadSelf(), n.as_ptr().cast()); 0 }
        3 => 0,                 // no memory dumps
        4 | 0x5356_4d41 => 0,   // dump permission and names of mappings: nothing depends on them
        _ => { orbis::log(&format!("Android code: prctl {what} is not known here")); fail(22) }
    }
}
extern "C" fn uid() -> u32 { 10100 } // an ordinary application
unsafe extern "C" fn uname(o: *mut [[u8; 65]; 6]) -> c_int {
    *o = [[0; 65]; 6];
    for (f, s) in (*o).iter_mut().zip(["Linux", "localhost", "5.10.0-rostation", "RoStation", "x86_64"]) { f[..s.len()].copy_from_slice(s.as_bytes()) }
    0
}
unsafe extern "C" fn sysinfo(o: *mut u64) -> c_int {
    ptr::write_bytes(o, 0, 14);
    *o = orbis::now_us() / 1_000_000;
    *o.add(4) = orbis::direct_memory() as u64;
    *o.add(5) = memory::free_memory() as u64;
    *o.add(10).cast::<u16>() = 1;
    *o.add(13).cast::<u32>() = 1;
    0
}
extern "C" fn getauxval(n: u64) -> u64 { match n { 6 => 0x4000, 23 => 0, _ => { fail(2); 0 } } }
#[repr(C)] struct MallInfo([usize; 10]);
extern "C" fn mallinfo() -> MallInfo { MallInfo([0; 10]) } // the client has its own allocator
extern "C" fn zero() -> c_int { 0 }
extern "C" fn not_permitted() -> c_int { orbis::log("Android code tried to start or control a process"); fail(1) }
extern "C" fn no_children() -> c_int { fail(10) }
extern "C" fn no_terminal() -> c_int { fail(25) }

pub fn symbol(name: &str) -> Option<usize> {
    crate::bionic::table! { name;
        "abort" => abort, "exit" => exit, "_exit" => exit, "_Exit" => exit, "__assert" => assert, "__android_log_assert" => rs_android_assert,
        "android_set_abort_message" => set_abort_message, "__android_log_buf_write" => log_buf_write, "syslog" => rs_syslog, "openlog" => nothing, "closelog" => nothing,
        "sigaction" => sigaction, "signal" => signal, "raise" => raise, "sigemptyset" => sigemptyset, "sigfillset" => sigfillset, "pthread_sigmask" => sigmask, "sigaltstack" => sigaltstack,
        "__system_property_get" => property_get,
        "dl_iterate_phdr" => dl_iterate_phdr, "dladdr" => dladdr, "dlopen" => dlopen, "dlsym" => dlsym, "dlclose" => dlclose, "dlerror" => dlerror,
        "syscall" => syscall, "arc4random_buf" => random, "prctl" => prctl, "uname" => uname, "sysinfo" => sysinfo, "getauxval" => getauxval, "mallinfo" => mallinfo,
        "getpid" => getpid, "getppid" => getppid, "getuid" => uid, "geteuid" => uid, "getpriority" => zero, "setpriority" => zero,
        "fork" => not_permitted, "execv" => not_permitted, "execve" => not_permitted, "system" => not_permitted, "ptrace" => not_permitted, "fchown" => not_permitted,
        "waitpid" => no_children, "tcgetattr" => no_terminal, "tcsetattr" => no_terminal,
    }
}

/// The unwinder's view of the mapped client: how many program headers, and whether they look right.
pub fn headers_test() -> Result<u16, String> {
    #[repr(C)] struct Phdr { kind: u32, flags: u32, rest: [u64; 6] }
    unsafe extern "C" fn see(i: *mut PhdrInfo, _n: usize, out: P) -> c_int {
        let h = core::slice::from_raw_parts((*i).headers as *const Phdr, (*i).count as usize);
        if h.iter().any(|p| p.kind == 0x6474_e550) && h.iter().any(|p| p.kind == 1 && p.flags & 1 != 0) { *out.cast::<u16>() = (*i).count }
        0
    }
    let mut n = 0u16;
    unsafe { dl_iterate_phdr(see, (&raw mut n).cast()); }
    if n == 0 { Err("no exception tables".into()) } else { Ok(n) }
}

pub fn selftest() -> Result<usize, String> {
    static HIT: AtomicU32 = AtomicU32::new(0);
    static WORD: AtomicU32 = AtomicU32::new(0);
    extern "C" fn handler(s: c_int) { HIT.store(s as u32, SeqCst) }
    unsafe extern "C" fn waiter(_a: P) -> P { while WORD.load(SeqCst) == 0 { syscall(202, &raw const WORD as usize, 128, 0, 0); } WORD.store(2, SeqCst); syscall(202, &raw const WORD as usize, 129, 1, 0); ptr::null_mut() }
    let mut n = 0;
    macro_rules! want { ($n:literal, $e:expr) => { if !$e { return Err($n.to_owned()) } n += 1; } }
    unsafe {
        let old = signal(10, handler as *const () as u64);
        want!("signal, raise", raise(10) == 0 && HIT.load(SeqCst) == 10 && signal(10, old) == handler as *const () as u64);
        let mut v = [1u8; 92];
        want!("__system_property_get", property_get(c"ro.product.manufacturer".as_ptr(), v.as_mut_ptr()) == 4 && &v[..5] == b"Sony\0");
        let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
        random(a.as_mut_ptr(), 32); random(b.as_mut_ptr(), 32);
        want!("arc4random_buf", a != b && a != [0; 32]);
        WORD.store(0, SeqCst);
        let mut t = ptr::null_mut();
        let make: extern "C" fn(*mut P, P, P, P) -> c_int = core::mem::transmute(threads::symbol("pthread_create").unwrap());
        let join: extern "C" fn(P, *mut P) -> c_int = core::mem::transmute(threads::symbol("pthread_join").unwrap());
        make(&mut t, ptr::null_mut(), waiter as *const () as P, ptr::null_mut());
        orbis::sleep_us(5000);
        WORD.store(1, SeqCst);
        syscall(202, &raw const WORD as usize, 129, 1, 0);
        while WORD.load(SeqCst) == 1 { syscall(202, &raw const WORD as usize, 128, 1, 0); }
        want!("futex", join(t, ptr::null_mut()) == 0 && WORD.load(SeqCst) == 2);
        let t0 = orbis::now_us();
        let wait = [0i64, 20_000_000];
        want!("futex with a time limit", syscall(202, &raw const WORD as usize, 128, 2, &raw const wait as usize) == -1 && (19_000..200_000).contains(&(orbis::now_us() - t0)));
        want!("dlsym", { let h = dlopen(c"libc.so".as_ptr(), 2); !h.is_null() && dlsym(h, c"strlen".as_ptr()) != 0 });
        let mut jump = [0u64; 32];
        let set: unsafe extern "C" fn(*mut u64) -> c_int = core::mem::transmute(crate::bionic::symbol("setjmp").unwrap());
        want!("setjmp", set(jump.as_mut_ptr()) == 0);
    }
    Ok(n)
}
