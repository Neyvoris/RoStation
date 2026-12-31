//! The DualShock 4 for the Roblox client: its own calls for controllers (`NativeInputInterface`).
//!
//! Shapes of the calls: Cordial's ADR-064. A stick is one call with both directions, up is positive;
//! a trigger is the third number, 0 to 1; a button is 1 while held. Type 1 draws PlayStation signs.
use crate::{net::Locked, orbis::{log, PadData}};
use alloc::{format, string::String};
use android_loader::Library;
use core::ffi::{c_char, c_int};

extern "C" {
    fn cordial_input_gamepad_connect(f: usize, id: c_int, kind: c_int, e: *mut c_char, n: usize) -> c_int;
    fn cordial_input_gamepad_disconnect(f: usize, id: c_int, e: *mut c_char, n: usize) -> c_int;
    fn cordial_input_gamepad_button(f: usize, id: c_int, key: c_int, value: c_int, e: *mut c_char, n: usize) -> c_int;
    fn cordial_input_gamepad_axis(f: usize, id: c_int, axis: c_int, x: f32, y: f32, z: f32, e: *mut c_char, n: usize) -> c_int;
    fn cordial_input_gamepad_supported_key(f: usize, id: c_int, key: c_int, yes: c_int, kind: c_int, e: *mut c_char, n: usize) -> c_int;
    fn cordial_input_gamepad_supported_motion(f: usize, id: c_int, axis: c_int, source: c_int, yes: c_int, kind: c_int, e: *mut c_char, n: usize) -> c_int;
}
/// PS4 bit and Android key: directions, cross A, circle B, square X, triangle Y, L1 R1 L2 R2, stick
/// clicks, OPTIONS as START, the touchpad as SELECT.
const KEYS: [(u32, c_int); 16] = [(0x10, 19), (0x40, 20), (0x80, 21), (0x20, 22), (0x4000, 96), (0x2000, 97), (0x8000, 99), (0x1000, 100),
    (0x400, 102), (0x800, 103), (0x100, 104), (0x200, 105), (2, 106), (4, 107), (8, 108), (0x10_0000, 109)];
const AXES: [c_int; 6] = [0, 1, 11, 14, 17, 18];
const ID: c_int = 1;
const PLAYSTATION: c_int = 1;

/// The newest state, written by the thread that owns the controller. `None`: off, or in the system menu.
static NOW: Locked<Option<PadData>> = Locked::new(None);
pub fn store(d: Option<PadData>) { NOW.with(|n| *n = d) }

fn stick([x, y]: [u8; 2]) -> [f32; 2] {
    let f = |v: u8| (v as f32 - 127.5) / 127.5;
    let (x, y) = (f(x), 0.0 - f(y));
    // A stick at rest is up to about 8 of 128 away from the middle.
    if x * x + y * y < 0.12 * 0.12 { [0.0; 2] } else { [x, y] }
}
/// Belongs to the thread that plays the main thread of the Android application.
pub struct Pad { calls: Option<[usize; 6]>, on: bool, buttons: u32, axes: [[f32; 3]; 4] }
impl Pad {
    pub fn new(lib: &Library) -> Self {
        let mut calls = [0; 6];
        for (c, n) in calls.iter_mut().zip(["nativeGamepadConnectEventWithGamepadType", "nativeGamepadDisconnectEvent", "nativeGamepadButtonEvent", "nativeGamepadAxisEvent", "nativeSetGamepadSupportedKeyWithGamepadType", "nativeSetGamepadSupportedMotionWithGamepadType"]) {
            match lib.symbol(&format!("Java_com_roblox_engine_jni_NativeInputInterface_{n}")) { Some(p) => *c = p as usize, None => { log(&format!("controller: {n} is not in this library")); return Self { calls: None, on: false, buttons: 0, axes: [[0.0; 3]; 4] } } }
        }
        Self { calls: Some(calls), on: false, buttons: 0, axes: [[0.0; 3]; 4] }
    }
    pub fn step(&mut self) {
        let Some(f) = self.calls else { return };
        let d = NOW.with(|n| *n);
        let mut e = [0 as c_char; 200];
        let mut bad = 0;
        let (p, n) = (e.as_mut_ptr(), e.len());
        let mut done = |r: c_int| if r < 0 { bad += 1 };
        unsafe {
            if d.is_some() && !self.on {
                done(cordial_input_gamepad_connect(f[0], ID, PLAYSTATION, p, n));
                for (_, k) in KEYS { done(cordial_input_gamepad_supported_key(f[4], ID, k, 1, PLAYSTATION, p, n)) }
                for a in AXES { done(cordial_input_gamepad_supported_motion(f[5], ID, a, 0x0100_0411, 1, PLAYSTATION, p, n)) }
                self.on = true;
                log("controller: connected to Roblox");
            }
            // Without a controller everything is let go. It stays connected: the system menu looks the same.
            let (buttons, axes) = d.map_or((0, [[0.0; 3]; 4]), |d| {
                let ([lx, ly], [rx, ry]) = (stick(d.left), stick(d.right));
                (d.buttons, [[lx, ly, 0.0], [rx, ry, 0.0], [0.0, 0.0, d.l2 as f32 / 255.0], [0.0, 0.0, d.r2 as f32 / 255.0]])
            });
            for (bit, key) in KEYS { if (buttons ^ self.buttons) & bit != 0 { done(cordial_input_gamepad_button(f[2], ID, key, (buttons & bit != 0) as c_int, p, n)) } }
            for (i, axis) in [0, 11, 17, 18].into_iter().enumerate() { if axes[i] != self.axes[i] { let [x, y, z] = axes[i]; done(cordial_input_gamepad_axis(f[3], ID, axis, x, y, z, p, n)) } }
            (self.buttons, self.axes) = (buttons, axes);
        }
        if bad > 0 {
            let text = String::from_utf8_lossy(&e.map(|c| c as u8)).trim_end_matches('\0').into();
            let text: String = text;
            log(&format!("controller: {bad} calls failed: {text}"));
            if !self.on || bad > 20 { unsafe { cordial_input_gamepad_disconnect(f[1], ID, e.as_mut_ptr(), e.len()); } self.calls = None }
        }
    }
}
