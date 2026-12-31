//! Android threads, locks and semaphores on top of the PS4 ones.
//!
//! Android's objects are plain data that may be 4-byte aligned and may start as zeros or as a static
//! initialiser; a PS4 object is a pointer the system fills in. The first word keeps what the static
//! initialiser said, and the next aligned 8 bytes keep the PS4 object, which is made on first use.
//! A normal lock released by a thread that does not own it is an error here; Android lets it pass.
use alloc::{format, string::String};
use core::{ffi::{c_char, c_int, c_long, c_void, CStr}, ptr, sync::atomic::{AtomicU32, AtomicUsize, Ordering::*}};

type Obj = *const AtomicUsize;
type P = *mut c_void;
extern "C" {
    fn __error() -> *mut c_int;
    fn scePthreadCreate(t: *mut P, a: *const c_void, f: P, arg: P, name: *const c_char) -> c_int;
    fn scePthreadJoin(t: P, r: *mut P) -> c_int;
    fn scePthreadDetach(t: P) -> c_int;
    fn scePthreadExit(r: P) -> !;
    fn scePthreadSelf() -> P;
    fn scePthreadRename(t: P, n: *const c_char) -> c_int;
    fn scePthreadGetthreadid() -> c_int;
    fn scePthreadYield();
    fn scePthreadAttrInit(a: P) -> c_int;
    fn scePthreadAttrDestroy(a: P) -> c_int;
    fn scePthreadAttrGet(t: P, a: P) -> c_int;
    fn scePthreadAttrGetstack(a: *const c_void, p: *mut P, n: *mut usize) -> c_int;
    fn scePthreadAttrSetstacksize(a: P, n: usize) -> c_int;
    fn scePthreadAttrSetdetachstate(a: P, s: c_int) -> c_int;
    fn scePthreadMutexattrInit(a: *mut usize) -> c_int;
    fn scePthreadMutexattrSettype(a: *mut usize, t: c_int) -> c_int;
    fn scePthreadMutexattrDestroy(a: *mut usize) -> c_int;
    fn scePthreadMutexInit(m: *mut usize, a: *const usize, n: *const c_char) -> c_int;
    fn scePthreadMutexDestroy(m: Obj) -> c_int;
    fn scePthreadMutexLock(m: Obj) -> c_int;
    fn scePthreadMutexTrylock(m: Obj) -> c_int;
    fn scePthreadMutexUnlock(m: Obj) -> c_int;
    fn scePthreadCondInit(c: *mut usize, a: *const usize, n: *const c_char) -> c_int;
    fn scePthreadCondDestroy(c: Obj) -> c_int;
    fn scePthreadCondWait(c: Obj, m: Obj) -> c_int;
    fn scePthreadCondTimedwait(c: Obj, m: Obj, us: u32) -> c_int;
    fn scePthreadCondSignal(c: Obj) -> c_int;
    fn scePthreadCondBroadcast(c: Obj) -> c_int;
    fn scePthreadRwlockInit(l: *mut usize, a: *const usize, n: *const c_char) -> c_int;
    fn scePthreadRwlockDestroy(l: Obj) -> c_int;
    fn scePthreadRwlockRdlock(l: Obj) -> c_int;
    fn scePthreadRwlockWrlock(l: Obj) -> c_int;
    fn scePthreadRwlockUnlock(l: Obj) -> c_int;
    fn scePthreadKeyCreate(k: *mut u32, d: P) -> c_int;
    fn scePthreadKeyDelete(k: u32) -> c_int;
    fn scePthreadGetspecific(k: u32) -> P;
    fn scePthreadSetspecific(k: u32, v: *const c_void) -> c_int;
    fn sceKernelCreateSema(s: *mut usize, n: *const c_char, attr: u32, init: c_int, max: c_int, o: *const c_void) -> c_int;
    fn sceKernelWaitSema(s: usize, n: c_int, t: *mut u32) -> c_int;
    fn sceKernelSignalSema(s: usize, n: c_int) -> c_int;
    fn sceKernelDeleteSema(s: usize) -> c_int;
    fn sceKernelGetCurrentCpu() -> c_int;
}

