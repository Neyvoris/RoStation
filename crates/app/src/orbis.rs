//! Thin bindings to the PS4 system libraries, as declared by the OpenOrbis headers.
#![allow(clashing_extern_declarations)]
use alloc::{ffi::CString, format, string::String};
use core::{ffi::{c_char, c_int, c_void}, ptr};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PadData {
    pub buttons: u32, pub left: [u8; 2], pub right: [u8; 2], pub l2: u8, pub r2: u8, _pad: u16,
    _motion: [f32; 10], _touch: [u8; 24], pub connected: u8, pub timestamp: u64, _rest: [u8; 32],
}
const _: () = assert!(core::mem::size_of::<PadData>() == 120);

#[repr(C)]
struct SwVersion { size: usize, text: [u8; 0x1c], version: u32 }

extern "C" {
    fn sceKernelGetSystemSwVersion(v: *mut SwVersion) -> i32;
    fn sceKernelIsNeoMode() -> i32;
    fn sceKernelGetDirectMemorySize() -> usize;
    fn sceKernelAvailableFlexibleMemorySize(out: *mut usize) -> i32;
    fn sceKernelGetProcessTime() -> u64;
    fn sceKernelUsleep(us: u32) -> i32;
    fn sceKernelMmap(a: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64, out: *mut *mut c_void) -> i32;
    fn sceKernelMprotect(a: *const c_void, len: usize, prot: i32) -> i32;
    fn sceKernelMunmap(a: *mut c_void, len: usize) -> i32;
    fn sceKernelDebugOutText(ch: i32, text: *const c_char, ...) -> i32;
    fn sceUserServiceInitialize(p: *const c_void) -> i32;
    fn sceUserServiceGetInitialUser(u: *mut i32) -> i32;
    fn scePadInit() -> i32;
    fn scePadOpen(user: i32, ty: i32, index: i32, p: *const c_void) -> i32;
    fn scePadReadState(h: i32, d: *mut PadData) -> i32;
    fn sceSystemServiceLoadExec(path: *const c_char, argv: *const *const c_char) -> i32;
    fn fread(p: *mut u8, s: usize, n: usize, f: *mut c_void) -> usize;
    fn unlink(p: *const c_char) -> c_int;
    fn mkdir(p: *const c_char, mode: u32) -> c_int;
    fn fopen(p: *const c_char, m: *const c_char) -> *mut c_void;
    fn fwrite(p: *const u8, s: usize, n: usize, f: *mut c_void) -> usize;
    fn fclose(f: *mut c_void) -> c_int;
    fn malloc(n: usize) -> *mut u8;
    fn free(p: *mut u8);
    fn posix_memalign(out: *mut *mut u8, align: usize, n: usize) -> c_int;
}

pub struct Alloc;
unsafe impl core::alloc::GlobalAlloc for Alloc {
    unsafe fn alloc(&self, l: core::alloc::Layout) -> *mut u8 {
        if l.align() <= 16 { return malloc(l.size()) }
        let mut p = ptr::null_mut();
        if posix_memalign(&mut p, l.align(), l.size()) == 0 { p } else { ptr::null_mut() }
    }
    unsafe fn dealloc(&self, p: *mut u8, _l: core::alloc::Layout) { free(p) }
}

const LOG: &core::ffi::CStr = c"/data/rostation/log.txt";

pub fn log_start() { unsafe { mkdir(c"/data/rostation".as_ptr(), 0o777); mkdir(c"/data/rostation/update".as_ptr(), 0o777);
    if read_file::<0x10000>(LOG).is_some_and(|b| b.len() == 0x10000) { append(c"w", b"") }
    append(c"a", b"\n"); } }

unsafe fn append(mode: &core::ffi::CStr, b: &[u8]) {
    let f = fopen(LOG.as_ptr(), mode.as_ptr());
    if !f.is_null() { fwrite(b.as_ptr(), 1, b.len(), f); fclose(f); }
}

