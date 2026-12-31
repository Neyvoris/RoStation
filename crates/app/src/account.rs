//! The sign-in, kept across a restart. The client holds its cookies in memory only and leaves keeping them to the
//! Java side of its Android application. What has to be called and when is Cordial's (`cookies.rs`, `identity.rs`, GPL-3.0).
//!
//! The file is a live session: whoever has it is signed in. Nothing here logs a cookie, a name or a number of a user.
use crate::{launch::fields, net::Locked, orbis::{self, log}};
use alloc::{ffi::CString, format, string::{String, ToString}, vec, vec::Vec};
use android_loader::Library;
use core::{ffi::{c_char, c_int, CStr}, sync::atomic::{AtomicU64, Ordering::*}};

extern "C" {
    fn cordial_cookies_get_for_domain(f: usize, class: *const c_char, domain: *const c_char, out: *mut c_char, cap: usize, needed: *mut usize, e: *mut c_char, en: usize) -> c_int;
    fn cordial_call_static_strings(f: usize, class: *const c_char, args: *const *const c_char, n: usize, e: *mut c_char, en: usize) -> c_int;
}
const CLASS: &CStr = c"com/roblox/engine/jni/NativeSettingsInterface";
const FOLDER: &CStr = c"/data/rostation/account";
const FILE: &CStr = c"/data/rostation/account/session";
const NEW: &CStr = c"/data/rostation/account/session.new";
const HEADER: &str = "RoStation session 1. Treat this file as a password.";
const HOSTS: [&str; 4] = ["roblox.com", ".roblox.com", "apis.roblox.com", "auth.roblox.com"];
const SESSION: &str = ".ROBLOSECURITY=";

/// What the client said about who signed in. Nothing is written while this is empty.
static WHO: Locked<Option<String>> = Locked::new(None);
/// When to look at the cookies next.
static NEXT: AtomicU64 = AtomicU64::new(0);

pub fn signed_in(json: &str) {
    WHO.with(|w| *w = Some(json.replace(['\n', '\r'], " ")));
    NEXT.store(orbis::now_us() + 2_000_000, Relaxed);
}
/// Also when Roblox no longer accepts the session. The lock keeps `save` from writing an older one afterwards.
pub fn signed_out() { WHO.with(|w| { *w = None; orbis::remove_file(NEW); orbis::remove_file(FILE) }) }

/// The client gives records of seven fields (Netscape's form) and takes only `name=value`.
fn pairs(records: &str) -> String {
    records.split("; ").filter_map(|r| {
        let f: Vec<_> = r.split('\t').collect();
        (f.len() >= 7 && !f[f.len() - 2].is_empty()).then(|| format!("{}={}", f[f.len() - 2], f[f.len() - 1]))
    }).collect::<Vec<_>>().join("; ")
}
type Jar = Vec<(String, String)>;
fn write(who: &str, jar: &Jar) -> String {
    let mut s = format!("{HEADER}\n{who}\n");
    for (host, c) in jar { if !c.contains(['\n', '\t']) { s += &format!("{host}\t{c}\n") } }
    // A half-written file has no such line.
    s + "end\n"
}
fn read(text: &str) -> Option<(String, Jar)> {
    let mut l = text.strip_suffix("\nend\n")?.lines();
    if l.next()? != HEADER { return None }
    Some((l.next()?.into(), l.filter_map(|x| x.split_once('\t').map(|(a, b)| (a.into(), b.into()))).collect()))
}

