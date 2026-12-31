//! UTF-8 to Android's 32-bit characters and back. The PS4 C library has 16-bit ones.
use crate::threads::fail;
use alloc::{format, string::String};
use core::{ffi::{c_char, c_int, c_void}, ptr};

const BAD: usize = usize::MAX;
const MORE: usize = usize::MAX - 1;
/// Android's `mbstate_t` starts with the bytes of an unfinished character.
type State = [u8; 4];
static mut OWN: [State; 4] = [[0; 4]; 4];
unsafe fn state(s: *mut State, i: usize) -> *mut State { if s.is_null() { (&raw mut OWN).cast::<State>().add(i) } else { s } }

unsafe fn decode(o: *mut u32, s: *const u8, n: usize, st: *mut State) -> usize {
    if s.is_null() { *st = [0; 4]; return 0 }
    let mut b = *st;
    let had = b.iter().take_while(|c| **c != 0).count();
    let (mut len, mut used) = (had, 0);
    loop {
        if len > 0 {
            match core::str::from_utf8(&b[..len]) {
                Ok(t) => { let c = t.chars().next().unwrap_or('\0') as u32; if !o.is_null() { *o = c } *st = [0; 4]; return used }
                Err(e) if e.error_len().is_some() => { *st = [0; 4]; fail(84); return BAD }
                Err(_) => {}
            }
        }
        if used == n { *st = b; return MORE }
        let c = *s.add(used);
        used += 1;
        if c == 0 {
            *st = [0; 4];
            if len > 0 { fail(84); return BAD }
            if !o.is_null() { *o = 0 }
            return 0
        }
        b[len] = c;
        len += 1;
    }
}
unsafe extern "C" fn mbrtowc(o: *mut u32, s: *const u8, n: usize, st: *mut State) -> usize { decode(o, s, n, state(st, 0)) }
unsafe extern "C" fn mbrlen(s: *const u8, n: usize, st: *mut State) -> usize { decode(ptr::null_mut(), s, n, state(st, 1)) }
unsafe extern "C" fn mbtowc(o: *mut u32, s: *const u8, n: usize) -> c_int { let mut st = [0; 4]; match decode(o, s, n, &mut st) { BAD => -1, MORE => fail(84), n => n as c_int } }
unsafe extern "C" fn wcrtomb(o: *mut u8, c: u32, _st: *mut State) -> usize {
    if o.is_null() { return 1 }
    let Some(c) = char::from_u32(c) else { fail(84); return BAD };
    let mut b = [0; 4];
    let s = c.encode_utf8(&mut b).as_bytes();
    ptr::copy_nonoverlapping(s.as_ptr(), o, s.len());
    s.len()
}
unsafe extern "C" fn mbsnrtowcs(o: *mut u32, src: *mut *const u8, max: usize, room: usize, st: *mut State) -> usize {
    let st = state(st, 2);
    let (mut s, mut left, mut n) = (*src, max, 0);
    while o.is_null() || n < room {
        let mut c = 0;
        let r = decode(&mut c, s, left, st);
        if r == BAD { if !o.is_null() { *src = s } return BAD }
        if r == MORE { if !o.is_null() { *src = s.add(left) } return n }
        if !o.is_null() { *o.add(n) = c }
        if c == 0 { if !o.is_null() { *src = ptr::null() } return n }
        s = s.add(r); left -= r; n += 1;
    }
    *src = s;
    n
}
unsafe extern "C" fn mbsrtowcs(o: *mut u32, src: *mut *const u8, room: usize, st: *mut State) -> usize { mbsnrtowcs(o, src, usize::MAX >> 1, room, st) }
unsafe extern "C" fn wcsnrtombs(o: *mut u8, src: *mut *const u32, max: usize, room: usize, _st: *mut State) -> usize {
    let (s, mut n) = (*src, 0);
    for i in 0..max {
        let c = *s.add(i);
        let mut b = [0; 4];
        let k = wcrtomb(b.as_mut_ptr(), c, ptr::null_mut());
        if k == BAD { if !o.is_null() { *src = s.add(i) } return BAD }
        if !o.is_null() {
            if n + k > room { *src = s.add(i); return n }
            ptr::copy_nonoverlapping(b.as_ptr(), o.add(n), k);
        }
        if c == 0 { if !o.is_null() { *src = ptr::null() } return n }
        n += k;
    }
    if !o.is_null() { *src = s.add(max) }
    n
}
unsafe extern "C" fn wcscoll_l(a: *const u32, b: *const u32, _l: *mut c_void) -> c_int {
    let mut i = 0;
    loop { let (x, y) = (*a.add(i) as i32, *b.add(i) as i32); if x != y { return if x < y { -1 } else { 1 } } if x == 0 { return 0 } i += 1 }
}
unsafe extern "C" fn wcsxfrm_l(o: *mut u32, s: *const u32, n: usize, _l: *mut c_void) -> usize {
    let mut len = 0;
    while *s.add(len) != 0 { len += 1 }
    if n > 0 { let k = len.min(n - 1); ptr::copy_nonoverlapping(s, o, k); *o.add(k) = 0 }
    len
}
unsafe extern "C" fn getwc(f: *mut c_void) -> u32 {
    let mut st = [0; 4];
    loop {
        let c = crate::files::fgetc(f);
        if c < 0 { return u32::MAX }
        let (b, mut o) = (c as u8, 0);
        match decode(&mut o, &b, 1, &mut st) { MORE => {} BAD => return u32::MAX, _ => return o }
    }
}
unsafe extern "C" fn ungetwc(c: u32, f: *mut c_void) -> u32 {
    let mut b = [0; 4];
    let n = wcrtomb(b.as_mut_ptr(), c, ptr::null_mut());
    if n == BAD { return u32::MAX }
    for x in b[..n].iter().rev() { if crate::files::ungetc(*x as c_int, f) < 0 { return u32::MAX } }
    c
}
unsafe extern "C" fn fputwc(c: u32, f: *mut c_void) -> u32 {
    let mut b = [0u8; 4];
    let n = wcrtomb(b.as_mut_ptr(), c, ptr::null_mut());
    if n == BAD || crate::files::fwrite(b.as_ptr().cast(), 1, n, f) < n { u32::MAX } else { c }
}

