//! DualShock 4 state -> Android gamepad events, and the NDK input queue that delivers them.
use core::{cell::UnsafeCell, ffi::c_void, hint::spin_loop, ptr, sync::atomic::{AtomicBool, AtomicI32, Ordering::*}};

const CAP: usize = 64;
const SOURCE_GAMEPAD: i32 = 0x401;
const SOURCE_JOYSTICK: i32 = 0x0100_0010;

/// AXIS_X, Y, Z, RZ, HAT_X, HAT_Y, LTRIGGER, RTRIGGER.
const AXES: [i32; 8] = [0, 1, 11, 14, 15, 16, 17, 18];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Event { Key { code: i32, down: bool }, Motion([f32; 8]) }

/// Controller state, independent of the platform. Bits follow `OrbisPadButton`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pad { pub buttons: u32, pub left: [u8; 2], pub right: [u8; 2], pub l2: u8, pub r2: u8 }
impl Default for Pad { fn default() -> Self { Pad { buttons: 0, left: [128; 2], right: [128; 2], l2: 0, r2: 0 } } }

pub const CROSS: u32 = 0x4000;
pub const CIRCLE: u32 = 0x2000;
pub const TRIANGLE: u32 = 0x1000;
pub const SQUARE: u32 = 0x8000;
pub const OPTIONS: u32 = 0x8;

/// (pad bit, Android key code), the mapping of the Linux hid-playstation layout.
const KEYS: [(u32, i32); 16] = [
    (CROSS, 96), (CIRCLE, 97), (SQUARE, 99), (TRIANGLE, 100),
    (0x400, 102), (0x800, 103), (0x100, 104), (0x200, 105), // L1 R1 L2 R2
    (0x2, 106), (0x4, 107), (OPTIONS, 108), (0x10_0000, 109), // L3 R3, start, touch pad as select
    (0x10, 19), (0x40, 20), (0x80, 21), (0x20, 22), // up down left right
];

/// Stick byte to -1..1 with a dead zone of about 9%.
pub fn axis(v: u8) -> f32 {
    let f = (v as f32 - 128.0) / 127.0;
    let f = if f < -1.0 { -1.0 } else { f };
    if f > -0.09 && f < 0.09 { 0.0 } else { f }
}

impl Pad {
    pub fn axes(&self) -> [f32; 8] {
        let hat = |neg: u32, pos: u32| (self.buttons & pos != 0) as i32 as f32 - (self.buttons & neg != 0) as i32 as f32;
        [axis(self.left[0]), axis(self.left[1]), axis(self.right[0]), axis(self.right[1]),
         hat(0x80, 0x20), hat(0x10, 0x40), self.l2 as f32 / 255.0, self.r2 as f32 / 255.0]
    }
    /// Events that lead from `self` to `next`.
    pub fn diff(&self, next: &Pad, mut emit: impl FnMut(Event)) {
        for (bit, code) in KEYS {
            if (self.buttons ^ next.buttons) & bit != 0 { emit(Event::Key { code, down: next.buttons & bit != 0 }) }
        }
        let (a, b) = (self.axes(), next.axes());
        if a != b { emit(Event::Motion(b)) }
    }
}

struct Ring { ev: [Event; CAP], head: usize, tail: usize }
pub struct Queue { lock: AtomicBool, ring: UnsafeCell<Ring>, ident: AtomicI32 }
unsafe impl Sync for Queue {} // `ring` is only touched while `lock` is held
pub static QUEUE: Queue = Queue {
    lock: AtomicBool::new(false), ident: AtomicI32::new(-1),
    ring: UnsafeCell::new(Ring { ev: [Event::Key { code: 0, down: false }; CAP], head: 0, tail: 0 }),
};

impl Queue {
    fn with<R>(&self, f: impl FnOnce(&mut Ring) -> R) -> R {
        while self.lock.compare_exchange_weak(false, true, Acquire, Relaxed).is_err() { spin_loop() }
        let r = f(unsafe { &mut *self.ring.get() });
        self.lock.store(false, Release);
        r
    }
    pub(crate) fn handle(&self) -> *mut c_void { self as *const _ as *mut c_void }
    pub(crate) fn reset(&self) { self.with(|r| { r.head = 0; r.tail = 0 }); self.ident.store(-1, Release) }
    /// Returns false when the app does not keep up and the event was dropped.
    pub fn push(&self, e: Event) -> bool {
        // One slot stays free: the app may still be reading the event it popped last.
        self.with(|r| if r.tail - r.head >= CAP - 1 { false } else { r.ev[r.tail % CAP] = e; r.tail += 1; true })
    }
    fn has(&self) -> bool { self.with(|r| r.head != r.tail) }
}

