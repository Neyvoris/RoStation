//! C library functions for Android code.
//!
//! Three kinds: names whose PS4 library version has the same binary interface and are passed on
//! as they are; small functions written here because Android's version differs; and nothing else.
//! A function that is known to behave differently and is not adapted yet stays missing on purpose:
//! - `long double` is 128-bit on Android x86-64 and 80-bit here (`roundl`, `llroundl`, `strtold_l`);
//! - `wchar_t` is 32-bit on Android and 16-bit in this C library, so its `wcs*` and `mbs*`
//!   functions cannot be used;
//! - error numbers, `struct stat`, sockets and signals have other layouts or values;
//! - threads are in `threads.rs` memory mappings in `memory.rs`, files in `files.rs`, sockets in `net.rs`,
//!   characters in `text.rs` and the rest in `system.rs`.
#![allow(clashing_extern_declarations)]
use crate::orbis;
use alloc::format;
use core::ffi::{c_char, c_int, c_long, c_void};

/// Android name to address of the function here.
macro_rules! table { ($name:ident; $($n:literal => $f:expr),* $(,)?) => { match $name { $($n => Some($f as *const () as usize),)* _ => None } } }
pub(crate) use table;

macro_rules! same { ($($n:ident)*) => {
    /// Only addresses are needed. Declaring these names would clash with the typed declarations.
    fn passed_on(name: &str) -> Option<usize> { match name { $(stringify!($n) => {
        let p: usize;
        unsafe { core::arch::asm!(concat!("mov {}, qword ptr [rip + ", stringify!($n), "@GOTPCREL]"), out(reg) p, options(nostack, pure, readonly)) }
        Some(p)
    })* _ => None } }
    pub const PASSED_ON: usize = [$(stringify!($n)),*].len();
} }
same! {
    acos acosf asin asinf atan atan2 atan2f atanf cbrt cbrtf ceilf cos cosf cosh coshf erfcf erff exp exp2 exp2f expf expm1
    finitef floorf fmod fmodf frexp frexpf hypotf ldexp ldexpf llround llroundf log log10 log10f log2 log2f logf
    lround lroundf modf modff nan nextafter nextafterf pow powf remainderf remquof round scalbn sin sincos sincosf sinf
    sinh sinhf tan tanf tanh tanhf
    memchr memcmp memcpy memmove memrchr memset strcasecmp strcat strchr strcmp strcpy strcspn strlen strncasecmp
    strncat strncmp strncpy strnlen strpbrk strrchr strspn strstr
    atof atoi atol atoll bsearch isspace ldiv qsort rand snprintf srand sscanf strtod strtof strtol strtoll strtoul strtoull
    tolower vsnprintf vsscanf
    difftime gmtime gmtime_r mktime strftime time
    localtime localtime_r tzset tzname timezone daylight localeconv getopt_long optarg optind setjmp longjmp
    __cxa_thread_atexit_impl __android_log_print
}

extern "C" {
    #[link_name = "strcmp"] fn c_strcmp(a: *const c_char, b: *const c_char) -> c_int;
    #[link_name = "strlen"] fn c_strlen(a: *const c_char) -> usize;
    #[link_name = "strtoll"] fn c_strtoll(s: *const c_char, e: *mut *mut c_char, b: c_int) -> i64;
    #[link_name = "strtoull"] fn c_strtoull(s: *const c_char, e: *mut *mut c_char, b: c_int) -> u64;
    #[link_name = "strftime"] fn c_strftime(o: *mut c_char, n: usize, f: *const c_char, t: *const c_void) -> usize;
    #[link_name = "vsnprintf"] fn c_vsnprintf(o: *mut c_char, n: usize, f: *const c_char, a: *mut c_void) -> c_int;
    #[link_name = "ilogb"] fn c_ilogb(x: f64) -> c_int;
    #[link_name = "towlower"] fn c_towlower(c: u32) -> u32;
    #[link_name = "towupper"] fn c_towupper(c: u32) -> u32;
    fn sceKernelClockGettime(id: c_int, t: *mut [c_long; 2]) -> c_int;
    fn abort() -> !;
}