pub struct Account { get: usize, set: usize, last: String }
impl Account {
    pub fn new(lib: &Library) -> Self {
        let f = |n: &str| lib.symbol(&format!("Java_com_roblox_engine_jni_NativeSettingsInterface_{n}")).map_or_else(|| { log(&format!("account: {n} is not in this library, the sign-in cannot be kept")); 0 }, |p| p as usize);
        Self { get: f("nativeGetCookiesForDomain"), set: f("nativeSetMultipleCookies"), last: String::new() }
    }
    fn cookies(&self, host: &str) -> String {
        let (mut b, mut n, mut e) = (vec![0u8; 1 << 16], 0, [0u8; 256]);
        let Ok(h) = CString::new(host) else { return String::new() };
        if self.get == 0 { return String::new() }
        if unsafe { cordial_cookies_get_for_domain(self.get, CLASS.as_ptr(), h.as_ptr(), b.as_mut_ptr().cast(), b.len(), &mut n, e.as_mut_ptr().cast(), e.len()) } < 0 { log(&format!("account: the cookies of {host} cannot be read, {n} bytes")); return String::new() }
        b.truncate(n);
        pairs(&String::from_utf8_lossy(&b))
    }
    /// Gives the cookies to the client. How many of them it has afterwards, and how many there were.
    fn give(&self, jar: &Jar) -> (usize, usize) {
        let count = |s: &str| s.split("; ").filter(|p| !p.is_empty()).count();
        let (mut has, mut all) = (0, 0);
        for (host, c) in jar {
            let (Ok(h), Ok(v)) = (CString::new(host.as_str()), CString::new(c.as_str())) else { continue };
            let mut e = [0u8; 256];
            all += count(c);
            if self.set != 0 && unsafe { cordial_call_static_strings(self.set, CLASS.as_ptr(), [h.as_ptr(), v.as_ptr()].as_ptr(), 2, e.as_mut_ptr().cast(), e.len()) } >= 0 { has += count(&self.cookies(host)).min(count(c)) }
        }
        (has, all)
    }
    /// After `nativeAppBridgeV2InitWithParams`, before which the client drops cookies without a word, and before the
    /// menu starts. Gives back who was signed in, in the client's own words.
    pub fn restore(&mut self) -> Option<String> {
        #[cfg(feature = "no-gpu-selftest")]
        self.check();
        let Some(b) = orbis::read_file::<{ 1 << 18 }>(FILE) else { log("account: no sign-in is kept"); return None };
        let Some((who, jar)) = read(&String::from_utf8_lossy(&b)).filter(|(w, j)| fields(w).is_some() && j.iter().any(|c| c.1.contains(SESSION))) else { log("account: the kept sign-in is damaged and not used"); return None };
        let (has, all) = self.give(&jar);
        log(&format!("account: a kept sign-in is used, the client has {has} of {all} cookies"));
        WHO.with(|w| *w = Some(who.clone()));
        NEXT.store(orbis::now_us() + 20_000_000, Relaxed);
        self.last = write(&who, &jar);
        Some(who)
    }
    /// On the thread that plays Android's main thread. Roblox renews cookies, so this looks again and again.
    pub fn step(&mut self) {
        let now = orbis::now_us();
        if now < NEXT.load(Relaxed) || WHO.with(|w| w.is_none()) { return }
        NEXT.store(now + 15_000_000, Relaxed);
        let jar: Jar = HOSTS.iter().map(|h| (h.to_string(), self.cookies(h))).filter(|c| !c.1.is_empty()).collect();
        if !jar.iter().any(|c| c.1.contains(SESSION)) { return }
        WHO.with(|w| {
            let Some(who) = w else { return };
            let text = write(who, &jar);
            if text == self.last && orbis::exists(FILE) { return }
            orbis::make_dir(FOLDER);
            let first = !orbis::exists(FILE);
            // Another name first, so a crash leaves either the old or the new one.
            let r = if orbis::write_private(NEW, text.as_bytes()) { orbis::rename_file(NEW, FILE) } else { -1 };
            if r < 0 { orbis::remove_file(NEW); return log(&format!("account: the sign-in cannot be kept, {r:#x}")) }
            if first { log("account: the sign-in is kept for the next start") }
            self.last = text;
        })
    }
    /// With made-up cookies, in the emulator only.
    #[cfg(feature = "no-gpu-selftest")]
    fn check(&mut self) {
        let who = "{\"userId\":1,\"username\":\"check\"}";
        let jar = vec![("roblox.com".to_string(), "ROSTATIONCHECK=a=b; .ROBLOSECURITY=not-a-session".to_string())];
        let text = write(who, &jar);
        let reads = read(&text) == Some((who.into(), jar.clone())) && read(&text[..text.len() - 5]).is_none() && pairs("#HttpOnly_.x\tTRUE\t/\tFALSE\t0\tA\tb=c; .x\tTRUE\t/\tFALSE\t0\tD\te") == "A=b=c; D=e";
        let given = self.give(&jar);
        signed_in(who);
        NEXT.store(0, Relaxed);
        self.step();
        let kept = orbis::read_file::<{ 1 << 18 }>(FILE).and_then(|b| read(&String::from_utf8_lossy(&b)));
        let good = kept.as_ref().is_some_and(|(w, j)| w == who && j.iter().any(|c| c.1.contains("ROSTATIONCHECK=a=b") && c.1.contains(".ROBLOSECURITY=not-a-session")));
        let back = kept.map_or((0, 1), |k| self.give(&k.1));
        signed_out();
        NEXT.store(0, Relaxed);
        self.step();
        log(&format!("account check: form {reads}, client has {} of {}, kept {good}, given back {} of {}, gone after signing out {}", given.0, given.1, back.0, back.1, !orbis::exists(FILE)));
        self.last.clear();
    }
}
