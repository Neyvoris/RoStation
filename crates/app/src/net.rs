//! Android sockets, `poll`, `select`, `epoll`, `eventfd` and `timerfd`.
//!
//! Sockets are PS4 ones; constants, addresses and error numbers are translated. There is no IPv6
//! here, and asking for it gives the error an Android device without IPv6 gives.
//! The last three do not exist on the PS4. Each takes the reading end of a pipe as its descriptor and
//! is handled in this file. `epoll` looks at its list again every 10 ms, so a descriptor added by
//! another thread is noticed with that delay. Edge-triggered events are reported again after the
//! descriptor was read or written, which is what programs that read until EAGAIN need.
#![allow(clashing_extern_declarations)]
use crate::{files, netstat, orbis, threads::{android_error, code, fail}};
use alloc::{borrow::ToOwned, boxed::Box, collections::BTreeMap, format, string::String, vec::Vec};
use core::{cell::UnsafeCell, ffi::{c_char, c_int, c_long, c_void, CStr}, net::{Ipv4Addr, Ipv6Addr}, ptr, sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering::*}};

type P = *mut c_void;
type S = *const c_char;
extern "C" {
    fn __error() -> *mut c_int;
    #[link_name = "pipe"] fn k_pipe(f: *mut c_int) -> c_int;
    fn sceKernelRead(fd: c_int, p: P, n: usize) -> isize;
    fn sceKernelWrite(fd: c_int, p: *const c_void, n: usize) -> isize;
    fn sceKernelClose(fd: c_int) -> c_int;
}
crate::late::late! { Kernel;
    "socket" fn k_socket(d: c_int, t: c_int, p: c_int) -> c_int;
    "socketpair" fn k_socketpair(d: c_int, t: c_int, p: c_int, o: *mut c_int) -> c_int;
    "bind" fn k_bind(s: c_int, a: *const Addr, n: u32) -> c_int;
    "connect" fn k_connect(s: c_int, a: *const Addr, n: u32) -> c_int;
    "listen" fn k_listen(s: c_int, n: c_int) -> c_int;
    "accept" fn k_accept(s: c_int, a: *mut Addr, n: *mut u32) -> c_int;
    "shutdown" fn k_shutdown(s: c_int, how: c_int) -> c_int;
    "getsockname" fn k_getsockname(s: c_int, a: *mut Addr, n: *mut u32) -> c_int;
    "getpeername" fn k_getpeername(s: c_int, a: *mut Addr, n: *mut u32) -> c_int;
    "getsockopt" fn k_getsockopt(s: c_int, l: c_int, o: c_int, v: P, n: *mut u32) -> c_int;
    "setsockopt" fn k_setsockopt(s: c_int, l: c_int, o: c_int, v: *const c_void, n: u32) -> c_int;
    "sendto" fn k_sendto(s: c_int, p: *const c_void, n: usize, f: c_int, a: *const Addr, l: u32) -> isize;
    "recvfrom" fn k_recvfrom(s: c_int, p: P, n: usize, f: c_int, a: *mut Addr, l: *mut u32) -> isize;
    "sendmsg" fn k_sendmsg(s: c_int, m: *const Msg, f: c_int) -> isize;
    "recvmsg" fn k_recvmsg(s: c_int, m: *mut Msg, f: c_int) -> isize;
    "poll" fn k_poll(f: *mut PollFd, n: u32, ms: c_int) -> c_int;
    "select" fn k_select(n: c_int, r: *mut u64, w: *mut u64, e: *mut u64, t: *mut [c_long; 2]) -> c_int;
    "ioctl" fn k_ioctl(f: c_int, cmd: u64, p: P) -> c_int;
}
crate::late::late! { Net;
    "sceNetInit" fn sceNetInit() -> c_int;
    "sceNetPoolCreate" fn sceNetPoolCreate(n: S, size: c_int, f: c_int) -> c_int;
    "sceNetPoolDestroy" fn sceNetPoolDestroy(p: c_int) -> c_int;
    "sceNetResolverCreate" fn sceNetResolverCreate(n: S, pool: c_int, f: c_int) -> c_int;
    "sceNetResolverDestroy" fn sceNetResolverDestroy(r: c_int) -> c_int;
    "sceNetResolverStartNtoa" fn sceNetResolverStartNtoa(r: c_int, host: S, a: *mut [u8; 4], timeout: c_int, retry: c_int, f: c_int) -> c_int;
}

/// A value behind a short lock.
pub struct Locked<T> { busy: AtomicBool, v: UnsafeCell<T> }
unsafe impl<T> Sync for Locked<T> {}
impl<T> Locked<T> {
    pub const fn new(v: T) -> Self { Self { busy: AtomicBool::new(false), v: UnsafeCell::new(v) } }
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        // Held for a moment only, and the shortest sleep of the system is longer than that.
        let mut tries = 0;
        while self.busy.swap(true, Acquire) { tries += 1; if tries < 200 { core::hint::spin_loop() } else { orbis::sleep_us(10) } }
        let r = f(unsafe { &mut *self.v.get() });
        self.busy.store(false, Release);
        r
    }
}
unsafe fn done(r: c_int) -> c_int { if r < 0 { *__error() = android_error(*__error()) } r }
/// The emulator's functions give -1 in 32 bits. No call moves that many bytes.
fn whole(r: isize) -> isize { if r == u32::MAX as isize { -1 } else { r } }
unsafe fn received(fd: c_int, r: isize) -> isize { let r = whole(r); if r < 0 { *__error() = android_error(*__error()) } touched(fd, false); moved(fd, false, r); r }
/// `n` is what should have gone. Only a full buffer makes "may be written" news again.
unsafe fn sent(fd: c_int, r: isize, n: usize) -> isize { let r = whole(r); if r < 0 { *__error() = android_error(*__error()) } if r < 0 || (r as usize) < n { touched(fd, true) } moved(fd, true, r); r }
/// Linux lets a connected UDP socket name an address; here that is an error even for the address it is connected to.
unsafe fn same_peer(s: c_int, a: &Addr) -> bool {
    let (e, mut p, mut l) = (*__error(), Addr::new(), 128);
    let same = android_error(e) == 106 && bit(&UDP, s) && k_getpeername(s, &mut p, &mut l) >= 0 && p.0[1..8] == a.0[1..8];
    *__error() = e;
    same
}

// Addresses. The PS4 has a length byte and a one-byte family where Android has a two-byte family.
#[repr(C, align(8))] struct Addr([u8; 128]);
impl Addr { fn new() -> Self { Addr([0; 128]) } }
unsafe fn to_ps4(a: *const u8, n: u32) -> Result<(Addr, u32), c_int> {
    if a.is_null() || !(2..=128).contains(&n) { return Err(22) }
    let mut o = Addr::new();
    ptr::copy_nonoverlapping(a, o.0.as_mut_ptr(), n as usize);
    let family = u16::from_le_bytes([o.0[0], o.0[1]]);
    if family > 2 { return Err(97) }
    (o.0[0], o.0[1]) = (n as u8, family as u8);
    Ok((o, n))
}
unsafe fn to_android(a: &mut Addr, len: u32, o: *mut u8, n: *mut u32) {
    if o.is_null() || n.is_null() { return }
    a.0[0] = a.0[1]; a.0[1] = 0;
    ptr::copy_nonoverlapping(a.0.as_ptr(), o, len.min(*n).min(128) as usize);
    *n = len;
}