/// Android's checked functions stop the program when a buffer is too small.
pub unsafe fn check(ok: bool, what: &str) {
    if !ok { orbis::log(&format!("Android code: {what}: buffer overflow prevented, stopping")); abort() }
}
unsafe extern "C" fn memcpy_chk(d: *mut u8, s: *const u8, n: usize, cap: usize) -> *mut u8 { check(n <= cap, "memcpy"); core::ptr::copy_nonoverlapping(s, d, n); d }
unsafe extern "C" fn memmove_chk(d: *mut u8, s: *const u8, n: usize, cap: usize) -> *mut u8 { check(n <= cap, "memmove"); core::ptr::copy(s, d, n); d }
unsafe extern "C" fn memset_chk(d: *mut u8, c: c_int, n: usize, cap: usize) -> *mut u8 { check(n <= cap, "memset"); core::ptr::write_bytes(d, c as u8, n); d }
unsafe extern "C" fn strlen_chk(s: *const c_char, cap: usize) -> usize { let n = c_strlen(s); check(n < cap, "strlen"); n }
unsafe extern "C" fn strcpy_chk(d: *mut c_char, s: *const c_char, cap: usize) -> *mut c_char {
    let n = c_strlen(s) + 1;
    check(n <= cap, "strcpy");
    core::ptr::copy_nonoverlapping(s, d, n);
    d
}
unsafe extern "C" fn strcat_chk(d: *mut c_char, s: *const c_char, cap: usize) -> *mut c_char {
    let (a, b) = (c_strlen(d), c_strlen(s) + 1);
    check(a + b <= cap, "strcat");
    core::ptr::copy_nonoverlapping(s, d.add(a), b);
    d
}
unsafe extern "C" fn strncpy_chk(d: *mut c_char, s: *const c_char, n: usize, cap: usize) -> *mut c_char { strncpy_chk2(d, s, n, cap, usize::MAX) }
unsafe extern "C" fn strncpy_chk2(d: *mut c_char, s: *const c_char, n: usize, cap: usize, from: usize) -> *mut c_char {
    check(n <= cap, "strncpy");
    let mut end = false;
    for i in 0..n {
        if !end { check(i < from, "strncpy source") }
        let c = if end { 0 } else { *s.add(i) };
        end |= c == 0;
        *d.add(i) = c;
    }
    d
}
unsafe extern "C" fn strchr_chk(s: *const c_char, c: c_int, cap: usize) -> *const c_char {
    let mut i = 0;
    loop {
        check(i < cap, "strchr");
        let x = *s.add(i);
        if x == c as c_char { return s.add(i) }
        if x == 0 { return core::ptr::null() }
        i += 1;
    }
}
unsafe extern "C" fn vsnprintf_chk(o: *mut c_char, n: usize, _f: c_int, cap: usize, f: *const c_char, a: *mut c_void) -> c_int { check(n <= cap, "vsnprintf"); c_vsnprintf(o, n, f, a) }
unsafe extern "C" fn vsprintf_chk(o: *mut c_char, _f: c_int, cap: usize, f: *const c_char, a: *mut c_void) -> c_int {
    let n = c_vsnprintf(o, cap.min(i32::MAX as usize), f, a);
    check(n < 0 || (n as usize) < cap, "vsprintf");
    n
}
unsafe fn fd_slot(fd: c_int, set: *mut u64, cap: usize) -> (*mut u64, u64) { check((0..1024).contains(&fd) && cap >= 128, "FD_SET"); (set.add(fd as usize / 64), 1 << (fd % 64)) }
unsafe extern "C" fn fd_set_chk(fd: c_int, set: *mut u64, cap: usize) { let (p, b) = fd_slot(fd, set, cap); *p |= b }
unsafe extern "C" fn fd_clr_chk(fd: c_int, set: *mut u64, cap: usize) { let (p, b) = fd_slot(fd, set, cap); *p &= !b }
unsafe extern "C" fn fd_isset_chk(fd: c_int, set: *const u64, cap: usize) -> c_int { let (p, b) = fd_slot(fd, set as *mut u64, cap); (*p & b != 0) as c_int }
unsafe extern "C" fn stack_chk_fail() -> ! { orbis::log("Android code: stack corruption detected, stopping"); abort() }
/// x86-64 code reads fs:0x28 instead; the PS4 keeps 0 there.
static STACK_GUARD: usize = 0;

