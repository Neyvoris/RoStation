//! Android files on top of PS4 ones.
//!
//! Android code sees its own file tree, kept in /data/rostation/root: `/data/data/x` is
//! `/data/rostation/root/data/data/x`. Paths are cleaned first, so `..` cannot leave the tree.
//! Files of a real Android system, such as `/proc/cpuinfo`, are simply absent.
//! Standard output and error go to the log. The current directory is `/`.
#![allow(clashing_extern_declarations)]
use crate::{memory::now_tv, net, orbis, threads::{android_error, code, fail}};
use alloc::{boxed::Box, format, string::String, vec::Vec};
use core::{ffi::{c_char, c_int, c_long, c_void, CStr}, ptr, sync::atomic::{AtomicU32, Ordering::*}};

type P = *mut c_void;
type S = *const c_char;
extern "C" {
    fn __error() -> *mut c_int;
    fn sceKernelOpen(p: S, flags: c_int, mode: u32) -> c_int;
    fn sceKernelClose(fd: c_int) -> c_int;
    fn sceKernelRead(fd: c_int, p: P, n: usize) -> isize;
    fn sceKernelWrite(fd: c_int, p: *const c_void, n: usize) -> isize;
    fn sceKernelWritev(fd: c_int, v: *const c_void, n: c_int) -> isize;
    #[link_name = "sceKernelPread"] fn k_pread(fd: c_int, p: P, n: usize, at: i64) -> isize;
    fn sceKernelPwrite(fd: c_int, p: *const c_void, n: usize, at: i64) -> isize;
    fn sceKernelLseek(fd: c_int, at: i64, from: c_int) -> i64;
    fn sceKernelStat(p: S, s: *mut Stat) -> c_int;
    fn sceKernelFstat(fd: c_int, s: *mut Stat) -> c_int;
    fn sceKernelMkdir(p: S, mode: u32) -> c_int;
    fn sceKernelRmdir(p: S) -> c_int;
    fn sceKernelUnlink(p: S) -> c_int;
    fn sceKernelRename(a: S, b: S) -> c_int;
    fn sceKernelFsync(fd: c_int) -> c_int;
    fn sceKernelFtruncate(fd: c_int, n: i64) -> c_int;
    fn sceKernelFchmod(fd: c_int, mode: u32) -> c_int;
    fn sceKernelGetdents(fd: c_int, p: *mut u8, n: c_int) -> c_int;
    fn sceKernelUtimes(p: S, t: *const [c_long; 4]) -> c_int;
    fn sceKernelFcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    #[link_name = "dup"] fn k_dup(fd: c_int) -> c_int;
    #[link_name = "pipe"] fn k_pipe(fd: *mut c_int) -> c_int;
    #[link_name = "malloc"] fn c_malloc(n: usize) -> *mut u8;
    #[link_name = "fopen"] fn c_fopen(p: S, m: S) -> P;
    #[link_name = "fdopen"] fn c_fdopen(fd: c_int, m: S) -> P;
    #[link_name = "fclose"] fn c_fclose(f: P) -> c_int;
    #[link_name = "fflush"] fn c_fflush(f: P) -> c_int;
    #[link_name = "fread"] fn c_fread(p: P, s: usize, n: usize, f: P) -> usize;
    #[link_name = "fwrite"] fn c_fwrite(p: *const c_void, s: usize, n: usize, f: P) -> usize;
    #[link_name = "fgetc"] fn c_fgetc(f: P) -> c_int;
    #[link_name = "ungetc"] fn c_ungetc(c: c_int, f: P) -> c_int;
    #[link_name = "fgets"] fn c_fgets(p: *mut c_char, n: c_int, f: P) -> *mut c_char;
    #[link_name = "fseeko"] fn c_fseek(f: P, at: i64, from: c_int) -> c_int;
    #[link_name = "ftello"] fn c_ftell(f: P) -> i64;
    #[link_name = "feof"] fn c_feof(f: P) -> c_int;
    #[link_name = "ferror"] fn c_ferror(f: P) -> c_int;
    #[link_name = "clearerr"] fn c_clearerr(f: P);
    #[link_name = "fileno"] fn c_fileno(f: P) -> c_int;
    #[link_name = "setvbuf"] fn c_setvbuf(f: P, b: *mut c_char, m: c_int, n: usize) -> c_int;
    // native/varargs.c
    fn rs_fprintf(f: P, s: S, ...) -> c_int;
    fn rs_printf(s: S, ...) -> c_int;
    fn rs_fscanf(f: P, s: S, ...) -> c_int;
    fn rs_vfprintf(f: P, s: S, a: P) -> c_int;
    fn vasprintf(o: *mut *mut c_char, s: S, a: P) -> c_int;
}

#[repr(C)] #[derive(Clone, Copy)]
struct Stat { dev: u32, ino: u32, mode: u16, nlink: u16, uid: u32, gid: u32, rdev: u32, times: [c_long; 6], size: i64, blocks: i64, blksize: u32, _flags: u32, _gen: u32, _spare: u32, _birth: [c_long; 2], _more: [u64; 4] }
const _: () = assert!(core::mem::offset_of!(Stat, size) == 72 && core::mem::offset_of!(Stat, _birth) == 104);
#[repr(C)]
struct AndroidStat { dev: u64, ino: u64, nlink: u64, mode: u32, uid: u32, gid: u32, _pad: u32, rdev: u64, size: i64, blksize: i64, blocks: i64, times: [c_long; 6], _more: [u64; 3] }
const _: () = assert!(core::mem::size_of::<AndroidStat>() == 144);

