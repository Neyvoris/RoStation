//! Android memory mappings on top of PS4 direct memory.
//!
//! The client brings its own allocator and asks the system only for mappings. Ordinary (flexible)
//! memory is far too small for it, so mappings come from direct memory, 5 GiB on this console.
//! Which physical block is behind an address is asked from the kernel, so there is no table here.
//! - `PROT_NONE` only takes the addresses; memory is added when they are made accessible.
//! - `madvise(MADV_DONTNEED)` clears the pages, as Android promises, but does not give memory back.
//! - Executable mappings are refused. Files are copied in; see `Shared` for the way back.
#![allow(clashing_extern_declarations)]
use crate::{files, net::Locked, orbis, threads::{code, fail}};
use alloc::{format, string::String};
use core::{ffi::{c_int, c_long, c_void}, ptr, sync::atomic::{AtomicBool, AtomicU32, Ordering::*}};

type P = *mut c_void;
#[repr(C)] struct Region { start: usize, end: usize, offset: usize, prot: c_int, kind: c_int, bits: u8, name: [u8; 32] }
const _: () = assert!(core::mem::size_of::<Region>() == 72);
extern "C" {
    fn sceKernelVirtualQuery(a: usize, find_next: c_int, r: *mut Region, n: usize) -> c_int;
    fn sceKernelReserveVirtualRange(a: *mut P, n: usize, flags: c_int, align: usize) -> c_int;
    fn sceKernelAllocateMainDirectMemory(n: usize, align: usize, kind: c_int, out: *mut usize) -> c_int;
    fn sceKernelReleaseDirectMemory(at: usize, n: usize) -> c_int;
    fn sceKernelMapDirectMemory(a: *mut P, n: usize, prot: c_int, flags: c_int, at: usize, align: usize) -> c_int;
    fn sceKernelAvailableDirectMemorySize(from: usize, to: usize, align: usize, at: *mut usize, n: *mut usize) -> c_int;
    fn sceKernelMunmap(a: usize, n: usize) -> c_int;
    fn sceKernelMprotect(a: usize, n: usize, prot: c_int) -> c_int;
    fn sceKernelPread(fd: c_int, p: P, n: usize, at: i64) -> isize;
    fn sceKernelPwrite(fd: c_int, p: *const c_void, n: usize, at: i64) -> isize;
    fn sceKernelClose(fd: c_int) -> c_int;
    fn sceKernelNanosleep(t: *const [c_long; 2], left: *mut [c_long; 2]) -> c_int;
    fn sceKernelGettimeofday(t: *mut [c_long; 2]) -> c_int;
}
const PAGE: usize = 0x4000;
const FIXED: c_int = 0x10;
const DIRECT: u8 = 2;
const COMMITTED: u8 = 16;
const ENOMEM: c_int = 12;
const EACCES: c_int = 13;
const EEXIST: c_int = 17;
const ENODEV: c_int = 19;
const EINVAL: c_int = 22;

/// Bounds of the mapping that holds `a`.
pub fn region_of(a: usize) -> (usize, usize) {
    let mut r: Region = unsafe { core::mem::zeroed() };
    if unsafe { sceKernelVirtualQuery(a, 0, &mut r, core::mem::size_of::<Region>()) } < 0 { (0, 0) } else { (r.start, r.end) }
}
struct Lock;
static BUSY: AtomicBool = AtomicBool::new(false);
fn lock() -> Lock { while BUSY.swap(true, Acquire) { orbis::sleep_us(20) } Lock }
impl Drop for Lock { fn drop(&mut self) { BUSY.store(false, Release) } }

/// Calls `f` for each mapped or reserved part of `a..b`: its bounds inside the range and its region.
unsafe fn parts(a: usize, b: usize, mut f: impl FnMut(usize, usize, &Region) -> Result<(), c_int>) -> Result<usize, c_int> {
    let (mut at, mut covered) = (a, 0);
    while at < b {
        let mut r: Region = core::mem::zeroed();
        if sceKernelVirtualQuery(at, 1, &mut r, core::mem::size_of::<Region>()) < 0 || r.start >= b { break }
        let (s, e) = (r.start.max(at), r.end.min(b));
        if e <= s { break }
        f(s, e, &r)?;
        covered += e - s;
        at = e;
    }
    Ok(covered)
}
fn check(r: c_int) -> Result<(), c_int> { match code(r) { 0 => Ok(()), e => Err(e) } }

