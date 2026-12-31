//! Sound for the Android side: one stereo or mono port of the system, 48 kHz, 16 bits.
//! The queue and its thread are in `native/java_glue.cpp`, where the Java classes play into it.
use crate::orbis::log;
use alloc::format;
use core::ffi::{c_int, c_void};

crate::late::late! { Audio;
    "sceAudioOutInit" fn init() -> c_int;
    "sceAudioOutOpen" fn port(user: c_int, kind: c_int, index: c_int, frames: u32, rate: u32, format: u32) -> c_int;
    "sceAudioOutOutput" fn output(port: c_int, data: *const c_void) -> c_int;
    "sceAudioOutClose" fn shut(port: c_int) -> c_int;
}
const SYSTEM_USER: c_int = 255;
/// Samples per channel in each `rs_audio_output`.
pub const FRAMES: u32 = 512;

/// The port, or a negative number. The hardware takes 48 kHz only.
#[no_mangle] pub unsafe extern "C" fn rs_audio_open(rate: u32, channels: u32) -> c_int {
    if rate != 48000 || !(1..=2).contains(&channels) { log(&format!("sound: {rate} Hz with {channels} channels is not possible here")); return -1 }
    init(); // an error means that it is ready already; `port` tells the rest
    let p = port(SYSTEM_USER, 0, 0, FRAMES, rate, channels - 1);
    log(&format!("sound: {rate} Hz, {channels} channels, the system answered {p:#x}"));
    p
}
/// Waits until the block before it has been played.
#[no_mangle] pub unsafe extern "C" fn rs_audio_output(port: c_int, data: *const c_void) -> c_int { output(port, data) }
#[no_mangle] pub unsafe extern "C" fn rs_audio_close(port: c_int) { output(port, core::ptr::null()); shut(port); log("sound: closed") }

/// Silence through the whole path: the port keeps the time and every buffer comes back.
pub fn check() {
    extern "C" { fn rs_audio_check() -> c_int; }
    let t = crate::orbis::now_us();
    let n = unsafe { rs_audio_check() };
    log(&format!("sound check: {n} of 20 buffers played in {} ms, 213 ms of sound", (crate::orbis::now_us() - t) / 1000));
}