const ROOT: &str = "/data/rostation/root";
/// `/a/./b//../c` becomes `/a/c`.
fn clean(p: &[u8]) -> Vec<u8> {
    let mut out: Vec<&[u8]> = Vec::new();
    for part in p.split(|c| *c == b'/') { match part { b"" | b"." => {} b".." => { out.pop(); } _ => out.push(part) } }
    let mut s = Vec::new();
    for part in out { s.push(b'/'); s.extend_from_slice(part) }
    if s.is_empty() { s.push(b'/') }
    s
}
/// The PS4 path of an Android path, ending with 0.
unsafe fn path(p: S) -> Result<Vec<u8>, c_int> {
    if p.is_null() { return Err(14) }
    let p = CStr::from_ptr(p).to_bytes();
    if p.is_empty() { return Err(2) }
    let p = clean(p);
    let mut out = match &p[..] { b"/dev/null" | b"/dev/zero" | b"/dev/random" | b"/dev/urandom" => Vec::new(), _ => Vec::from(ROOT.as_bytes()) };
    out.extend_from_slice(&p);
    if out.len() > 1023 { return Err(36) }
    out.push(0);
    Ok(out)
}
fn int(r: Result<c_int, c_int>) -> c_int { r.unwrap_or_else(fail) }
fn done(r: c_int) -> c_int { if r < 0 { fail(code(r)) } else { r } }
fn long(r: isize) -> isize { if r < 0 { fail(code(r as c_int)) as isize } else { r } }
unsafe fn with(p: S, f: impl FnOnce(S) -> c_int) -> c_int { int(path(p).map(|p| done(f(p.as_ptr().cast())))) }
/// The C library here leaves a PS4 error number behind.
unsafe fn translate() { *__error() = android_error(*__error()) }

/// Files the client looked for and did not get. The first ones are the most telling.
unsafe fn missing(p: S, e: c_int) {
    static N: AtomicU32 = AtomicU32::new(0);
    if !p.is_null() && N.fetch_add(1, Relaxed) < 200 { orbis::log(&format!("Android code: open({}) failed with {e}", CStr::from_ptr(p).to_string_lossy())) }
}

/// The client's patch cache is found full of zeros after every run. Everything done to that file goes to the log,
/// until the step that loses its contents is known.
struct Watched { fd: c_int, writes: u32, bytes: usize, zeros: usize, reads: u32, got: usize }
static WATCHED: net::Locked<Vec<Watched>> = net::Locked::new(Vec::new());
static WATCHING: AtomicU32 = AtomicU32::new(0);
static WATCH_LINES: AtomicU32 = AtomicU32::new(0);
unsafe fn watched_name(p: S) -> bool { !p.is_null() && CStr::from_ptr(p).to_bytes().windows(18).any(|w| w == b"UniversalApp_cache") }
fn watch_say(s: &str) { if WATCH_LINES.fetch_add(1, Relaxed) < 150 { orbis::log(&format!("cache file: {s}")) } }
unsafe fn watch_open(p: S, fd: c_int, how: &str) {
    if !watched_name(p) { return }
    watch_say(&format!("open {} ({how}) gave {fd}, size {}", CStr::from_ptr(p).to_string_lossy(), size_of(fd)));
    if fd >= 0 { WATCHED.with(|w| w.push(Watched { fd, writes: 0, bytes: 0, zeros: 0, reads: 0, got: 0 })); WATCHING.fetch_add(1, SeqCst); }
}
unsafe fn size_of(fd: c_int) -> i64 { let mut s: Stat = core::mem::zeroed(); if fd >= 0 && sceKernelFstat(fd, &mut s) >= 0 { s.size } else { -1 } }
unsafe fn watch_data(fd: c_int, p: *const c_void, asked: usize, r: isize, at: i64, write: bool) {
    if WATCHING.load(Relaxed) == 0 { return }
    let n = r.max(0) as usize;
    let first = WATCHED.with(|w| { let w = w.iter_mut().find(|w| w.fd == fd)?;
        let b = core::slice::from_raw_parts(p.cast::<u8>(), n);
        let empty = n > 0 && b.iter().all(|b| *b == 0);
        if write { w.writes += 1; w.bytes += n; if empty { w.zeros += n } } else { w.reads += 1; w.got += n }
        Some(((if write { w.writes } else { w.reads }) <= 4 || r != asked as isize, empty, Vec::from(&b[..n.min(8)]))) });
    if let Some((true, empty, b)) = first { watch_say(&format!("{} {fd}: {asked} bytes at {at} gave {r}, starts with {b:02x?}, all zeros: {empty}", if write { "write" } else { "read" })) }
}
pub unsafe fn watch_step(fd: c_int, what: &str, a: i64, b: i64, r: i64) {
    if WATCHING.load(Relaxed) != 0 && WATCHED.with(|w| w.iter().any(|w| w.fd == fd)) { watch_say(&format!("{what} {fd} ({a}, {b}) gave {r}, size {}", size_of(fd))) }
}
unsafe fn watch_close(fd: c_int) {
    if WATCHING.load(Relaxed) == 0 { return }
    let Some(w) = WATCHED.with(|w| w.iter().position(|w| w.fd == fd).map(|i| w.swap_remove(i))) else { return };
    WATCHING.fetch_sub(1, SeqCst);
    watch_say(&format!("close {fd}: {} writes, {} bytes, {} of them in writes of only zeros; {} reads, {} bytes; size {}", w.writes, w.bytes, w.zeros, w.reads, w.got, size_of(fd)));
}
/// What the file holds now, read past the client.
unsafe fn watch_file(p: S, when: &str) {
    if !watched_name(p) { return }
    let fd = with(p, |p| sceKernelOpen(p, 0, 0));
    if fd < 0 { return watch_say(&format!("{when}: {} is not there", CStr::from_ptr(p).to_string_lossy())) }
    let size = size_of(fd);
    let mut full = 0;
    let mut b = [0u8; 64];
    for i in 0..16 { if k_pread(fd, b.as_mut_ptr().cast(), 64, size / 16 * i) > 0 && b != [0; 64] { full += 1 } }
    sceKernelClose(fd);
    watch_say(&format!("{when}: {} has {size} bytes, data in {full} of 16 places", CStr::from_ptr(p).to_string_lossy()));
}

