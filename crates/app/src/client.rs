//! The start of the client's application, in the order in which the Android app calls its library.
//! The order is Cordial's (`cordial-run/activity.rs`, `app_bridge.rs`), without GameActivity.
use crate::{memory, orbis::{self, log}, net::Locked};
use alloc::{ffi::CString, format, string::String, vec::Vec};
use android_loader::Library;
use core::{ffi::{c_char, c_int, CStr}, mem::transmute as to, ptr};

type E = *mut c_char;
extern "C" {
    fn cordial_call_static_strings(f: usize, class: *const c_char, args: *const *const c_char, n: usize, e: E, en: usize) -> c_int;
    fn cordial_call_static_bool_string(f: usize, class: *const c_char, flag: c_int, text: *const c_char, e: E, en: usize) -> c_int;
    fn cordial_set_device_info(f: usize, w: c_int, h: c_int, e: E, en: usize) -> c_int;
    fn cordial_init_storage_manager(f: usize, a: *const c_char, b: *const c_char, e: E, en: usize) -> c_int;
    fn cordial_asset_manager_init(f: usize, e: E, en: usize) -> c_int;
    fn cordial_local_storage_set_platform_impl(f: usize, e: E, en: usize) -> c_int;
    fn cordial_set_init_params(f: usize, assets: *const c_char, w: c_int, h: c_int, e: E, en: usize) -> c_int;
    fn cordial_update_screen_orientation(f: usize, w: c_int, h: c_int, e: E, en: usize) -> c_int;
    fn cordial_init_client_settings(f: usize, a: *const c_char, b: *const c_char, c: *const c_char, r: *mut c_int, e: E, en: usize) -> c_int;
    fn cordial_init_flags(f: usize, names: *const c_char, e: E, en: usize) -> c_int;
    fn cordial_read_local_flags(f: usize, e: E, en: usize) -> c_int;
    fn cordial_call_bare(f: usize, e: E, en: usize) -> c_int;
    fn cordial_activity_lifecycle(f: usize, activity: *const c_char, e: E, en: usize) -> c_int;
    fn cordial_appbridge_call_bare(f: usize, e: E, en: usize) -> c_int;
    fn cordial_appbridge_init(f: usize, assets: *const c_char, w: c_int, h: c_int, e: E, en: usize) -> c_int;
    fn cordial_appbridge_start_app(f: usize, assets: *const c_char, w: c_int, h: c_int, e: E, en: usize) -> c_int;
    fn cordial_post_client_settings_loaded(f: usize, e: E, en: usize) -> c_int;
    fn cordial_set_display_size(w: c_int, h: c_int);
    fn cordial_set_ui_mode_night(night: c_int);
    fn cordial_set_touchscreen_present(present: c_int);
    fn cordial_app_ready_set_sink(f: extern "C" fn(*const c_char));
    fn cordial_build_user_agent(b: *mut c_char, n: usize) -> usize;
}

const FILES: &CStr = c"/data/data/com.roblox.client/files";
const CACHE: &CStr = c"/data/data/com.roblox.client/cache";
const EXTERNAL: &CStr = c"/sdcard/Android/data/com.roblox.client/files";
/// Where the `assets/content` folder of the APK lies.
pub const CONTENT: &CStr = c"/data/app/assets/content";
const GL: &str = "Java_com_roblox_engine_jni_NativeGLInterface_";
const SET: &str = "Java_com_roblox_engine_jni_NativeSettingsInterface_";
const SET_CLASS: &CStr = c"com/roblox/engine/jni/NativeSettingsInterface";
const GL_CLASS: &CStr = c"com/roblox/engine/jni/NativeGLInterface";
pub const W: c_int = 1920;
pub const H: c_int = 1080;

static STEP: Locked<String> = Locked::new(String::new());
pub fn step_name() -> String { STEP.with(|s| s.clone()) }

/// The screen the application last said was ready.
static SCREEN: Locked<String> = Locked::new(String::new());
extern "C" fn ready(name: *const c_char) {
    if name.is_null() { return }
    let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
    log(&format!("client: Roblox says its screen \"{name}\" is ready"));
    SCREEN.with(|s| *s = name.into_owned());
}
pub fn screen() -> Option<String> { SCREEN.with(|s| (!s.is_empty()).then(|| s.clone())) }

