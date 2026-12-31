//! The rest of libandroid and libmediandk that the client library asks for.
//!
//! Working parts: loopers with descriptors, files of the APK, configuration and media format lists.
//! There is no video codec, no hardware buffer and no image reader here: making one fails with the
//! error an Android device gives for something it does not support, and the log says so.
use crate::{cstr, platform, QUEUE};
use alloc::{boxed::Box, format, string::String, vec::Vec, ffi::CString};
use core::{cell::UnsafeCell, ffi::{c_char, c_void, CStr}, ptr, sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, Ordering::*}};

type P = *mut c_void;
type S = *const c_char;

/// A value behind a short lock.
pub(crate) struct Lock<T> { busy: AtomicBool, v: UnsafeCell<T> }
unsafe impl<T: Send> Sync for Lock<T> {}
impl<T> Lock<T> {
    pub const fn new(v: T) -> Self { Self { busy: AtomicBool::new(false), v: UnsafeCell::new(v) } }
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        while self.busy.swap(true, Acquire) { crate::sleep_us(10) }
        let r = f(unsafe { &mut *self.v.get() });
        self.busy.store(false, Release);
        r
    }
}
/// A function of the Android C library, as the client itself would get it.
macro_rules! libc { ($n:literal, fn($($t:ty),*) -> $r:ty) => { crate::resolve($n).map(|f| core::mem::transmute::<usize, unsafe extern "C" fn($($t),*) -> $r>(f)) } }
fn log(s: &str) { (platform().log)(s) }

// Loopers. One for each thread that asks; `ALooper_wake` and other threads are noticed within 2 ms.
type Callback = unsafe extern "C" fn(i32, i32, P) -> i32;
#[derive(Clone, Copy)] struct Fd { fd: i32, ident: i32, events: i32, call: Option<Callback>, data: usize }
pub(crate) struct Looper { refs: AtomicI32, woken: AtomicBool, fds: Lock<Vec<Fd>> }
#[repr(C)] struct PollFd { fd: i32, events: i16, revents: i16 }
static LOOPERS: Lock<Vec<(usize, usize)>> = Lock::new(Vec::new());
/// The looper that the input queue was attached to.
pub(crate) static INPUT: AtomicPtr<Looper> = AtomicPtr::new(ptr::null_mut());
fn thread() -> usize { unsafe { libc!("pthread_self", fn() -> usize).map_or(1, |f| f()) } }

pub(crate) extern "C" fn looper_for_thread() -> *mut Looper {
    let t = thread();
    LOOPERS.with(|l| l.iter().find(|x| x.0 == t).map_or(ptr::null_mut(), |x| x.1 as *mut Looper))
}
pub(crate) extern "C" fn looper_prepare(_opts: i32) -> *mut Looper {
    let old = looper_for_thread();
    if !old.is_null() { return old }
    let l = Box::into_raw(Box::new(Looper { refs: AtomicI32::new(1), woken: AtomicBool::new(false), fds: Lock::new(Vec::new()) }));
    let t = thread();
    LOOPERS.with(|v| v.push((t, l as usize)));
    l
}
extern "C" fn looper_acquire(l: *mut Looper) { unsafe { (*l).refs.fetch_add(1, AcqRel); } }
/// The thread's own reference is never given back, so a looper lives as long as the process.
extern "C" fn looper_release(l: *mut Looper) { unsafe { (*l).refs.fetch_sub(1, AcqRel); } }
extern "C" fn looper_wake(l: *mut Looper) { unsafe { (*l).woken.store(true, Release) } }
unsafe extern "C" fn looper_add(l: *mut Looper, fd: i32, ident: i32, events: i32, call: Option<Callback>, data: P) -> i32 {
    if call.is_none() && ident < 0 { return -1 }
    let new = Fd { fd, ident: if call.is_some() { -2 } else { ident }, events, call, data: data as usize };
    (*l).fds.with(|v| { v.retain(|f| f.fd != fd); v.push(new) });
    1
}
unsafe extern "C" fn looper_remove(l: *mut Looper, fd: i32) -> i32 { (*l).fds.with(|v| { let n = v.len(); v.retain(|f| f.fd != fd); (v.len() != n) as i32 }) }

