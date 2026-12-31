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

fn number(s: &str) -> Option<[u32; 3]> {
    let mut p = s.trim().split('.').map(|x| x.parse().ok());
    let v = [p.next()??, p.next()??, p.next()??];
    p.next().is_none().then_some(v)
}
fn read(p: &CStr) -> Option<[u32; 3]> { number(core::str::from_utf8(&orbis::read_file::<32>(p)?).ok()?) }

/// The system refuses to overwrite a running program over FTP. So the running file gets another
/// name and an equal copy takes its place, which the next version may replace at any time.
fn make_replaceable() -> String {
    const COPY: &CStr = c"/data/rostation/update/copy.bin";
    const RUNNING: &CStr = c"/data/rostation/update/running.bin";
    let t = orbis::now_us();
    if !orbis::copy_file(EBOOT, COPY) { orbis::remove_file(COPY); return "copy failed, close the program before the next update".into() }
    orbis::remove_file(RUNNING);
    let r = orbis::rename_file(EBOOT, RUNNING);
    if r < 0 { orbis::remove_file(COPY); return format!("rename failed {r:#x}, close the program before the next update") }
    let r = orbis::rename_file(COPY, EBOOT);
    if r < 0 { let back = orbis::rename_file(RUNNING, EBOOT); return format!("rename failed {r:#x}, put back {back:#x}") }
    format!("replaceable while running, {} ms", (orbis::now_us() - t) / 1000)
}

/// Does not return when a newer version starts. Otherwise says why this one keeps running.
pub fn start_newest(skip: bool) -> String {
    let own = number(env!("CARGO_PKG_VERSION")).unwrap();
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
pub fn confirm() { if read(TRYING) == number(env!("CARGO_PKG_VERSION")) { orbis::remove_file(TRYING) } }