unsafe fn drop_range(a: usize, n: usize) -> Result<(), c_int> {
    parts(a, a + n, |s, e, r| {
        check(sceKernelMunmap(s, e - s))?;
        if r.bits & DIRECT != 0 { check(sceKernelReleaseDirectMemory(r.offset + s - r.start, e - s))? }
        Ok(())
    }).map(|_| ())
}
/// Without an address the kernel looks for room below 32 GiB only, where the program itself lies too. That space
/// was full in 0.11.4: requests failed with 1.5 GiB of memory left. Applications have more from here on.
const ROOMY: usize = 0x10_0000_0000;
unsafe fn reserve(at: usize, n: usize) -> Result<usize, c_int> {
    let one = |hint: usize, flags: c_int| { let mut p = hint as P; check(sceKernelReserveVirtualRange(&mut p, n, flags, PAGE)).map(|_| p as usize) };
    if at != 0 { return one(at, FIXED) }
    let (first, second) = if n >= 16 << 20 { (ROOMY, 0) } else { (0, ROOMY) };
    one(first, 0).or_else(|_| one(second, 0))
}
/// Zeroed read-write memory, at `at` unless that is 0. One block of the console's memory when there is one,
/// otherwise several: Roblox asked for 160 MiB at once and there was no block of that size (0.11.1).
unsafe fn commit(at: usize, n: usize) -> Result<usize, c_int> {
    if at == 0 && n >= 16 << 20 {
        let p = reserve(0, n)?;
        return commit(p, n).inspect_err(|_| { let _ = drop_range(p, n); });
    }
    match commit_whole(at, n) { Err(ENOMEM) if n >= 1 << 20 => {} r => return r }
    let p = if at == 0 { reserve(0, n)? } else { at };
    let half = (n / 2 + PAGE - 1) & !(PAGE - 1);
    if let Err(e) = commit(p, half).and_then(|_| commit(p + half, n - half)) {
        // The caller's own range stays reserved; the one taken here goes away.
        let _ = drop_range(p, n);
        if at != 0 { let _ = reserve(at, n); }
        return Err(e);
    }
    Ok(p)
}
unsafe fn commit_whole(at: usize, n: usize) -> Result<usize, c_int> {
    let (mut phys, big) = (0, 2 << 20);
    let mut align = if n >= big && at % big == 0 { big } else { PAGE };
    if sceKernelAllocateMainDirectMemory(n, align, 0, &mut phys) < 0 {
        align = PAGE;
        if sceKernelAllocateMainDirectMemory(n, align, 0, &mut phys) < 0 { return Err(ENOMEM) }
    }
    let mut p = at as P;
    let mut r = check(sceKernelMapDirectMemory(&mut p, n, 3, if at != 0 { FIXED } else { 0 }, phys, align));
    if r.is_err() && at == 0 { p = ROOMY as P; r = check(sceKernelMapDirectMemory(&mut p, n, 3, 0, phys, align)) }
    if let Err(e) = r {
        static SAID: AtomicU32 = AtomicU32::new(0);
        if SAID.fetch_add(1, Relaxed) < 5 { orbis::log(&format!("memory: no room for {n:#x} at {at:#x}, error {e}")) }
        sceKernelReleaseDirectMemory(phys, n);
        return Err(e);
    }
    ptr::write_bytes(p.cast::<u8>(), 0, n);
    Ok(p as usize)
}
unsafe fn protect(a: usize, n: usize, prot: c_int) -> Result<(), c_int> {
    if prot & 4 != 0 { return Err(EACCES) }
    let own = if prot & 2 != 0 { 3 } else { prot };
    let covered = parts(a, a + n, |s, e, r| {
        if r.bits & COMMITTED == 0 { if own == 0 { return Ok(()) } commit(s, e - s)?; }
        check(sceKernelMprotect(s, e - s, own))
    })?;
    if covered == n { Ok(()) } else { Err(ENOMEM) }
}
fn round(n: usize) -> Result<usize, c_int> { if n == 0 || n > 1 << 40 { Err(if n == 0 { EINVAL } else { ENOMEM }) } else { Ok((n + PAGE - 1) & !(PAGE - 1)) } }