/// The first steps of the program's connections, for the log: when requests get no answer, this
/// tells whether the connection, the first message or the reply is missing. No contents.
#[derive(Clone, Copy)] struct Trace { on: bool, start: u64, out: usize, got: usize, polls: u8 }
static TRACES: Locked<[Trace; 256]> = Locked::new([Trace { on: false, start: 0, out: 0, got: 0, polls: 0 }; 256]);
static TRACED: AtomicI32 = AtomicI32::new(0);
/// A game begins: its own connections get lines too, whatever the menu has used up.
pub fn trace_more() { TRACED.store(130, Relaxed) }
unsafe fn trace(fd: c_int, f: impl FnOnce(&mut Trace) -> Option<String>) {
    if !(0..256).contains(&fd) || TRACED.load(Relaxed) > 250 { return }
    let e = *__error();
    if let Some(s) = TRACES.with(|t| { let t = &mut t[fd as usize]; if t.on { let at = t.start; f(t).map(|s| format!("net {fd}: {s}, {} ms", (orbis::now_us() - at) / 1000)) } else { None } }) { TRACED.fetch_add(1, Relaxed); orbis::log(&s) }
    *__error() = e;
}
pub unsafe fn moved(fd: c_int, out: bool, r: isize) {
    if is_socket(fd) { let e = *__error(); netstat::moved(fd, bit(&UDP, fd), out, r, e); *__error() = e }
    trace(fd, |t| {
        let n = if out { &mut t.out } else { &mut t.got };
        let first = *n == 0;
        if r > 0 { *n += r as usize }
        let e = *__error();
        if r > 0 && first { Some(format!("first {} bytes {}", r, if out { "sent" } else { "received" })) }
        else if r == 0 && !out { Some(format!("closed by the other side after {} sent, {} received", t.out, t.got)) }
        else if r < 0 && e != 11 { Some(format!("{} failed with {e} after {} sent, {} received", if out { "sending" } else { "receiving" }, t.out, t.got)) }
        else { None }
    });
}
unsafe fn prepare(fd: c_int, kind: c_int) {
    mark(&SOCKETS, fd, true);
    mark(&NOT_WAITING, fd, false);
    let one = 1;
    k_setsockopt(fd, 0xffff, 0x800, (&raw const one).cast(), 4); // a closed peer is an error, not a signal
    if kind & 0x800 != 0 { files::fcntl(fd, 4, 0x802); }
}
/// F_GETFL and F_SETFL of a socket, as Android's flags. PS4 sockets have an option of their own for
/// not waiting, SO_NBIO; `fcntl` on the console refuses them.
pub unsafe fn waiting(fd: c_int, set: Option<bool>) -> c_int {
    let Some(on) = set else { return 2 | if bit(&NOT_WAITING, fd) { 0x800 } else { 0 } };
    let v = on as c_int;
    if done(k_setsockopt(fd, 0xffff, 0x1200, (&raw const v).cast(), 4)) < 0 { return -1 }
    mark(&NOT_WAITING, fd, on);
    0
}
pub fn is_socket(fd: c_int) -> bool { bit(&SOCKETS, fd) }
unsafe extern "C" fn socket(d: c_int, kind: c_int, p: c_int) -> c_int {
    if d != 1 && d != 2 { return fail(97) }
    let fd = done(k_socket(d, kind & 0xf, p));
    if fd >= 0 { prepare(fd, kind); mark(&UDP, fd, kind & 0xf == 2) } else { let e = *__error(); netstat::error("socket", e); *__error() = e }
    fd
}
unsafe extern "C" fn socketpair(d: c_int, kind: c_int, p: c_int, o: *mut c_int) -> c_int {
    let r = done(k_socketpair(d, kind & 0xf, p, o));
    if r >= 0 { prepare(*o, kind); prepare(*o.add(1), kind) }
    r
}
unsafe extern "C" fn bind(s: c_int, a: *const u8, n: u32) -> c_int { match to_ps4(a, n) { Ok((a, n)) => done(k_bind(s, &a, n)), Err(e) => fail(e) } }
unsafe extern "C" fn connect(s: c_int, a: *const u8, n: u32) -> c_int {
    touched(s, true);
    let (a, n) = match to_ps4(a, n) { Ok(a) => a, Err(e) => { orbis::log(&format!("net {s}: connect refused here, error {e}")); return fail(e) } };
    let start = orbis::now_us();
    static BEGUN: AtomicI32 = AtomicI32::new(0);
    if BEGUN.fetch_add(1, Relaxed) < 12 { orbis::log(&format!("net {s}: connecting, family {}", a.0[1])) }
    let mut r = done(k_connect(s, &a, n));
    // Family 0 ends the connection of a UDP socket. This system does it and still answers with an error.
    if r < 0 && a.0[1] == 0 && bit(&UDP, s) {
        let (e, mut p, mut l) = (*__error(), Addr::new(), 128);
        if done(k_getpeername(s, &mut p, &mut l)) < 0 && *__error() == 107 { r = 0 }
        *__error() = e;
    }
    if a.0[1] == 2 && (0..256).contains(&s) { TRACES.with(|t| t[s as usize] = Trace { on: true, start, out: 0, got: 0, polls: 0 }) }
    let e = *__error();
    if r < 0 && e != 115 { netstat::error("connect", e) }
    trace(s, |_| Some(format!("connect to {}.{}.{}.{} port {} gave {r}, error {}", a.0[4], a.0[5], a.0[6], a.0[7], u16::from_be_bytes([a.0[2], a.0[3]]), if r < 0 { e } else { 0 })));
    *__error() = e;
    r
}
unsafe extern "C" fn listen(s: c_int, n: c_int) -> c_int { done(k_listen(s, n)) }
unsafe extern "C" fn accept4(s: c_int, a: *mut u8, n: *mut u32, kind: c_int) -> c_int {
    let (mut own, mut len) = (Addr::new(), 128);
    let fd = done(k_accept(s, &mut own, &mut len));
    touched(s, false);
    if fd >= 0 { prepare(fd, kind); if kind & 0x800 == 0 { files::fcntl(fd, 4, 2); } to_android(&mut own, len, a, n) }
    fd
}
unsafe extern "C" fn accept(s: c_int, a: *mut u8, n: *mut u32) -> c_int { accept4(s, a, n, 0) }
unsafe extern "C" fn shutdown(s: c_int, how: c_int) -> c_int { done(k_shutdown(s, how)) }
unsafe extern "C" fn getsockname(s: c_int, a: *mut u8, n: *mut u32) -> c_int { let (mut own, mut len) = (Addr::new(), 128); let r = done(k_getsockname(s, &mut own, &mut len)); if r >= 0 { to_android(&mut own, len, a, n) } r }
unsafe extern "C" fn getpeername(s: c_int, a: *mut u8, n: *mut u32) -> c_int { let (mut own, mut len) = (Addr::new(), 128); let r = done(k_getpeername(s, &mut own, &mut len)); if r >= 0 { to_android(&mut own, len, a, n) } r }

fn option(level: c_int, o: c_int) -> Option<(c_int, c_int)> {
    let to = match (level, o) {
        (1, 2) => 4, (1, 3) => 0x1008, (1, 4) => 0x1007, (1, 5) => 0x10, (1, 6) => 0x20, (1, 7) => 0x1001, (1, 8) => 0x1002, (1, 9) => 8,
        (1, 10) => 0x100, (1, 30) => 2, (1, 38) => 0x1016, (1, 13) => 0x80, (1, 15) => 0x200, (1, 20) => 0x1006, (1, 21) => 0x1005,
        (6, 1) => 1, (6, 2) => 2, (6, 4) => 256, (6, 5) => 512, (6, 6) => 1024, (0, 1) => 3, (0, 2) => 4,
        _ => return None,
    };
    Some((if level == 1 { 0xffff } else { level }, to))
}
/// FreeBSD's IP_DONTFRAG. Linux has IP_MTU_DISCOVER there, with more values.
const DONTFRAG: c_int = 67;
/// Once for each option: which one, and what the caller is told.
fn say_option(s: c_int, what: &str, level: c_int, o: c_int, e: c_int) {
    static SAID: Locked<Vec<(c_int, c_int, bool)>> = Locked::new(Vec::new());
    let key = (level, o, what == "set");
    if SAID.with(|l| { let new = !l.contains(&key) && l.len() < 40; if new { l.push(key) } new }) {
        let name = match (level, o) { (0, 10) => " (IP_MTU_DISCOVER)", (17, 103) => " (UDP_SEGMENT)", (17, 104) => " (UDP_GRO)", (0, 11) => " (IP_RECVERR)", _ => "" };
        orbis::log(&format!("net {s}: {what} socket option {level}/{o}{name}: {}", if e == 0 { "done".into() } else { format!("refused with {e}") }));
    }
}
unsafe extern "C" fn setsockopt(s: c_int, level: c_int, o: c_int, v: *const c_void, n: u32) -> c_int {
    if (level, o) == (0, 10) {
        // DO and PROBE forbid fragments. DONT and WANT allow them; the path's own limit, which WANT would also
        // use, is not known here.
        if v.is_null() || n < 4 { return fail(22) }
        let on: c_int = match *v.cast::<c_int>() { 2 | 3 => 1, 0 | 1 | 4 | 5 => 0, _ => return fail(22) };
        let r = done(k_setsockopt(s, 0, DONTFRAG, (&raw const on).cast(), 4));
        let e = *__error();
        say_option(s, "set", level, o, if r < 0 { e } else { 0 });
        *__error() = e;
        return r
    }
    // What the console cannot do (UDP_GRO, UDP_SEGMENT and others) is refused as an older Linux refuses it:
    // the caller then has to take one packet at a time, which it can.
    let Some((l, k)) = option(level, o) else { say_option(s, "set", level, o, 92); return fail(92) };
    let mut r = k_setsockopt(s, l, k, v, n);
    if r >= 0 {
        static SIZES: AtomicI32 = AtomicI32::new(0);
        if level == 1 && (o == 7 || o == 8) && n >= 4 && SIZES.fetch_add(1, Relaxed) < 12 {
            let (mut has, mut l4) = (0, 4);
            k_getsockopt(s, l, k, (&raw mut has).cast(), &mut l4);
            orbis::log(&format!("net {s}: {} buffer of {} asked, {has} given", if o == 7 { "send" } else { "receive" }, *v.cast::<c_int>()));
        }
        return r
    }
    let e = android_error(*__error());
    static SAID: Locked<Vec<(c_int, c_int)>> = Locked::new(Vec::new());
    if SAID.with(|l| { let new = !l.contains(&(level, o)); if new { l.push((level, o)) } new }) { orbis::log(&format!("net {s}: the system refused option {level}/{o}, value {}, error {e}", if n >= 4 { *v.cast::<c_int>() } else { -1 })) }
    // Linux cuts a buffer size that is too large; here the call fails. The largest that fits is taken.
    if (level, o) == (1, 7) || (level, o) == (1, 8) {
        let mut size = if n >= 4 { *v.cast::<c_int>() } else { 0 };
        while r < 0 && size > 4096 { size /= 2; r = k_setsockopt(s, l, k, (&raw const size).cast(), 4) }
        return if r < 0 { fail(e) } else { 0 };
    }
    fail(e)
}
unsafe extern "C" fn getsockopt(s: c_int, level: c_int, o: c_int, v: P, n: *mut u32) -> c_int {
    if v.is_null() || n.is_null() { return fail(14) }
    if (level, o) == (0, 10) || (level, o) == (1, 39) {
        if *n < 4 { return fail(22) }
        let (mut own, mut len) = (Addr::new(), 128);
        let mut on: c_int = 0;
        let r = if level == 1 { on = 2; k_getsockname(s, &mut own, &mut len) } else { let mut l = 4; k_getsockopt(s, 0, DONTFRAG, (&raw mut on).cast(), &mut l) };
        if done(r) < 0 { return -1 }
        *v.cast::<c_int>() = if level == 1 { own.0[1] as c_int } else if on != 0 { 2 } else { 0 };
        *n = 4;
        return 0
    }
    let Some((l, k)) = option(level, o) else { say_option(s, "get", level, o, 92); return fail(92) };
    let r = done(k_getsockopt(s, l, k, v, n));
    if r >= 0 && (level, o) == (1, 4) && *n >= 4 {
        *v.cast::<c_int>() = android_error(*v.cast());
        let e = *v.cast::<c_int>();
        trace(s, |_| Some(format!("state of the connection: {e}")));
    }
    r
}