/// The PS4 has FreeBSD error numbers. Up to 34 they equal Android's, except 11.
pub fn android_error(e: c_int) -> c_int {
    const FROM_35: [u8; 32] = [11, 115, 114, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 40, 36, 112, 113, 39];
    match e {
        11 => 35,
        0..=34 => e,
        35..=66 => FROM_35[e as usize - 35] as c_int,
        68 => 87, 69 => 122, 70 => 116, 77 => 37, 78 => 38, 82 => 43, 83 => 42, 84 => 75, 85 => 125, 86 => 84, 87 => 61,
        _ => 5,
    }
}
/// Result of a `sce` call (0x8002_00nn on failure) as an Android error number, 0 for success.
pub fn code(r: c_int) -> c_int { if r >= 0 { 0 } else { android_error(r & 0xff) } }
/// errno of a function the console does not have (PS4 number, translated by the caller).
#[cfg(not(feature = "no-gpu-selftest"))]
pub fn absent() { unsafe { *__error() = 78 } }
/// Sets errno and returns -1. PS4 and Android code share the variable, so passed-on functions that
/// only report EDOM, EINVAL, ENOMEM or ERANGE need no translation.
pub fn fail(e: c_int) -> c_int { unsafe { *__error() = e } -1 }
fn posix(e: c_int) -> c_int { if e == 0 { 0 } else { fail(e) } }

const EINVAL: c_int = 22;
const EPERM: c_int = 1;
const NAME: *const c_char = c"Android".as_ptr();

unsafe fn word(o: P) -> &'static AtomicU32 { &*o.cast() }
unsafe fn slot(o: P) -> &'static AtomicUsize { &*(((o as usize + 11) & !7) as *const AtomicUsize) }
/// The PS4 object of `o`, made now if this is the first use. Two threads may race; one object stays.
unsafe fn obj(o: P, make: unsafe fn(u32, *mut usize) -> c_int, drop: unsafe extern "C" fn(Obj) -> c_int) -> Result<Obj, c_int> {
    let s = slot(o);
    if s.load(Acquire) == 0 {
        let mut new = 0;
        let r = make(word(o).load(Relaxed), &mut new);
        if r < 0 { return Err(code(r)) }
        if s.compare_exchange(0, new, AcqRel, Acquire).is_err() { drop((&raw const new).cast()); }
    }
    Ok(s)
}
unsafe fn destroy(o: P, drop: unsafe extern "C" fn(Obj) -> c_int) -> c_int {
    let s = slot(o);
    let r = if s.load(Acquire) == 0 { 0 } else { code(drop(s)) };
    if r == 0 { s.store(0, Release); word(o).store(0, Relaxed) }
    r
}
macro_rules! ok { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return e } } }

// Mutexes. Bits 14 and 15 of the first word are the type, as in Android's static initialisers.
unsafe fn make_mutex(w: u32, out: *mut usize) -> c_int {
    let mut a = 0;
    let r = scePthreadMutexattrInit(&mut a);
    if r < 0 { return r }
    scePthreadMutexattrSettype(&mut a, match w >> 14 & 3 { 1 => 2, 2 => 1, _ => 3 });
    let r = scePthreadMutexInit(out, &a, NAME);
    scePthreadMutexattrDestroy(&mut a);
    r
}
unsafe fn mutex(m: P) -> Result<Obj, c_int> { obj(m, make_mutex, scePthreadMutexDestroy) }
unsafe extern "C" fn mutex_init(m: P, a: *const c_long) -> c_int {
    word(m).store(if a.is_null() { 0 } else { (*a as u32 & 3) << 14 }, Relaxed);
    slot(m).store(0, Release);
    mutex(m).err().unwrap_or(0)
}
unsafe extern "C" fn mutex_destroy(m: P) -> c_int { destroy(m, scePthreadMutexDestroy) }
pub unsafe extern "C" fn mutex_lock(m: P) -> c_int { code(scePthreadMutexLock(ok!(mutex(m)))) }
unsafe extern "C" fn mutex_trylock(m: P) -> c_int { code(scePthreadMutexTrylock(ok!(mutex(m)))) }
pub unsafe extern "C" fn mutex_unlock(m: P) -> c_int { code(scePthreadMutexUnlock(ok!(mutex(m)))) }
unsafe extern "C" fn attr_zero(a: *mut c_long) -> c_int { *a = 0; 0 }
unsafe extern "C" fn mutexattr_settype(a: *mut c_long, t: c_int) -> c_int { if !(0..=2).contains(&t) { return EINVAL } *a = *a & !3 | t as c_long; 0 }