/// A whole small file, at most `N` bytes of it.
pub fn read_file<const N: usize>(path: &core::ffi::CStr) -> Option<alloc::vec::Vec<u8>> {
    let mut b = alloc::vec![0; N];
    unsafe {
        let f = fopen(path.as_ptr(), c"r".as_ptr());
        if f.is_null() { return None }
        let n = fread(b.as_mut_ptr(), 1, N, f);
        b.truncate(n);
        fclose(f);
    }
    Some(b)
}
/// A large file in its own memory block, which the caller unmaps.
pub fn map_file(path: &core::ffi::CStr) -> Result<(*mut u8, usize, usize), String> {
    use android_loader::Memory;
    extern "C" { fn fseeko(f: *mut c_void, o: i64, w: c_int) -> c_int; fn ftello(f: *mut c_void) -> i64; }
    unsafe {
        let f = fopen(path.as_ptr(), c"rb".as_ptr());
        if f.is_null() { return Err(String::from("no file")) }
        fseeko(f, 0, 2);
        let n = ftello(f).max(0) as usize;
        fseeko(f, 0, 0);
        let len = (n + 0x3fff) & !0x3fff;
        let r = if n == 0 { Err(String::from("empty file")) } else { Mem.map(len).map_err(|e| format!("no memory for the file, {e:#x}")) };
        let r = r.and_then(|p| {
            let mut got = 0;
            while got < n {
                let k = fread(p.add(got), 1, (n - got).min(4 << 20), f);
                if k == 0 { break }
                got += k;
            }
            if got == n { Ok((p, n, len)) } else { Mem.unmap(p, len); Err(format!("read {got} of {n} bytes")) }
        });
        fclose(f);
        r
    }
}
/// A whole file of any size.
pub fn read_all(path: &core::ffi::CStr) -> Option<alloc::vec::Vec<u8>> {
    let mut all = alloc::vec::Vec::new();
    unsafe {
        let f = fopen(path.as_ptr(), c"rb".as_ptr());
        if f.is_null() { return None }
        let mut b = alloc::vec![0u8; 1 << 16];
        loop { let n = fread(b.as_mut_ptr(), 1, b.len(), f); if n == 0 { break } all.extend_from_slice(&b[..n]) }
        fclose(f);
    }
    Some(all)
}
pub fn exists(path: &core::ffi::CStr) -> bool {
    extern "C" { fn sceKernelOpen(p: *const c_char, f: c_int, m: u32) -> c_int; fn sceKernelClose(fd: c_int) -> c_int; }
    unsafe { let fd = sceKernelOpen(path.as_ptr(), 0, 0); fd >= 0 && { sceKernelClose(fd); true } }
}
pub fn write_file(path: &core::ffi::CStr, b: &[u8]) -> bool {
    unsafe {
        let f = fopen(path.as_ptr(), c"w".as_ptr());
        !f.is_null() && { let n = fwrite(b.as_ptr(), 1, b.len(), f); fclose(f) == 0 && n == b.len() }
    }
}
pub fn rename_file(a: &core::ffi::CStr, b: &core::ffi::CStr) -> i32 {
    extern "C" { fn sceKernelRename(a: *const c_char, b: *const c_char) -> i32; }
    unsafe { sceKernelRename(a.as_ptr(), b.as_ptr()) }
}
/// Copies a whole file. The copy may be started like a program: without that right the system refuses
/// it, and later uploads over it keep the wrong rights. False when anything went wrong.
pub fn copy_file(from: &core::ffi::CStr, to: &core::ffi::CStr) -> bool {
    let mut b = alloc::vec![0u8; 1 << 20];
    unsafe {
        let (i, o) = (fopen(from.as_ptr(), c"rb".as_ptr()), fopen(to.as_ptr(), c"wb".as_ptr()));
        let mut good = !i.is_null() && !o.is_null();
        let mut total = 0;
        while good {
            let n = fread(b.as_mut_ptr(), 1, b.len(), i);
            if n == 0 { break }
            good = fwrite(b.as_ptr(), 1, n, o) == n;
            total += n;
        }
        if good { extern "C" { fn ferror(f: *mut c_void) -> c_int; } good = ferror(i) == 0 && total > 0 }
        if !i.is_null() { fclose(i); }
        extern "C" { fn fileno(f: *mut c_void) -> c_int; fn sceKernelFchmod(fd: c_int, mode: u32) -> c_int; }
        if !o.is_null() { good &= sceKernelFchmod(fileno(o), 0o777) >= 0; good &= fclose(o) == 0 }
        good
    }
}
pub fn make_dir(path: &core::ffi::CStr) { unsafe { mkdir(path.as_ptr(), 0o777); } }
/// Only this program's user may read the file, from before anything is in it.
pub fn write_private(path: &core::ffi::CStr, b: &[u8]) -> bool {
    extern "C" { fn fileno(f: *mut c_void) -> c_int; fn sceKernelFchmod(fd: c_int, mode: u32) -> c_int; }
    unsafe {
        let f = fopen(path.as_ptr(), c"w".as_ptr());
        !f.is_null() && { let m = sceKernelFchmod(fileno(f), 0o600) >= 0; let n = if m { fwrite(b.as_ptr(), 1, b.len(), f) } else { 0 }; fclose(f) == 0 && m && n == b.len() }
    }
}
pub fn remove_file(path: &core::ffi::CStr) { unsafe { unlink(path.as_ptr()); } }
/// Replaces this process with another executable. Returns only when the system refuses.
pub fn load_exec(path: &core::ffi::CStr) -> i32 { unsafe { sceSystemServiceLoadExec(path.as_ptr(), ptr::null()) } }