/// Android's (Linux's) texts, since its error numbers are not the PS4's.
pub fn error_text(e: c_int) -> &'static core::ffi::CStr {
    match e {
        0 => c"Success", 1 => c"Operation not permitted", 2 => c"No such file or directory", 3 => c"No such process", 4 => c"Interrupted system call", 5 => c"I/O error",
        6 => c"No such device or address", 7 => c"Argument list too long", 9 => c"Bad file descriptor", 10 => c"No child processes", 11 => c"Try again", 12 => c"Out of memory",
        13 => c"Permission denied", 14 => c"Bad address", 16 => c"Device or resource busy", 17 => c"File exists", 18 => c"Cross-device link", 19 => c"No such device",
        20 => c"Not a directory", 21 => c"Is a directory", 22 => c"Invalid argument", 23 => c"File table overflow", 24 => c"Too many open files", 25 => c"Not a typewriter",
        27 => c"File too large", 28 => c"No space left on device", 29 => c"Illegal seek", 30 => c"Read-only file system", 32 => c"Broken pipe",
        33 => c"Math argument out of domain of func", 34 => c"Math result not representable", 35 => c"Resource deadlock would occur", 36 => c"File name too long",
        38 => c"Function not implemented", 39 => c"Directory not empty", 40 => c"Too many symbolic links encountered", 75 => c"Value too large for defined data type",
        84 => c"Illegal byte sequence", 88 => c"Socket operation on non-socket", 90 => c"Message too long", 92 => c"Protocol not available", 93 => c"Protocol not supported",
        95 => c"Operation not supported on transport endpoint", 97 => c"Address family not supported by protocol", 98 => c"Address already in use", 99 => c"Cannot assign requested address",
        100 => c"Network is down", 101 => c"Network is unreachable", 103 => c"Software caused connection abort", 104 => c"Connection reset by peer", 105 => c"No buffer space available",
        106 => c"Transport endpoint is already connected", 107 => c"Transport endpoint is not connected", 110 => c"Connection timed out", 111 => c"Connection refused",
        112 => c"Host is down", 113 => c"No route to host", 114 => c"Operation already in progress", 115 => c"Operation now in progress", 125 => c"Operation canceled",
        _ => c"Unknown error",
    }
}
extern "C" fn strerror(e: c_int) -> *const c_char { error_text(e).as_ptr() }
unsafe extern "C" fn strerror_r(e: c_int, o: *mut u8, n: usize) -> c_int {
    let s = error_text(e).to_bytes();
    if n == 0 { return 34 }
    let k = s.len().min(n - 1);
    ptr::copy_nonoverlapping(s.as_ptr(), o, k);
    *o.add(k) = 0;
    if k < s.len() { 34 } else { 0 }
}
unsafe extern "C" fn gnu_strerror_r(e: c_int, o: *mut u8, n: usize) -> *mut u8 { strerror_r(e, o, n); o }