/// What each thread does with its time, for the log. A thread writes its own processor time down whenever it
/// is about to wait, so nothing has to look into other threads.
struct Use { id: AtomicUsize, cpu: AtomicUsize, waited: AtomicUsize, seen: AtomicUsize, seen_wait: AtomicUsize, name: [AtomicUsize; 2] }
static USES: [Use; 256] = [const { Use { id: AtomicUsize::new(0), cpu: AtomicUsize::new(0), waited: AtomicUsize::new(0), seen: AtomicUsize::new(0), seen_wait: AtomicUsize::new(0), name: [const { AtomicUsize::new(0) }; 2] } }; 256];
fn own_use(id: usize) -> Option<&'static Use> {
    let first = (id >> 4).wrapping_mul(0x9e37_79b9) >> 8;
    (0..16).map(|i| &USES[(first + i) & 255]).find(|u| match u.id.load(Relaxed) { 0 => u.id.compare_exchange(0, id, Relaxed, Relaxed).is_ok(), o => o == id } || u.id.load(Relaxed) == id)
}
/// Before a wait. Gives the time for `paused`.
pub fn pausing() -> u64 {
    let Some(u) = own_use(unsafe { scePthreadSelf() } as usize) else { return 0 };
    let mut t = [0; 2];
    if unsafe { crate::bionic::clock_gettime(3, &mut t) } == 0 { u.cpu.store(t[0] as usize * 1_000_000 + t[1] as usize / 1000, Relaxed) }
    crate::orbis::now_us()
}
fn paused(from: u64) {
    if from == 0 { return }
    if let Some(u) = own_use(unsafe { scePthreadSelf() } as usize) { u.waited.fetch_add((crate::orbis::now_us() - from) as usize, Relaxed); }
}
/// The two busiest worker threads of the client, for `profile`. They live as long as the client.
pub static HOT: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
/// The busiest threads since the last call: processor time and time in waits, in ms.
pub fn busiest() -> String {
    let mut all: alloc::vec::Vec<(usize, usize, String, usize)> = USES.iter().filter(|u| u.id.load(Relaxed) != 0).map(|u| {
        let (cpu, wait) = (u.cpu.load(Relaxed), u.waited.load(Relaxed));
        let name: alloc::vec::Vec<u8> = u.name.iter().flat_map(|n| n.load(Relaxed).to_le_bytes()).take_while(|b| *b != 0).collect();
        (cpu.saturating_sub(u.seen.swap(cpu, Relaxed)), wait.saturating_sub(u.seen_wait.swap(wait, Relaxed)), String::from_utf8_lossy(&name).into_owned(), u.id.load(Relaxed))
    }).collect();
    let (count, total) = (all.len(), all.iter().map(|a| a.0).sum::<usize>());
    all.sort_by(|a, b| b.0.cmp(&a.0));
    let mut s = format!("{count} threads used {} ms:", total / 1000);
    let mut hot = all.iter().filter(|a| a.0 > 1_000_000 && a.2.contains("Worker")).map(|a| a.3);
    for h in &HOT { h.store(hot.next().unwrap_or(0), Relaxed) }
    for (c, w, n, _) in all.iter().take(10).filter(|a| a.0 > 20_000) { s += &format!(" [{n}] {}, waited {};", c / 1000, w / 1000) }
    s
}