pub(crate) unsafe extern "C" fn looper_poll(timeout_ms: i32, fd: *mut i32, events: *mut i32, data: *mut P) -> i32 {
    let me = looper_for_thread();
    if me.is_null() { log("[android] ALooper_poll without a looper"); return -4 }
    let give = |f: i32, e: i32, d: usize| {
        if !fd.is_null() { *fd = f }
        if !events.is_null() { *events = e }
        if !data.is_null() { *data = d as P }
    };
    let mut left = timeout_ms as i64 * 1000;
    loop {
        if (*me).woken.swap(false, AcqRel) { return -1 }
        if INPUT.load(Acquire) == me { if let Some(ident) = QUEUE.waiting() { give(-1, 1, 0); return ident } }
        let list = (*me).fds.with(|v| v.clone());
        let step = if timeout_ms >= 0 { left.clamp(0, 2000) } else { 2000 };
        if list.is_empty() { if step > 0 { crate::sleep_us(step.min(500) as u32); left -= step.min(500) } }
        else {
            let mut p: Vec<PollFd> = list.iter().map(|f| PollFd { fd: f.fd, events: (f.events & 1 | (f.events & 2) << 1) as i16, revents: 0 }).collect();
            let Some(poll) = libc!("poll", fn(*mut PollFd, u64, i32) -> i32) else { return -4 };
            if poll(p.as_mut_ptr(), p.len() as u64, (step as i32 + 999) / 1000) < 0 { return -4 }
            left -= step;
            let mut called = false;
            for (f, p) in list.iter().zip(&p) {
                if p.revents == 0 { continue }
                let r = p.revents as i32;
                let e = r & 1 | (r & 4) >> 1 | (r & 0x38) >> 1;
                match f.call {
                    None => { give(f.fd, e, f.data); return f.ident }
                    Some(call) => { called = true; if call(f.fd, e, f.data as P) == 0 { looper_remove(me, f.fd); } }
                }
            }
            if called { return -2 }
        }
        if timeout_ms >= 0 && left <= 0 { return -3 }
    }
}
pub(crate) unsafe extern "C" fn looper_poll_all(ms: i32, fd: *mut i32, events: *mut i32, data: *mut P) -> i32 {
    loop { let r = looper_poll(ms, fd, events, data); if r != -2 { return r } }
}

// Files of the APK. They lie unpacked under this directory of the Android file tree.
const ASSETS: &str = "/data/app/assets/";
static MANAGER: u8 = 0;
pub struct Asset { path: CString, data: Vec<u8>, at: usize }
extern "C" fn manager(_env: P, _m: P) -> P { &raw const MANAGER as P }
unsafe fn open(path: &CStr) -> i32 { libc!("open", fn(S, i32, u32) -> i32).map_or(-1, |f| f(path.as_ptr(), 0, 0)) }
unsafe extern "C" fn asset_open(_m: P, name: S, _mode: i32) -> *mut Asset {
    let name = cstr(name);
    let Ok(path) = CString::new(format!("{ASSETS}{name}")) else { return ptr::null_mut() };
    let fd = open(&path);
    if fd < 0 { log(&format!("[android] asset {name} is not there")); return ptr::null_mut() }
    let (Some(read), Some(close)) = (libc!("read", fn(i32, *mut u8, usize) -> isize), libc!("close", fn(i32) -> i32)) else { return ptr::null_mut() };
    let mut data = Vec::new();
    let good = loop {
        let at = data.len();
        data.resize(at + 0x10000, 0u8);
        let n = read(fd, data.as_mut_ptr().add(at), 0x10000);
        data.truncate(at + n.max(0) as usize);
        if n <= 0 { break n == 0 }
    };
    close(fd);
    if good { Box::into_raw(Box::new(Asset { path, data, at: 0 })) } else { ptr::null_mut() }
}
unsafe extern "C" fn asset_close(a: *mut Asset) { if !a.is_null() { drop(Box::from_raw(a)) } }
unsafe extern "C" fn asset_buffer(a: *mut Asset) -> *const u8 { (*a).data.as_ptr() }
unsafe extern "C" fn asset_length(a: *mut Asset) -> i64 { (*a).data.len() as i64 }
unsafe extern "C" fn asset_read(a: *mut Asset, to: *mut u8, n: usize) -> i32 {
    let a = &mut *a;
    let n = n.min(a.data.len() - a.at);
    ptr::copy_nonoverlapping(a.data.as_ptr().add(a.at), to, n);
    a.at += n;
    n as i32
}
unsafe extern "C" fn asset_seek(a: *mut Asset, at: i64, from: i32) -> i64 {
    let a = &mut *a;
    let to = at + match from { 0 => 0, 1 => a.at as i64, 2 => a.data.len() as i64, _ => return -1 };
    if to < 0 || to > a.data.len() as i64 { return -1 }
    a.at = to as usize;
    to
}
unsafe extern "C" fn asset_left(a: *mut Asset) -> i64 { ((*a).data.len() - (*a).at) as i64 }
unsafe extern "C" fn asset_fd(a: *mut Asset, start: *mut i64, len: *mut i64) -> i32 { *start = 0; *len = (*a).data.len() as i64; open(&(*a).path) }

