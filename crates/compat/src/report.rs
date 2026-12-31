//! Reads an APK without changing or running it and lists what its x86-64 code needs.
use android_loader::Image;
use std::{collections::{BTreeMap, BTreeSet}, io::{Cursor, Read}};

pub struct Lib { pub name: String, pub needed: Vec<String>, pub imports: Vec<String>, pub exports: Vec<String>, pub tls: bool, pub problem: Option<String> }

fn read_lib(name: &str, data: &[u8]) -> Lib {
    let mut l = Lib { name: name.into(), needed: vec![], imports: vec![], exports: vec![], tls: false, problem: None };
    let r = Image::parse(data).and_then(|i| {
        l.tls = i.has_tls();
        l.needed = i.needed()?;
        for s in i.symbols()? { if s.defined { l.exports.push(s.name) } else if !s.name.is_empty() { l.imports.push(s.name) } }
        Ok(())
    });
    l.problem = r.err().map(|e| format!("{e:?}"));
    l
}

/// ABIs found and the x86_64 libraries.
pub fn open(data: Vec<u8>, name: &str) -> Result<(BTreeSet<String>, Vec<Lib>), String> {
    if data.starts_with(b"\x7fELF") { return Ok((BTreeSet::new(), vec![read_lib(name, &data)])) }
    let mut z = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| format!("not an ELF file or an APK: {e}"))?;
    let (mut abis, mut libs) = (BTreeSet::new(), vec![]);
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        let path = f.name().to_string();
        // Split bundles (.apks, .xapk) hold one APK per ABI.
        if path.ends_with(".apk") {
            let mut b = vec![];
            f.read_to_end(&mut b).map_err(|e| e.to_string())?;
            let (a, l) = open(b, &path)?;
            abis.extend(a); libs.extend(l);
        } else if let Some((abi, file)) = path.strip_prefix("lib/").and_then(|p| p.split_once('/')) {
            abis.insert(abi.to_string());
            if abi == "x86_64" && file.ends_with(".so") {
                let mut b = vec![];
                f.read_to_end(&mut b).map_err(|e| e.to_string())?;
                libs.push(read_lib(file, &b));
            }
        }
    }
    Ok((abis, libs))
}

fn group(sym: &str) -> &'static str {
    let up = |p: &str| sym.strip_prefix(p).and_then(|r| r.chars().next()).is_some_and(|c| c.is_ascii_uppercase());
    if up("egl") { "EGL" } else if up("gl") { "OpenGL ES" } else if up("vk") { "Vulkan" }
    else if up("A") || sym.starts_with("__android_log") { "Android NDK" } else if sym.starts_with("sl") && up("sl") { "OpenSL ES" }
    else if sym.starts_with("_Z") || sym.starts_with("__cxa") { "C++ runtime" } else { "libc and other" }
}

/// Text report. `supported` says whether the PS4 build answers a name.
pub fn render(abis: &BTreeSet<String>, libs: &[Lib], supported: &dyn Fn(&str) -> bool) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    if !abis.is_empty() { let _ = writeln!(o, "ABIs in the package: {}", abis.iter().cloned().collect::<Vec<_>>().join(", ")); }
    if libs.is_empty() { let _ = writeln!(o, "No x86_64 libraries: this package cannot run without ARM translation."); }
    let inside: BTreeSet<&str> = libs.iter().flat_map(|l| l.exports.iter().map(|s| s.as_str())).collect();
    for l in libs {
        let _ = writeln!(o, "\n{}  (needs: {})", l.name, l.needed.join(", "));
        if let Some(p) = &l.problem { let _ = writeln!(o, "  cannot be loaded yet: {p}"); }
        if l.tls { let _ = writeln!(o, "  cannot be loaded yet: uses a thread-local storage segment"); }
        let mut g: BTreeMap<&str, (usize, Vec<&str>)> = BTreeMap::new();
        for s in &l.imports {
            let e = g.entry(group(s)).or_default();
            e.0 += 1;
            if !supported(s) && !inside.contains(s.as_str()) { e.1.push(s) }
        }
        for (k, (n, miss)) in g {
            let _ = writeln!(o, "  {k:<15} {:>4} of {n:>4} available", n - miss.len());
            if !miss.is_empty() { let _ = writeln!(o, "      missing: {}", miss.join(" ")); }
        }
    }
    o
}