/// The client reads the state of its memory from the files of Linux. These have the real numbers of the PS4.
pub fn proc_files() {
    let (all, free) = (orbis::direct_memory(), memory::free_memory());
    let used = all - free.min(all);
    // Every page given out here is backed by memory at once, so nothing can be promised beyond it: 2 means that.
    // The client's allocator (mimalloc) then asks for addresses first and for memory when it needs it.
    static ONCE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
    if !ONCE.swap(true, core::sync::atomic::Ordering::Relaxed) { orbis::write_file(c"/data/rostation/root/proc/sys/vm/overcommit_memory", b"2\n"); }
    let put = |name: &str, text: String| {
        let (Ok(a), Ok(b)) = (CString::new(format!("/data/rostation/root/proc/{name}.new")), CString::new(format!("/data/rostation/root/proc/{name}"))) else { return };
        if orbis::write_file(&a, text.as_bytes()) { orbis::rename_file(&a, &b); }
    };
    put("meminfo", format!("MemTotal:       {:>8} kB\nMemFree:        {:>8} kB\nMemAvailable:   {:>8} kB\nBuffers:               0 kB\nCached:                0 kB\nSwapTotal:             0 kB\nSwapFree:              0 kB\n", all >> 10, free >> 10, free >> 10));
    put("self/statm", format!("{0} {0} 0 0 0 {0} 0\n", used >> 12));
    put("self/status", format!("Name:\troblox\nState:\tR (running)\nVmPeak:\t{0:>8} kB\nVmSize:\t{0:>8} kB\nVmHWM:\t{0:>8} kB\nVmRSS:\t{0:>8} kB\nVmSwap:\t       0 kB\n", used >> 10));
}

struct Calls<'a> { lib: &'a Library, failed: u32, done: u32 }
impl Calls<'_> {
    /// Logs before the call: when it crashes, the last line says where.
    fn call(&mut self, name: &str, f: impl FnOnce(usize, E, usize) -> c_int) -> bool {
        let short = name.rsplit('_').next().unwrap_or(name);
        let Some(p) = self.lib.symbol(name) else { log(&format!("client step: {short} is not in this library")); self.failed += 1; return false };
        STEP.with(|s| *s = short.into());
        let (t, mut e) = (orbis::now_us(), [0u8; 256]);
        log(&format!("client step: {short}"));
        let r = f(p as usize, e.as_mut_ptr().cast(), e.len());
        let ms = (orbis::now_us() - t) / 1000;
        if ms > 20 { log(&format!("client step: {short} took {ms} ms")) }
        if r < 0 { let n = e.iter().position(|c| *c == 0).unwrap_or(0); log(&format!("client step: {short} failed: {}", String::from_utf8_lossy(&e[..n]))); self.failed += 1; return false }
        self.done += 1;
        true
    }
    fn strings(&mut self, name: &str, class: &CStr, args: &[&CStr]) {
        let a: Vec<_> = args.iter().map(|s| s.as_ptr()).collect();
        self.call(name, |f, e, n| unsafe { cordial_call_static_strings(f, class.as_ptr(), a.as_ptr(), a.len(), e, n) });
    }
}

fn folders() {
    for f in ["sdcard", "sdcard/Android", "sdcard/Android/data", "sdcard/Android/data/com.roblox.client", "sdcard/Android/data/com.roblox.client/files", "data", "data/app", "data/app/assets",
        "data/data", "data/data/com.roblox.client", "data/data/com.roblox.client/shared_prefs"] { make(f) }
    for f in ["files", "files/exe", "files/appData", "files/appData/LocalStorage", "files/appData/OTAPatchBackups", "files/appData/rbx-storage", "files/appData/ClientSettings", "files/appData/logs", "cache", "cache/ContentProvider_2", "cache/rbx-storage", "cache/sounds"] {
        make(&format!("data/data/com.roblox.client/{f}"))
    }
}
fn make(f: &str) { if let Ok(p) = CString::new(format!("/data/rostation/root/{f}")) { orbis::make_dir(&p) } }

/// Before the library's constructors: its allocator reads `/proc` there.
pub fn prepare() {
    folders();
    for f in ["proc", "proc/self", "proc/sys", "proc/sys/vm"] { make(f) }
    proc_files();
}