// Configuration: what Android calls a television. English, 1920x1080 at 320 dpi.
#[derive(Default)] pub struct Config { language: [u8; 2], country: [u8; 2], nav_hidden: i32, size: i32, dp: [i32; 2] }
extern "C" fn config_new() -> *mut Config { Box::into_raw(Box::default()) }
unsafe extern "C" fn config_delete(c: *mut Config) { if !c.is_null() { drop(Box::from_raw(c)) } }
unsafe extern "C" fn config_fill(c: *mut Config, _m: P) { *c = Config { language: *b"en", country: *b"US", nav_hidden: 1, size: 3, dp: [platform().width / 2, platform().height / 2] } }
unsafe extern "C" fn config_language(c: *const Config, o: *mut [u8; 2]) { *o = (*c).language }
unsafe extern "C" fn config_country(c: *const Config, o: *mut [u8; 2]) { *o = (*c).country }
unsafe extern "C" fn config_nav_hidden(c: *const Config) -> i32 { (*c).nav_hidden }
unsafe extern "C" fn config_size(c: *const Config) -> i32 { (*c).size }
unsafe extern "C" fn config_width(c: *const Config) -> i32 { (*c).dp[0] }
unsafe extern "C" fn config_height(c: *const Config) -> i32 { (*c).dp[1] }

// Media formats: a list of names with values.
enum Value { Int(i32), Float(f32), Text(String), Bytes(Vec<u8>) }
#[derive(Default)] pub struct Format { list: Vec<(String, Value)>, text: CString }
impl Format {
    unsafe fn set(&mut self, n: S, v: Value) { let n = cstr(n); self.list.retain(|x| x.0 != n); self.list.push((n, v)) }
    unsafe fn get(&self, n: S) -> Option<&Value> { let n = cstr(n); self.list.iter().find(|x| x.0 == n).map(|x| &x.1) }
}
extern "C" fn format_new() -> *mut Format { Box::into_raw(Box::default()) }
unsafe extern "C" fn format_delete(f: *mut Format) -> i32 { if !f.is_null() { drop(Box::from_raw(f)) } 0 }
unsafe extern "C" fn format_set_int(f: *mut Format, n: S, v: i32) { (*f).set(n, Value::Int(v)) }
unsafe extern "C" fn format_set_float(f: *mut Format, n: S, v: f32) { (*f).set(n, Value::Float(v)) }
unsafe extern "C" fn format_set_text(f: *mut Format, n: S, v: S) { (*f).set(n, Value::Text(cstr(v))) }
unsafe extern "C" fn format_set_bytes(f: *mut Format, n: S, p: *const u8, len: usize) { (*f).set(n, Value::Bytes(core::slice::from_raw_parts(p, len).to_vec())) }
unsafe extern "C" fn format_get_int(f: *mut Format, n: S, o: *mut i32) -> bool { if let Some(Value::Int(v)) = (*f).get(n) { *o = *v; true } else { false } }
unsafe extern "C" fn format_get_bytes(f: *mut Format, n: S, o: *mut *const u8, len: *mut usize) -> bool { if let Some(Value::Bytes(v)) = (*f).get(n) { *o = v.as_ptr(); *len = v.len(); true } else { false } }
unsafe extern "C" fn format_text(f: *mut Format) -> S {
    let mut s = String::new();
    for (n, v) in &(*f).list {
        if !s.is_empty() { s += ", " }
        s += &match v { Value::Int(v) => format!("{n}: int32({v})"), Value::Float(v) => format!("{n}: float({v})"), Value::Text(v) => format!("{n}: string({v})"), Value::Bytes(v) => format!("{n}: data({} bytes)", v.len()) };
    }
    (*f).text = CString::new(s).unwrap_or_default();
    (*f).text.as_ptr()
}