const FLAGS: [(c_int, c_int); 9] = [(0x40, 0x200), (0x80, 0x800), (0x200, 0x400), (0x400, 8), (0x800, 4), (0x10000, 0x20000), (0x20000, 0x100), (0x80000, 0x100000), (0x101000, 0x80)];
fn to_ps4(f: c_int) -> c_int { FLAGS.iter().filter(|(a, _)| f & a == *a).fold(f & 3, |v, (_, b)| v | b) }
fn to_android(f: c_int) -> c_int { FLAGS.iter().filter(|(_, b)| f & b == *b).fold(f & 3, |v, (a, _)| v | a) }
unsafe extern "C" fn open(p: S, flags: c_int, mode: u32) -> c_int {
    let r = with(p, |p| sceKernelOpen(p, to_ps4(flags), mode));
    if r < 0 { missing(p, *__error()) } else { crate::memory::save_file(r) }
    let e = *__error();
    watch_open(p, r, &format!("flags {flags:#x}"));
    *__error() = e;
    r
}
pub unsafe extern "C" fn close(fd: c_int) -> c_int { watch_close(fd); net::closed(fd); if crate::memory::keep_open(fd) { return 0 } done(sceKernelClose(fd)) }
pub unsafe extern "C" fn read(fd: c_int, p: P, n: usize) -> isize { if let Some(r) = net::read(fd, p, n) { return r } let r = long(sceKernelRead(fd, p, n)); watch_data(fd, p, n, r, -1, false); net::moved(fd, false, r); net::touched(fd, false); r }
pub unsafe extern "C" fn write(fd: c_int, p: *const c_void, n: usize) -> isize { if let Some(r) = net::write(fd, p, n) { return r } if (1..=2).contains(&fd) { say(p.cast(), n); return n as isize } let r = long(write_all(fd, p, n)); watch_data(fd, p, n, r, -1, true); net::moved(fd, true, r); if r < 0 || (r as usize) < n as usize || !net::is_socket(fd) { net::touched(fd, true) } r }
/// Large writes go in parts. The 62 MiB patch cache arrived as zeros, and the log shall tell whether it was given as zeros.
unsafe fn write_all(fd: c_int, p: *const c_void, n: usize) -> isize {
    const PART: usize = 1 << 20;
    if n <= 4 * PART { return sceKernelWrite(fd, p, n) }
    let b = core::slice::from_raw_parts(p.cast::<u8>(), n);
    orbis::log(&format!("files: writing {} MiB, starts with {:02x?}, {} zeros in the first 4096", n >> 20, &b[..8], b[..4096].iter().filter(|b| **b == 0).count()));
    let mut at = 0;
    while at < n {
        let r = sceKernelWrite(fd, p.cast::<u8>().add(at).cast(), PART.min(n - at));
        if r <= 0 { return if at > 0 { at as isize } else { r } }
        at += r as usize;
    }
    at as isize
}
unsafe extern "C" fn writev(fd: c_int, v: *const c_void, n: c_int) -> isize { 
    let parts = core::slice::from_raw_parts(v.cast::<[usize; 2]>(), n.max(0) as usize);
    if parts.iter().map(|p| p[1]).sum::<usize>() > 4 << 20 {
        let mut all = 0;
        for p in parts { let r = write(fd, p[0] as *const c_void, p[1]); if r < 0 { return if all > 0 { all } else { r } } all += r; if (r as usize) < p[1] { break } }
        return all;
    }
    let r = long(sceKernelWritev(fd, v, n)); watch_step(fd, "writev", n as i64, 0, r as i64); net::moved(fd, true, r); if r < 0 || (r as usize) < n as usize || !net::is_socket(fd) { net::touched(fd, true) } r }
unsafe extern "C" fn pread(fd: c_int, p: P, n: usize, at: i64) -> isize { let r = long(k_pread(fd, p, n, at)); watch_data(fd, p, n, r, at, false); r }
unsafe extern "C" fn pwrite(fd: c_int, p: *const c_void, n: usize, at: i64) -> isize { if n > 4 << 20 { orbis::log(&format!("files: pwrite of {} MiB at {at}, starts with {:02x?}", n >> 20, core::slice::from_raw_parts(p.cast::<u8>(), 8))) } let r = long(sceKernelPwrite(fd, p, n, at)); watch_data(fd, p, n, r, at, true); r }
unsafe extern "C" fn lseek(fd: c_int, at: i64, from: c_int) -> i64 { let r = long(sceKernelLseek(fd, at, from) as isize) as i64; watch_step(fd, "lseek", at, from as i64, r); r }
unsafe fn fits(n: usize, cap: usize) { crate::bionic::check(n <= cap, "read or write") }
unsafe extern "C" fn read_chk(fd: c_int, p: P, n: usize, cap: usize) -> isize { fits(n, cap); read(fd, p, n) }
unsafe extern "C" fn write_chk(fd: c_int, p: *const c_void, n: usize, cap: usize) -> isize { fits(n, cap); write(fd, p, n) }
unsafe extern "C" fn pread_chk(fd: c_int, p: P, n: usize, at: i64, cap: usize) -> isize { fits(n, cap); pread(fd, p, n, at) }
unsafe extern "C" fn pipe(fd: *mut c_int) -> c_int { let r = k_pipe(fd); if r < 0 { translate() } r }
unsafe extern "C" fn fsync(fd: c_int) -> c_int { crate::memory::save_file(fd); done(sceKernelFsync(fd)) }
unsafe extern "C" fn ftruncate(fd: c_int, n: i64) -> c_int { let r = done(sceKernelFtruncate(fd, n)); watch_step(fd, "ftruncate", n, 0, r as i64); r }
unsafe extern "C" fn fchmod(fd: c_int, m: u32) -> c_int { done(sceKernelFchmod(fd, m)) }
/// Makes the file long enough. The space itself is not promised here.
unsafe extern "C" fn fallocate(fd: c_int, at: i64, n: i64) -> c_int {
    if at < 0 || n <= 0 { return 22 }
    let mut s: Stat = core::mem::zeroed();
    let mut r = sceKernelFstat(fd, &mut s);
    if r >= 0 && s.size < at + n { r = sceKernelFtruncate(fd, at + n) }
    watch_step(fd, "posix_fallocate", at, n, r as i64);
    code(r)
}
pub unsafe extern "C" fn fcntl(fd: c_int, cmd: c_int, arg: usize) -> c_int {
    match cmd {
        // The console refuses F_SETFL on a socket, and the client then gives up before it connects.
        3 | 4 if net::is_socket(fd) => net::waiting(fd, (cmd == 4).then_some(arg & 0x800 != 0)),
        0..=2 => done(sceKernelFcntl(fd, cmd, arg)),
        3 => { let r = done(sceKernelFcntl(fd, 3, 0usize)); if r < 0 { r } else { to_android(r) } }
        4 => { let r = done(sceKernelFcntl(fd, 4, to_ps4(arg as c_int) as usize)); if r < 0 { static SAID: AtomicU32 = AtomicU32::new(0); if SAID.fetch_add(1, Relaxed) < 5 { orbis::log(&format!("Android code: fcntl({fd}, F_SETFL, {arg:#x}) failed with {}", *__error())) } } r }
        // Record locks only work between processes, and there is one.
        5 => { *(arg as *mut i16) = 2; 0 }
        6 | 7 => 0,
        1030 => done(sceKernelFcntl(fd, 17, arg)),
        _ => { orbis::log(&format!("Android code: fcntl command {cmd} is not known here")); fail(22) }
    }
}