/// The version is in the library as text: `2.751.0.1608`.
pub fn version(file: &[u8]) -> CString {
    let good = |b: &[u8]| {
        let n = b.iter().take(20).position(|c| *c == 0)?;
        let s = core::str::from_utf8(&b[..n]).ok()?;
        let p: Vec<_> = s.split('.').collect();
        (p.len() == 4 && p[1].len() == 3 && p.iter().all(|x| !x.is_empty() && x.bytes().all(|c| c.is_ascii_digit()))).then(|| CString::new(s).ok())?
    };
    let mut at = 0;
    while let Some(n) = file[at..].iter().position(|c| *c == b'2') {
        at += n + 1;
        if at > 1 && file[at - 2] == 0 && file.get(at) == Some(&b'.') { if let Some(v) = good(&file[at - 1..]) { return v } }
    }
    CString::default()
}

/// Everything up to the call that hands over the window. `surface` makes that call too.
pub unsafe fn start(lib: &Library, version: &CStr, surface: bool) -> Result<(String, crate::launch::Launch), String> {
    let mut c = Calls { lib, failed: 0, done: 0 };
    folders();
    crate::files::drop_empty_caches();
    for f in ["proc", "proc/self", "proc/sys", "proc/sys/vm"] { make(f) }
    proc_files();
    cordial_app_ready_set_sink(ready);
    let looper = android_runtime::resolve("ALooper_prepare").ok_or("no looper")?;
    to::<usize, extern "C" fn(c_int) -> usize>(looper)(0);
    let has = |p: &str| CString::new(format!("/data/rostation/root{p}")).is_ok_and(|p| orbis::exists(&p));
    log(&format!("client: version {}, assets {}, certificates {}", version.to_string_lossy(), if has("/data/app/assets/content") { "are there" } else { "are missing" }, if has("/data/data/com.roblox.client/files/exe/cacert.pem") { "are there" } else { "are missing" }));

    cordial_set_ui_mode_night(1);
    cordial_set_touchscreen_present(0);
    cordial_set_display_size(W, H);
    let own = |n: &str| format!("{SET}{n}");
    c.strings(&own("nativeSetBaseUrl"), SET_CLASS, &[c"https://www.roblox.com/", c"https://api.roblox.com/"]);
    let dirs = |c: &mut Calls| {
        c.strings(&own("nativeSetFilesDirectory"), SET_CLASS, &[FILES]);
        c.strings(&own("nativeSetCacheDirectory"), SET_CLASS, &[CACHE]);
        c.strings(&own("nativeSetExternalDirectory"), SET_CLASS, &[EXTERNAL]);
        c.strings(&own("nativeSetBaseDataDirectories"), SET_CLASS, &[FILES, CACHE]);
    };
    dirs(&mut c);

    // The flags come from Roblox. Without a file the client uses the values built into it.
    let settings = crate::settings::load().and_then(|b| CString::new(b).ok());
    log(&format!("client: settings {}", settings.as_ref().map_or("built in".into(), |s| format!("{} bytes", s.as_bytes().len()))));
    let settings = settings.unwrap_or(c"{\"applicationSettings\":{}}".into());
    let mut code = 0;
    c.call(&format!("{GL}nativeInitClientSettings"), |f, e, n| cordial_init_client_settings(f, settings.as_ptr(), c"".as_ptr(), c"".as_ptr(), &mut code, e, n));
    log(&format!("client: nativeInitClientSettings answered {code}"));
    let names = CString::new(include_str!("flag-names.txt")).unwrap();
    c.call("Java_com_roblox_client_flags_FlagJniInterface_nativeInitializeNativeFlags", |f, e, n| cordial_init_flags(f, names.as_ptr(), e, n));

    c.call(&own("nativeSetDeviceInfo"), |f, e, n| cordial_set_device_info(f, W, H, e, n));
    let storage = "Java_com_roblox_client_LocalStorageManager_initStorageManagerNativeV3";
    c.call(storage, |f, e, n| cordial_init_storage_manager(f, FILES.as_ptr(), CACHE.as_ptr(), e, n));
    c.strings(&own("nativeSetDefaultAppPolicyFile"), SET_CLASS, &[c"content/guac/defaultConfigs/GuacDefaultPolicy-GlobalDist.json"]);
    c.strings(&own("nativeSetPreferencesFile"), SET_CLASS, &[c"/data/data/com.roblox.client/files/appData/GlobalBasicSettings_13.xml"]);
    c.strings("Java_com_roblox_client_startup_MainGameActivity_nativeSetAssetPath", c"com/roblox/client/startup/MainGameActivity", &[CONTENT]);
    c.strings(&own("nativeSetRobloxVersion"), SET_CLASS, &[version]);
    c.strings(&own("nativeOverrideChannelPlatformName"), SET_CLASS, &[c"GoogleAndroidApp"]);
    c.strings(&own("nativeSetRobloxChannel"), SET_CLASS, &[c"production"]);
    dirs(&mut c);
    let mut ua = [0u8; 512];
    cordial_build_user_agent(ua.as_mut_ptr().cast(), ua.len());
    if let Ok(u) = CStr::from_bytes_until_nul(&ua) { log(&format!("client: user agent {}", u.to_string_lossy())); c.strings(&format!("{GL}setWebviewUserAgent"), GL_CLASS, &[u]) }
    c.call("Java_com_roblox_client_JNIAAssetManagerSetup_initNative", |f, e, n| cordial_asset_manager_init(f, e, n));
    c.call("Java_com_roblox_protocols_localstorageplatforminterface_generated_ILocalStorageHandlerCore_setPlatformImpl", |f, e, n| cordial_local_storage_set_platform_impl(f, e, n));
    c.call("Java_com_roblox_client_startup_MainGameActivity_nativeAppBridgeSetInitParams", |f, e, n| cordial_set_init_params(f, CONTENT.as_ptr(), W, H, e, n));
    c.call("Java_com_roblox_engine_jni_NativeInputInterface_nativeUpdateScreenOrientation", |f, e, n| cordial_update_screen_orientation(f, W, H, e, n));
    c.call(&format!("{GL}readLocalFlags"), |f, e, n| cordial_read_local_flags(f, e, n));
    c.call("Java_com_roblox_client_startup_MainGameActivity_nativeRetryInit", |f, e, n| cordial_call_bare(f, e, n));
    for s in ["PreCreated", "Created", "PostCreated", "PreStarted", "Started", "PostStarted", "PreResumed", "Resumed", "PostResumed"] {
        c.call(&format!("Java_com_roblox_universalapp_activitylifecyclecallbacks_JNIActivityLifecycleCallbacks_nativeOn{s}"), |f, e, n| cordial_activity_lifecycle(f, c"com.roblox.client.ActivityNativeMain".as_ptr(), e, n));
    }
    for s in ["nativeGameGlobalInit", "nativeUpdateAdapterInit"] { c.call(&format!("{GL}{s}"), |f, e, n| cordial_appbridge_call_bare(f, e, n)); }

    c.call(&format!("{GL}nativeAppBridgeV2InitWithParams"), |f, e, n| cordial_appbridge_init(f, CONTENT.as_ptr(), W, H, e, n));
    // As in `ActivityNativeMain`: the listener is there before the menu starts.
    if !crate::launch::check() { log("game: the reader of the Play message is broken") }
    let launch = crate::launch::Launch::new(lib);
    c.call(&format!("{GL}nativeAppBridgeStartLuaAppDM"), |f, e, n| cordial_appbridge_call_bare(f, e, n));
    c.call(&format!("{GL}setTaskSchedulerBackgroundMode"), |f, e, n| cordial_call_static_bool_string(f, GL_CLASS.as_ptr(), 0, c"ASMA.start".as_ptr(), e, n));
    if surface {
        c.call(&format!("{GL}nativeAppBridgeV2StartAppWithParams"), |f, e, n| cordial_appbridge_start_app(f, CONTENT.as_ptr(), W, H, e, n));
    }
    pump(250);
    c.call(&format!("{GL}nativePostClientSettingsLoadedInitialization3"), |f, e, n| cordial_post_client_settings_loaded(f, e, n));
    STEP.with(|s| *s = "the message loop".into());
    Ok((format!("{} calls answered, {} failed", c.done, c.failed), launch))
}

/// The message loop of the Android main thread.
pub fn pump(ms: i32) {
    let Some(p) = android_runtime::resolve("ALooper_pollOnce") else { return };
    let end = orbis::now_us() + ms as u64 * 1000;
    loop {
        let left = (end.saturating_sub(orbis::now_us()) / 1000).min(10) as c_int;
        unsafe { to::<usize, extern "C" fn(c_int, *mut c_int, *mut c_int, *mut usize) -> c_int>(p)(left, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()); }
        if orbis::now_us() >= end { break }
    }
}