// Condition variables. The first word is 2 when deadlines are on the monotonic clock.
unsafe fn make_cond(_w: u32, out: *mut usize) -> c_int { scePthreadCondInit(out, ptr::null(), NAME) }
unsafe fn cond(c: P) -> Result<Obj, c_int> { obj(c, make_cond, scePthreadCondDestroy) }
unsafe extern "C" fn cond_init(c: P, a: *const c_long) -> c_int {
    word(c).store(if a.is_null() { 0 } else { *a as u32 & 2 }, Relaxed);
    slot(c).store(0, Release);
    cond(c).err().unwrap_or(0)
}
unsafe extern "C" fn condattr_setclock(a: *mut c_long, id: c_int) -> c_int { if !(0..=1).contains(&id) { return EINVAL } *a = *a & !2 | (id as c_long) << 1; 0 }
unsafe extern "C" fn cond_destroy(c: P) -> c_int { destroy(c, scePthreadCondDestroy) }
unsafe extern "C" fn cond_signal(c: P) -> c_int { code(scePthreadCondSignal(ok!(cond(c)))) }
pub unsafe extern "C" fn cond_broadcast(c: P) -> c_int { code(scePthreadCondBroadcast(ok!(cond(c)))) }
pub unsafe extern "C" fn cond_wait(c: P, m: P) -> c_int { let t = pausing(); let r = code(scePthreadCondWait(ok!(cond(c)), ok!(mutex(m)))); paused(t); r }
pub unsafe extern "C" fn cond_timedwait(c: P, m: P, t: *const [c_long; 2]) -> c_int {
    let [s, ns] = *t;
    if !(0..1_000_000_000).contains(&ns) { return EINVAL }
    let mut now = [0; 2];
    crate::bionic::clock_gettime((word(c).load(Relaxed) & 2 != 0) as c_int, &mut now);
    let left = (s as i128 - now[0] as i128) * 1_000_000 + (ns as i128 - now[1] as i128 + 999) / 1000;
    // Longer waits end early and look like a wake-up without a reason, which callers must expect.
    let t = pausing();
    let r = code(scePthreadCondTimedwait(ok!(cond(c)), ok!(mutex(m)), left.clamp(1, 1 << 31) as u32));
    paused(t);
    r
}

unsafe fn make_rwlock(_w: u32, out: *mut usize) -> c_int { scePthreadRwlockInit(out, ptr::null(), NAME) }
unsafe fn rwlock(l: P) -> Result<Obj, c_int> { obj(l, make_rwlock, scePthreadRwlockDestroy) }
unsafe extern "C" fn rwlock_init(l: P, _a: P) -> c_int { word(l).store(0, Relaxed); slot(l).store(0, Release); rwlock(l).err().unwrap_or(0) }
unsafe extern "C" fn rwlock_destroy(l: P) -> c_int { destroy(l, scePthreadRwlockDestroy) }
unsafe extern "C" fn rwlock_rdlock(l: P) -> c_int { code(scePthreadRwlockRdlock(ok!(rwlock(l)))) }
unsafe extern "C" fn rwlock_wrlock(l: P) -> c_int { code(scePthreadRwlockWrlock(ok!(rwlock(l)))) }
unsafe extern "C" fn rwlock_unlock(l: P) -> c_int { code(scePthreadRwlockUnlock(ok!(rwlock(l)))) }

unsafe extern "C" fn once(o: *const AtomicU32, f: extern "C" fn()) -> c_int {
    let o = &*o;
    match o.compare_exchange(0, 1, Acquire, Acquire) {
        Ok(_) => { f(); o.store(2, Release) }
        Err(_) => while o.load(Acquire) != 2 { crate::orbis::sleep_us(50) },
    }
    0
}