unsafe fn convert(r: c_int, s: &Stat, o: *mut AndroidStat) -> c_int {
    if r < 0 { return fail(code(r)) }
    *o = AndroidStat { dev: s.dev as u64, ino: s.ino as u64, nlink: s.nlink as u64, mode: s.mode as u32, uid: s.uid, gid: s.gid, _pad: 0, rdev: s.rdev as u64,
        size: s.size, blksize: s.blksize as i64, blocks: s.blocks, times: s.times, _more: [0; 3] };
    0
}
/// Which file this is, and its length.
pub unsafe fn identity(fd: c_int) -> Option<((u32, u32), i64)> { let mut s: Stat = core::mem::zeroed(); if sceKernelFstat(fd, &mut s) < 0 { None } else { Some(((s.dev, s.ino), s.size)) } }
unsafe extern "C" fn stat(p: S, o: *mut AndroidStat) -> c_int { let mut s: Stat = core::mem::zeroed(); int(path(p).map(|p| convert(sceKernelStat(p.as_ptr().cast(), &mut s), &s, o))) }
unsafe extern "C" fn fstat(fd: c_int, o: *mut AndroidStat) -> c_int { let mut s: Stat = core::mem::zeroed(); convert(sceKernelFstat(fd, &mut s), &s, o) }
/// What RoStation lets the client keep on the disk. The PS4 refuses to say how much is free (`_fstatfs` gives
/// error 1), and without an answer the client treats its storage as unusable. So this is a limit set here, like
/// Android's own per-app one, not a measurement; when the disk itself is full, writing fails as usual.
const QUOTA: u64 = 4 << 30;
unsafe fn used(dir: &str, deep: u32) -> u64 {
    let Ok(p) = alloc::ffi::CString::new(dir) else { return 0 };
    let d = opendir(p.as_ptr());
    if d.is_null() { return 0 }
    let mut all = 0;
    loop {
        let e = readdir(d);
        if e.is_null() { break }
        let name = CStr::from_ptr(e.cast::<c_char>().add(19)).to_string_lossy();
        if name == "." || name == ".." { continue }
        let path = format!("{dir}/{name}");
        let Ok(p) = alloc::ffi::CString::new(path.as_str()) else { continue };
        let mut s: AndroidStat = core::mem::zeroed();
        if stat(p.as_ptr(), &mut s) < 0 { continue }
        all += if s.mode & 0xf000 == 0x4000 { if deep > 0 { used(&path, deep - 1) } else { 0 } } else { s.size as u64 };
    }
    closedir(d);
    all
}
/// Bytes the client may still write. Counted again at most once a minute.
#[no_mangle] pub unsafe extern "C" fn rs_storage_left() -> u64 {
    static LEFT: net::Locked<(u64, i64)> = net::Locked::new((0, 0));
    LEFT.with(|l| {
        let now = orbis::now_us() as i64;
        if l.1 == 0 || now - l.1 > 60_000_000 {
            let n = used("/data/data/com.roblox.client", 8) + used("/sdcard/Android/data/com.roblox.client", 8);
            if l.1 == 0 { orbis::log(&format!("storage: Roblox uses {} MiB of the {} MiB given to it, counted in {} ms", n >> 20, QUOTA >> 20, (orbis::now_us() as i64 - now) / 1000)) }
            *l = (QUOTA.saturating_sub(n), now);
        }
        l.0
    })
}
/// Android's `struct statvfs`.
unsafe extern "C" fn statvfs(p: S, out: *mut [u64; 14]) -> c_int {
    let mut s: Stat = core::mem::zeroed();
    if with(p, |p| sceKernelStat(p, &mut s)) < 0 { return -1 }
    const BLOCK: u64 = 4096;
    let left = rs_storage_left() / BLOCK;
    *out = [BLOCK, BLOCK, QUOTA / BLOCK, left, left, 1 << 20, 1 << 19, 1 << 19, 0, 0, 255, 0, 0, 0];
    0
}
unsafe extern "C" fn access(p: S, _mode: c_int) -> c_int { let mut s: Stat = core::mem::zeroed(); with(p, |p| sceKernelStat(p, &mut s)) }
unsafe extern "C" fn mkdir(p: S, mode: u32) -> c_int { with(p, |p| sceKernelMkdir(p, mode)) }
unsafe extern "C" fn rmdir(p: S) -> c_int { with(p, |p| sceKernelRmdir(p)) }
unsafe extern "C" fn unlink(p: S) -> c_int { watch_file(p, "unlink"); with(p, |p| sceKernelUnlink(p)) }
unsafe extern "C" fn remove(p: S) -> c_int {
    let mut s: Stat = core::mem::zeroed();
    with(p, |p| { let r = sceKernelStat(p, &mut s); if r < 0 { r } else if s.mode & 0xf000 == 0x4000 { sceKernelRmdir(p) } else { sceKernelUnlink(p) } })
}
unsafe extern "C" fn rename(a: S, b: S) -> c_int {
    watch_file(a, "before rename");
    let r = int(path(b).map(|k| with(a, |a| sceKernelRename(a, k.as_ptr().cast()))));
    let e = *__error();
    watch_file(b, "after rename");
    *__error() = e;
    r
}
unsafe extern "C" fn utimes(p: S, t: *const [c_long; 4]) -> c_int {
    let now = now_tv();
    let own = [now[0], now[1], now[0], now[1]];
    with(p, |p| sceKernelUtimes(p, if t.is_null() { &own } else { t }))
}
unsafe extern "C" fn utime(p: S, t: *const [c_long; 2]) -> c_int { if t.is_null() { utimes(p, ptr::null()) } else { utimes(p, &[(*t)[0], 0, (*t)[1], 0]) } }
/// The tree has no links.
unsafe extern "C" fn readlink(p: S, _o: *mut c_char, _n: usize) -> isize { if access(p, 0) < 0 { -1 } else { fail(22) as isize } }
unsafe extern "C" fn getcwd(o: *mut u8, n: usize) -> *mut u8 {
    let o = if o.is_null() { c_malloc(n.max(2)) } else if n < 2 { fail(34); return ptr::null_mut() } else { o };
    *o = b'/'; *o.add(1) = 0;
    o
}
unsafe extern "C" fn realpath(p: S, o: *mut u8) -> *mut u8 {
    if access(p, 0) < 0 { return ptr::null_mut() }
    let s = clean(CStr::from_ptr(p).to_bytes());
    let o = if o.is_null() { c_malloc(4096) } else { o };
    ptr::copy_nonoverlapping(s.as_ptr(), o, s.len());
    *o.add(s.len()) = 0;
    o
}

