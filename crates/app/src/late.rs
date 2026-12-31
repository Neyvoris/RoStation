//! System functions that are looked up while running, not when the program is loaded.
//!
//! 0.6.0 asked the loader for libSceNet and 24 more names and never reached its first log line.
//! A function that is absent this way costs one log line and an error for the caller, not the start.
use crate::orbis;
use alloc::format;
use core::{ffi::{c_char, c_int, c_void}, ptr, sync::atomic::{AtomicI32, AtomicUsize, Ordering::*}};

#[derive(Clone, Copy, PartialEq)] pub enum Lib { Kernel, Net, Ssl, Http, Audio }
extern "C" {
    fn sceKernelDlsym(h: c_int, n: *const c_char, o: *mut usize) -> c_int;
    fn sceKernelLoadStartModule(p: *const c_char, n: usize, a: *const c_void, f: u32, o: *mut c_void, r: *mut c_int) -> c_int;
}

unsafe fn handle(l: Lib) -> c_int {
    static HANDLES: [AtomicI32; 5] = [const { AtomicI32::new(0) }; 5];
    let h = &HANDLES[l as usize];
    let known = h.load(Acquire);
    if known != 0 { return known }
    let names: &[&core::ffi::CStr] = match l {
        Lib::Kernel => &[c"libkernel.sprx", c"/system/common/lib/libkernel.sprx"],
        Lib::Net => &[c"libSceNet.sprx", c"/system/common/lib/libSceNet.sprx"],
        Lib::Ssl => &[c"libSceSsl.sprx", c"/system/common/lib/libSceSsl.sprx"],
        Lib::Audio => &[c"libSceAudioOut.sprx", c"/system/common/lib/libSceAudioOut.sprx"],
        Lib::Http => &[c"libSceHttp.sprx", c"/system/common/lib/libSceHttp.sprx"],
    };
    let mut r = -1;
    for n in names {
        r = sceKernelLoadStartModule(n.as_ptr(), 0, ptr::null(), 0, ptr::null_mut(), ptr::null_mut());
        orbis::log(&format!("library {}: {r:#x}", n.to_string_lossy()));
        if r > 0 { break }
    }
    // The first module of every PS4 process after the program itself.
    if r <= 0 && l == Lib::Kernel { r = 0x2001 }
    h.store(r, Release);
    r
}

/// The address of `name` (it ends with 0), or 1 when the system does not have it.
pub unsafe fn find(l: Lib, name: &str, cache: &AtomicUsize) -> usize {
    let known = cache.load(Acquire);
    if known != 0 { return known }
    let mut a = 0;
    let h = handle(l);
    let r = if h > 0 { sceKernelDlsym(h, name.as_ptr().cast(), &mut a) } else { h };
    if r < 0 || a == 0 { orbis::log(&format!("system function {} is not available, {r:#x}", &name[..name.len() - 1])); a = 1 }
    // A crash inside the call that follows then shows its name as the last line.
    else { orbis::log(&format!("system function {}: first use", &name[..name.len() - 1])) }
    cache.store(a, Release);
    a
}

/// Declares functions like an `extern` block does. A missing one sets ENOSYS and returns -1.
/// The emulator has no `sceKernelDlsym` for its own libraries, so its build links them as usual.
macro_rules! late { ($lib:ident; $($sys:literal fn $n:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => { $(
    #[cfg(not(feature = "no-gpu-selftest"))]
    #[allow(non_snake_case)]
    unsafe extern "C" fn $n($($a: $t),*) -> $r {
        static AT: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
        match $crate::late::find($crate::late::Lib::$lib, concat!($sys, "\0"), &AT) {
            1 => { $crate::threads::absent(); -1 as $r }
            f => core::mem::transmute::<usize, unsafe extern "C" fn($($t),*) -> $r>(f)($($a),*),
        }
    }
    #[cfg(feature = "no-gpu-selftest")]
    extern "C" { #[link_name = $sys] fn $n($($a: $t),*) -> $r; }
)* } }
pub(crate) use late;