unsafe fn map(hint: usize, n: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> Result<usize, c_int> {
    let n = round(n)?;
    let (keep, fixed, anon) = (flags & 0x10_0000 != 0, flags & 0x10_0010 != 0, flags & 0x20 != 0);
    if prot & 4 != 0 { return Err(EACCES) }
    if fixed && (hint == 0 || hint % PAGE != 0) || !anon && off as usize % PAGE != 0 { return Err(EINVAL) }
    // Also a mapping that may not be written yet: `mprotect` can allow it later.
    let shared = !anon && flags & 1 != 0 && (prot & 2 != 0 || files::writable(fd));
    if shared && n >= 1 << 20 { orbis::log(&format!("memory: file {fd}, {} MiB, shared, protection {prot}, flags {flags:#x}, offset {off}", n >> 20)) }
    if shared && fixed { return Err(ENODEV) }
    if fixed { write_back(hint, n, true); }
    let _l = lock();
    if fixed {
        if keep && parts(hint, hint + n, |_, _, _| Ok(()))? != 0 { return Err(EEXIST) }
        drop_range(hint, n)?;
    }
    let at = if fixed { hint } else { 0 };
    if prot == 0 && !shared { return reserve(at, n) }
    let p = commit(at, n)?;
    if !anon {
        save_file(fd);
        let mut got = 0;
        while got < n {
            let r = sceKernelPread(fd, (p + got) as P, n - got, off + got as i64);
            if r < 0 { drop_range(p, n)?; return Err(code(r as c_int)) }
            if r == 0 { break }
            got += r as usize;
        }
    }
    if shared { share(p, n, fd, off) }
    if prot & 2 == 0 { protect(p, n, prot)? }
    Ok(p)
}
/// Shared writable mappings of files. SQLite keeps its index of the write-ahead log in one, and the client
/// writes its cached app patch (62 MiB) through one. A mapping here is a copy. Its changed pages go to the
/// file by `msync`, `munmap`, `fsync`, before the file is opened or mapped again, and every second from a
/// thread, because Linux keeps such changes even if the program never unmaps the file. Without that the
/// patch cache stayed full of zeros in 0.11.1 and Roblox could not start again.
/// `lent` means `fd` is the client's own number, because the system gave no second one; `kept` keeps it open.
struct Shared { at: usize, n: usize, fd: c_int, lent: bool, off: i64, file: (u32, u32), sums: alloc::vec::Vec<u64> }
static SHARED: Locked<alloc::vec::Vec<Shared>> = Locked::new(alloc::vec::Vec::new());
unsafe fn sum(at: usize) -> u64 {
    let w = core::slice::from_raw_parts(at as *const u64, PAGE / 8);
    let mut h = [1u64, 2, 3, 4];
    for c in w.chunks_exact(4) { for i in 0..4 { h[i] = (h[i] ^ c[i]).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29) } }
    h.iter().fold(0, |a, b| (a ^ b).wrapping_mul(0xff51_afd7_ed55_8ccd).rotate_left(31))
}
impl Shared {
    /// Writes the changed pages among `pages`, the last ones first: a file whose start is there is whole.
    unsafe fn save(&mut self, pages: core::ops::Range<usize>) -> bool {
        let Some((_, end)) = files::identity(self.fd) else {
            static SAID: AtomicU32 = AtomicU32::new(0);
            if SAID.fetch_add(1, Relaxed) < 5 { orbis::log(&format!("memory: the file {} behind a mapping of {} KiB is gone, its changes are lost", self.fd, self.n >> 10)) }
            return false
        };
        for i in pages.rev() {
            let now = sum(self.at + i * PAGE);
            if now == self.sums[i] { continue }
            let off = self.off + (i * PAGE) as i64;
            // The file keeps its length: Linux does not write what lies beyond the end either.
            let (mut done, n) = (0, (PAGE as i64).min(end - off).max(0) as usize);
            while done < n {
                let r = sceKernelPwrite(self.fd, (self.at + i * PAGE + done) as *const c_void, n - done, off + done as i64);
                if r <= 0 {
                    static SAID: AtomicU32 = AtomicU32::new(0);
                    if SAID.fetch_add(1, Relaxed) < 5 { orbis::log(&format!("memory: a mapped file was not written: {:#x}, page {i}", r)) }
                    return false;
                }
                done += r as usize;
            }
            // A page past the end stays marked as changed, for when the file grows.
            if n > 0 { self.sums[i] = now }
        }
        true
    }
}
/// The new mapping's pages equal the file's.
unsafe fn share(at: usize, n: usize, fd: c_int, off: i64) {
    let own = files::second(fd);
    let lent = own < 0;
    if n >= 1 << 20 || lent {
        static SAID: AtomicU32 = AtomicU32::new(0);
        if SAID.fetch_add(1, Relaxed) < 20 { orbis::log(&format!("memory: file {fd} of a shared mapping, own number {own}{}", if lent { ", so the client's is kept open" } else { "" })) }
    }
    let fd = if lent { fd } else { own };
    let Some((file, _)) = files::identity(fd) else {
        orbis::log(&format!("memory: file {fd} of a shared mapping of {} KiB has no identity, changes will not be written", n >> 10));
        if !lent { sceKernelClose(fd); }
        return
    };
    let sums = (0..n / PAGE).map(|i| sum(at + i * PAGE)).collect();
    SHARED.with(|s| s.push(Shared { at, n, fd, lent, off, file, sums }));
    if n >= 1 << 20 { orbis::log(&format!("memory: a file of {} MiB is mapped for writing", n >> 20)) }
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Relaxed) { return }
    extern "C" fn run(_: *mut u8) -> *mut u8 {
        loop { orbis::sleep_us(1_000_000); unsafe { save_all() } }
    }
    let mut t = 0;
    if crate::pthread_create(&mut t, ptr::null(), run, ptr::null_mut()) != 0 { orbis::log("memory: no thread for the mapped files") }
}
/// A part at a time, so that others wait for the list only briefly.
unsafe fn save_all() {
    const STEP: usize = 64;
    let mut k = 0;
    loop {
        let Some(n) = SHARED.with(|s| s.get(k).map(|m| m.sums.len())) else { return };
        let mut to = n;
        while to > 0 {
            let from = to.saturating_sub(STEP);
            SHARED.with(|s| if let Some(m) = s.get_mut(k) { if m.sums.len() == n { m.save(from..to); } });
            to = from;
        }
        k += 1;
    }
}
unsafe fn write_back(a: usize, n: usize, last: bool) -> bool {
    let mut saved = true;
    let mut ended = alloc::vec::Vec::new();
    SHARED.with(|s| s.retain_mut(|m| {
        if m.at >= a + n || a >= m.at + m.n { return true }
        let ok = m.save(0..m.sums.len());
        saved &= ok;
        if m.n >= 1 << 20 { orbis::log(&format!("memory: {} MiB of a mapped file written back: {ok}, the mapping {}", m.n >> 20, if last { "ends" } else { "stays" })) }
        if last { ended.push((m.fd, m.lent)) }
        !last
    }));
    for (fd, lent) in ended {
        // A number the client lent is closed when the client is done with it and no other mapping needs it.
        let still = lent && SHARED.with(|s| s.iter().any(|m| m.lent && m.fd == fd));
        if !lent || !still && KEPT.with(|k| k.iter().position(|f| *f == fd).map(|i| k.swap_remove(i))).is_some() { sceKernelClose(fd); }
    }
    saved
}
/// Numbers the client closed while a mapping still writes through them.
static KEPT: Locked<alloc::vec::Vec<c_int>> = Locked::new(alloc::vec::Vec::new());
/// Whether `fd` has to stay open for a mapping. The client has closed it, and sees no difference.
pub fn keep_open(fd: c_int) -> bool {
    SHARED.with(|s| if s.iter().any(|m| m.lent && m.fd == fd) { KEPT.with(|k| if !k.contains(&fd) { k.push(fd) }); true } else { false })
}
fn is_shared(a: usize, n: usize) -> bool { SHARED.with(|s| s.iter().any(|m| m.at < a + n && a < m.at + m.n)) }
/// The file behind `fd` is about to be read in another way.
pub unsafe fn save_file(fd: c_int) {
    if SHARED.with(|s| s.is_empty()) { return }
    let Some((file, _)) = files::identity(fd) else { return };
    SHARED.with(|s| for m in s.iter_mut() { if m.file == file { m.save(0..m.sums.len()); } });
}
unsafe extern "C" fn msync(a: usize, n: usize, _f: c_int) -> c_int { if write_back(a, n, false) { 0 } else { fail(5) } }
/// Failures go to the log, since the client's own message rarely says what it asked for.
fn say(what: &str, a: usize, n: usize, prot: c_int, e: c_int) { orbis::log(&format!("Android code: {what}({a:#x}, {n:#x}, protection {prot}) failed with {e}")) }