/// The file is closed after every line, so the last line survives a crash.
/// Lines that wait for the writer below. Before it runs, `log` writes by itself.
static LINES: crate::net::Locked<String> = crate::net::Locked::new(String::new());
static WRITER: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// A thread writes the log from now on. In 0.11.0 one line held a thread of the client for 2.5 s.
pub fn log_in_background() {
    extern "C" fn run(_: *mut u8) -> *mut u8 {
        let mut slow = 0;
        loop {
            sleep_us(10_000);
            let text = LINES.with(core::mem::take);
            if text.is_empty() { continue }
            // Not to the debug output too: on the PS4 one call held this thread for 2.5 s while shaders were compiled.
            let t = now_us();
            unsafe { append(c"a", text.as_bytes()) }
            if now_us() - t > 200_000 && slow < 20 { slow += 1; log(&format!("log: the file took {} ms", (now_us() - t) / 1000)) }
        }
    }
    let mut t = 0;
    if unsafe { crate::pthread_create(&mut t, ptr::null(), run, ptr::null_mut()) } == 0 { WRITER.store(true, core::sync::atomic::Ordering::SeqCst) }
}
/// Waits until everything is written, for a moment at most.
pub fn log_flush() { for _ in 0..100 { if LINES.with(|l| l.is_empty()) { break } sleep_us(10_000) } sleep_us(30_000) }

pub fn log(s: &str) {
    let line = format!("{:>10} ms  {s}\n", now_us() / 1000);
    if WRITER.load(core::sync::atomic::Ordering::SeqCst) { LINES.with(|l| l.push_str(&line)); return }
    unsafe {
        append(c"a", line.as_bytes());
        if let Ok(c) = CString::new(line) { sceKernelDebugOutText(0, c"%s".as_ptr(), c.as_ptr()); }
    }
}

pub fn now_us() -> u64 { unsafe { sceKernelGetProcessTime() } }
pub fn sleep_us(us: u32) { unsafe { sceKernelUsleep(us); } }
pub fn is_pro() -> bool { unsafe { sceKernelIsNeoMode() == 1 } }
pub fn direct_memory() -> usize { unsafe { sceKernelGetDirectMemorySize() } }
pub fn flexible_memory() -> Result<usize, i32> {
    let mut n = 0;
    let r = unsafe { sceKernelAvailableFlexibleMemorySize(&mut n) };
    if r < 0 { Err(r) } else { Ok(n) }
}
pub fn firmware() -> String {
    let mut v = SwVersion { size: core::mem::size_of::<SwVersion>(), text: [0; 0x1c], version: 0 };
    let r = unsafe { sceKernelGetSystemSwVersion(&mut v) };
    if r < 0 { return format!("error {r:#x}") }
    // 0x12008001 means 12.00; the low digits are a build number.
    format!("{:x}.{:02x}", v.version >> 24, v.version >> 16 & 0xff)
}

pub struct Controller(i32);
impl Controller {
    pub fn open() -> Result<Self, (&'static str, i32)> {
        unsafe {
            let prio = 700u32; // default user priority; "already initialised" is not an error here
            sceUserServiceInitialize(&prio as *const u32 as _);
            let mut user = 0;
            let r = sceUserServiceGetInitialUser(&mut user);
            if r < 0 { return Err(("sceUserServiceGetInitialUser", r)) }
            let r = scePadInit();
            if r < 0 { return Err(("scePadInit", r)) }
            let h = scePadOpen(user, 0, 0, ptr::null());
            if h < 0 { Err(("scePadOpen", h)) } else { Ok(Controller(h)) }
        }
    }
    /// `None` when the controller is off or the system menu has the input.
    pub fn read(&self) -> Option<PadData> {
        let mut d: PadData = unsafe { core::mem::zeroed() };
        let r = unsafe { scePadReadState(self.0, &mut d) };
        (r >= 0 && d.connected != 0 && d.buttons & 0x8000_0000 == 0).then_some(d)
    }
}

const RW: i32 = 3;
/// Ordinary (flexible) memory through the documented kernel calls. No privileges are raised.
pub struct Mem;
impl Mem { pub unsafe fn unmap(&mut self, p: *mut u8, len: usize) { sceKernelMunmap(p.cast(), len); } }
impl android_loader::Memory for Mem {
    fn map(&mut self, len: usize) -> Result<*mut u8, i32> {
        let mut p = ptr::null_mut();
        // MAP_PRIVATE | MAP_ANON
        let r = unsafe { sceKernelMmap(ptr::null_mut(), len, RW, 0x1002, -1, 0, &mut p) };
        if r < 0 { Err(r) } else { Ok(p.cast()) }
    }
    unsafe fn protect(&mut self, p: *mut u8, len: usize, prot: android_loader::Prot) -> Result<(), i32> {
        use android_loader::Prot::*;
        let r = sceKernelMprotect(p.cast(), len, match prot { R => 1, RW => 3, RX => 5, RWX => 7 });
        if r < 0 { Err(r) } else { Ok(()) }
    }
}
