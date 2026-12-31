//! Fresh versions delivered over FTP, so that the package is installed only once.
//!
//! The sender puts `eboot.bin` into /data/rostation/update and only then `version.txt`, so a
//! half-copied file is never started. The installed program compares the versions at start and
//! jumps into the newer one. A version that did not live long enough to draw 120 frames leaves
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

/// Does not return when a newer version starts. Otherwise says why this one keeps running.
pub fn start_newest(skip: bool) -> String {
    let own = number(env!("CARGO_PKG_VERSION")).unwrap();
    let Some(new) = read(VERSION) else { return "none delivered".into() };
    let name = format!("{}.{}.{}", new[0], new[1], new[2]);
    if new == own { return "this is the delivered version".into() }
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

/// The running version works.
pub fn confirm() { orbis::remove_file(TRYING) }