struct Dir { fd: c_int, at: usize, len: usize, n: i64, buf: [u8; 4096], out: [u64; 35] }
unsafe extern "C" fn opendir(p: S) -> *mut Dir {
    let fd = with(p, |p| sceKernelOpen(p, 0x20000, 0));
    if fd < 0 { return ptr::null_mut() }
    Box::into_raw(Box::new(Dir { fd, at: 0, len: 0, n: 0, buf: [0; 4096], out: [0; 35] }))
}
unsafe extern "C" fn readdir(d: *mut Dir) -> *mut u64 {
    let d = &mut *d;
    loop {
        if d.at >= d.len {
            let r = sceKernelGetdents(d.fd, d.buf.as_mut_ptr(), 4096);
            if r <= 0 { if r < 0 { fail(code(r)); } return ptr::null_mut() }
            (d.at, d.len) = (0, r as usize);
        }
        let e = &d.buf[d.at..];
        let size = u16::from_le_bytes([e[4], e[5]]) as usize;
        if size < 8 { d.at = d.len; continue }
        let ino = u32::from_le_bytes([e[0], e[1], e[2], e[3]]);
        let (kind, len) = (e[6], e[7] as usize);
        let name = &e[8..8 + len.min(size - 8)];
        d.at += size;
        if ino == 0 && name.is_empty() { continue }
        d.n += 1;
        // u64 inode, i64 position, u16 size, u8 type, name
        let o = d.out.as_mut_ptr().cast::<u8>();
        d.out[0] = ino as u64;
        d.out[1] = d.n as u64;
        o.add(16).cast::<u16>().write(280);
        *o.add(18) = kind;
        ptr::copy_nonoverlapping(name.as_ptr(), o.add(19), name.len());
        *o.add(19 + name.len()) = 0;
        return d.out.as_mut_ptr()
    }
}
unsafe extern "C" fn closedir(d: *mut Dir) -> c_int { let d = Box::from_raw(d); close(d.fd) }

// Streams. `__sF` holds Android's three standard ones, 152 bytes each; others are PS4 streams.
static STD: [u64; 57] = [0; 57];
#[repr(transparent)] struct Shared<T>(T);
unsafe impl<T> Sync for Shared<T> {}
static STDIN: Shared<*const u64> = Shared(&raw const STD as _);
static STDOUT: Shared<*const u64> = Shared(unsafe { (&raw const STD as *const u64).add(19) });
static STDERR: Shared<*const u64> = Shared(unsafe { (&raw const STD as *const u64).add(38) });
static NO_ENV: Shared<*const u64> = Shared(ptr::null());
static ENVIRON: Shared<*const Shared<*const u64>> = Shared(&raw const NO_ENV);
fn is_std(f: P) -> bool { (f as usize).wrapping_sub(&raw const STD as usize) < 456 }

/// Standard output for native/varargs.c and the functions here.
#[no_mangle] unsafe extern "C" fn rs_std_write(p: *const u8, n: usize) { say(p, n) }
#[no_mangle] extern "C" fn rs_is_std(f: P) -> c_int { is_std(f) as c_int }
unsafe fn say(p: *const u8, n: usize) {
    let s = String::from_utf8_lossy(core::slice::from_raw_parts(p, n)).into_owned();
    if !s.trim().is_empty() { orbis::log(&format!("[output] {}", s.trim_end())) }
}