/// MSG_ flags. Those that only advise are left out; one that is new here is logged once.
fn flags(f: c_int) -> c_int {
    const KNOWN: c_int = 1 | 2 | 4 | 0x20 | 0x40 | 0x80 | 0x100 | 0x800 | 0x2000 | 0x4000 | 0x1_0000 | 0x4000_0000;
    static SAID: AtomicI32 = AtomicI32::new(0);
    if f & !KNOWN != 0 && SAID.fetch_or(f & !KNOWN, Relaxed) & f != f & !KNOWN { orbis::log(&format!("net: message flags {f:#x} are not all known here")) }
    [(1, 1), (2, 2), (4, 4), (0x20, 0x10), (0x40, 0x80), (0x80, 8), (0x100, 0x40), (0x4000, 0x20000)].iter().filter(|(a, _)| f & a != 0).fold(0, |v, (_, b)| v | b)
}
/// An error found after some messages had already been taken: Linux keeps it for the next call.
static KEPT: [AtomicI32; 1024] = [const { AtomicI32::new(0) }; 1024];
/// What `receive` has to answer without asking the system.
fn before_receive(s: c_int, f: c_int) -> Option<c_int> {
    // MSG_ERRQUEUE: nothing is ever put there, since IP_RECVERR is refused. It must not take ordinary data.
    if f & 0x2000 != 0 { return Some(11) }
    match usize::try_from(s).ok().and_then(|i| KEPT.get(i)).map_or(0, |k| if k.load(Relaxed) != 0 { k.swap(0, Relaxed) } else { 0 }) { 0 => None, e => Some(e) }
}
unsafe extern "C" fn sendto(s: c_int, p: *const c_void, n: usize, f: c_int, a: *const u8, len: u32) -> isize {
    let r = if a.is_null() { k_sendto(s, p, n, flags(f), ptr::null(), 0) } else {
        let (a, len) = match to_ps4(a, len) { Ok(a) => a, Err(e) => return fail(e) as isize };
        let r = whole(k_sendto(s, p, n, flags(f), &a, len));
        if r < 0 && same_peer(s, &a) { k_sendto(s, p, n, flags(f), ptr::null(), 0) } else { r }
    };
    sent(s, r, n)
}
unsafe extern "C" fn sendto_chk(s: c_int, p: *const c_void, n: usize, cap: usize, f: c_int, a: *const u8, len: u32) -> isize { crate::bionic::check(n <= cap, "sendto"); sendto(s, p, n, f, a, len) }
unsafe extern "C" fn recvfrom(s: c_int, p: P, n: usize, f: c_int, a: *mut u8, len: *mut u32) -> isize {
    if let Some(e) = before_receive(s, f) { return fail(e) as isize }
    let (mut own, mut l) = (Addr::new(), 128);
    let r = k_recvfrom(s, p, n, flags(f), &mut own, &mut l);
    if r >= 0 { to_android(&mut own, l, a, len) }
    received(s, r)
}
#[repr(C)] struct Msg { name: *mut Addr, name_len: u32, iov: P, iov_len: c_int, control: P, control_len: u32, flags: c_int }
#[repr(C)] struct AndroidMsg { name: *mut u8, name_len: u32, iov: P, iov_len: usize, control: P, control_len: usize, flags: c_int }
#[repr(C)] struct ManyMsg { m: AndroidMsg, len: u32 }
unsafe extern "C" fn sendmsg(s: c_int, m: *const AndroidMsg, f: c_int) -> isize {
    let m = &*m;
    let mut a = (Addr::new(), 0);
    if !m.name.is_null() { a = match to_ps4(m.name, m.name_len) { Ok(a) => a, Err(e) => return fail(e) as isize } }
    if m.control_len > 0 {
        // Extra data cannot be passed on. A size for cutting the message into packets changes what is sent.
        let c = m.control.cast::<c_int>();
        let (level, kind) = if m.control_len >= 16 && !c.is_null() { (*c.add(2), *c.add(3)) } else { (-1, -1) };
        say_option(s, "message with", level, kind, if level == 17 { 22 } else { 0 });
        if level == 17 { return fail(22) as isize }
    }
    let mut own = Msg { name: if a.1 > 0 { &mut a.0 } else { ptr::null_mut() }, name_len: a.1, iov: m.iov, iov_len: m.iov_len as c_int, control: ptr::null_mut(), control_len: 0, flags: 0 };
    let n = if m.iov.is_null() { 0 } else { core::slice::from_raw_parts(m.iov.cast::<[usize; 2]>(), m.iov_len).iter().map(|v| v[1]).sum() };
    let mut r = whole(k_sendmsg(s, &own, flags(f)));
    if r < 0 && a.1 > 0 && same_peer(s, &a.0) { (own.name, own.name_len) = (ptr::null_mut(), 0); r = k_sendmsg(s, &own, flags(f)) }
    sent(s, r, n)
}
/// Extra data beside the message is not passed on; its length is given as 0.
unsafe extern "C" fn recvmsg(s: c_int, m: *mut AndroidMsg, f: c_int) -> isize {
    if let Some(e) = before_receive(s, f) { return fail(e) as isize }
    let m = &mut *m;
    let mut a = Addr::new();
    let mut own = Msg { name: &mut a, name_len: 128, iov: m.iov, iov_len: m.iov_len as c_int, control: ptr::null_mut(), control_len: 0, flags: 0 };
    let r = k_recvmsg(s, &mut own, flags(f));
    if r >= 0 {
        to_android(&mut a, own.name_len, m.name, &mut m.name_len);
        m.control_len = 0;
        m.flags = if own.flags & 0x10 != 0 { 0x20 } else { 0 };
    }
    received(s, r)
}
unsafe extern "C" fn sendmmsg(s: c_int, v: *mut ManyMsg, n: u32, f: c_int) -> c_int {
    let n = n.min(1024);
    for i in 0..n { let m = &mut *v.add(i as usize); let r = sendmsg(s, &m.m, f); if r < 0 { return if i > 0 { i as c_int } else { -1 } } m.len = r as u32 }
    n as c_int
}
/// `t` limits the time for all messages. Linux looks at it only after each message and may wait for ever for the
/// next one; here the wait ends too. As there, the first message is waited for without a limit.
unsafe extern "C" fn recvmmsg(s: c_int, v: *mut ManyMsg, n: u32, f: c_int, t: *mut [c_long; 2]) -> c_int {
    let limit = if t.is_null() { None } else {
        let [sec, ns] = *t;
        if sec < 0 || !(0..1_000_000_000).contains(&ns) { return fail(22) }
        Some((sec as u64).saturating_mul(1_000_000).saturating_add((ns as u64).div_ceil(1000)))
    };
    let start = orbis::now_us();
    let left = || limit.map(|l| l.saturating_sub(orbis::now_us() - start));
    let waits = f & 0x40 == 0 && !bit(&NOT_WAITING, s);
    let mut got = 0;
    for i in 0..n.min(1024) {
        // MSG_WAITFORONE: only the first message may be waited for.
        let more = if i > 0 && f & 0x1_0000 != 0 { 0x40 } else { 0 };
        if i > 0 && waits && more == 0 { if let Some(l) = left() { if wait(&mut [PollFd { fd: s, events: 1, revents: 0 }], l.div_ceil(1000).min(i64::MAX as u64) as i64) <= 0 { break } } }
        let m = &mut *v.add(i as usize);
        let r = recvmsg(s, &mut m.m, f & !0x1_0000 | more);
        if r < 0 {
            let e = *__error();
            if i == 0 { return -1 }
            if e != 11 && e != 4 { if let Some(k) = usize::try_from(s).ok().and_then(|i| KEPT.get(i)) { k.store(e, Relaxed) } }
            break
        }
        m.len = r as u32;
        got = i as c_int + 1;
        if left() == Some(0) { break }
    }
    if let Some(l) = left() { *t = [l as c_long / 1_000_000, l as c_long % 1_000_000 * 1000] }
    got
}
unsafe extern "C" fn next_header(_m: P, _c: P) -> P { ptr::null_mut() }
unsafe extern "C" fn ioctl(fd: c_int, cmd: c_int, p: P) -> c_int {
    match cmd {
        0x541b => done(k_ioctl(fd, 0x4004667f, p)),
        0x5421 if is_socket(fd) => waiting(fd, Some(*p.cast::<c_int>() != 0)),
        0x5421 => done(k_ioctl(fd, 0x8004667e, p)),
        _ => { orbis::log(&format!("Android code: ioctl {cmd:#x} is not known here")); fail(25) }
    }
}