unsafe extern "C" fn sem_init(s: P, _shared: c_int, n: u32) -> c_int {
    let mut h = 0;
    if n > i32::MAX as u32 { return fail(EINVAL) }
    let r = sceKernelCreateSema(&mut h, NAME, 1, n as c_int, c_int::MAX, ptr::null());
    if r >= 0 { slot(s).store(h, Release) }
    posix(code(r))
}
unsafe extern "C" fn sem_destroy(s: P) -> c_int { posix(code(sceKernelDeleteSema(slot(s).swap(0, AcqRel)))) }
unsafe extern "C" fn sem_post(s: P) -> c_int { posix(code(sceKernelSignalSema(slot(s).load(Acquire), 1))) }
unsafe extern "C" fn sem_wait(s: P) -> c_int { posix(code(sceKernelWaitSema(slot(s).load(Acquire), 1, ptr::null_mut()))) }

// Threads. The attribute object is 56 bytes on Android; the PS4 keeps a pointer in its first 8.
// Android threads get 1 MiB of stack unless they ask, PS4 threads much less.
// They also share a core in turns (3, round robin), as on Linux: by default a PS4 thread keeps its core
// until it waits, and the client has more busy threads than the console has cores.
crate::late::late! { Kernel;
    "scePthreadAttrSetinheritsched" fn attr_inherit(a: P, how: c_int) -> c_int;
    "scePthreadAttrSetschedpolicy" fn attr_policy(a: P, p: c_int) -> c_int;
}
unsafe extern "C" fn attr_init(a: P) -> c_int {
    let r = scePthreadAttrInit(a);
    if r < 0 { return code(r) }
    let e = *__error();
    if attr_policy(a, 3) >= 0 { attr_inherit(a, 0); }
    *__error() = e;
    code(scePthreadAttrSetstacksize(a, 1 << 20))
}
unsafe extern "C" fn attr_destroy(a: P) -> c_int { code(scePthreadAttrDestroy(a)) }
unsafe extern "C" fn attr_getstack(a: P, p: *mut P, n: *mut usize) -> c_int { code(scePthreadAttrGetstack(a, p, n)) }
unsafe extern "C" fn attr_setstacksize(a: P, n: usize) -> c_int { if n < 0x4000 { EINVAL } else { code(scePthreadAttrSetstacksize(a, (n + 0x3fff) & !0x3fff)) } }
unsafe extern "C" fn attr_setdetachstate(a: P, s: c_int) -> c_int { if !(0..=1).contains(&s) { EINVAL } else { code(scePthreadAttrSetdetachstate(a, s)) } }
unsafe extern "C" fn create(t: *mut P, a: P, f: P, arg: P) -> c_int {
    if !a.is_null() { return code(scePthreadCreate(t, a, f, arg, NAME)) }
    let mut own = [0u64; 7];
    let a: P = own.as_mut_ptr().cast();
    let e = attr_init(a);
    if e != 0 { return e }
    let r = code(scePthreadCreate(t, a, f, arg, NAME));
    attr_destroy(a);
    r
}
unsafe extern "C" fn join(t: P, r: *mut P) -> c_int { code(scePthreadJoin(t, r)) }
unsafe extern "C" fn detach(t: P) -> c_int { code(scePthreadDetach(t)) }
extern "C" fn equal(a: P, b: P) -> c_int { (a == b) as c_int }
unsafe extern "C" fn getattr_np(t: P, a: P) -> c_int { let r = scePthreadAttrInit(a); code(if r < 0 { r } else { scePthreadAttrGet(t, a) }) }
fn note_name(t: P, n: &[u8]) {
    let Some(u) = own_use(t as usize) else { return };
    let mut b = [0u8; 16];
    b[..n.len()].copy_from_slice(n);
    for (i, w) in u.name.iter().enumerate() { w.store(usize::from_le_bytes(b[i * 8..][..8].try_into().unwrap_or_default()), Relaxed) }
}
pub unsafe extern "C" fn setname(t: P, n: *const c_char) -> c_int { if CStr::from_ptr(n).count_bytes() > 15 { 34 } else { note_name(t, CStr::from_ptr(n).to_bytes()); code(scePthreadRename(t, n)) } }

