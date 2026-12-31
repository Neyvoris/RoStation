//! Who draws on the screen: RoStation's own scene, or the Roblox client from its own thread.
//!
//! OpenGL state is one for the whole program here, so only one thread may draw at a time. The client
//! takes the screen when it makes the window current; the scene stops first. If the client's code
//! crashes, its drawing thread is held and the scene comes back with the message.
use crate::{gl, orbis::{self, log}, start};
use alloc::{format, vec::Vec};
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering::*};

const SCENE: u32 = 0;
const ASKED: u32 = 1;
const CLIENT: u32 = 2;
static OWNER: AtomicU32 = AtomicU32::new(SCENE);
static FRAMES: AtomicU32 = AtomicU32::new(0);
/// Processor time of the thread that shows the frames, in µs since its first frame.
/// A game is on: the numbers in the log go on however long it takes.
static PLAYING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub fn game_over() { PLAYING.store(false, SeqCst) }
static DRAWER: AtomicUsize = AtomicUsize::new(0);
fn cpu_us(id: i32) -> usize { let mut t = [0; 2]; if unsafe { crate::bionic::clock_gettime(id, &mut t) } < 0 { 0 } else { t[0] as usize * 1_000_000 + t[1] as usize / 1000 } }
/// Nothing else draws in the emulator check.
#[cfg(feature = "no-gpu-selftest")]
pub fn no_scene() { OWNER.store(CLIENT, SeqCst); unsafe { gl::ps4glResetState() } }

/// Called on the thread that wants to draw, before its first OpenGL call.
pub fn claim() {
    if !start::began() || OWNER.load(SeqCst) == CLIENT { return }
    log("screen: Roblox asks for it");
    OWNER.store(ASKED, SeqCst);
    while OWNER.load(SeqCst) != CLIENT { orbis::sleep_us(1000) }
    unsafe { gl::ps4glResetState() }
    log("screen: Roblox draws now");
}

pub fn swap() {
    // After a crash the scene owns OpenGL again: this thread must not go on.
    if start::began() && start::broken() { loop { orbis::sleep_us(1_000_000) } }
    DRAWER.store(cpu_us(3), SeqCst);
    if start::began() && FRAMES.fetch_add(1, SeqCst) < 3 { log("screen: Roblox shows a frame") }
    unsafe { gl::ps4glSwapBuffers() }
    // Here no frame is being drawn. Another thread caught half of one in 0.11.1.
    let n = WANTED.swap(0, SeqCst);
    if n != 0 { picture(n) }
}

/// Pictures of a game: the client was asked to start one now.
pub fn game() { PLAYING.store(true, SeqCst); crate::net::trace_more(); GAME.store(orbis::now_us() as usize | 1, SeqCst) }
static GAME: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
/// The number of the picture that the next `swap` takes, or 0.
static WANTED: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// A small picture of what is on the screen, for reports.
fn picture(n: u32) {
    const W: usize = 960;
    const H: usize = 540;
    let mut b: Vec<u8> = Vec::with_capacity(54 + W * H * 3);
    let size = (54 + W * H * 3) as u32;
    b.extend_from_slice(b"BM");
    for v in [size, 0, 54, 40, W as u32, H as u32, 1 | 24 << 16, 0, size - 54, 2835, 2835, 0, 0] { b.extend_from_slice(&v.to_le_bytes()) }
    b.resize(size as usize, 0);
    unsafe { gl::ps4glGrab(b[54..].as_mut_ptr()) }
    let Ok(p) = alloc::ffi::CString::new(format!("/data/rostation/screen-{n}.bmp")) else { return };
    log(&format!("screen: picture {n} {}", if orbis::write_file(&p, &b) { "saved" } else { "not saved" }));
}

/// Called by the scene before each of its frames. Does not return while the client draws.
pub fn give(mut input: impl FnMut()) {
    if OWNER.load(SeqCst) != ASKED { return }
    log("screen: the scene stops");
    orbis::log_in_background();
    OWNER.store(CLIENT, SeqCst);
    let (t0, mut last, mut seen, mut pictures) = (orbis::now_us(), orbis::now_us(), 0, 0);
    let (mut game, mut taken, mut number) = (0usize, 0usize, 0u32);
    let mut drawer = 0usize;
    while !start::broken() {
        input();
        orbis::sleep_us(4000);
        let now = orbis::now_us();
        if pictures < 6 && FRAMES.load(SeqCst) > 2 && now - t0 > [3, 8, 15, 30, 60, 120][pictures] * 1_000_000 { pictures += 1; WANTED.store(pictures as u32, SeqCst) }
        let g = GAME.load(SeqCst);
        // Two minutes of a game are enough to see where the time goes.
        if g != 0 && now as i64 - (g as i64) < 120_000_000 { crate::profile::sample(&crate::threads::HOT) }
        if g != game { (game, taken) = (g, 0) }
        if game != 0 && taken < 6 && now as i64 - game as i64 > [6, 10, 15, 22, 35, 60][taken] * 1_000_000 { taken += 1; WANTED.store(6 + number % 12 + 1, SeqCst); number += 1 }
        if now - last < 5_000_000 { continue }
        let n = FRAMES.load(SeqCst);
        let playing = PLAYING.load(SeqCst);
        if playing || now - t0 < 600_000_000 { log(&format!("screen: Roblox drew {} frames in {} ms", n - seen, (now - last) / 1000)) }
        let d = DRAWER.load(SeqCst);
        if playing || now - t0 < 600_000_000 { log(&format!("screen: processor time {} ms in the thread that draws; {}", d.saturating_sub(drawer) / 1000, crate::threads::busiest())) }
        drawer = d;
        if let Some(p) = crate::profile::report() { log(&format!("profile: {p}")) }
        let mut r = [0 as core::ffi::c_char; 400];
        unsafe { gl::ps4glReport(r.as_mut_ptr(), 400) }
        let r = unsafe { core::ffi::CStr::from_ptr(r.as_ptr()) }.to_string_lossy();
        if playing || now - t0 < 600_000_000 { log(&format!("screen: {r}; {}", crate::memory::memory_left())) }
        if playing || now - t0 < 600_000_000 { log(&format!("network: {}", crate::netstat::report())) }
        (last, seen) = (now, n);
    }
    log("screen: Roblox stopped, the scene is back");
    orbis::sleep_us(200_000);
    unsafe { gl::ps4glResetState() }
    OWNER.store(SCENE, SeqCst);
}