pub(crate) extern "C" fn looper_prepare(_opts: i32) -> *mut c_void { QUEUE.handle() }
pub(crate) extern "C" fn looper_for_thread() -> *mut c_void { QUEUE.handle() }
pub(crate) unsafe extern "C" fn looper_poll(timeout_ms: i32, fd: *mut i32, events: *mut i32, data: *mut *mut c_void) -> i32 {
    let mut left = timeout_ms as i64 * 1000;
    loop {
        let ident = QUEUE.ident.load(Acquire);
        if ident >= 0 && QUEUE.has() {
            if !fd.is_null() { *fd = -1 }
            if !events.is_null() { *events = 1 }
            if !data.is_null() { *data = ptr::null_mut() }
            return ident;
        }
        if timeout_ms >= 0 && left <= 0 { return -3 } // ALOOPER_POLL_TIMEOUT
        crate::sleep_us(500);
        left -= 500;
    }
}
pub(crate) extern "C" fn queue_attach(_q: *mut c_void, _l: *mut c_void, ident: i32, _cb: *mut c_void, _d: *mut c_void) { QUEUE.ident.store(ident, Release) }
pub(crate) extern "C" fn queue_detach(_q: *mut c_void) { QUEUE.ident.store(-1, Release) }
pub(crate) extern "C" fn queue_has(_q: *mut c_void) -> i32 { QUEUE.has() as i32 }
pub(crate) unsafe extern "C" fn queue_get(_q: *mut c_void, out: *mut *const Event) -> i32 {
    QUEUE.with(|r| if r.head == r.tail { -1 } else { *out = &r.ev[r.head % CAP]; r.head += 1; 0 })
}
pub(crate) extern "C" fn queue_predispatch(_q: *mut c_void, _e: *const Event) -> i32 { 0 }
pub(crate) extern "C" fn queue_finish(_q: *mut c_void, _e: *const Event, _handled: i32) {}

pub(crate) unsafe extern "C" fn ev_type(e: *const Event) -> i32 { match *e { Event::Key { .. } => 1, Event::Motion(_) => 2 } }
pub(crate) unsafe extern "C" fn ev_source(e: *const Event) -> i32 { match *e { Event::Key { .. } => SOURCE_GAMEPAD, Event::Motion(_) => SOURCE_JOYSTICK } }
pub(crate) extern "C" fn ev_device(_e: *const Event) -> i32 { 1 }
pub(crate) unsafe extern "C" fn key_action(e: *const Event) -> i32 { matches!(*e, Event::Key { down: false, .. }) as i32 }
pub(crate) unsafe extern "C" fn key_code(e: *const Event) -> i32 { if let Event::Key { code, .. } = *e { code } else { 0 } }
pub(crate) extern "C" fn key_repeat(_e: *const Event) -> i32 { 0 }
pub(crate) extern "C" fn motion_action(_e: *const Event) -> i32 { 2 } // ACTION_MOVE
pub(crate) extern "C" fn motion_pointers(_e: *const Event) -> usize { 1 }
pub(crate) unsafe extern "C" fn motion_axis(e: *const Event, a: i32, _p: usize) -> f32 {
    match (*e, AXES.iter().position(|&x| x == a)) { (Event::Motion(v), Some(i)) => v[i], _ => 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    #[test]
    fn pad_changes_become_android_events() {
        let mut got = std::vec::Vec::new();
        let next = Pad { buttons: CROSS | 0x20, left: [255, 128], ..Pad::default() };
        Pad::default().diff(&next, |e| got.push(e));
        assert_eq!(got, [Event::Key { code: 96, down: true }, Event::Key { code: 22, down: true },
            Event::Motion([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])]);
        assert_eq!(axis(130), 0.0);
        assert_eq!(axis(0), -1.0);
    }
}