unsafe extern "C" fn fopen(p: S, m: S) -> P {
    let f = match path(p) { Ok(k) => { let f = c_fopen(k.as_ptr().cast(), m); if f.is_null() { translate() } f } Err(e) => { fail(e); ptr::null_mut() } };
    if f.is_null() { missing(p, *__error()) } else { watch_open(p, c_fileno(f), "fopen") }
    f
}
unsafe extern "C" fn fdopen(fd: c_int, m: S) -> P { let f = c_fdopen(fd, m); if f.is_null() { translate() } f }
unsafe extern "C" fn fclose(f: P) -> c_int { if is_std(f) { 0 } else { watch_close(c_fileno(f)); if crate::memory::keep_open(c_fileno(f)) { return c_fflush(f) } c_fclose(f) } }
unsafe extern "C" fn fflush(f: P) -> c_int { if is_std(f) { 0 } else { let r = c_fflush(f); if r != 0 { translate() } r } }
unsafe extern "C" fn fread(p: P, s: usize, n: usize, f: P) -> usize { if is_std(f) { 0 } else { let r = c_fread(p, s, n, f); watch_data(c_fileno(f), p, s * n, (r * s) as isize, -1, false); r } }
unsafe extern "C" fn fread_chk(p: P, s: usize, n: usize, f: P, cap: usize) -> usize { fits(s.saturating_mul(n), cap); fread(p, s, n, f) }
/// As `write_all`, for the C library's files.
unsafe fn fwrite_all(p: *const c_void, s: usize, n: usize, f: P) -> usize {
    let all = s * n;
    let b = core::slice::from_raw_parts(p.cast::<u8>(), all);
    orbis::log(&format!("files: fwrite of {} MiB, starts with {:02x?}, {} zeros in the first 4096", all >> 20, &b[..8], b[..4096].iter().filter(|b| **b == 0).count()));
    let mut at = 0;
    while at < all {
        let r = c_fwrite(p.cast::<u8>().add(at).cast(), 1, (1 << 20).min(all - at), f);
        if r == 0 { break }
        at += r;
    }
    at / s
}
pub unsafe extern "C" fn fwrite(p: *const c_void, s: usize, n: usize, f: P) -> usize { if is_std(f) { say(p.cast(), s * n); return n } let r = if s.saturating_mul(n) > 4 << 20 { fwrite_all(p, s, n, f) } else { c_fwrite(p, s, n, f) }; watch_data(c_fileno(f), p, s * n, (r * s) as isize, -1, true); if r < n { translate() } r }
unsafe extern "C" fn fwrite_chk(p: *const c_void, s: usize, n: usize, f: P, cap: usize) -> usize { fits(s.saturating_mul(n), cap); fwrite(p, s, n, f) }
pub unsafe extern "C" fn fgetc(f: P) -> c_int { if is_std(f) { -1 } else { c_fgetc(f) } }
pub unsafe extern "C" fn ungetc(c: c_int, f: P) -> c_int { if is_std(f) { -1 } else { c_ungetc(c, f) } }
unsafe extern "C" fn fgets(p: *mut c_char, n: c_int, f: P) -> *mut c_char { if is_std(f) { ptr::null_mut() } else { c_fgets(p, n, f) } }
unsafe extern "C" fn fputc(c: c_int, f: P) -> c_int { let b = c as u8; if fwrite((&raw const b).cast(), 1, 1, f) == 1 { b as c_int } else { -1 } }
unsafe extern "C" fn fputs(s: S, f: P) -> c_int { let n = CStr::from_ptr(s).count_bytes(); if fwrite(s.cast(), 1, n, f) == n { 1 } else { -1 } }
unsafe extern "C" fn puts(s: S) -> c_int { say(s.cast(), CStr::from_ptr(s).count_bytes()); 1 }
unsafe extern "C" fn fseek(f: P, at: i64, from: c_int) -> c_int { if is_std(f) { return fail(29) } let r = c_fseek(f, at, from); if r < 0 { translate() } r }
unsafe extern "C" fn ftell(f: P) -> i64 { if is_std(f) { return fail(29) as i64 } let r = c_ftell(f); if r < 0 { translate() } r }
unsafe extern "C" fn feof(f: P) -> c_int { if is_std(f) { (f as usize == &raw const STD as usize) as c_int } else { c_feof(f) } }
unsafe extern "C" fn ferror(f: P) -> c_int { if is_std(f) { 0 } else { c_ferror(f) } }
unsafe extern "C" fn clearerr(f: P) { if !is_std(f) { c_clearerr(f) } }
unsafe extern "C" fn fileno(f: P) -> c_int { if is_std(f) { ((f as usize - &raw const STD as usize) / 152) as c_int } else { c_fileno(f) } }
unsafe extern "C" fn setvbuf(f: P, b: *mut c_char, m: c_int, n: usize) -> c_int { if is_std(f) { 0 } else { c_setvbuf(f, b, m, n) } }

extern "C" fn getenv(_n: S) -> S { ptr::null() }

pub fn symbol(name: &str) -> Option<usize> {
    crate::bionic::table! { name;
        "open" => open, "__open_2" => open, "close" => close, "read" => read, "write" => write, "writev" => writev,
        "pread" => pread, "pread64" => pread, "pwrite" => pwrite, "lseek" => lseek, "__read_chk" => read_chk, "__write_chk" => write_chk, "__pread_chk" => pread_chk,
        "pipe" => pipe, "fsync" => fsync, "ftruncate" => ftruncate, "fchmod" => fchmod, "posix_fallocate" => fallocate, "fcntl" => fcntl,
        "stat" => stat, "statvfs" => statvfs, "lstat" => stat, "fstat" => fstat, "access" => access, "mkdir" => mkdir, "rmdir" => rmdir, "unlink" => unlink, "remove" => remove,
        "rename" => rename, "utime" => utime, "utimes" => utimes, "readlink" => readlink, "__readlink_chk" => readlink, "getcwd" => getcwd, "realpath" => realpath,
        "opendir" => opendir, "readdir" => readdir, "closedir" => closedir,
        "__sF" => &raw const STD, "stdin" => &raw const STDIN, "stdout" => &raw const STDOUT, "stderr" => &raw const STDERR,
        "fopen" => fopen, "fdopen" => fdopen, "fclose" => fclose, "fflush" => fflush, "fread" => fread, "__fread_chk" => fread_chk,
        "fwrite" => fwrite, "__fwrite_chk" => fwrite_chk, "fgetc" => fgetc, "getc" => fgetc, "ungetc" => ungetc, "fgets" => fgets, "fputc" => fputc,
        "fputs" => fputs, "puts" => puts, "fseek" => fseek, "fseeko" => fseek, "ftell" => ftell, "ftello" => ftell, "feof" => feof, "ferror" => ferror,
        "clearerr" => clearerr, "fileno" => fileno, "setvbuf" => setvbuf,
        "fprintf" => rs_fprintf, "printf" => rs_printf, "vfprintf" => rs_vfprintf, "fscanf" => rs_fscanf, "vasprintf" => vasprintf,
        "getenv" => getenv, "environ" => &raw const ENVIRON,
    }
}

