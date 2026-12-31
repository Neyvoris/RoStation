//! Fresh versions delivered over FTP, so that the package is installed only once.
//!
//! The sender puts `eboot.bin` into /data/rostation/update and only then `version.txt`, so a
//! half-copied file is never started. The installed program compares the versions at start and
//! jumps into the newer one. A version that did not live long enough to draw 30 frames leaves
//! its number in `trying.txt` and is not started again.
use crate::orbis::{self, log};
use alloc::{format, string::String};
use core::ffi::CStr;

const EBOOT: &CStr = c"/data/rostation/update/eboot.bin";
const VERSION: &CStr = c"/data/rostation/update/version.txt";
const TRYING: &CStr = c"/data/rostation/update/trying.txt";
const COPY: &CStr = c"/data/rostation/update/copy.bin";
const RUNNING: &CStr = c"/data/rostation/update/running.bin";
/// The running file has the name `RUNNING`; `EBOOT` may be a newer one by now.
static RENAMED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The version that runs well and the one that did so before it, for the way back.
const GOOD: [&CStr; 2] = [c"/data/rostation/update/good.bin", c"/data/rostation/update/good.txt"];
const PREVIOUS: [&CStr; 2] = [c"/data/rostation/update/previous.bin", c"/data/rostation/update/previous.txt"];
fn text(v: [u32; 3]) -> String { format!("{}.{}.{}", v[0], v[1], v[2]) }

/// Keeps a copy of the running version, and the one kept so far as the previous.
fn keep(own: [u32; 3], from: &CStr) {
    if read(GOOD[1]) == Some(own) || read(VERSION) != Some(own) { return }
    let had = read(GOOD[1]);
    if had.is_some() {
        orbis::remove_file(PREVIOUS[1]);
        orbis::remove_file(PREVIOUS[0]);
        let r = orbis::rename_file(GOOD[0], PREVIOUS[0]);
        if r < 0 { return log(&format!("update: the previous version is not kept, rename {r:#x}")) }
        orbis::rename_file(GOOD[1], PREVIOUS[1]);
    }
    // The number is written last: without it a half-made copy counts for nothing.
    if orbis::copy_file(from, GOOD[0]) && orbis::write_file(GOOD[1], text(own).as_bytes()) {
        log(&format!("update: {} is kept, the one before it is {}", text(own), read(PREVIOUS[1]).map_or("none".into(), text)))
    } else { orbis::remove_file(GOOD[1]); orbis::remove_file(GOOD[0]); log("update: no copy of this version could be kept") }
}
/// Puts the last version that ran well, other than this one, in the place of the delivered one.
fn put_back(own: [u32; 3]) -> Result<[u32; 3], String> {
    let Some((from, old)) = [GOOD, PREVIOUS].iter().find_map(|k| Some((k[0], read(k[1]).filter(|v| *v != own)?))) else { return Err("no previous version to go back to".into()) };
    if !orbis::copy_file(from, COPY) { orbis::remove_file(COPY); return Err("the previous version cannot be copied".into()) }
    orbis::remove_file(RUNNING);
    let r = orbis::rename_file(EBOOT, RUNNING);
    if r < 0 { orbis::remove_file(COPY); return Err(format!("not changed, rename {r:#x}")) }
    let r = orbis::rename_file(COPY, EBOOT);
    if r < 0 || !orbis::write_file(VERSION, text(old).as_bytes()) {
        orbis::remove_file(EBOOT);
        let back = orbis::rename_file(RUNNING, EBOOT);
        orbis::write_file(VERSION, text(own).as_bytes());
        return Err(format!("not changed, rename {r:#x}, put back {back:#x}"))
    }
    orbis::remove_file(TRYING);
    Ok(old)
}
/// R2 held while the program opens. Does not return when the previous version starts.
fn go_back(own: [u32; 3]) -> String {
    let old = match put_back(own) { Ok(v) => v, Err(e) => return e };
    log(&format!("update: back from {} to {}", text(own), text(old)));
    let r = orbis::load_exec(EBOOT);
    if r >= 0 { orbis::sleep_us(5_000_000) }
    format!("{} starts the next time, LoadExec {r:#x}", text(old))
}

fn number(s: &str) -> Option<[u32; 3]> {
    let mut p = s.trim().split('.').map(|x| x.parse().ok());
    let v = [p.next()??, p.next()??, p.next()??];
    p.next().is_none().then_some(v)
}
fn read(p: &CStr) -> Option<[u32; 3]> { number(core::str::from_utf8(&orbis::read_file::<32>(p)?).ok()?) }

