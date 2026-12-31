//! The Play button. Roblox's menu publishes `Game.launch`; on Android the Java side listens and starts the game with
//! `nativeAppBridgeV2StartGameWithParam`. Without a listener the button does nothing (0.11.1).
//! The order of the calls is Cordial's (`game_launch.rs`, GPL-3.0).
use crate::{net::Locked, orbis::log};
use alloc::{ffi::CString, format, string::String, vec::Vec};
use android_loader::Library;
use core::{ffi::{c_char, c_int, CStr}};

const STRINGS: [&str; 13] = ["accessCode", "callId", "eventId", "gameId", "gameIdToExclude", "gameJoinContext", "isoContext", "joinAttemptId",
    "joinAttemptOrigin", "launchData", "linkCode", "referralPage", "reservedServerAccessCode"];
const NUMBERS: [&str; 4] = ["placeId", "conversationId", "referredByPlayerId", "joinRequestType"];
/// `StartGameFields` of third_party/android_java/cordial/init_params.cpp.
#[repr(C)]
struct Fields { strings: [*const c_char; 13], numbers: [i64; 3], request: i32 }

type E = *mut c_char;
extern "C" {
    fn cordial_messagebus_subscribe(f: usize, id: *const c_char, sink: extern "C" fn(*const c_char), e: E, n: usize) -> c_int;
    fn cordial_appbridge_start_game(f: usize, assets: *const c_char, w: c_int, h: c_int, p: *const Fields, out: *mut c_int, e: E, n: usize) -> c_int;
    fn cordial_appbridge_call_bare(f: usize, e: E, n: usize) -> c_int;
    fn cordial_appbridge_update_surface_app(f: usize, assets: *const c_char, w: c_int, h: c_int, e: E, n: usize) -> c_int;
    fn cordial_take_game_left() -> c_int;
}

/// The bus calls this on a thread of the client: only `step` may call back into it.
static ASKED: Locked<Vec<String>> = Locked::new(Vec::new());
extern "C" fn asked(json: *const c_char) {
    if json.is_null() { return }
    let s = unsafe { CStr::from_ptr(json) }.to_string_lossy().into_owned();
    ASKED.with(|a| a.push(s));
}

const GL: &str = "Java_com_roblox_engine_jni_NativeGLInterface_";
const NAMES: [&str; 7] = ["nativeAppBridgeV2StartGameWithParam", "nativeOnExperienceSessionResume", "nativeOnFragmentStart", "nativeOnExperienceSessionPause",
    "nativeOnFragmentStop", "nativeAppBridgeV2LeaveGame", "nativeAppBridgeV2UpdateSurfaceAppWithPlatformParams"];

/// Belongs to the thread that plays the main thread of the Android application.
pub struct Launch { calls: [usize; 7], playing: bool }
impl Launch {
    /// Before the menu starts.
    pub fn new(lib: &Library) -> Self {
        let calls = NAMES.map(|n| lib.symbol(&format!("{GL}{n}")).map_or_else(|| { log(&format!("game: {n} is not in this library")); 0 }, |p| p as usize));
        let bus = lib.symbol("Java_com_roblox_universalapp_messagebus_MessageBus_doSubscribeRaw").map_or(0, |p| p as usize);
        if bus == 0 { log("game: this library has no message bus, Play will do nothing") }
        else { run("listening for Play", |e, n| unsafe { cordial_messagebus_subscribe(bus, c"Game.launch".as_ptr(), asked, e, n) }); }
        Self { calls, playing: false }
    }
    fn bare(&self, which: &[usize]) {
        for &i in which { if self.calls[i] != 0 { run(NAMES[i], |e, n| unsafe { cordial_appbridge_call_bare(self.calls[i], e, n) }); } }
    }
    pub fn step(&mut self, assets: &CStr, w: c_int, h: c_int) {
        // The emulator has nobody to press the button.
        #[cfg(feature = "no-gpu-selftest")]
        {
            static N: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
            if N.fetch_add(1, core::sync::atomic::Ordering::Relaxed) == 150 { asked(c"{\"placeId\":1818,\"joinAttemptOrigin\":\"check\"}".as_ptr()) }
        }
        for json in ASKED.with(core::mem::take) {
            let Some((values, names)) = parse(&json) else { log(&format!("game: Play sent {} bytes that are not understood", json.len())); continue };
            // Names only: the values can hold invitations.
            log(&format!("game: Play, place {}, with {}", values.1[0], names.join(" ")));
            let text = values.0.map(|s| CString::new(s).unwrap_or_default());
            let [a, b, c, request] = values.1;
            let f = Fields { strings: core::array::from_fn(|i| text[i].as_ptr()), numbers: [a, b, c], request: request as i32 };
            let mut out = 0;
            if self.calls[0] == 0 { continue }
            if run(NAMES[0], |e, n| unsafe { cordial_appbridge_start_game(self.calls[0], assets.as_ptr(), w, h, &f, &mut out, e, n) }) {
                log(&format!("game: the client answered {out}"));
                self.playing = true;
                self.bare(&[1, 2]);
            }
        }
        if unsafe { cordial_take_game_left() } != 0 {
            log("game: left");
            if core::mem::take(&mut self.playing) {
                self.bare(&[3, 4, 5]);
                if self.calls[6] != 0 { run(NAMES[6], |e, n| unsafe { cordial_appbridge_update_surface_app(self.calls[6], assets.as_ptr(), w, h, e, n) }); }
            }
        }
    }
}