/// Files that start with zeros: RoStation up to 0.11.3 left the cached patches of the client like that, and the
/// client then stops before its first picture. They are only caches, and the client downloads them again.
pub fn drop_empty_caches() {
    const DIR: &str = "/data/data/com.roblox.client/files";
    unsafe {
        let mut names = Vec::from([String::from("UniversalApp_cache")]);
        let d = opendir(alloc::ffi::CString::new(format!("{DIR}/appData/OTAPatchBackups")).unwrap_or_default().as_ptr());
        if !d.is_null() {
            loop { let e = readdir(d); if e.is_null() { break } names.push(format!("appData/OTAPatchBackups/{}", CStr::from_ptr(e.cast::<c_char>().add(19)).to_string_lossy())) }
            closedir(d);
        }
        for n in names {
            if n.ends_with('.') { continue }
            let Ok(p) = alloc::ffi::CString::new(format!("{DIR}/{n}")) else { continue };
            let fd = with(p.as_ptr(), |p| sceKernelOpen(p, 0, 0));
            if fd < 0 { continue }
            let mut b = [1u8; 64];
            let r = sceKernelRead(fd, b.as_mut_ptr().cast(), 64);
            sceKernelClose(fd);
            if r != 64 || b != [0; 64] { continue }
            let sum = alloc::ffi::CString::new(format!("{DIR}/{n}_checksum")).unwrap_or_default();
            let done = remove(p.as_ptr()) == 0;
            remove(sum.as_ptr());
            orbis::log(&format!("client: the cache {n} is full of zeros, removed: {done}"));
        }
    }
}