/// Android numbers of the clocks on the left.
pub unsafe extern "C" fn clock_gettime(id: c_int, t: *mut [c_long; 2]) -> c_int {
    let own = match id { 0 | 5 => 0, 1 | 4 | 6 | 7 => 4, 2 => 15, 3 => 14, _ => return -1 };
    if sceKernelClockGettime(own, t) < 0 { -1 } else { 0 }
}
unsafe extern "C" fn clock() -> c_long { let mut t = [0; 2]; if clock_gettime(2, &mut t) < 0 { -1 } else { t[0] * 1_000_000 + t[1] / 1000 } }
unsafe extern "C" fn ilogb(x: f64) -> c_int { if x == 0.0 { -c_int::MAX } else if x.is_nan() { c_int::MAX } else { c_ilogb(x) } }

// Android has one locale in practice, "C" with UTF-8. The handle is only passed around.
static LOCALE: u64 = 0;
extern "C" fn new_locale(_m: c_int, _n: *const c_char, _b: *mut c_void) -> *const u64 { &raw const LOCALE }
extern "C" fn use_locale(_l: *mut c_void) -> *const u64 { &raw const LOCALE }
extern "C" fn free_locale(_l: *mut c_void) {}
unsafe extern "C" fn strcoll_l(a: *const c_char, b: *const c_char, _l: *mut c_void) -> c_int { c_strcmp(a, b) }
unsafe extern "C" fn strxfrm_l(d: *mut c_char, s: *const c_char, n: usize, _l: *mut c_void) -> usize {
    let len = c_strlen(s);
    if n > 0 { let k = len.min(n - 1); core::ptr::copy_nonoverlapping(s, d, k); *d.add(k) = 0 }
    len
}
unsafe extern "C" fn strftime_l(o: *mut c_char, n: usize, f: *const c_char, t: *const c_void, _l: *mut c_void) -> usize { c_strftime(o, n, f, t) }
unsafe extern "C" fn strtoll_l(s: *const c_char, e: *mut *mut c_char, b: c_int, _l: *mut c_void) -> i64 { c_strtoll(s, e, b) }
unsafe extern "C" fn strtoull_l(s: *const c_char, e: *mut *mut c_char, b: c_int, _l: *mut c_void) -> u64 { c_strtoull(s, e, b) }

macro_rules! class { ($($n:ident $c:ident)*) => {
    extern "C" { $(fn $c(c: u32) -> c_int;)* }
    $(unsafe extern "C" fn $n(c: u32, _l: *mut c_void) -> c_int { $c(c) })*
} }
class! { alpha iswalpha blank iswblank cntrl iswcntrl digit iswdigit lower iswlower print iswprint punct iswpunct space iswspace upper iswupper xdigit iswxdigit }
unsafe extern "C" fn towlower_l(c: u32, _l: *mut c_void) -> u32 { c_towlower(c) }
unsafe extern "C" fn towupper_l(c: u32, _l: *mut c_void) -> u32 { c_towupper(c) }

// 32-bit characters.
// Volatile, or the optimiser turns the loop into a call to the C library's 16-bit `wcslen`.
unsafe extern "C" fn wcslen(s: *const u32) -> usize { let mut n = 0; while s.add(n).read_volatile() != 0 { n += 1 } n }
unsafe extern "C" fn wmemchr(s: *const u32, c: u32, n: usize) -> *const u32 { (0..n).map(|i| s.add(i)).find(|p| **p == c).unwrap_or(core::ptr::null()) }
unsafe extern "C" fn wmemcmp(a: *const i32, b: *const i32, n: usize) -> c_int {
    (0..n).map(|i| (*a.add(i), *b.add(i))).find(|(x, y)| x != y).map_or(0, |(x, y)| if x < y { -1 } else { 1 })
}
extern "C" fn btowc(c: c_int) -> u32 { if (0..128).contains(&c) { c as u32 } else { u32::MAX } }
extern "C" fn wctob(c: u32) -> c_int { if c < 128 { c as c_int } else { -1 } }
extern "C" fn mb_cur_max() -> usize { 4 }

/// For native/varargs.c.
#[no_mangle]
unsafe extern "C" fn rs_android_log(p: c_int, tag: *const c_char, text: *const c_char) -> c_int { android_runtime::log_write(p, tag, text) }

/// The process is ended by the system without running destructors, as on Android.
extern "C" fn cxa_atexit(_f: *const c_void, _a: *mut c_void, _d: *mut c_void) -> c_int { 0 }
extern "C" fn cxa_finalize(_d: *mut c_void) {}
extern "C" fn page_size() -> c_int { 0x4000 }