// Not supported on this platform. Numbers from <media/NdkMediaError.h>.
const UNSUPPORTED: i32 = -10002;
unsafe extern "C" fn codec_none(name: S) -> P { log(&format!("[android] no video codec here: {}", cstr(name))); ptr::null_mut() }
extern "C" fn codec_error() -> isize { -10003 } // nobody can have a codec to pass in
extern "C" fn codec_null() -> P { ptr::null_mut() }
unsafe extern "C" fn reader_new(_w: i32, _h: i32, _f: i32, _u: u64, _n: i32, o: *mut P) -> i32 { log("[android] no AImageReader here"); if !o.is_null() { *o = ptr::null_mut() } UNSUPPORTED }
extern "C" fn unused() {}

unsafe extern "C" fn window_from(_env: P, surface: P) -> P { if surface.is_null() { ptr::null_mut() } else { crate::window() } }

#[repr(transparent)] struct Key(S);
unsafe impl Sync for Key {}
macro_rules! table { ($($n:literal => $f:expr,)* ; $($k:literal = $v:literal,)*) => {
    pub(crate) const NAMES: &[&str] = &[$($n,)* $($k),*];
    pub(crate) fn own(name: &str) -> Option<usize> { match name {
        $($n => Some($f as *const () as usize),)*
        $($k => { static K: Key = Key($v.as_ptr()); Some(&raw const K as usize) })*
        _ => None,
    } }
} }
table! {
    "ALooper_prepare" => looper_prepare, "ALooper_forThread" => looper_for_thread, "ALooper_pollOnce" => looper_poll, "ALooper_pollAll" => looper_poll_all,
    "ALooper_acquire" => looper_acquire, "ALooper_release" => looper_release, "ALooper_wake" => looper_wake, "ALooper_addFd" => looper_add, "ALooper_removeFd" => looper_remove,
    "AAssetManager_fromJava" => manager, "AAssetManager_open" => asset_open, "AAsset_close" => asset_close, "AAsset_getBuffer" => asset_buffer,
    "AAsset_getLength" => asset_length, "AAsset_getLength64" => asset_length, "AAsset_read" => asset_read, "AAsset_seek" => asset_seek, "AAsset_seek64" => asset_seek, "AAsset_getRemainingLength" => asset_left, "AAsset_getRemainingLength64" => asset_left, "AAsset_openFileDescriptor" => asset_fd,
    "AConfiguration_new" => config_new, "AConfiguration_delete" => config_delete, "AConfiguration_fromAssetManager" => config_fill,
    "AConfiguration_getLanguage" => config_language, "AConfiguration_getCountry" => config_country, "AConfiguration_getNavHidden" => config_nav_hidden,
    "AConfiguration_getScreenSize" => config_size, "AConfiguration_getScreenWidthDp" => config_width, "AConfiguration_getScreenHeightDp" => config_height,
    "AMediaFormat_new" => format_new, "AMediaFormat_delete" => format_delete, "AMediaFormat_setInt32" => format_set_int, "AMediaFormat_setFloat" => format_set_float,
    "AMediaFormat_setString" => format_set_text, "AMediaFormat_setBuffer" => format_set_bytes, "AMediaFormat_getInt32" => format_get_int,
    "AMediaFormat_getBuffer" => format_get_bytes, "AMediaFormat_toString" => format_text,
    "AMediaCodec_createCodecByName" => codec_none, "AMediaCodec_createDecoderByType" => codec_none, "AMediaCodec_createEncoderByType" => codec_none,
    "AMediaCodec_configure" => codec_error, "AMediaCodec_delete" => codec_error, "AMediaCodec_dequeueInputBuffer" => codec_error, "AMediaCodec_dequeueOutputBuffer" => codec_error,
    "AMediaCodec_flush" => codec_error, "AMediaCodec_queueInputBuffer" => codec_error, "AMediaCodec_releaseOutputBuffer" => codec_error,
    "AMediaCodec_start" => codec_error, "AMediaCodec_stop" => codec_error,
    "AMediaCodec_getInputBuffer" => codec_null, "AMediaCodec_getOutputBuffer" => codec_null, "AMediaCodec_getOutputFormat" => codec_null,
    "AImageReader_newWithUsage" => reader_new, "AImageReader_acquireNextImage" => codec_error, "AImageReader_getWindow" => codec_error, "AImageReader_delete" => unused,
    "AImage_delete" => unused, "AImage_getHardwareBuffer" => codec_error, "AImage_getTimestamp" => codec_error,
    "AHardwareBuffer_acquire" => unused, "AHardwareBuffer_release" => unused,
    "ANativeWindow_fromSurface" => window_from,
    ;
    "AMEDIAFORMAT_KEY_BIT_RATE" = c"bitrate", "AMEDIAFORMAT_KEY_CHANNEL_COUNT" = c"channel-count", "AMEDIAFORMAT_KEY_COLOR_FORMAT" = c"color-format",
    "AMEDIAFORMAT_KEY_FRAME_RATE" = c"frame-rate", "AMEDIAFORMAT_KEY_HEIGHT" = c"height", "AMEDIAFORMAT_KEY_I_FRAME_INTERVAL" = c"i-frame-interval",
    "AMEDIAFORMAT_KEY_MIME" = c"mime", "AMEDIAFORMAT_KEY_SAMPLE_RATE" = c"sample-rate", "AMEDIAFORMAT_KEY_STRIDE" = c"stride", "AMEDIAFORMAT_KEY_WIDTH" = c"width",
}