// An Android app runs with ordinary scheduling, priority 0, and may not ask for more.
unsafe extern "C" fn getsched(_t: P, policy: *mut c_int, p: *mut c_int) -> c_int { *policy = 0; *p = 0; 0 }
unsafe extern "C" fn setsched(_t: P, policy: c_int, p: *const c_int) -> c_int { match (policy, *p) { (0 | 3 | 5, 0) => 0, (0 | 3 | 5, _) => EINVAL, _ => EPERM } }
unsafe extern "C" fn attr_setsched(_a: P, p: *const c_int) -> c_int { if (0..=99).contains(&*p) { 0 } else { EINVAL } }
extern "C" fn sched_max(p: c_int) -> c_int { match p { 1 | 2 => 99, 0 | 3 | 5 => 0, _ => fail(EINVAL) } }
extern "C" fn sched_min(p: c_int) -> c_int { match p { 1 | 2 => 1, 0 | 3 | 5 => 0, _ => fail(EINVAL) } }
unsafe extern "C" fn sched_getparam(_pid: c_int, p: *mut c_int) -> c_int { *p = 0; 0 }
extern "C" fn sched_getscheduler(_pid: c_int) -> c_int { 0 }
unsafe extern "C" fn sched_setscheduler(_pid: c_int, policy: c_int, p: *const c_int) -> c_int { posix(setsched(ptr::null_mut(), policy, p)) }
unsafe extern "C" fn sched_yield() -> c_int { pausing(); scePthreadYield(); 0 }

// Keys have the top bit set, as on Android, so 0 is never a key.
const KEY: u32 = 1 << 31;
unsafe extern "C" fn key_create(k: *mut u32, d: P) -> c_int { let mut n = 0; let r = code(scePthreadKeyCreate(&mut n, d)); if r == 0 { *k = n | KEY } r }
unsafe extern "C" fn key_delete(k: u32) -> c_int { if k & KEY == 0 { EINVAL } else { code(scePthreadKeyDelete(k & !KEY)) } }
unsafe extern "C" fn getspecific(k: u32) -> P { if k & KEY == 0 { ptr::null_mut() } else { scePthreadGetspecific(k & !KEY) } }
unsafe extern "C" fn setspecific(k: u32, v: *const c_void) -> c_int { if k & KEY == 0 { EINVAL } else { code(scePthreadSetspecific(k & !KEY, v)) } }

/// There is no `fork` here, so the handlers would never run.
extern "C" fn atfork(_a: P, _b: P, _c: P, _d: P) -> c_int { 0 }

pub fn symbol(name: &str) -> Option<usize> {
    crate::bionic::table! { name;
        "__errno" => __error, "__register_atfork" => atfork, "gettid" => scePthreadGetthreadid,
        "pthread_create" => create, "pthread_join" => join, "pthread_detach" => detach, "pthread_exit" => scePthreadExit,
        "pthread_self" => scePthreadSelf, "pthread_equal" => equal, "pthread_setname_np" => setname, "pthread_getattr_np" => getattr_np,
        "pthread_attr_init" => attr_init, "pthread_attr_destroy" => attr_destroy, "pthread_attr_getstack" => attr_getstack,
        "pthread_attr_setstacksize" => attr_setstacksize, "pthread_attr_setdetachstate" => attr_setdetachstate, "pthread_attr_setschedparam" => attr_setsched,
        "pthread_getschedparam" => getsched, "pthread_setschedparam" => setsched,
        "pthread_mutex_init" => mutex_init, "pthread_mutex_destroy" => mutex_destroy, "pthread_mutex_lock" => mutex_lock,
        "pthread_mutex_trylock" => mutex_trylock, "pthread_mutex_unlock" => mutex_unlock,
        "pthread_mutexattr_init" => attr_zero, "pthread_mutexattr_destroy" => attr_zero, "pthread_mutexattr_settype" => mutexattr_settype,
        "pthread_cond_init" => cond_init, "pthread_cond_destroy" => cond_destroy, "pthread_cond_wait" => cond_wait,
        "pthread_cond_timedwait" => cond_timedwait, "pthread_cond_signal" => cond_signal, "pthread_cond_broadcast" => cond_broadcast,
        "pthread_condattr_init" => attr_zero, "pthread_condattr_destroy" => attr_zero, "pthread_condattr_setclock" => condattr_setclock,
        "pthread_rwlock_init" => rwlock_init, "pthread_rwlock_destroy" => rwlock_destroy, "pthread_rwlock_rdlock" => rwlock_rdlock,
        "pthread_rwlock_wrlock" => rwlock_wrlock, "pthread_rwlock_unlock" => rwlock_unlock, "pthread_once" => once,
        "pthread_key_create" => key_create, "pthread_key_delete" => key_delete, "pthread_getspecific" => getspecific, "pthread_setspecific" => setspecific,
        "sem_init" => sem_init, "sem_destroy" => sem_destroy, "sem_post" => sem_post, "sem_wait" => sem_wait,
        "sched_yield" => sched_yield, "sched_getcpu" => sceKernelGetCurrentCpu, "sched_get_priority_max" => sched_max, "sched_get_priority_min" => sched_min,
        "sched_getparam" => sched_getparam, "sched_getscheduler" => sched_getscheduler, "sched_setscheduler" => sched_setscheduler,
    }
}

