//! Roblox's own settings document, which its Android app downloads before it starts the client.
//!
//! Without it the client uses the values built into the library. On the PS4 (0.11.1) it then asked the Java side for a
//! login screen that this build of the app does not have, and waited for ever.
//! The document is public: no account, no cookie. It is passed on as it came.
use crate::orbis;
use alloc::vec::Vec;
#[cfg(not(feature = "no-gpu-selftest"))]
use {alloc::format, core::ffi::{c_char, c_int, c_void}};

const FILE: &core::ffi::CStr = c"/data/rostation/client/settings.json";
#[cfg(not(feature = "no-gpu-selftest"))]
const URL: &core::ffi::CStr = c"https://clientsettingscdn.roblox.com/v2/settings/application/GoogleAndroidApp";

/// The newest document, or the one kept from an earlier start.
pub fn load() -> Option<Vec<u8>> {
    #[cfg(not(feature = "no-gpu-selftest"))]
    {
        const TRY: &core::ffi::CStr = c"/data/rostation/client/settings.try";
        const NEW: &core::ffi::CStr = c"/data/rostation/client/settings.new";
        // The file stays behind when the program died in here: then the next start goes without a download.
        if orbis::exists(TRY) { orbis::remove_file(TRY); orbis::log("settings: the last download did not end, this start uses the kept file"); }
        else {
            orbis::write_file(TRY, b"1");
            let t = orbis::now_us();
            let got = unsafe { download() };
            orbis::remove_file(TRY);
            let ms = (orbis::now_us() - t) / 1000;
            match got {
                Ok(b) if plausible(&b) => {
                    let kept = orbis::write_file(NEW, &b) && { orbis::remove_file(FILE); orbis::rename_file(NEW, FILE) >= 0 };
                    orbis::log(&format!("settings: {} bytes from Roblox in {ms} ms, kept {kept}", b.len()));
                    return Some(b);
                }
                Ok(b) => orbis::log(&format!("settings: {} bytes that are not the document, {ms} ms", b.len())),
                Err((what, code)) => orbis::log(&format!("settings: {what} gave {code:#x}, {ms} ms")),
            }
        }
    }
    orbis::read_all(FILE).filter(|b| plausible(b))
}

fn plausible(b: &[u8]) -> bool {
    b.len() > 10_000 && b[b.len().saturating_sub(4)..].contains(&b'}') && b.windows(21).take(4096).any(|w| w == b"\"applicationSettings\"")
}

#[cfg(not(feature = "no-gpu-selftest"))]
crate::late::late! { Net;
    "sceNetInit" fn sceNetInit() -> c_int;
    "sceNetPoolCreate" fn sceNetPoolCreate(n: *const c_char, size: c_int, f: c_int) -> c_int;
    "sceNetPoolDestroy" fn sceNetPoolDestroy(p: c_int) -> c_int;
}
#[cfg(not(feature = "no-gpu-selftest"))]
crate::late::late! { Ssl;
    "sceSslInit" fn sceSslInit(size: usize) -> c_int;
    "sceSslTerm" fn sceSslTerm(c: c_int) -> c_int;
}
#[cfg(not(feature = "no-gpu-selftest"))]
crate::late::late! { Http;
    "sceHttpInit" fn sceHttpInit(net: c_int, ssl: c_int, size: usize) -> c_int;
    "sceHttpTerm" fn sceHttpTerm(c: c_int) -> c_int;
    "sceHttpCreateTemplate" fn sceHttpCreateTemplate(c: c_int, agent: *const c_char, version: c_int, proxy: c_int) -> c_int;
    "sceHttpDeleteTemplate" fn sceHttpDeleteTemplate(t: c_int) -> c_int;
    "sceHttpSetConnectTimeOut" fn sceHttpSetConnectTimeOut(i: c_int, us: u32) -> c_int;
    "sceHttpSetRecvTimeOut" fn sceHttpSetRecvTimeOut(i: c_int, us: u32) -> c_int;
    "sceHttpSetResolveTimeOut" fn sceHttpSetResolveTimeOut(i: c_int, us: u32) -> c_int;
    "sceHttpCreateConnectionWithURL" fn sceHttpCreateConnectionWithURL(t: c_int, u: *const c_char, keep: c_int) -> c_int;
    "sceHttpDeleteConnection" fn sceHttpDeleteConnection(c: c_int) -> c_int;
    "sceHttpCreateRequestWithURL" fn sceHttpCreateRequestWithURL(c: c_int, method: c_int, u: *const c_char, n: u64) -> c_int;
    "sceHttpDeleteRequest" fn sceHttpDeleteRequest(r: c_int) -> c_int;
    "sceHttpSendRequest" fn sceHttpSendRequest(r: c_int, b: *const c_void, n: usize) -> c_int;
    "sceHttpGetStatusCode" fn sceHttpGetStatusCode(r: c_int, o: *mut c_int) -> c_int;
    "sceHttpReadData" fn sceHttpReadData(r: c_int, b: *mut c_void, n: u32) -> c_int;
}

/// Through the PS4's own HTTPS library, which checks the certificate against the console's list.
#[cfg(not(feature = "no-gpu-selftest"))]
unsafe fn download() -> Result<Vec<u8>, (&'static str, c_int)> {
    let ok = |what, r: c_int| if r < 0 { Err((what, r)) } else { Ok(r) };
    sceNetInit();
    let pool = ok("the network pool", sceNetPoolCreate(c"settings".as_ptr(), 128 << 10, 0))?;
    let body = (|| {
        let ssl = ok("sceSslInit", sceSslInit(512 << 10))?;
        let body = (|| {
            let http = ok("sceHttpInit", sceHttpInit(pool, ssl, 512 << 10))?;
            let body = (|| {
                let t = ok("the template", sceHttpCreateTemplate(http, c"RoStation".as_ptr(), 2, 1))?;
                sceHttpSetResolveTimeOut(t, 4_000_000);
                sceHttpSetConnectTimeOut(t, 5_000_000);
                sceHttpSetRecvTimeOut(t, 8_000_000);
                let body = (|| {
                    let c = ok("the connection", sceHttpCreateConnectionWithURL(t, URL.as_ptr(), 0))?;
                    let body = (|| {
                        let r = ok("the request", sceHttpCreateRequestWithURL(c, 0, URL.as_ptr(), 0))?;
                        let body = (|| {
                            ok("sending", sceHttpSendRequest(r, core::ptr::null(), 0))?;
                            let mut status = 0;
                            ok("the status", sceHttpGetStatusCode(r, &mut status))?;
                            if status != 200 { return Err(("the server", status)) }
                            let (mut all, mut b) = (Vec::new(), alloc::vec![0u8; 1 << 16]);
                            loop {
                                let n = ok("reading", sceHttpReadData(r, b.as_mut_ptr().cast(), b.len() as u32))?;
                                if n == 0 { break Ok(all) }
                                all.extend_from_slice(&b[..n as usize]);
                                if all.len() > 32 << 20 { break Err(("the size", all.len() as c_int)) }
                            }
                        })();
                        sceHttpDeleteRequest(r);
                        body
                    })();
                    sceHttpDeleteConnection(c);
                    body
                })();
                sceHttpDeleteTemplate(t);
                body
            })();
            sceHttpTerm(http);
            body
        })();
        sceSslTerm(ssl);
        body
    })();
    sceNetPoolDestroy(pool);
    body
}