/// Run on the console after [`crate::install`]. Returns the number of checks or the first failure.
pub fn selftest() -> Result<usize, &'static str> {
    let mut n = 0;
    macro_rules! want { ($n:literal, $e:expr) => { if !$e { return Err($n) } n += 1; } }
    unsafe {
        let f = format_new();
        format_set_text(f, c"mime".as_ptr(), c"video/avc".as_ptr());
        format_set_int(f, c"width".as_ptr(), 1);
        format_set_int(f, c"width".as_ptr(), 640);
        let mut v = 0;
        want!("AMediaFormat", format_get_int(f, *(own("AMEDIAFORMAT_KEY_WIDTH").unwrap() as *const S), &mut v) && v == 640 && !format_get_int(f, c"height".as_ptr(), &mut v)
            && CStr::from_ptr(format_text(f)) == c"mime: string(video/avc), width: int32(640)");
        format_delete(f);
        let c = config_new();
        config_fill(c, ptr::null_mut());
        let mut l = [0; 2];
        config_language(c, &mut l);
        want!("AConfiguration", l == *b"en" && config_width(c) == platform().width / 2);
        config_delete(c);
        let l = looper_prepare(1);
        want!("ALooper_forThread", !l.is_null() && looper_for_thread() == l && looper_poll(0, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) == -3);
        looper_wake(l);
        want!("ALooper_wake", looper_poll(1000, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) == -1);
        let (Some(pipe), Some(write), Some(close)) = (libc!("pipe", fn(*mut i32) -> i32), libc!("write", fn(i32, S, usize) -> isize), libc!("close", fn(i32) -> i32)) else { return Err("libc") };
        let mut p = [0; 2];
        want!("ALooper_addFd", pipe(p.as_mut_ptr()) == 0 && looper_add(l, p[0], 7, 1, None, 9 as P) == 1 && looper_poll(5, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) == -3);
        write(p[1], c"x".as_ptr(), 1);
        let (mut fd, mut ev, mut data) = (0, 0, ptr::null_mut());
        want!("ALooper_pollOnce", looper_poll(1000, &mut fd, &mut ev, &mut data) == 7 && fd == p[0] && ev == 1 && data as usize == 9);
        unsafe extern "C" fn call(_f: i32, e: i32, d: P) -> i32 { *d.cast::<i32>() = e; 0 }
        let mut got = 0;
        looper_add(l, p[0], 0, 1, Some(call), (&raw mut got).cast());
        want!("ALooper callback", looper_poll(1000, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) == -2 && got == 1 && looper_remove(l, p[0]) == 0);
        for f in p { close(f); }
        want!("AAssetManager_open", asset_open(ptr::null_mut(), c"no/such/file".as_ptr(), 0).is_null());
    }
    Ok(n)
}