unsafe extern "C" fn mmap(a: usize, n: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> isize {
    match map(a, n, prot, flags, fd, off) { Ok(p) => { if fd >= 0 { files::watch_step(fd, if flags & 1 != 0 { "mmap, shared," } else { "mmap, private," }, n as i64, off, p as i64) } p as isize } Err(e) => { say("mmap", a, n, prot, e); if e == ENOMEM { orbis::log(&memory_left()) } fail(e) as isize } }
}
unsafe extern "C" fn munmap(a: usize, n: usize) -> c_int {
    if a % PAGE != 0 { say("munmap", a, n, 0, EINVAL); return fail(EINVAL) }
    write_back(a, n, true);
    match round(n).and_then(|n| { let _l = lock(); drop_range(a, n) }) { Ok(()) => 0, Err(e) => { say("munmap", a, n, 0, e); fail(e) } }
}
unsafe extern "C" fn mprotect(a: usize, n: usize, prot: c_int) -> c_int {
    if n == 0 { return 0 }
    if prot & 3 == 0 { write_back(a, n, true); } // the thread could not read it any more
    let r = if a % PAGE != 0 { Err(EINVAL) } else { round(n).and_then(|n| { let _l = lock(); protect(a, n, prot) }) };
    match r { Ok(()) => 0, Err(e) => { say("mprotect", a, n, prot, e); fail(e) } }
}
unsafe extern "C" fn madvise(a: usize, n: usize, advice: c_int) -> c_int {
    if a % PAGE != 0 { return fail(EINVAL) }
    if advice != 4 || n == 0 { return 0 } // the others are only hints
    // A file's pages come back from the file, so they keep what they hold.
    if is_shared(a, n) { write_back(a, n, false); return 0 }
    let r = round(n).and_then(|n| { let _l = lock(); parts(a, a + n, |s, e, r| {
        if r.bits & COMMITTED == 0 { return Ok(()) }
        let n = e - s;
        if r.prot & 2 == 0 { check(sceKernelMprotect(s, n, 3))? }
        ptr::write_bytes(s as *mut u8, 0, n);
        if r.prot & 2 == 0 { check(sceKernelMprotect(s, n, r.prot & 7))? }
        Ok(())
    }) });
    match r { Ok(_) => 0, Err(e) => fail(e) }
}
unsafe extern "C" fn mremap(a: usize, old: usize, new: usize, flags: c_int) -> isize {
    let go = || {
        if a % PAGE != 0 || flags & !1 != 0 { return Err(EINVAL) }
        let (old, new) = (round(old)?, round(new)?);
        if new != old && is_shared(a, old) { return Err(ENOMEM) }
        if new <= old { if new < old { let _l = lock(); drop_range(a + new, old - new)? } return Ok(a) }
        if flags & 1 == 0 { return Err(ENOMEM) }
        let _l = lock();
        let mut rw = true;
        if parts(a, a + old, |_, _, r| { rw &= r.prot & 3 == 3; Ok(()) })? != old || !rw { return Err(EINVAL) }
        let p = commit(0, new)?;
        ptr::copy_nonoverlapping(a as *const u8, p as *mut u8, old);
        drop_range(a, old)?;
        Ok(p)
    };
    match go() { Ok(p) => p as isize, Err(e) => { say("mremap", a, new, 3, e); fail(e) as isize } }
}
/// Direct memory is never swapped out, and mapped files are private copies.
extern "C" fn nothing_to_do(_a: usize, _n: usize, _f: c_int) -> c_int { 0 }

/// The largest free block of direct memory, which is what one mapping can get.
pub fn free_memory() -> usize {
    let (mut at, mut n) = (0, 0);
    if unsafe { sceKernelAvailableDirectMemorySize(0, orbis::direct_memory(), PAGE, &mut at, &mut n) } < 0 { 0 } else { n }
}
/// All of the free direct memory: the largest block and what lies on both sides of it.
fn free_between(from: usize, to: usize, left: &mut u32) -> usize {
    let (mut at, mut n) = (0, 0);
    if from >= to || *left == 0 || unsafe { sceKernelAvailableDirectMemorySize(from, to, PAGE, &mut at, &mut n) } < 0 || n == 0 { return 0 }
    *left -= 1;
    n + free_between(from, at, left) + free_between(at + n, to, left)
}
pub fn memory_left() -> String {
    let all = free_between(0, orbis::direct_memory(), &mut 200);
    format!("memory: {} MiB free, the largest block {} MiB", all >> 20, free_memory() >> 20)
}
/// Android's numbers for the names. Six cores belong to the application.
extern "C" fn sysconf(what: c_int) -> c_long {
    match what {
        6 => 100,
        0x27 | 0x28 => PAGE as c_long,
        0x60 | 0x61 => 6,
        0x62 => (orbis::direct_memory() / PAGE) as c_long,
        0x63 => (free_memory() / PAGE) as c_long,
        _ => { orbis::log(&format!("Android code: sysconf({what}) is not known here")); fail(EINVAL) as c_long }
    }
}
unsafe extern "C" fn nanosleep(t: *const [c_long; 2], left: *mut [c_long; 2]) -> c_int { crate::threads::pausing(); match code(sceKernelNanosleep(t, left)) { 0 => 0, e => fail(e) } }
unsafe extern "C" fn gettimeofday(t: *mut [c_long; 2], zone: *mut [c_int; 2]) -> c_int {
    if !zone.is_null() { *zone = [0; 2] }
    if t.is_null() { return 0 }
    match code(sceKernelGettimeofday(t)) { 0 => 0, e => fail(e) }
}

pub fn now_tv() -> [c_long; 2] { let mut t = [0; 2]; unsafe { sceKernelGettimeofday(&mut t); } t }

pub fn symbol(name: &str) -> Option<usize> {
    crate::bionic::table! { name;
        "mmap" => mmap, "munmap" => munmap, "mprotect" => mprotect, "madvise" => madvise, "mremap" => mremap,
        "mlock" => nothing_to_do, "msync" => msync,
        "sysconf" => sysconf, "nanosleep" => nanosleep, "gettimeofday" => gettimeofday,
    }
}

/// The checks of mapped files. They run at every start on the console, since dup() behaves differently there.
pub fn check_mapped_files() -> Result<usize, alloc::string::String> {
    let mut done = 0;
    macro_rules! want { ($what:literal, $e:expr) => { if !$e { return Err($what.into()) } done += 1; } }
    unsafe {
        orbis::make_dir(c"/data/rostation/root");
        want!("a file mapped for writing", files::mapping_works(|n, fd| mmap(0, n, 3, 1, fd, 0) as usize, |p, n| munmap(p, n) == 0));
        want!("a file mapped before it may be written", files::mapping_works(|n, fd| { let p = mmap(0, n, 1, 1, fd, 0) as usize; if mprotect(p, n, 3) == 0 { p } else { usize::MAX } }, |p, n| munmap(p, n) == 0));
        want!("mappings that outlive their file number", files::closed_mapping_works(|n, fd| mmap(0, n, 3, 1, fd, 0) as usize, |p, n| munmap(p, n) == 0));
        want!("64 MiB through a mapping", files::large_mapping_works(|n, fd| mmap(0, n, 3, 1, fd, 0) as usize, |p, n| msync(p, n, 4) == 0, |p, n| munmap(p, n) == 0));
    }
    Ok(done)
}
pub fn selftest() -> Result<usize, String> {
    const M: usize = 1 << 20;
    const NEW: c_int = 0x22;
    let before = free_memory();
    let mut done = 0;
    macro_rules! want { ($n:literal, $e:expr) => { if !$e { return Err($n.into()) } done += 1; } }
    unsafe {
        let whole = |p: usize, n: usize, v: u8| core::slice::from_raw_parts(p as *const u8, n).iter().all(|b| *b == v);
        let p = mmap(0, 4 * M, 3, NEW, -1, 0) as usize;
        want!("mmap", p != usize::MAX && whole(p, 4 * M, 0));
        ptr::write_bytes(p as *mut u8, 7, 4 * M);
        want!("munmap of the middle", munmap(p + M, M) == 0 && whole(p, M, 7) && whole(p + 2 * M, 2 * M, 7));
        want!("madvise", madvise(p, PAGE, 4) == 0 && whole(p, PAGE, 0) && whole(p + PAGE, M - PAGE, 7));
        want!("mprotect to read-only and back", mprotect(p, M, 1) == 0 && whole(p + PAGE, PAGE, 7) && mprotect(p, M, 3) == 0);
        let q = mremap(p + 2 * M, 2 * M, 3 * M, 1) as usize;
        want!("mremap", q != usize::MAX && whole(q, 2 * M, 7) && whole(q + 2 * M, M, 0));
        want!("munmap", munmap(p, M) == 0 && munmap(q, 3 * M) == 0);
        // How allocators work: take many addresses, then add memory to parts of them.
        let r = mmap(0, 1 << 30, 0, NEW | 0x4000, -1, 0) as usize;
        want!("mmap without access", r != usize::MAX);
        want!("mprotect adds memory", mprotect(r + 64 * M, 2 * M, 3) == 0 && whole(r + 64 * M, 2 * M, 0));
        ptr::write_bytes((r + 64 * M) as *mut u8, 9, 2 * M);
        want!("mmap at a fixed address", mmap(r + 65 * M, M, 3, NEW | FIXED, -1, 0) as usize == r + 65 * M && whole(r + 64 * M, M, 9) && whole(r + 65 * M, M, 0));
        want!("mmap takes memory away", mmap(r + 64 * M, M, 0, NEW | FIXED, -1, 0) as usize == r + 64 * M);
        want!("munmap of everything", munmap(r, 1 << 30) == 0);
        let r = mmap(0, 40 << 30, 0, NEW | 0x4000, -1, 0) as usize;
        want!("40 GiB of addresses", r != usize::MAX && mprotect(r + (39 << 30), M, 3) == 0 && whole(r + (39 << 30), M, 0) && munmap(r, 40 << 30) == 0);
        want!("memory given back", free_memory() == before);
        done += check_mapped_files()?;
        want!("sysconf", sysconf(0x27) == 0x4000 && sysconf(0x63) > 0);
        let (mut a, mut b) = ([0; 2], [0; 2]);
        gettimeofday(&mut a, ptr::null_mut()); let s = nanosleep(&[0, 20_000_000], ptr::null_mut()); gettimeofday(&mut b, ptr::null_mut());
        want!("nanosleep, gettimeofday", s == 0 && a[0] > 1_700_000_000 && (19_000..200_000).contains(&((b[0] - a[0]) * 1_000_000 + b[1] - a[1])));
    }
    Ok(done)
}