/// Real threads against the functions above. Returns the number of checks.
pub fn selftest() -> Result<usize, String> {
    #[repr(C, align(8))] struct Shared { pad: u32, m: [u32; 10], c: [u32; 12], once: u32, _gap: u32, s: [u32; 4], n: usize, turn: usize }
    static mut S: Shared = Shared { pad: 0, m: [0; 10], c: [0; 12], once: 0, _gap: 0, s: [0; 4], n: 0, turn: 0 };
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    static ENDED: AtomicUsize = AtomicUsize::new(0);
    static KEY_: AtomicU32 = AtomicU32::new(0);
    extern "C" fn first() { crate::orbis::sleep_us(2000); CALLS.fetch_add(1, SeqCst); }
    extern "C" fn end(_v: P) { ENDED.fetch_add(1, SeqCst); }
    unsafe extern "C" fn work(arg: P) -> P {
        let (m, c, id) = ((&raw mut S.m).cast(), (&raw mut S.c).cast(), arg as usize);
        once((&raw const S.once).cast(), first);
        if CALLS.load(SeqCst) != 1 { return ptr::null_mut() }
        setspecific(KEY_.load(SeqCst), arg);
        for _ in 0..500 { mutex_lock(m); let n = (&raw const S.n).read_volatile(); (&raw mut S.n).write_volatile(n + 1); mutex_unlock(m); }
        // Threads take turns 1, 2, 3, 4, which needs the condition variable.
        mutex_lock(m);
        while (&raw const S.turn).read_volatile() != id { cond_wait(c, m); }
        (&raw mut S.turn).write_volatile(id + 1);
        cond_broadcast(c);
        mutex_unlock(m);
        sem_post((&raw mut S.s).cast());
        *__error() = id as c_int;
        crate::orbis::sleep_us(2000);
        if getspecific(KEY_.load(SeqCst)) == arg && *__error() == id as c_int { (id * 10) as P } else { ptr::null_mut() }
    }
    let mut done = 0;
    macro_rules! want { ($n:literal, $e:expr) => { if !$e { return Err($n.into()) } done += 1; } }
    unsafe {
        // `m` is at an address that is not a multiple of 8, which Android allows.
        S = core::mem::zeroed();
        S.turn = 1;
        CALLS.store(0, SeqCst); ENDED.store(0, SeqCst);
        let mut k = 0;
        want!("pthread_key_create", key_create(&mut k, end as *const () as P) == 0 && k & KEY != 0);
        KEY_.store(k, SeqCst);
        want!("sem_init", sem_init((&raw mut S.s).cast(), 0, 0) == 0);
        let mut t = [ptr::null_mut(); 4];
        for (i, t) in t.iter_mut().enumerate() { let e = create(t, ptr::null_mut(), work as *const () as P, (i + 1) as P); if e != 0 { return Err(format!("pthread_create {e}")) } }
        for _ in 0..4 { sem_wait((&raw mut S.s).cast()); }
        let mut good = true;
        for (i, t) in t.iter().enumerate() { let mut r = ptr::null_mut(); good &= join(*t, &mut r) == 0 && r as usize == (i + 1) * 10; }
        want!("pthread_create, once, keys, errno, join", good);
        want!("pthread_mutex", S.n == 2000);
        want!("pthread_cond", S.turn == 5);
        want!("key destructor", ENDED.load(SeqCst) == 4);
        key_delete(k);
        sem_destroy((&raw mut S.s).cast());

        let mut m = [0u32; 10]; m[0] = 0x4000;
        let p: P = m.as_mut_ptr().cast();
        want!("recursive mutex", mutex_lock(p) == 0 && mutex_lock(p) == 0 && mutex_trylock(p) == 0 && mutex_unlock(p) == 0 && mutex_unlock(p) == 0 && mutex_unlock(p) == 0 && mutex_destroy(p) == 0);
        p.cast::<[u32; 10]>().write([0x8000, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        want!("error-checking mutex", mutex_lock(p) == 0 && mutex_lock(p) == 35 && mutex_unlock(p) == 0 && mutex_unlock(p) == EPERM && mutex_destroy(p) == 0);
        want!("pthread_mutex_init", mutex_init(p, ptr::null()) == 0 && mutex_lock(p) == 0 && mutex_trylock(p) == 16);
        for clock in 0..2 {
            let (mut c, mut a, mut at, mut to) = ([0u32; 12], 0, [0; 2], [0; 2]);
            let c: P = c.as_mut_ptr().cast();
            condattr_setclock(&mut a, clock);
            cond_init(c, &a);
            crate::bionic::clock_gettime(clock, &mut at);
            at[1] += 30_000_000;
            if at[1] >= 1_000_000_000 { at[1] -= 1_000_000_000; at[0] += 1 }
            let r = cond_timedwait(c, p, &at);
            crate::bionic::clock_gettime(clock, &mut to);
            let late = (to[0] - at[0]) * 1000 + (to[1] - at[1]) / 1_000_000;
            if r != 110 || !(-1..200).contains(&late) { return Err(format!("pthread_cond_timedwait: clock {clock}, result {r}, {late} ms late")) }
            done += 1;
            cond_destroy(c);
        }
        mutex_unlock(p); mutex_destroy(p);
        let mut l = [0u32; 14]; let l: P = l.as_mut_ptr().cast();
        want!("pthread_rwlock", rwlock_rdlock(l) == 0 && rwlock_rdlock(l) == 0 && rwlock_unlock(l) == 0 && rwlock_unlock(l) == 0 && rwlock_wrlock(l) == 0 && rwlock_unlock(l) == 0 && rwlock_destroy(l) == 0);
        let (mut a, mut low, mut n) = ([0u64; 7], ptr::null_mut(), 0);
        let a: P = a.as_mut_ptr().cast();
        let here = &raw const n as usize;
        want!("the report of busy threads", { let from = crate::orbis::now_us(); while crate::orbis::now_us() - from < 40_000 {} setname(scePthreadSelf(), c"checking".as_ptr()); pausing(); let s = busiest(); crate::orbis::log(&s); s.contains("[checking]") });
        want!("where a thread is", {
            static GO: AtomicU32 = AtomicU32::new(1);
            extern "C" fn spin(_: *mut u8) -> *mut u8 { while GO.load(Relaxed) != 0 { core::hint::spin_loop() } ptr::null_mut() }
            let mut t: P = ptr::null_mut();
            let made = create(&mut t, ptr::null_mut(), spin as *const () as P, ptr::null_mut()) == 0;
            let seen = made && crate::profile::works(t as usize);
            GO.store(0, Relaxed);
            if made { join(t, ptr::null_mut()); }
            seen
        });
        want!("pthread_getattr_np", getattr_np(scePthreadSelf(), a) == 0 && attr_getstack(a, &mut low, &mut n) == 0 && (low as usize..low as usize + n).contains(&here));
        attr_destroy(a);
    }
    Ok(done)
}