/// Whether the client may write to `fd`.
pub unsafe fn writable(fd: c_int) -> bool { let r = sceKernelFcntl(fd, 3, 0usize); r >= 0 && r & 3 == 2 }
/// A second number for an open file, or the error of the last way tried.
static NO_SECOND: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub unsafe fn second(fd: c_int) -> c_int {
    if NO_SECOND.load(Relaxed) { return -1 }
    let e = *__error();
    let mut r = k_dup(fd);
    if r < 0 {
        let first = *__error();
        r = sceKernelFcntl(fd, 0, 0usize); // F_DUPFD
        static SAID: AtomicU32 = AtomicU32::new(0);
        if SAID.fetch_add(1, Relaxed) < 3 { orbis::log(&format!("files: dup({fd}) failed with {first}, fcntl gave {r:#x}")) }
    }
    // A number that does not lead to the same file is of no use.
    if r >= 0 && identity(r).map(|i| i.0) != identity(fd).map(|i| i.0) { orbis::log(&format!("files: the second number {r} for {fd} is not the same file")); sceKernelClose(r); r = -1 }
    *__error() = e;
    r
}
/// Two mappings of a file that is closed at once, with a second number for it and without one.
pub unsafe fn closed_mapping_works(map: impl Fn(usize, c_int) -> usize, unmap: impl Fn(usize, usize) -> bool) -> bool {
    const N: usize = 2 << 14;
    let name = c"/mapped.bin".as_ptr();
    let mut ok = true;
    for alone in [false, true] {
        NO_SECOND.store(alone, Relaxed);
        let fd = open(name, 0x40 | 0x200 | 2, 0o644);
        ok &= fd >= 0 && ftruncate(fd, N as i64) == 0;
        let (p, q) = (map(N, fd), map(N, fd));
        NO_SECOND.store(false, Relaxed);
        ok &= close(fd) == 0;
        if p == usize::MAX || q == usize::MAX { return false }
        *(p as *mut u8) = 3;
        ok &= unmap(p, N);
        *(q as *mut u8).add(20_000) = 4;
        ok &= unmap(q, N);
        let two = open(name, 0, 0);
        for (at, v) in [(0, 3u8), (20_000, 4)] { let mut b = 0u8; ok &= pread(two, (&raw mut b).cast(), 1, at) == 1 && b == v }
        // Nothing stays open: the number is free again.
        ok &= close(two) == 0 && identity(fd).is_none();
        remove(name);
    }
    ok
}
/// As the client writes its patch cache: 64 MiB, mapped, the file closed at once, filled, then renamed.
/// Once for each version, because it writes 64 MiB to the disk.
pub unsafe fn large_mapping_works(map: impl Fn(usize, c_int) -> usize, sync: impl Fn(usize, usize) -> bool, unmap: impl Fn(usize, usize) -> bool) -> bool {
    const N: usize = 64 << 20;
    const WORDS: usize = N / 8;
    let mark = concat!("/mapped-64-", env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast();
    if access(mark, 0) == 0 { return true }
    let (a, b) = (c"/mapped-64.tmp".as_ptr(), c"/mapped-64.bin".as_ptr());
    let value = |i: usize, k: u64| (i as u64 + k).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    // The first word that is wrong in the file, read as any other program would.
    let wrong = |p: S, k: u64| {
        let fd = open(p, 0, 0);
        if fd < 0 { return Some(usize::MAX) }
        let mut part = alloc::vec![0u64; 1 << 17];
        let mut bad = None;
        for at in (0..WORDS).step_by(part.len()) {
            if long(k_pread(fd, part.as_mut_ptr().cast(), part.len() * 8, at as i64 * 8)) != part.len() as isize * 8 { bad = Some(at); break }
            if let Some(i) = part.iter().enumerate().position(|(i, v)| *v != value(at + i, k)) { bad = Some(at + i); break }
        }
        close(fd);
        bad
    };
    let t = orbis::now_us();
    let fd = open(a, 0x40 | 0x200 | 2, 0o644);
    if fd < 0 || fallocate(fd, 0, N as i64) != 0 { close(fd); remove(a); return false }
    let p = map(N, fd);
    close(fd);
    if p == usize::MAX { remove(a); return false }
    let fill = |k| for i in 0..WORDS { *(p as *mut u64).add(i) = value(i, k) };
    fill(0);
    let synced = sync(p, N) && wrong(a, 0).is_none();
    fill(1);
    let renamed = rename(a, b) == 0;
    let ended = unmap(p, N);
    let after = wrong(b, 1);
    remove(a); remove(b);
    let ok = synced && renamed && ended && after.is_none();
    orbis::log(&format!("files: 64 MiB through a mapping: after msync {synced}, rename {renamed}, munmap {ended}, first wrong word at the end {after:?}, {} ms", (orbis::now_us() - t) / 1000));
    if ok { let m = open(mark, 0x40 | 1, 0o644); if m >= 0 { close(m); } }
    ok
}

/// Changes in a mapping reach the file: before it is opened again, from the thread, and at the end; an
/// untouched older mapping does not put its old contents back.
pub unsafe fn mapping_works(map: impl Fn(usize, c_int) -> usize, unmap: impl Fn(usize, usize) -> bool) -> bool {
    const N: usize = 5 << 14;
    let name = c"/mapped.bin".as_ptr();
    let fd = open(name, 0x40 | 0x200 | 2, 0o644);
    if fd < 0 || ftruncate(fd, N as i64 - 100) != 0 { return false }
    let holds = |fd, at: usize, v: u8| { let mut b = 0u8; pread(fd, (&raw mut b).cast(), 1, at as i64) == 1 && b == v };
    let (p, old) = (map(N, fd), map(N, fd));
    if p == usize::MAX || old == usize::MAX { return false }
    ptr::write_bytes(p as *mut u8, 7, N);
    let two = open(name, 0, 0);
    let mut ok = holds(two, 0, 7) && holds(two, N - 101, 7);
    *(p as *mut u8).add(20_000) = 9;
    orbis::sleep_us(1_300_000);
    ok &= holds(two, 20_000, 9);
    *(p as *mut u8) = 5;
    ok &= unmap(p, N) && unmap(old, N) && holds(two, 0, 5) && holds(two, 20_000, 9) && lseek(fd, 0, 2) == N as i64 - 100;
    close(two); close(fd); remove(name);
    ok
}

pub fn selftest() -> Result<usize, String> {
    let mut n = 0;
    macro_rules! want { ($n:literal, $e:expr) => { if !$e { return Err(format!("{}, errno {}", $n, *__error())) } n += 1; } }
    unsafe {
        orbis::make_dir(c"/data/rostation/root");
        let (dir, a, b) = (c"/check/".as_ptr(), c"/check/./a.txt".as_ptr(), c"/x/../check/b.txt".as_ptr());
        remove(a); remove(b); rmdir(dir);
        want!("mkdir", mkdir(dir, 0o755) == 0 && mkdir(dir, 0o755) == -1 && *__error() == 17);
        let fd = open(a, 0x80000 | 0x40 | 0x200 | 2, 0o644);
        want!("open", fd >= 0);
        want!("write, lseek, read", { let mut v = [0u8; 8]; write(fd, c"rostation".as_ptr().cast(), 9) == 9 && lseek(fd, 2, 0) == 2 && read(fd, v.as_mut_ptr().cast(), 8) == 7 && &v == b"station\0" });
        want!("the record of the cache file", {
            let (a, b) = (c"/test-UniversalApp_cache.tmp".as_ptr(), c"/test-UniversalApp_cache".as_ptr());
            let fd = open(a, 0x40 | 0x200 | 2, 0o644);
            let data = [7u8; 256];
            let ok = write(fd, data.as_ptr().cast(), 256) == 256 && WATCHED.with(|w| w.iter().any(|w| w.fd == fd && w.writes == 1 && w.bytes == 256 && w.zeros == 0));
            close(fd);
            ok && rename(a, b) == 0 && unlink(b) == 0 && WATCHING.load(SeqCst) == 0
        });
        want!("pwrite, pread", { let mut v = [0u8; 2]; pwrite(fd, c"RO".as_ptr().cast(), 2, 0) == 2 && pread(fd, v.as_mut_ptr().cast(), 2, 0) == 2 && &v == b"RO" });
        let mut s: AndroidStat = core::mem::zeroed();
        want!("fstat", fstat(fd, &mut s) == 0 && s.size == 9 && s.mode & 0xf000 == 0x8000);
        want!("fcntl", fcntl(fd, 3, 0) & 3 == 2);
        want!("close", close(fd) == 0 && close(fd) == -1 && *__error() == 9);
        want!("open with O_EXCL", open(a, 0xc1, 0o644) == -1 && *__error() == 17);
        want!("rename", rename(a, b) == 0 && access(a, 0) == -1 && *__error() == 2 && access(b, 0) == 0);
        want!("stat of a directory", stat(dir, &mut s) == 0 && s.mode & 0xf000 == 0x4000);
        let d = opendir(dir);
        want!("opendir", !d.is_null());
        let mut found = false;
        loop { let e = readdir(d); if e.is_null() { break } found |= CStr::from_ptr(e.cast::<c_char>().add(19)) == c"b.txt" }
        want!("readdir", closedir(d) == 0 && found);
        let f = fopen(b, c"r+".as_ptr());
        want!("fopen", !f.is_null());
        want!("fgets, fgetc, feof", { let mut v = [0; 4]; !fgets(v.as_mut_ptr(), 4, f).is_null() && CStr::from_ptr(v.as_ptr()) == c"ROs" && fgetc(f) == b't' as c_int && feof(f) == 0 });
        want!("fprintf, ftell, fscanf", { fseek(f, 0, 0); let mut v = 0i32; rs_fprintf(f, c"%d %s".as_ptr(), 42i32, c"ok".as_ptr()) == 5 && ftell(f) == 5 && fseek(f, 0, 0) == 0 && rs_fscanf(f, c"%d".as_ptr(), &mut v) == 1 && v == 42 });
        want!("fclose", fclose(f) == 0);
        want!("realpath", { let mut v = [0u8; 4096]; !realpath(b, v.as_mut_ptr()).is_null() && v.starts_with(b"/check/b.txt\0") });
        want!("paths stay inside", path(c"/../../etc/x".as_ptr()).is_ok_and(|p| p == b"/data/rostation/root/etc/x\0"));
        want!("fopen of a missing file", c_fopen(c"/data/rostation/root/check/none".as_ptr(), c"r".as_ptr()).is_null() && { translate(); *__error() == 2 });
        want!("remove", remove(b) == 0 && remove(dir) == 0 && access(dir, 0) == -1);
        want!("pipe", { let (mut p, mut v) = ([0; 2], [0u8; 2]); pipe(p.as_mut_ptr()) == 0 && write(p[1], c"ab".as_ptr().cast(), 2) == 2 && read(p[0], v.as_mut_ptr().cast(), 2) == 2 && &v == b"ab" && close(p[0]) == 0 && close(p[1]) == 0 });
    }
    Ok(n)
}