fn run(what: &str, f: impl FnOnce(E, usize) -> c_int) -> bool {
    let mut e = [0u8; 256];
    log(&format!("game: {what}"));
    let r = f(e.as_mut_ptr().cast(), e.len());
    if r < 0 { let n = e.iter().position(|c| *c == 0).unwrap_or(0); log(&format!("game: {what} failed: {}", String::from_utf8_lossy(&e[..n]))) }
    r >= 0
}

/// The text of a JSON string; `at` stands after the opening quote and ends after the closing one.
fn string(b: &[u8], at: &mut usize) -> Option<String> {
    let mut out: Vec<u16> = Vec::new();
    let mut raw: Vec<u8> = Vec::new();
    let mut text = String::new();
    loop {
        let c = *b.get(*at)?;
        *at += 1;
        if c != b'\\' || b.get(*at) != Some(&b'u') { if !out.is_empty() { text.push_str(&String::from_utf16_lossy(&out)); out.clear() } }
        if c != b'"' && c != b'\\' { raw.push(c); continue }
        text.push_str(core::str::from_utf8(&raw).ok()?);
        raw.clear();
        if c == b'"' { return Some(text) }
        let e = *b.get(*at)?;
        *at += 1;
        match e {
            b'u' => { out.push(u16::from_str_radix(core::str::from_utf8(b.get(*at..*at + 4)?).ok()?, 16).ok()?); *at += 4 }
            b'n' => text.push('\n'), b't' => text.push('\t'), b'r' => text.push('\r'), b'b' => text.push('\u{8}'), b'f' => text.push('\u{c}'),
            c => text.push(c as char),
        }
    }
}

type Values = ([String; 13], [i64; 4]);
/// The payload is one flat object. A number may come as text. `None`: not such an object, or no place.
fn parse(json: &str) -> Option<(Values, Vec<String>)> {
    let b = json.as_bytes();
    let (mut v, mut names): (Values, _) = (Default::default(), Vec::new());
    let mut at = 0;
    let skip = |at: &mut usize| while b.get(*at).is_some_and(|c| c.is_ascii_whitespace()) { *at += 1 };
    let mut eat = |at: &mut usize, c: u8| { skip(at); (b.get(*at) == Some(&c)).then(|| *at += 1) };
    eat(&mut at, b'{')?;
    if eat(&mut at, b'}').is_none() {
        loop {
            eat(&mut at, b'"')?;
            let key = string(b, &mut at)?;
            eat(&mut at, b':')?;
            let value = if eat(&mut at, b'"').is_some() { string(b, &mut at)? } else {
                // A number, true, false, null, or something nested that is passed over.
                let (from, mut deep) = (at, 0);
                loop {
                    match *b.get(at)? {
                        b'"' => { at += 1; string(b, &mut at)?; continue }
                        b'{' | b'[' => deep += 1,
                        b'}' | b']' if deep > 0 => deep -= 1,
                        b',' | b'}' if deep == 0 => break,
                        _ => {}
                    }
                    at += 1;
                }
                json.get(from..at)?.trim().into()
            };
            let name = if key == "gameInstanceId" { "gameId" } else { &key };
            if let Some(i) = STRINGS.iter().position(|s| *s == name) { if value != "null" { v.0[i] = value } names.push(key) }
            else if let Some(i) = NUMBERS.iter().position(|s| *s == name) { v.1[i] = value.parse().ok()?; names.push(key) }
            else { names.push(format!("({key})")) }
            if eat(&mut at, b',').is_some() { continue }
            eat(&mut at, b'}')?;
            break;
        }
    }
    (v.1[0] > 0).then_some((v, names))
}

/// For the check at the start: the reader above needs no client.
pub fn check() -> bool {
    parse(r#"{"placeId":"1818","joinAttemptId":"a-\u0041\"b","isPlayTogetherGame":false,"x":{"y":[1,"}"]},"gameInstanceId":"q"}"#)
        .is_some_and(|(v, n)| v.1[0] == 1818 && v.0[7] == "a-A\"b" && v.0[3] == "q" && n.len() == 5)
        && parse("{}").is_none() && parse("{\"placeId\":{}}").is_none()
}
