//! Numbers about the network every 5 s, for the whole session. Counts, sizes, error numbers and times only:
//! no contents, no addresses, no names.
use crate::{net::Locked, orbis};
use alloc::{collections::BTreeMap, format, string::String};
use core::sync::atomic::{AtomicU64, Ordering::*};

const Z: AtomicU64 = AtomicU64::new(0);
/// Packets and bytes: [UDP][out], for TCP the "packets" are calls.
static CALLS: [[AtomicU64; 2]; 2] = [const { [const { Z }; 2] }; 2];
static BYTES: [[AtomicU64; 2]; 2] = [const { [const { Z }; 2] }; 2];
/// Nothing to read or no room to write yet (EAGAIN).
static LATER: [AtomicU64; 2] = [const { Z }; 2];
static ERRORS: Locked<BTreeMap<(&'static str, i32), u32>> = Locked::new(BTreeMap::new());
static LAST_IN: AtomicU64 = Z;
static LONGEST_GAP: AtomicU64 = Z;
static WAITS: AtomicU64 = Z;
static TIMEOUTS: AtomicU64 = Z;
static INTERRUPTED: AtomicU64 = Z;
static OVER: AtomicU64 = Z;
static INSIDE: AtomicU64 = Z;
static LONGEST_WAIT: AtomicU64 = Z;
static TIMER_READS: AtomicU64 = Z;
static TIMER_MISSED: AtomicU64 = Z;
static TIMER_LATE: AtomicU64 = Z;
/// When a descriptor was reported as readable and not read since.
static READY: [AtomicU64; 1024] = [const { Z }; 1024];
static HANDLED: AtomicU64 = Z;
static HANDLED_US: AtomicU64 = Z;
static HANDLED_MAX: AtomicU64 = Z;

fn at(fd: i32) -> Option<&'static AtomicU64> { usize::try_from(fd).ok().and_then(|i| READY.get(i)) }
pub fn error(what: &'static str, e: i32) { ERRORS.with(|l| *l.entry((what, e)).or_default() += 1) }
pub fn moved(fd: i32, udp: bool, out: bool, r: isize, e: i32) {
    if !out { if let Some(t) = at(fd) { let t = t.swap(0, Relaxed); if t != 0 {
        let us = orbis::now_us().saturating_sub(t);
        HANDLED.fetch_add(1, Relaxed); HANDLED_US.fetch_add(us, Relaxed); HANDLED_MAX.fetch_max(us, Relaxed);
    } } }
    if r < 0 { if e == 11 { LATER[out as usize].fetch_add(1, Relaxed); } else { error(if out { "send" } else { "receive" }, e) } return }
    CALLS[udp as usize][out as usize].fetch_add(1, Relaxed);
    BYTES[udp as usize][out as usize].fetch_add(r as u64, Relaxed);
    if udp && !out {
        let now = orbis::now_us();
        let last = LAST_IN.swap(now, Relaxed);
        if last != 0 { LONGEST_GAP.fetch_max(now.saturating_sub(last), Relaxed); }
    }
}
pub fn ready(fd: i32) { if let Some(t) = at(fd) { let _ = t.compare_exchange(0, orbis::now_us(), Relaxed, Relaxed); } }
pub fn forget(fd: i32) { if let Some(t) = at(fd) { t.store(0, Relaxed) } }
pub fn wait_begins() -> u64 { WAITS.fetch_add(1, Relaxed); INSIDE.fetch_add(1, Relaxed); orbis::now_us() }
/// `end` is when the time given to the wait was over.
pub fn wait_ends(from: u64, end: u64, n: i32) {
    let now = orbis::now_us();
    INSIDE.fetch_sub(1, Relaxed);
    LONGEST_WAIT.fetch_max(now - from, Relaxed);
    if n == 0 { TIMEOUTS.fetch_add(1, Relaxed); OVER.fetch_max(now.saturating_sub(end), Relaxed); }
}
pub fn interrupted() { INTERRUPTED.fetch_add(1, Relaxed); }
/// A timer was read: how late, and how many of its times had passed (more than one: some were missed).
pub fn timer(late: u64, times: u64) { TIMER_READS.fetch_add(1, Relaxed); TIMER_MISSED.fetch_add(times - 1, Relaxed); TIMER_LATE.fetch_max(late, Relaxed); }

/// Since the last call.
pub fn report() -> String {
    let t = |a: &AtomicU64| a.swap(0, Relaxed);
    let ms = |us: u64| us as f32 / 1000.0;
    let mut s = String::new();
    for (i, name) in [(1, "UDP"), (0, "TCP")] {
        s += &format!("{name} out {} / {} B, in {} / {} B; ", t(&CALLS[i][1]), t(&BYTES[i][1]), t(&CALLS[i][0]), t(&BYTES[i][0]));
    }
    let last = LAST_IN.load(Relaxed);
    let quiet = if last == 0 { 0 } else { orbis::now_us().saturating_sub(last) };
    s += &format!("longest pause between UDP packets {:.0} ms, {:.0} ms since the last; not yet: {} reads, {} writes; ", ms(t(&LONGEST_GAP)), ms(quiet), t(&LATER[0]), t(&LATER[1]));
    s += &format!("waits {}, timed out {}, interrupted {}, over time by {:.1} ms at most, longest {:.0} ms, {} threads waiting now; ", t(&WAITS), t(&TIMEOUTS), t(&INTERRUPTED), ms(t(&OVER)), ms(t(&LONGEST_WAIT)), INSIDE.load(Relaxed));
    let n = t(&HANDLED);
    s += &format!("ready to read: {:.2} ms on average, {:.1} ms at most; ", ms(t(&HANDLED_US)) / n.max(1) as f32, ms(t(&HANDLED_MAX)));
    s += &format!("timers read {}, times missed {}, late by {:.1} ms at most; errors:", t(&TIMER_READS), t(&TIMER_MISSED), ms(t(&TIMER_LATE)));
    let e = ERRORS.with(core::mem::take);
    if e.is_empty() { s += " none" }
    for ((what, e), n) in e { s += &format!(" {what} {e} x{n}") }
    s
}