// Waiting.
#[repr(C)] #[derive(Clone, Copy)] struct PollFd { fd: c_int, events: i16, revents: i16 }
/// `times`: how many expiries of a timer the last event stood for.
struct Watch { fd: c_int, events: u32, data: u64, told: u32, times: u64 }
enum Virtual {
    Event { count: u64, one: bool, wait: bool, write_end: c_int },
    /// Times in microseconds of the process clock; `next` is 0 when stopped.
    Timer { next: u64, every: u64, wait: bool, real: bool, write_end: c_int },
    Epoll { list: Vec<Watch>, write_end: c_int },
}
static TABLE: Locked<BTreeMap<c_int, Virtual>> = Locked::new(BTreeMap::new());
/// One bit for each descriptor in the table, and one for each that some `epoll` watches.
static OURS: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
static WATCHED: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
static UDP: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
static SOCKETS: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
static NOT_WAITING: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
fn bit(b: &[AtomicU64; 16], fd: c_int) -> bool { (0..1024).contains(&fd) && b[fd as usize / 64].load(Acquire) >> (fd % 64) & 1 != 0 }
fn mark(b: &[AtomicU64; 16], fd: c_int, on: bool) { if (0..1024).contains(&fd) { let m = 1 << (fd % 64); if on { b[fd as usize / 64].fetch_or(m, AcqRel); } else { b[fd as usize / 64].fetch_and(!m, AcqRel); } } }

/// The descriptor was read or written, so edge-triggered events may come again.
pub fn touched(fd: c_int, out: bool) {
    if !bit(&WATCHED, fd) { return }
    TABLE.with(|t| for v in t.values_mut() { if let Virtual::Epoll { list, .. } = v { for w in list { if w.fd == fd { w.told &= if out { !4 } else { !0x19 } } } } })
}
unsafe fn add(make: impl FnOnce(c_int) -> Virtual) -> c_int {
    let mut p = [0; 2];
    if done(k_pipe(p.as_mut_ptr())) < 0 { return -1 }
    if p[0] >= 1024 { sceKernelClose(p[0]); sceKernelClose(p[1]); return fail(24) }
    TABLE.with(|t| t.insert(p[0], make(p[1])));
    mark(&OURS, p[0], true);
    p[0]
}
/// Expiries of the timer `fd` that nobody has read yet.
fn unread(t: &BTreeMap<c_int, Virtual>, fd: c_int) -> u64 {
    match t.get(&fd) { Some(Virtual::Timer { next, every, .. }) => { let now = orbis::now_us(); if *next == 0 || now < *next { 0 } else if *every == 0 { 1 } else { (now - *next) / *every + 1 } } _ => 0 }
}
fn expirations(next: &mut u64, every: u64) -> u64 {
    let now = orbis::now_us();
    if *next == 0 || now < *next { return 0 }
    let late = now - *next;
    let n = if every == 0 { *next = 0; 1 } else { let n = late / every + 1; *next += n * every; n };
    netstat::timer(late, n);
    n
}
/// `read` of a descriptor from this file, or `None` for the others.
pub unsafe fn read(fd: c_int, p: P, n: usize) -> Option<isize> {
    if !bit(&OURS, fd) { return None }
    if n < 8 { return Some(fail(22) as isize) }
    loop {
        let r = TABLE.with(|t| match t.get_mut(&fd) {
            Some(Virtual::Event { count, one, wait, .. }) => {
                if *count == 0 { return Err(*wait) }
                let v = if *one { 1 } else { *count };
                *count -= v;
                if *count == 0 { let mut b = 0u8; sceKernelRead(fd, (&raw mut b).cast(), 1); }
                Ok(v)
            }
            Some(Virtual::Timer { next, every, wait, .. }) => match expirations(next, *every) { 0 => Err(*wait), n => Ok(n) },
            _ => Err(false),
        });
        match r {
            Ok(v) => { touched(fd, false); p.cast::<u64>().write_unaligned(v); return Some(8) }
            Err(false) => { touched(fd, false); return Some(fail(11) as isize) }
            Err(true) => { wait(&mut [PollFd { fd, events: 1, revents: 0 }], 1000); }
        }
    }
}
pub unsafe fn write(fd: c_int, p: *const c_void, n: usize) -> Option<isize> {
    if !bit(&OURS, fd) { return None }
    if n < 8 { return Some(fail(22) as isize) }
    let v = p.cast::<u64>().read_unaligned();
    let good = TABLE.with(|t| match t.get_mut(&fd) {
        Some(Virtual::Event { count, write_end, .. }) if v != u64::MAX => {
            if *count == 0 && v > 0 { sceKernelWrite(*write_end, c"x".as_ptr().cast(), 1); }
            *count = count.saturating_add(v);
            true
        }
        _ => false,
    });
    if good { touched(fd, false) }
    Some(if good { 8 } else { fail(22) as isize })
}
pub unsafe fn closed(fd: c_int) {
    trace(fd, |t| { t.on = false; Some(format!("closed here after {} sent, {} received", t.out, t.got)) });
    mark(&SOCKETS, fd, false);
    mark(&UDP, fd, false);
    netstat::forget(fd);
    if let Some(k) = usize::try_from(fd).ok().and_then(|i| KEPT.get(i)) { k.store(0, Relaxed) }
    if bit(&OURS, fd) {
        mark(&OURS, fd, false);
        if let Some(Virtual::Event { write_end, .. } | Virtual::Timer { write_end, .. } | Virtual::Epoll { write_end, .. }) = TABLE.with(|t| t.remove(&fd)) { sceKernelClose(write_end); }
    }
    if bit(&WATCHED, fd) {
        mark(&WATCHED, fd, false);
        TABLE.with(|t| for v in t.values_mut() { if let Virtual::Epoll { list, .. } = v { list.retain(|w| w.fd != fd) } });
    }
}
/// When the timer behind `fd` fires, on the process clock.
fn fires(fd: c_int) -> Option<u64> { if !bit(&OURS, fd) { return None } TABLE.with(|t| match t.get(&fd) { Some(Virtual::Timer { next, .. }) => Some(if *next == 0 { u64::MAX } else { *next }), _ => None }) }