pub fn symbol(name: &str) -> Option<usize> {
    table! { name;
        "__memcpy_chk" => memcpy_chk, "__memmove_chk" => memmove_chk, "__memset_chk" => memset_chk, "__strlen_chk" => strlen_chk,
        "__strcpy_chk" => strcpy_chk, "__strcat_chk" => strcat_chk, "__strncpy_chk" => strncpy_chk, "__strncpy_chk2" => strncpy_chk2,
        "__strchr_chk" => strchr_chk, "__vsnprintf_chk" => vsnprintf_chk, "__vsprintf_chk" => vsprintf_chk,
        "__FD_SET_chk" => fd_set_chk, "__FD_CLR_chk" => fd_clr_chk, "__FD_ISSET_chk" => fd_isset_chk,
        "__stack_chk_fail" => stack_chk_fail, "__stack_chk_guard" => &raw const STACK_GUARD,
        "clock_gettime" => clock_gettime, "clock" => clock, "ilogb" => ilogb, "getpagesize" => page_size,
        "newlocale" => new_locale, "uselocale" => use_locale, "freelocale" => free_locale,
        "strcoll_l" => strcoll_l, "strxfrm_l" => strxfrm_l, "strftime_l" => strftime_l, "strtoll_l" => strtoll_l, "strtoull_l" => strtoull_l,
        "iswalpha_l" => alpha, "iswblank_l" => blank, "iswcntrl_l" => cntrl, "iswdigit_l" => digit, "iswlower_l" => lower,
        "iswprint_l" => print, "iswpunct_l" => punct, "iswspace_l" => space, "iswupper_l" => upper, "iswxdigit_l" => xdigit,
        "towlower_l" => towlower_l, "towupper_l" => towupper_l,
        "wcslen" => wcslen, "wmemchr" => wmemchr, "wmemcmp" => wmemcmp, "btowc" => btowc, "wctob" => wctob,
        "__ctype_get_mb_cur_max" => mb_cur_max, "__cxa_atexit" => cxa_atexit, "__cxa_finalize" => cxa_finalize,
    }.or_else(|| passed_on(name)).or_else(|| crate::threads::symbol(name)).or_else(|| crate::memory::symbol(name)).or_else(|| crate::files::symbol(name)).or_else(|| crate::net::symbol(name)).or_else(|| crate::text::symbol(name)).or_else(|| crate::system::symbol(name))
}

