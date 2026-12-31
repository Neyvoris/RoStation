//! Where the busiest worker threads spend their time during a game, for the log.
//!
//! A signal stops a thread for a moment, and its handler notes the address it was at.
//! Only counts of addresses go to the log: inside the client, inside RoStation, or inside the system.
use crate::{memory, orbis, start};
use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
use core::{ffi::{c_int, c_void}, sync::atomic::{AtomicU32, AtomicUsize, Ordering::*}};

crate::late::late! { Kernel;
    "pthread_kill" fn kill(t: *mut c_void, n: c_int) -> c_int;
    "sceKernelRaiseException" fn raise(t: *mut c_void, n: c_int) -> c_int;
}
/// SIGUSR1 there. The client has its own handlers for crashes only.
const NUMBER: c_int = 30;
const MOST: usize = 4096;
/// The address, the nearest address in RoStation on the stack, the nearest one in the client there.
static RING: [[AtomicUsize; 3]; MOST] = [const { [const { AtomicUsize::new(0) }; 3] }; MOST];
static COUNT: AtomicUsize = AtomicUsize::new(0);
static OWN: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
/// 0: not tried, 1: works, 2: not available.
static STATE: AtomicU32 = AtomicU32::new(0);
/// Addresses in RoStation are given from here: `nm build/rostation.elf | grep rs_profile_zero`.
#[no_mangle] #[inline(never)] extern "C" fn rs_profile_zero() -> usize { rs_profile_zero as *const () as usize }

fn own(a: usize) -> bool { (OWN[0].load(Relaxed)..OWN[1].load(Relaxed)).contains(&a) }
/// The registers are laid out as in `start::fault`. No lock and no heap here: the thread may hold either.
unsafe extern "C" fn note(_n: c_int, _info: *const u8, context: *const u64) {
    let r = |i: usize| *context.add(8 + i) as usize;
    let (ip, sp) = (r(20), r(23));
    let (mut a, mut b) = (0, 0);
    if sp % 8 == 0 && sp > 0x10000 {
        for i in 0..96 {
            let p = sp + i * 8;
            if p & 0x3fff == 0 && i > 0 || a != 0 && b != 0 { break }
            let v = *(p as *const usize);
            if a == 0 && own(v) { a = v }
            if b == 0 && start::inside(v).is_some() { b = v }
        }
    }
    let n = COUNT.fetch_add(1, Relaxed);
    if n < MOST { for (s, v) in RING[n].iter().zip([ip, a, b]) { s.store(v, Relaxed) } }
}
fn ready() -> bool {
    if STATE.load(Relaxed) == 0 {
        let (s, e) = memory::region_of(rs_profile_zero());
        OWN[0].store(s, Relaxed); OWN[1].store(e, Relaxed);
        let r = start::handle(NUMBER, note as *const () as usize);
        orbis::log(&format!("profile: handler {r:#x}, own code of {} KiB", (e - s) >> 10));
        STATE.store(if r >= 0 && e > s { 1 } else { 2 }, Relaxed);
    }
    STATE.load(Relaxed) == 1
}
/// One of the two ways to signal a thread. When neither works, sampling stops.
fn send(t: *mut c_void) {
    static WAY: AtomicU32 = AtomicU32::new(0);
    unsafe {
        if WAY.load(Relaxed) == 0 {
            let r = kill(t, NUMBER);
            if r == 0 { return }
            orbis::log(&format!("profile: pthread_kill gave {r:#x}"));
            WAY.store(1, Relaxed);
        }
        let r = raise(t, NUMBER);
        if r < 0 { orbis::log(&format!("profile: sceKernelRaiseException gave {r:#x}, no samples")); STATE.store(2, Relaxed) }
    }
}
pub fn sample(threads: &[AtomicUsize]) {
    if !ready() || COUNT.load(Relaxed) >= MOST { return }
    for t in threads { let t = t.load(Relaxed); if t != 0 { send(t as _) } }
}
/// The samples since the last call.
pub fn report() -> Option<String> {
    let n = COUNT.swap(0, Relaxed).min(MOST);
    if n == 0 { return None }
    let zero = rs_profile_zero();
    let mut kinds = [0; 3];
    let mut lists: [BTreeMap<(isize, isize), u32>; 3] = Default::default();
    for s in &RING[..n] {
        let [ip, a, b] = [0, 1, 2].map(|i| s[i].load(Relaxed));
        let from = |a: usize| if a == 0 { 0 } else { a.wrapping_sub(zero) as isize };
        let (k, key) = match start::inside(ip) {
            Some(o) => (0, ((o & !255) as isize, 0)),
            None if own(ip) => (1, (from(ip) & !15, start::inside(b).unwrap_or(0) as isize)),
            None => (2, (from(a), start::inside(b).unwrap_or(0) as isize)),
        };
        kinds[k] += 1;
        *lists[k].entry(key).or_default() += 1;
    }
    let mut s = format!("{n} samples: Roblox {}, RoStation {}, system {}", kinds[0], kinds[1], kinds[2]);
    for (l, name) in lists.iter().zip(["Roblox", "RoStation", "system, called from RoStation"]) {
        let mut v: Vec<_> = l.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        s += &format!("\n    {name}:");
        for ((a, b), n) in v.iter().take(12) { s += &{ let g = if *a < 0 { "-" } else { "+" }; let a = a.unsigned_abs(); if *b != 0 { format!(" {g}{a:#x} for {b:#x}: {n};") } else { format!(" {g}{a:#x}: {n};") } } }
    }
    Some(s)
}
/// Samples the calling program's own thread `t` and says whether its address was seen.
pub fn works(t: usize) -> bool {
    if !ready() { return false }
    let t = [AtomicUsize::new(t)];
    for _ in 0..10 { sample(&t); orbis::sleep_us(2000) }
    let seen = RING[..COUNT.load(Relaxed).min(MOST)].iter().filter(|s| own(s[0].load(Relaxed)) || own(s[1].load(Relaxed))).count();
    if let Some(r) = report() { orbis::log(&format!("profile: {r}")) }
    seen > 0
}