/// The system's `poll`, or `select` where `poll` does nothing, as in shadPS4. Found out once with a pipe.
/// `select` cannot tell a closed peer from data; reading tells.
unsafe fn sys_poll(f: *mut PollFd, n: u32, ms: c_int) -> c_int {
    static MODE: AtomicI32 = AtomicI32::new(0);
    if MODE.load(Acquire) == 0 {
        let mut p = [0; 2];
        if k_pipe(p.as_mut_ptr()) < 0 { return -1 }
        sceKernelWrite(p[1], c"x".as_ptr().cast(), 1);
        let mut t = PollFd { fd: p[0], events: 1, revents: 0 };
        let works = k_poll(&mut t, 1, 0) == 1 && t.revents == 1;
        for p in p { sceKernelClose(p); }
        MODE.store(if works { 1 } else { 2 }, Release);
        orbis::log(if works { "waiting with poll" } else { "waiting with select, poll does nothing here" });
    }
    if MODE.load(Acquire) == 1 { return k_poll(f, n, ms) }
    let f = core::slice::from_raw_parts_mut(f, n as usize);
    let (mut sets, mut top) = ([[0u64; 16]; 3], 0);
    for p in f.iter() {
        if !(0..1024).contains(&p.fd) { continue }
        for (s, m) in sets.iter_mut().zip([0x41, 4, 2]) { if p.events & m != 0 { s[p.fd as usize / 64] |= 1 << (p.fd % 64); top = top.max(p.fd + 1) } }
    }
    if top == 0 { orbis::sleep_us(ms.max(0) as u32 * 1000); return 0 }
    let mut t = [ms as c_long / 1000, ms as c_long % 1000 * 1000];
    let [r, w, e] = &mut sets;
    let got = k_select(top, r.as_mut_ptr(), w.as_mut_ptr(), e.as_mut_ptr(), if ms < 0 { ptr::null_mut() } else { &mut t });
    if got < 0 { return got }
    let mut total = 0;
    for p in f {
        p.revents = 0;
        if !(0..1024).contains(&p.fd) || got == 0 { continue }
        for (s, m) in sets.iter().zip([0x41, 4, 2]) { if s[p.fd as usize / 64] >> (p.fd % 64) & 1 != 0 { p.revents |= p.events & m } }
        total += (p.revents != 0) as c_int;
    }
    total
}
/// `poll` with timers. A negative time waits for ever.
unsafe fn wait(f: &mut [PollFd], ms: i64) -> c_int {
    let from = netstat::wait_begins();
    let end = if ms < 0 { u64::MAX } else { from.saturating_add((ms as u64).saturating_mul(1000)) };
    let n = wait_with(f, end, &orbis::now_us, &fires, &mut |f, left| {
        if f.is_empty() { orbis::sleep_us(left as u32 * 1000); return 0 }
        let n = sys_poll(f.as_mut_ptr(), f.len() as u32, left);
        if done(n) < 0 { -*__error() } else { n }
    });
    netstat::wait_ends(from, end, n);
    if n < 0 { let e = -n; netstat::error("wait", e); return fail(e) }
    n
}
/// The same with the clock, the timers and the system's part given, so that a check can play them.
/// `poll` answers with an error number below 0.
fn wait_with(f: &mut [PollFd], end: u64, now: &dyn Fn() -> u64, fires: &dyn Fn(c_int) -> Option<u64>, poll: &mut dyn FnMut(&mut [PollFd], c_int) -> c_int) -> c_int {
    loop {
        let t = now();
        let (mut until, mut timers) = (end, false);
        for p in f.iter() { if p.fd >= 0 && p.events & 1 != 0 { if let Some(at) = fires(p.fd) { timers = true; until = until.min(at) } } }
        // Another thread may set a timer meanwhile, and that does not wake this one: look again soon.
        let left = until.saturating_sub(t).div_ceil(1000).min(if timers { 10 } else { 100 }) as c_int;
        for p in f.iter_mut() { p.revents = 0 }
        let n = poll(f, left);
        // A signal of our own; the client has none that would have to end the wait.
        if n == -4 { netstat::interrupted(); for p in f.iter_mut() { p.revents = 0 } } else if n < 0 { return n }
        // After the wait and not only before it: a timer may have fired in the last moment (missed up to 0.12.0).
        let t = now();
        if timers { for p in f.iter_mut() { if p.fd >= 0 && p.events & 1 != 0 && fires(p.fd).is_some_and(|at| at <= t) { p.revents |= 1 } } }
        let n = f.iter().filter(|p| p.revents != 0).count() as c_int;
        if n > 0 || t >= end { return n }
    }
}
/// The four bits after the first five mean the same but are placed differently.
unsafe fn polled(p: &PollFd, how: &str) {
    if p.revents & 1 != 0 && is_socket(p.fd) { netstat::ready(p.fd) }
    if p.revents != 0 { trace(p.fd, |t| { t.polls = t.polls.saturating_add(1); (t.polls <= 3).then(|| format!("{how} asked {:#x}, got {:#x}", p.events, p.revents)) }) }
}
fn event_bits(e: i16) -> i16 { e & 0xdf | if e & 0x100 != 0 { 4 } else { 0 } }
unsafe extern "C" fn poll(f: *mut PollFd, n: u64, ms: c_int) -> c_int {
    let f: &mut [PollFd] = if n == 0 { &mut [] } else { core::slice::from_raw_parts_mut(f, n as usize) };
    let mut own: Vec<PollFd> = f.iter().map(|p| PollFd { fd: p.fd, events: event_bits(p.events), revents: 0 }).collect();
    let r = wait(&mut own, ms as i64);
    for p in &own { polled(p, "poll") }
    for (p, o) in f.iter_mut().zip(&own) { p.revents = o.revents | if o.revents & 4 != 0 { p.events & 0x100 } else { 0 } }
    r
}
unsafe extern "C" fn select(n: c_int, r: *mut u64, w: *mut u64, e: *mut u64, t: *const [c_long; 2]) -> c_int {
    let has = |s: *mut u64, fd: usize| !s.is_null() && *s.add(fd / 64) >> (fd % 64) & 1 != 0;
    let mut own = Vec::new();
    for fd in 0..n.clamp(0, 1024) as usize {
        let ev = has(r, fd) as i16 | (has(e, fd) as i16) << 1 | (has(w, fd) as i16) << 2;
        if ev != 0 { own.push(PollFd { fd: fd as c_int, events: ev, revents: 0 }) }
    }
    let got = wait(&mut own, if t.is_null() { -1 } else { (*t)[0] * 1000 + ((*t)[1] + 999) / 1000 });
    if got < 0 { return got }
    for s in [r, w, e] { if !s.is_null() { for i in 0..(n.clamp(0, 1024) as usize).div_ceil(64) { *s.add(i) = 0 } } }
    let mut total = 0;
    for p in &own {
        if p.revents & 0x20 != 0 { return fail(9) }
        for (s, want, mask) in [(r, 1, 0x19), (w, 4, 0xc), (e, 2, 2)] {
            if p.events & want != 0 && p.revents & mask != 0 { *s.add(p.fd as usize / 64) |= 1 << (p.fd % 64); total += 1 }
        }
    }
    total
}

unsafe extern "C" fn epoll_create1(_f: c_int) -> c_int { add(|write_end| Virtual::Epoll { list: Vec::new(), write_end }) }
unsafe extern "C" fn epoll_ctl(ep: c_int, op: c_int, fd: c_int, e: *const u8) -> c_int {
    let new = if op == 2 { None } else { Some((e.cast::<u32>().read_unaligned(), e.add(4).cast::<u64>().read_unaligned())) };
    if new.is_some() && files::fcntl(fd, 3, 0) < 0 { return -1 }
    let r = TABLE.with(|t| {
        let Some(Virtual::Epoll { list, .. }) = t.get_mut(&ep) else { return 22 };
        let at = list.iter().position(|w| w.fd == fd);
        match (op, at, new) {
            (1, None, Some((events, data))) => { list.push(Watch { fd, events, data, told: 0, times: 0 }); 0 }
            (1, Some(_), _) => 17,
            (3, Some(i), Some((events, data))) => { list[i] = Watch { fd, events, data, told: 0, times: 0 }; 0 }
            (2, Some(i), _) => { list.remove(i); 0 }
            (2 | 3, None, _) => 2,
            _ => 22,
        }
    });
    if r == 0 && op == 1 { mark(&WATCHED, fd, true) }
    if r == 0 { 0 } else { fail(r) }
}
unsafe extern "C" fn epoll_wait(ep: c_int, out: *mut u8, max: c_int, ms: c_int) -> c_int {
    if max <= 0 { return fail(22) }
    let end = if ms < 0 { u64::MAX } else { orbis::now_us() + ms as u64 * 1000 };
    loop {
        // An edge-triggered timer that nobody reads is news again each time it fires.
        TABLE.with(|t| {
            let late: Vec<_> = match t.get(&ep) { Some(Virtual::Epoll { list, .. }) => list.iter().filter(|w| w.events & 1 << 31 != 0 && w.told & 1 != 0 && bit(&OURS, w.fd)).map(|w| (w.fd, unread(t, w.fd), w.times)).filter(|(_, n, was)| n > was).collect(), _ => return };
            if let Some(Virtual::Epoll { list, .. }) = t.get_mut(&ep) { for w in list { if late.iter().any(|l| l.0 == w.fd) { w.told &= !1 } } }
        });
        let Some(mut own) = TABLE.with(|t| match t.get(&ep) { Some(Virtual::Epoll { list, .. }) => Some(list.iter()
            // Bits already reported to an edge-triggered watcher are not waited for.
            // A closed connection is told once too, and one that waits for EPOLL_CTL_MOD (EPOLLONESHOT) is silent.
            .filter(|w| w.events & 0x0fff_ffff != 0 && !(w.events & 1 << 31 != 0 && w.told & 0x18 != 0))
            .map(|w| PollFd { fd: w.fd, events: event_bits(w.events as i16) & if w.events & 1 << 31 != 0 { !(w.told as i16) } else { -1 }, revents: 0 }).collect::<Vec<_>>()), _ => None }) else { return fail(9) };
        let left = end.saturating_sub(orbis::now_us()).div_ceil(1000).min(10) as i64;
        let some = wait(&mut own, left);
        if some < 0 { return -1 }
        for p in &own { polled(p, "epoll") }
        let (mut n, mut told) = (0, Vec::new());
        TABLE.with(|t| {
            let times: Vec<_> = own.iter().filter(|p| p.revents & 1 != 0 && bit(&OURS, p.fd)).map(|p| (p.fd, unread(t, p.fd))).collect();
            let Some(Virtual::Epoll { list, .. }) = t.get_mut(&ep) else { return };
            for p in own.iter().filter(|p| p.revents != 0) {
                let Some(w) = list.iter_mut().find(|w| w.fd == p.fd) else { continue };
                if n == max || w.events & 0x0fff_ffff == 0 { continue }
                let mut got = p.revents as u32 & (w.events | 0x18);
                if p.revents & 4 != 0 { got |= w.events & 0x100 } // EPOLLWRNORM is the same as EPOLLOUT
                // Two threads may wait for the same list: an edge goes to one of them.
                if w.events & 1 << 31 != 0 { got &= !w.told }
                if got == 0 { continue }
                w.times = times.iter().find(|x| x.0 == w.fd).map_or(0, |x| x.1);
                let o = out.add(n as usize * 12);
                o.cast::<u32>().write_unaligned(got);
                o.add(4).cast::<u64>().write_unaligned(w.data);
                n += 1;
                if w.events & 1 << 31 != 0 { w.told |= got }
                if w.events & 1 << 30 != 0 { w.events = 0 }
                told.push(w.fd);
            }
            // More were ready than there was room for: those come first the next time, as on Linux.
            if n == max { let (mut rest, mut done): (Vec<_>, Vec<_>) = core::mem::take(list).into_iter().partition(|w| !told.contains(&w.fd)); rest.append(&mut done); *list = rest }
        });
        if n > 0 || orbis::now_us() >= end { return n }
        if some > 0 { orbis::sleep_us(1000) } // something this list does not ask for: do not turn in circles
    }
}
unsafe extern "C" fn eventfd(n: u32, f: c_int) -> c_int { add(|write_end| { if n > 0 { sceKernelWrite(write_end, c"x".as_ptr().cast(), 1); } Virtual::Event { count: n as u64, one: f & 1 != 0, wait: f & 0x800 == 0, write_end } }) }
unsafe extern "C" fn timerfd_create(clock: c_int, f: c_int) -> c_int { add(|write_end| Virtual::Timer { next: 0, every: 0, wait: f & 0x800 == 0, real: clock == 0, write_end }) }
unsafe extern "C" fn timerfd_settime(fd: c_int, f: c_int, new: *const [c_long; 4], old: *mut [c_long; 4]) -> c_int {
    let [es, en, s, n] = *new;
    if en as u64 > 999_999_999 || n as u64 > 999_999_999 || es < 0 || s < 0 { return fail(22) }
    let good = TABLE.with(|t| {
        let Some(Virtual::Timer { next, every, real, .. }) = t.get_mut(&fd) else { return false };
        let now = orbis::now_us();
        if !old.is_null() { let l = if *next == 0 { 0 } else { (*next).saturating_sub(now).max(1) } as i64; *old = [*every as i64 / 1_000_000, *every as i64 % 1_000_000 * 1000, l / 1_000_000, l % 1_000_000 * 1000] }
        let mut at = s * 1_000_000 + (n + 999) / 1000;
        if f & 1 != 0 && at != 0 { let mut c = [0; 2]; crate::bionic::clock_gettime(if *real { 0 } else { 1 }, &mut c); at = (at - c[0] * 1_000_000 - c[1] / 1000).max(1) }
        *next = if at == 0 { 0 } else { now + at as u64 };
        *every = es as u64 * 1_000_000 + (en as u64).div_ceil(1000);
        true
    });
    touched(fd, false);
    if good { 0 } else { fail(22) }
}