/// Calls the functions the way Android code does, through their addresses, and checks known answers.
pub fn selftest() -> Result<usize, alloc::string::String> {
    use core::mem::transmute as t;
    let get = |n: &str| symbol(n).ok_or_else(|| format!("{n} is missing"));
    let mut done = 0;
    macro_rules! want { ($n:literal, $ty:ty, |$f:ident| $e:expr) => { { let $f: $ty = unsafe { t(get($n)?) }; #[allow(unused_unsafe)] if !unsafe { $e } { return Err($n.into()) } done += 1; } } }
    type F1 = extern "C" fn(f64) -> f64;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
    want!("sin", F1, |f| near(f(0.5), 0.479425538604203));
    want!("cos", F1, |f| near(f(0.5), 0.8775825618903728));
    want!("exp", F1, |f| near(f(1.0), core::f64::consts::E));
    want!("log2", F1, |f| f(8.0) == 3.0);
    want!("cbrt", F1, |f| near(f(27.0), 3.0));
    want!("pow", extern "C" fn(f64, f64) -> f64, |f| f(2.0, 10.0) == 1024.0);
    want!("powf", extern "C" fn(f32, f32) -> f32, |f| f(3.0, 2.0) == 9.0);
    want!("floorf", extern "C" fn(f32) -> f32, |f| f(-1.5) == -2.0);
    want!("fmodf", extern "C" fn(f32, f32) -> f32, |f| f(7.5, 2.0) == 1.5);
    want!("ilogb", extern "C" fn(f64) -> c_int, |f| f(0.0) == -c_int::MAX && f(8.0) == 3);
    want!("sincosf", extern "C" fn(f32, *mut f32, *mut f32), |f| { let (mut s, mut c) = (9.0, 9.0); f(0.0, &mut s, &mut c); s == 0.0 && c == 1.0 });
    want!("strtod", extern "C" fn(*const c_char, *mut *mut c_char) -> f64, |f| f(c"2.5e3x".as_ptr(), core::ptr::null_mut()) == 2500.0);
    want!("strtoull_l", extern "C" fn(*const c_char, *mut *mut c_char, c_int, usize) -> u64, |f| f(c"ff".as_ptr(), core::ptr::null_mut(), 16, 0) == 255);
    want!("strstr", extern "C" fn(*const c_char, *const c_char) -> *const c_char, |f| { let s = c"rostation"; f(s.as_ptr(), c"sta".as_ptr()) == s.as_ptr().add(2) });
    want!("__strlen_chk", extern "C" fn(*const c_char, usize) -> usize, |f| f(c"four".as_ptr(), 5) == 4);
    want!("__strncpy_chk2", extern "C" fn(*mut u8, *const c_char, usize, usize, usize) -> *mut u8, |f| { let mut b = [7u8; 6]; f(b.as_mut_ptr(), c"ab".as_ptr(), 5, 6, 3); b == [b'a', b'b', 0, 0, 0, 7] });
    want!("snprintf", unsafe extern "C" fn(*mut u8, usize, *const c_char, ...) -> c_int, |f| { let mut b = [0u8; 32]; let n = f(b.as_mut_ptr(), 32, c"%d %s %.2f %zu".as_ptr(), -5i32, c"ab".as_ptr(), 1.5f64, 7usize); n == 12 && &b[..13] == b"-5 ab 1.50 7\0" });
    want!("sscanf", unsafe extern "C" fn(*const c_char, *const c_char, ...) -> c_int, |f| { let (mut a, mut b) = (0i32, 0f32); f(c"12 0.25".as_ptr(), c"%d %f".as_ptr(), &mut a, &mut b) == 2 && a == 12 && b == 0.25 });
    extern "C" fn cmp(a: *const c_void, b: *const c_void) -> c_int { unsafe { *a.cast::<i32>() - *b.cast::<i32>() } }
    want!("qsort", extern "C" fn(*mut i32, usize, usize, extern "C" fn(*const c_void, *const c_void) -> c_int), |f| { let mut v = [3, 1, 2]; f(v.as_mut_ptr(), 3, 4, cmp); v == [1, 2, 3] });
    want!("gmtime_r", extern "C" fn(*const i64, *mut [i32; 14]) -> *mut c_void, |f| { let mut m = [0; 14]; f(&951_782_400, &mut m); m[5] == 100 && m[4] == 1 && m[3] == 29 }); // 29 Feb 2000
    want!("time", extern "C" fn(*mut i64) -> i64, |f| f(core::ptr::null_mut()) > 1_700_000_000);
    want!("clock_gettime", extern "C" fn(c_int, *mut [c_long; 2]) -> c_int, |f| {
        let (mut a, mut b) = ([0; 2], [0; 2]);
        let r = f(1, &mut a) | { orbis::sleep_us(20_000); f(1, &mut b) };
        let ms = (b[0] - a[0]) * 1000 + (b[1] - a[1]) / 1_000_000;
        r == 0 && (19..200).contains(&ms) && f(99, &mut a) == -1
    });
    want!("clock", extern "C" fn() -> c_long, |f| f() >= 0);
    want!("iswalpha_l", extern "C" fn(u32, usize) -> c_int, |f| f('a' as u32, 0) != 0 && f('1' as u32, 0) == 0 && f(0x416, 0) != 0);
    want!("towupper_l", extern "C" fn(u32, usize) -> u32, |f| f(0x436, 0) == 0x416);
    want!("wcslen", extern "C" fn(*const u32) -> usize, |f| f([1, 2, 3, 0].as_ptr()) == 3);
    want!("wmemcmp", extern "C" fn(*const i32, *const i32, usize) -> c_int, |f| f([1, 2].as_ptr(), [1, 3].as_ptr(), 2) < 0);
    want!("__FD_ISSET_chk", extern "C" fn(c_int, *const u64, usize) -> c_int, |f| { let mut s = [0u64; 16]; fd_set_chk(70, s.as_mut_ptr(), 128); f(70, s.as_ptr(), 128) == 1 && f(71, s.as_ptr(), 128) == 0 });
    Ok(done)
}