extern "C" { fn rs_roundl(); fn rs_llroundl(); fn rs_strtold(); fn rs_quad_test() -> c_int; }

pub fn symbol(name: &str) -> Option<usize> {
    crate::bionic::table! { name;
        "mbrtowc" => mbrtowc, "mbrlen" => mbrlen, "mbtowc" => mbtowc, "wcrtomb" => wcrtomb, "mbsnrtowcs" => mbsnrtowcs, "mbsrtowcs" => mbsrtowcs, "wcsnrtombs" => wcsnrtombs,
        "wcscoll_l" => wcscoll_l, "wcsxfrm_l" => wcsxfrm_l, "getwc" => getwc, "ungetwc" => ungetwc, "fputwc" => fputwc,
        "strerror" => strerror, "strerror_r" => strerror_r, "__gnu_strerror_r" => gnu_strerror_r,
        "roundl" => rs_roundl, "llroundl" => rs_llroundl, "strtold_l" => rs_strtold,
    }
}

pub fn selftest() -> Result<usize, String> {
    let mut n = 0;
    macro_rules! want { ($n:literal, $e:expr) => { if !$e { return Err($n.into()) } n += 1; } }
    unsafe {
        let s = "aЖ€😀\0";
        let (mut o, mut p) = ([9u32; 6], s.as_ptr());
        want!("mbsrtowcs", mbsrtowcs(o.as_mut_ptr(), &mut p, 6, ptr::null_mut()) == 4 && p.is_null() && o == ['a' as u32, 0x416, 0x20ac, 0x1f600, 0, 9]);
        let (mut b, mut q) = ([7u8; 12], o.as_ptr());
        want!("wcsnrtombs", wcsnrtombs(b.as_mut_ptr(), &mut q, 6, 12, ptr::null_mut()) == 10 && q.is_null() && &b[..11] == s.as_bytes());
        let (mut st, mut c, e) = ([0; 4], 0, "€");
        want!("mbrtowc in pieces", mbrtowc(&mut c, e.as_ptr(), 1, &mut st) == MORE && mbrtowc(&mut c, e.as_ptr().add(1), 1, &mut st) == MORE && mbrtowc(&mut c, e.as_ptr().add(2), 1, &mut st) == 1 && c == 0x20ac);
        want!("mbrtowc of bad text", mbrtowc(&mut c, [0xff].as_ptr(), 1, &mut st) == BAD);
        want!("strerror_r", { let mut b = [0u8; 8]; strerror_r(110, b.as_mut_ptr(), 8) == 34 && &b == b"Connect\0" });
        let r = rs_quad_test();
        if r != 0 { return Err(format!("128-bit numbers, case {r}")) }
        n += 1;
    }
    Ok(n)
}