// Names.
#[repr(C)] struct Info { flags: c_int, family: c_int, kind: c_int, proto: c_int, len: u32, name: *mut c_char, addr: *mut u8, next: *mut Info }
/// Asks the console's DNS. The answer is one IPv4 address.
unsafe fn lookup(host: &CStr) -> Result<[u8; 4], c_int> {
    // The emulator has no names; a server for the check runs beside it.
    #[cfg(feature = "no-gpu-selftest")]
    if true { return Ok([127, 0, 0, 1]) }
    static READY: AtomicI32 = AtomicI32::new(0);
    if READY.swap(1, AcqRel) == 0 { sceNetInit(); } // an error means it was initialised already
    let pool = sceNetPoolCreate(c"dns".as_ptr(), 0x4000, 0);
    if pool < 0 { return Err(pool) }
    let r = sceNetResolverCreate(c"dns".as_ptr(), pool, 0);
    let mut a = [0; 4];
    let e = if r < 0 { r } else { sceNetResolverStartNtoa(r, host.as_ptr(), &mut a, 5_000_000, 2, 0) };
    if r >= 0 { sceNetResolverDestroy(r); }
    sceNetPoolDestroy(pool);
    if e < 0 { Err(e) } else { Ok(a) }
}
unsafe extern "C" fn getaddrinfo(host: S, service: S, h: *const Info, out: *mut *mut Info) -> c_int {
    let (f, family, kind, proto) = if h.is_null() { (0, 0, 0, 0) } else { ((*h).flags, (*h).family, (*h).kind, (*h).proto) };
    *out = ptr::null_mut();
    if family != 0 && family != 2 { return if family == 10 { 8 } else { 5 } }
    if host.is_null() && service.is_null() { return 8 }
    let port = if service.is_null() { 0 } else { match CStr::from_ptr(service).to_str() {
        Ok("http" | "ws") => 80, Ok("https" | "wss") => 443, Ok("domain") => 53, Ok(s) => match s.parse::<u16>() { Ok(p) => p, Err(_) => return 9 }, Err(_) => return 9,
    } };
    let addr = if host.is_null() { if f & 1 != 0 { [0; 4] } else { [127, 0, 0, 1] } } else {
        let host = CStr::from_ptr(host);
        match host.to_str().ok().and_then(|s| if s == "localhost" { Some(Ipv4Addr::LOCALHOST) } else { s.parse::<Ipv4Addr>().ok() }) {
            Some(a) => a.octets(),
            None if f & 4 != 0 => return 8,
            None => match lookup(host) { Ok(a) => { static SAID: AtomicI32 = AtomicI32::new(0); if SAID.fetch_add(1, Relaxed) < 40 { orbis::log(&format!("net: {} is {}", host.to_string_lossy(), Ipv4Addr::from(a))) } a } Err(e) => { orbis::log(&format!("Android code: no address for {}, {e:#x}", host.to_string_lossy())); return if e as u32 & 0xff == 0xe4 || e as u32 & 0xff == 0xe2 { 2 } else { 8 } } },
        }
    };
    for (k, p) in [(2, 17), (1, 6)] { // the first of the finished list is the stream
        if kind != 0 && kind != k || proto != 0 && proto != p { continue }
        let mut a = Box::new([0u8; 16]);
        a[0] = 2;
        a[2..4].copy_from_slice(&port.to_be_bytes());
        a[4..8].copy_from_slice(&addr);
        *out = Box::into_raw(Box::new(Info { flags: 0, family: 2, kind: k, proto: p, len: 16, name: ptr::null_mut(), addr: Box::into_raw(a).cast(), next: *out }));
    }
    if (*out).is_null() { return 7 }
    if f & 2 != 0 && !host.is_null() { (**out).name = CStr::from_ptr(host).to_owned().into_raw() }
    0
}
unsafe extern "C" fn freeaddrinfo(mut i: *mut Info) {
    while !i.is_null() {
        let b = Box::from_raw(i);
        drop(Box::from_raw(b.addr.cast::<[u8; 16]>()));
        if !b.name.is_null() { drop(alloc::ffi::CString::from_raw(b.name)) }
        i = b.next;
    }
}
extern "C" fn gai_strerror(e: c_int) -> S { match e { 0 => c"Success", 2 => c"Temporary failure in name resolution", 5 => c"Address family not supported", 7 => c"Socket type not supported", 8 => c"Name or service not known", 9 => c"Service not supported", _ => c"Name resolution failed" }.as_ptr() }
unsafe fn put(s: &str, o: *mut u8, n: usize) -> bool { if s.len() >= n { return false } ptr::copy_nonoverlapping(s.as_ptr(), o, s.len()); *o.add(s.len()) = 0; true }
/// Gives the number form. Names for addresses are not looked up.
unsafe extern "C" fn getnameinfo(a: *const u8, len: u32, h: *mut u8, hn: usize, s: *mut u8, sn: usize, f: c_int) -> c_int {
    if len < 16 || *a != 2 || *a.add(1) != 0 { return 5 }
    if f & 4 != 0 && !h.is_null() { return 8 }
    let b = |i| *a.add(i);
    if !h.is_null() && hn > 0 && !put(&format!("{}", Ipv4Addr::new(b(4), b(5), b(6), b(7))), h, hn) { return 12 }
    if !s.is_null() && sn > 0 && !put(&format!("{}", u16::from_be_bytes([b(2), b(3)])), s, sn) { return 12 }
    0
}
#[repr(C)] struct Host { name: *mut c_char, aliases: *const *const u8, kind: c_int, len: c_int, list: *const *const u8 }
unsafe extern "C" fn gethostbyname(n: S) -> *const Host {
    let mut out = ptr::null_mut();
    if getaddrinfo(n, c"0".as_ptr(), ptr::null(), &mut out) != 0 { return ptr::null() }
    let a = Box::leak(Box::new([0u8; 4])); // rare, and the caller never frees it
    ptr::copy_nonoverlapping((*out).addr.add(4), a.as_mut_ptr(), 4);
    freeaddrinfo(out);
    let list = Box::leak(Box::new([a.as_ptr(), ptr::null(), ptr::null()]));
    Box::leak(Box::new(Host { name: CStr::from_ptr(n).to_owned().into_raw(), aliases: list.as_ptr().add(1), kind: 2, len: 4, list: list.as_ptr() }))
}
unsafe extern "C" fn inet_pton(f: c_int, s: S, o: *mut u8) -> c_int {
    let Ok(s) = CStr::from_ptr(s).to_str() else { return 0 };
    match f {
        2 => s.parse::<Ipv4Addr>().map_or(0, |a| { o.cast::<[u8; 4]>().write(a.octets()); 1 }),
        10 => s.parse::<Ipv6Addr>().map_or(0, |a| { o.cast::<[u8; 16]>().write(a.octets()); 1 }),
        _ => fail(97),
    }
}
unsafe extern "C" fn inet_ntop(f: c_int, a: *const u8, o: *mut u8, n: u32) -> *const u8 {
    let s = match f { 2 => format!("{}", Ipv4Addr::from(a.cast::<[u8; 4]>().read())), 10 => format!("{}", Ipv6Addr::from(a.cast::<[u8; 16]>().read())), _ => { fail(97); return ptr::null() } };
    if put(&s, o, n as usize) { o } else { fail(28); ptr::null() }
}
extern "C" fn no_index(_n: S) -> u32 { fail(19); 0 }
extern "C" fn no_name(_i: u32, _o: *mut c_char) -> *mut c_char { fail(6); ptr::null_mut() }
unsafe extern "C" fn gethostname(o: *mut u8, n: usize) -> c_int { if put("localhost", o, n) { 0 } else { fail(36) } }
static ANY6: [u8; 16] = [0; 16];
static LOOP6: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];