/// The system refuses to overwrite a running program over FTP. So the running file gets another
/// name and an equal copy takes its place, which the next version may replace at any time.
fn make_replaceable() -> String {
    let t = orbis::now_us();
    if !orbis::copy_file(EBOOT, COPY) { orbis::remove_file(COPY); return "copy failed, close the program before the next update".into() }
    orbis::remove_file(RUNNING);
    let r = orbis::rename_file(EBOOT, RUNNING);
    if r < 0 { orbis::remove_file(COPY); return format!("rename failed {r:#x}, close the program before the next update") }
    let r = orbis::rename_file(COPY, EBOOT);
    if r < 0 { let back = orbis::rename_file(RUNNING, EBOOT); return format!("rename failed {r:#x}, put back {back:#x}") }
    RENAMED.store(true, core::sync::atomic::Ordering::Relaxed);
    format!("replaceable while running, {} ms", (orbis::now_us() - t) / 1000)
}

/// Does not return when a newer version starts. Otherwise says why this one keeps running.
pub fn start_newest(skip: bool, back: bool) -> String {
    let own = number(env!("CARGO_PKG_VERSION")).unwrap();
    if back { return go_back(own) }
    let Some(new) = read(VERSION) else { return "none delivered".into() };
    let name = format!("{}.{}.{}", new[0], new[1], new[2]);
    if new == own { return format!("this is the delivered version, {}", make_replaceable()) }
    if new < own { return format!("{name} is older, ignored") }
    if skip { return format!("{name} skipped with L1") }
    if read(TRYING) == Some(new) { return format!("{name} did not start last time, ignored") }
    if !orbis::write_file(TRYING, name.as_bytes()) { return "cannot write trying.txt".into() }
    log(&format!("update: starting {name} (if this is the last line, it crashed)"));
    let r = orbis::load_exec(EBOOT);
    // On success the system ends this process a little later.
    if r >= 0 { orbis::sleep_us(5_000_000) }
    format!("{name} not started, LoadExec {r:#x}")
}

/// The running version works. An older one that runs instead of it says nothing about it.
pub fn confirm() {
    let own = number(env!("CARGO_PKG_VERSION"));
    if read(TRYING) == own { orbis::remove_file(TRYING) }
    if let Some(own) = own { keep(own, if RENAMED.load(core::sync::atomic::Ordering::Relaxed) { RUNNING } else { EBOOT }) }
}

/// Keeping and going back with small files instead of programs, in the emulator only.
#[cfg(feature = "no-gpu-selftest")]
pub fn selftest() -> &'static str {
    let deliver = |v: &str| orbis::write_file(EBOOT, v.as_bytes()) && orbis::write_file(VERSION, v.as_bytes());
    let is = |p: &CStr, v: &str| orbis::read_file::<32>(p).is_some_and(|b| &b[..v.len()] == v.as_bytes());
    let (a, b, c) = ([9, 0, 1], [9, 0, 2], [9, 0, 3]);
    for p in [EBOOT, VERSION, GOOD[0], GOOD[1], PREVIOUS[0], PREVIOUS[1], COPY, RUNNING] { orbis::remove_file(p) }
    let mut ok = deliver("9.0.1") && put_back(a).is_err() && is(EBOOT, "9.0.1");
    keep(a, EBOOT);
    ok &= put_back(a).is_err() && deliver("9.0.2");
    // The new one does not run well: back to the one before.
    ok &= put_back(b) == Ok(a) && is(EBOOT, "9.0.1") && is(VERSION, "9.0.1");
    ok &= deliver("9.0.2"); keep(b, EBOOT); keep(b, EBOOT);
    ok &= is(GOOD[0], "9.0.2") && is(PREVIOUS[0], "9.0.1") && put_back(b) == Ok(a) && is(EBOOT, "9.0.1");
    // The older one runs again, and from it the way leads forward.
    keep(a, EBOOT);
    ok &= is(GOOD[0], "9.0.1") && is(PREVIOUS[0], "9.0.2") && put_back(a) == Ok(b);
    ok &= deliver("9.0.3") && put_back(c) == Ok(a);
    // A number without its file changes nothing.
    ok &= deliver("9.0.3"); orbis::remove_file(GOOD[0]);
    ok &= put_back(c).is_err() && is(EBOOT, "9.0.3") && is(VERSION, "9.0.3");
    for p in [EBOOT, VERSION, GOOD[0], GOOD[1], PREVIOUS[0], PREVIOUS[1], COPY, RUNNING] { orbis::remove_file(p) }
    if ok { "passed" } else { "FAILED" }
}