pub fn symbol(name: &str) -> Option<usize> {
    crate::bionic::table! { name;
        "socket" => socket, "socketpair" => socketpair, "bind" => bind, "connect" => connect, "listen" => listen, "accept" => accept, "accept4" => accept4,
        "shutdown" => shutdown, "getsockname" => getsockname, "getpeername" => getpeername, "setsockopt" => setsockopt, "getsockopt" => getsockopt,
        "sendto" => sendto, "__sendto_chk" => sendto_chk, "recvfrom" => recvfrom, "sendmsg" => sendmsg, "recvmsg" => recvmsg, "sendmmsg" => sendmmsg, "recvmmsg" => recvmmsg,
        "__cmsg_nxthdr" => next_header, "ioctl" => ioctl, "poll" => poll, "select" => select,
        "epoll_create" => epoll_create1, "epoll_create1" => epoll_create1, "epoll_ctl" => epoll_ctl, "epoll_wait" => epoll_wait,
        "eventfd" => eventfd, "timerfd_create" => timerfd_create, "timerfd_settime" => timerfd_settime,
        "getaddrinfo" => getaddrinfo, "freeaddrinfo" => freeaddrinfo, "gai_strerror" => gai_strerror, "getnameinfo" => getnameinfo, "gethostbyname" => gethostbyname,
        "inet_pton" => inet_pton, "inet_ntop" => inet_ntop, "if_nametoindex" => no_index, "if_indextoname" => no_name, "gethostname" => gethostname,
        "in6addr_any" => &raw const ANY6, "in6addr_loopback" => &raw const LOOP6,
    }
}

/// Waits of 9, 10 and 11 ms for a timer of 10 ms, with a clock that only the wait moves; the same with a signal
/// in the middle and with a timer that is set while another thread waits.
fn timer_checks() -> bool {
    use core::cell::Cell;
    let run = |wait_ms: u64, set_at: u64, fire: u64, signal: bool| {
        let (clock, signal) = (Cell::new(0u64), Cell::new(signal));
        let mut f = [PollFd { fd: 5, events: 1, revents: 0 }];
        let n = wait_with(&mut f, wait_ms * 1000, &|| clock.get(), &|_| Some(if clock.get() >= set_at { fire } else { u64::MAX }), &mut |_, left| {
            if signal.replace(false) { clock.set(clock.get() + 300); return -4 }
            clock.set(clock.get() + left as u64 * 1000);
            0
        });
        (n, f[0].revents, clock.get() / 1000)
    };
    run(9, 0, 10_000, false) == (0, 0, 9) && run(10, 0, 10_000, false) == (1, 1, 10) && run(11, 0, 10_000, false) == (1, 1, 10)
        && run(10, 0, 10_000, true).0 == 1 && run(500, 15_000, 30_000, false) == (1, 1, 30)
        && run(0, 0, 10_000, false) == (0, 0, 0) && run(0, 0, 0, false).0 == 1
}
pub fn selftest() -> Result<usize, String> {
    let mut n = 0;
    macro_rules! want { ($n:literal, $e:expr) => { let e = *__error(); orbis::log(concat!("network step: ", $n)); *__error() = e; if !$e { return Err(format!("{}, errno {}", $n, *__error())) } n += 1; } }
    unsafe {
        let _ = code(0);
        let ev = |events: u32, data: u64| { let mut b = [0u8; 12]; b[..4].copy_from_slice(&events.to_le_bytes()); b[4..].copy_from_slice(&data.to_le_bytes()); b };
        let e = eventfd(0, 0x800);
        let mut v = 0u64;
        want!("eventfd", e >= 0 && files::read(e, (&raw mut v).cast(), 8) == -1 && *__error() == 11 && files::write(e, ptr::from_ref(&5u64).cast(), 8) == 8 && files::write(e, ptr::from_ref(&2u64).cast(), 8) == 8);
        let mut p = [PollFd { fd: e, events: 1, revents: 0 }];
        want!("poll", poll(p.as_mut_ptr(), 1, 0) == 1 && p[0].revents == 1 && files::read(e, (&raw mut v).cast(), 8) == 8 && v == 7 && poll(p.as_mut_ptr(), 1, 0) == 0);
        let t = timerfd_create(1, 0x800);
        want!("timerfd", timerfd_settime(t, 0, &[0, 10_000_000, 0, 30_000_000], ptr::null_mut()) == 0 && files::read(t, (&raw mut v).cast(), 8) == -1);
        let ep = epoll_create1(0);
        let mut out = [0u8; 48];
        want!("epoll_ctl", epoll_ctl(ep, 1, t, ev(1, 77).as_ptr()) == 0 && epoll_ctl(ep, 1, t, ev(1, 77).as_ptr()) == -1 && *__error() == 17);
        let t0 = orbis::now_us();
        let r = epoll_wait(ep, out.as_mut_ptr(), 4, 1000);
        let took = orbis::now_us() - t0;
        want!("epoll_wait for a timer", r == 1 && out[..12] == ev(1, 77) && (20_000..300_000).contains(&took) && files::read(t, (&raw mut v).cast(), 8) == 8 && v >= 1);
        files::close(t);
        want!("a timer that fires as the wait ends", timer_checks());
        want!("epoll with little room, one-shot", {
            let (a, b) = (eventfd(1, 0x800), eventfd(1, 0x800));
            let ep = epoll_create1(0);
            let mut o = [0u8; 12];
            let mut seen = || if epoll_wait(ep, o.as_mut_ptr(), 1, 0) == 1 { o[4] } else { 0 };
            epoll_ctl(ep, 1, a, ev(1, 1).as_ptr()); epoll_ctl(ep, 1, b, ev(1, 2).as_ptr());
            let turns = [seen(), seen(), seen()] == [1, 2, 1];
            epoll_ctl(ep, 3, a, ev(1 | 1 << 30, 1).as_ptr()); epoll_ctl(ep, 2, b, ptr::null());
            let once = [seen(), seen()] == [1, 0] && epoll_ctl(ep, 3, a, ev(1 | 1 << 30, 1).as_ptr()) == 0 && seen() == 1;
            for f in [a, b, ep] { files::close(f); }
            turns && once
        });

        want!("edge-triggered: a timer nobody reads, a peer that hung up", {
            let t = timerfd_create(1, 0x800);
            timerfd_settime(t, 0, &[0, 20_000_000, 0, 10_000_000], ptr::null_mut());
            let ep = epoll_create1(0);
            let mut o = [0u8; 48];
            epoll_ctl(ep, 1, t, ev(1 | 1 << 31, 5).as_ptr());
            let timer = epoll_wait(ep, o.as_mut_ptr(), 4, 500) == 1 && epoll_wait(ep, o.as_mut_ptr(), 4, 0) == 0 && epoll_wait(ep, o.as_mut_ptr(), 4, 500) == 1;
            files::close(t); files::close(ep);
            timer
        });

        // UDP inside the console.
        let (u, w) = (socket(2, 2 | 0x800, 0), socket(2, 2, 0));
        let mut at = [0u8; 16]; at[0] = 2; at[4..8].copy_from_slice(&[127, 0, 0, 1]);
        let mut len = 16;
        want!("UDP socket", u >= 0 && w >= 0 && bind(w, at.as_ptr(), 16) == 0 && getsockname(w, at.as_mut_ptr(), &mut len) == 0 && connect(u, at.as_ptr(), 16) == 0);
        let mut data = [[0u8; 8]; 4];
        let iov: [[usize; 2]; 4] = core::array::from_fn(|i| [data[i].as_mut_ptr() as usize, 8]);
        let mut from = [[0u8; 16]; 4];
        let mut many: [ManyMsg; 4] = core::array::from_fn(|i| ManyMsg { m: AndroidMsg { name: from[i].as_mut_ptr(), name_len: 16, iov: (&raw const iov[i]) as P, iov_len: 1, control: ptr::null_mut(), control_len: 0, flags: 0 }, len: 0 });
        let send = |n: usize| (0..n).all(|i| sendto(u, [i as u8 + 1; 8].as_ptr().cast(), i + 1, 0, ptr::null(), 0) == i as isize + 1);
        want!("recvmmsg, MSG_WAITFORONE", send(3) && { orbis::sleep_us(5000); recvmmsg(w, many.as_mut_ptr(), 4, 0x1_0000, ptr::null_mut()) == 3 } && many[..3].iter().map(|m| m.len).eq([1, 2, 3]) && data[2][..4] == [3, 3, 3, 0] && from[2][0] == 2 && from[2][4..8] == [127, 0, 0, 1]);
        want!("recvmmsg with a time limit", send(2) && { let (t0, mut l) = (orbis::now_us(), [0, 40_000_000]); recvmmsg(w, many.as_mut_ptr(), 4, 0, &mut l) == 2 && (35_000..300_000).contains(&(orbis::now_us() - t0)) && l == [0, 0] });
        want!("recvmmsg without data", recvmmsg(w, many.as_mut_ptr(), 4, 0x40, ptr::null_mut()) == -1 && *__error() == 11 && recvmmsg(w, many.as_mut_ptr(), 4, 0, &mut [0, -1]) == -1 && *__error() == 22);
        want!("MSG_ERRQUEUE takes no data", send(1) && { orbis::sleep_us(2000); recvfrom(w, data[0].as_mut_ptr().cast(), 8, 0x2000 | 0x40, ptr::null_mut(), ptr::null_mut()) == -1 && *__error() == 11 && recvfrom(w, data[0].as_mut_ptr().cast(), 8, 0x40, ptr::null_mut(), ptr::null_mut()) == 1 });
        // Not every system has it. What counts: done and then visible, or refused with the right number.
        let (mut mode, mut l) = (2i32, 4);
        want!("IP_MTU_DISCOVER", match setsockopt(u, 0, 10, (&raw const mode).cast(), 4) { 0 => { mode = 0; getsockopt(u, 0, 10, (&raw mut mode).cast(), &mut l) == 0 && mode == 2 } _ => [92, 22, 95].contains(&*__error()) });
        let r = sendto(u, data[0].as_ptr().cast(), 2, 0, at.as_ptr(), 16);
        let e = *__error();
        orbis::log(&format!("network step: sendto the connected address gave {r}, errno {e}"));
        *__error() = e;
        want!("sendto the connected address", r == 2);
        // Only told: the emulator answers 0 and keeps the connection.
        let r = connect(u, [0u8; 16].as_ptr(), 16);
        let (mut p, mut l) = ([0u8; 16], 16);
        orbis::log(&format!("network step: connect to nothing gave {r}, then getpeername {}", getpeername(u, p.as_mut_ptr(), &mut l)));
        want!("UDP_GRO is refused", setsockopt(u, 17, 104, (&raw const mode).cast(), 4) == -1 && *__error() == 92);
        files::close(u); files::close(w);

        // TCP inside the console.
        let s = socket(2, 1 | 0x800, 0);
        let mut a = [0u8; 16]; a[0] = 2; a[4..8].copy_from_slice(&[127, 0, 0, 1]);
        let one = 1i32;
        want!("socket", s >= 0 && setsockopt(s, 1, 2, (&raw const one).cast(), 4) == 0);
        want!("IPv6 is refused", socket(10, 1, 0) == -1 && *__error() == 97);
        let mut len = 16;
        want!("bind, listen, getsockname", bind(s, a.as_ptr(), 16) == 0 && listen(s, 4) == 0 && getsockname(s, a.as_mut_ptr(), &mut len) == 0 && a[0] == 2 && a[1] == 0 && a[2..4] != [0, 0]);
        want!("accept without a caller", accept(s, ptr::null_mut(), ptr::null_mut()) == -1 && *__error() == 11);
        epoll_ctl(ep, 1, s, ev(1, 1).as_ptr());
        let c = socket(2, 1 | 0x800, 0);
        let r = connect(c, a.as_ptr(), 16);
        want!("connect", r == 0 || *__error() == 115);
        want!("epoll_wait for a caller", epoll_wait(ep, out.as_mut_ptr(), 4, 1000) == 1 && out[..12] == ev(1, 1));
        let (mut from, mut len) = ([0u8; 16], 16);
        let d = accept4(s, from.as_mut_ptr(), &mut len, 0x800);
        want!("accept4", d >= 0 && from[0] == 2 && from[4..8] == [127, 0, 0, 1]);
        let (mut so, mut l) = (9i32, 4);
        want!("getsockopt SO_ERROR", { let mut p = [PollFd { fd: c, events: 4, revents: 0 }]; poll(p.as_mut_ptr(), 1, 1000) == 1 && getsockopt(c, 1, 4, (&raw mut so).cast(), &mut l) == 0 && so == 0 });
        epoll_ctl(ep, 1, d, ev(1 | 1 << 31, 2).as_ptr());
        let mut b = [0u8; 8];
        want!("sendto, recvfrom", sendto(c, c"hello".as_ptr().cast(), 5, 0x4000, ptr::null(), 0) == 5 && epoll_wait(ep, out.as_mut_ptr(), 4, 1000) == 1 && out[4] == 2);
        want!("edge-triggered epoll", epoll_wait(ep, out.as_mut_ptr(), 4, 0) == 0 && recvfrom(d, b.as_mut_ptr().cast(), 8, 0, ptr::null_mut(), ptr::null_mut()) == 5 && &b[..5] == b"hello"
            && recvfrom(d, b.as_mut_ptr().cast(), 8, 0, ptr::null_mut(), ptr::null_mut()) == -1 && *__error() == 11 && sendto(c, b.as_ptr().cast(), 1, 0, ptr::null(), 0) == 1 && epoll_wait(ep, out.as_mut_ptr(), 4, 1000) == 1);
        let mut set = [0u64; 16]; set[d as usize / 64] = 1 << (d % 64);
        want!("select", select(d + 1, set.as_mut_ptr(), ptr::null_mut(), ptr::null_mut(), &[1, 0]) == 1 && set[d as usize / 64] == 1 << (d % 64));
        recvfrom(d, b.as_mut_ptr().cast(), 8, 0, ptr::null_mut(), ptr::null_mut());
        files::close(c);
        want!("closed peer", { let mut p = [PollFd { fd: d, events: 1, revents: 0 }]; poll(p.as_mut_ptr(), 1, 1000) == 1 && files::read(d, b.as_mut_ptr().cast(), 8) == 0 });
        // One event for the end of the connection, not one at every call, and no turning in circles meanwhile.
        want!("a closed peer is told once", { let first = epoll_wait(ep, out.as_mut_ptr(), 4, 1000); let t0 = orbis::now_us(); let again = epoll_wait(ep, out.as_mut_ptr(), 4, 30); first <= 1 && again == 0 && orbis::now_us() - t0 >= 29_000 });
        for f in [d, s, ep, e] { files::close(f); }
        want!("inet_pton, inet_ntop", inet_pton(2, c"10.0.0.7".as_ptr(), b.as_mut_ptr()) == 1 && b[..4] == [10, 0, 0, 7] && { let mut o = [0u8; 46]; !inet_ntop(10, LOOP6.as_ptr(), o.as_mut_ptr(), 46).is_null() && o.starts_with(b"::1\0") });
        want!("getaddrinfo of a number", { let mut o = ptr::null_mut(); let r = getaddrinfo(c"1.2.3.4".as_ptr(), c"443".as_ptr(), ptr::null(), &mut o); let good = r == 0 && (*o).kind == 1 && core::slice::from_raw_parts((*o).addr, 8) == [2, 0, 1, 187, 1, 2, 3, 4]; freeaddrinfo(o); good });
    }
    Ok(n)
}
/// Whether names are found depends on the network, so this is only reported.
pub fn dns_test() -> String {
    let t = orbis::now_us();
    match unsafe { lookup(c"www.roblox.com") } { Ok(a) => format!("www.roblox.com is {} ({} ms)", Ipv4Addr::from(a), (orbis::now_us() - t) / 1000), Err(e) => format!("www.roblox.com not found, {e:#x}") }
}

/// One connection to Roblox's web server made step by step, on a thread of its own, for the log.
/// Nothing is sent. It tells what the console answers when the client's requests stay without one.
pub fn try_connection() {
    extern "C" fn run(_: *mut u8) -> *mut u8 {
        unsafe {
            let a = match lookup(c"www.roblox.com") { Ok(a) => a, Err(e) => { orbis::log(&format!("network step: no address, {e:#x}")); return ptr::null_mut() } };
            for wait in [false, true] {
                let kind = if wait { "waiting" } else { "not waiting" };
                orbis::log(&format!("network step: {kind} connection to {}", Ipv4Addr::from(a)));
                let s = socket(2, 1 | if wait { 0 } else { 0x800 }, 6);
                if s < 0 { orbis::log(&format!("network step: no socket, error {}", *__error())); break }
                let mut to = [0u8; 16];
                to[0] = 2; to[2] = 1; to[3] = 187; to[4..8].copy_from_slice(&a);
                let t = orbis::now_us();
                let r = connect(s, to.as_ptr(), 16);
                let e = *__error();
                orbis::log(&format!("network step: connect gave {r}, error {}, {} ms", if r < 0 { e } else { 0 }, (orbis::now_us() - t) / 1000));
                let mut p = PollFd { fd: s, events: 4, revents: 0 };
                let r = poll(&mut p, 1, 5000);
                let (mut e, mut n) = (-1, 4);
                getsockopt(s, 1, 4, (&raw mut e).cast(), &mut n);
                orbis::log(&format!("network step: poll gave {r}, events {:#x}, state {e}, {} ms", p.revents, (orbis::now_us() - t) / 1000));
                closed(s);
                sceKernelClose(s);
            }
        }
        ptr::null_mut()
    }
    let mut t = 0;
    unsafe { crate::pthread_create(&mut t, ptr::null(), run, ptr::null_mut()); }
}
