//! `cargo xtask pkg`: build everything into build/. `cargo xtask guest`: only the Android sample.
//! Needs OO_PS4_TOOLCHAIN, LLVM 18+ and Python 3 on PATH, and the two Rust targets in README.md.
use std::{env, fs, path::{Path, PathBuf}, process::Command};

type R<T = ()> = Result<T, String>;

fn run(c: &mut Command) -> R {
    let name = format!("{c:?}");
    match c.status() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("{s}: {name}")),
        Err(e) => Err(format!("{e}: {name}")),
    }
}
/// LLVM tools are plain on Windows and may carry a version suffix on Debian and Ubuntu.
fn llvm(tool: &str) -> String {
    [tool.to_string(), format!("{tool}-19"), format!("{tool}-18")].into_iter()
        .find(|t| Command::new(t).arg("--version").output().is_ok()).unwrap_or(tool.into())
}
fn python() -> &'static str { if cfg!(windows) { "python" } else { "python3" } }

struct Dirs { root: PathBuf, build: PathBuf, gen: PathBuf }

fn guest(d: &Dirs) -> R {
    // Stand-ins for the NDK's link-time libraries: only the names matter, the code is never used.
    let stubs = d.build.join("ndk-stubs");
    fs::create_dir_all(&stubs).map_err(|e| e.to_string())?;
    let src = fs::read_to_string(d.root.join("guest/stubs/symbols.txt")).map_err(|e| e.to_string())?;
    for line in src.lines().filter(|l| !l.starts_with('#')) {
        let Some((lib, names)) = line.split_once(':') else { continue };
        let c = stubs.join(format!("{lib}.c"));
        fs::write(&c, names.split_whitespace().map(|n| format!("void {n}(void) {{}}\n")).collect::<String>()).map_err(|e| e.to_string())?;
        run(Command::new(llvm("clang")).args(["--target=x86_64-linux-android26", "-w", "-shared", "-nostdlib", "-fuse-ld=lld", "-fno-builtin"])
            .arg(format!("-Wl,-soname,lib{lib}.so")).arg("-o").arg(stubs.join(format!("lib{lib}.so"))).arg(&c))?;
    }
    let flags = ["-Clinker-flavor=ld.lld".to_string(), format!("-Clinker={}", llvm("ld.lld")), format!("-Lnative={}", stubs.display()),
        "-Clink-arg=-zmax-page-size=16384".into(), "-Clink-arg=-zseparate-loadable-segments".into(), "-Cdefault-linker-libraries=no".into()];
    run(Command::new("cargo").current_dir(&d.root).args(["build", "--release", "-p", "hello-android", "--target", "x86_64-linux-android"])
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f")))?;
    fs::copy(d.root.join("target/x86_64-linux-android/release/libhello_android.so"), d.gen.join("libhello_android.so")).map_err(|e| e.to_string())?;
    Ok(())
}

fn pkg(d: &Dirs, selftest: bool) -> R {
    let tc = PathBuf::from(env::var("OO_PS4_TOOLCHAIN").map_err(|_| "set OO_PS4_TOOLCHAIN to the OpenOrbis PS4Toolchain folder")?);
    let gl = d.root.join("third_party/ps4gl_gnm");
    guest(d)?;
    for s in ["cube.vert", "cube.frag", "hud.vert", "hud.frag"] {
        run(Command::new(python()).arg(gl.join("tools/shadersbC.py")).arg(d.root.join("crates/app/shaders").join(s)).arg("-o").arg(d.gen.join(format!("{s}.sb"))))?;
    }
    let features: &[&str] = if selftest { &["--features", "no-gpu-selftest"] } else { &[] };
    run(Command::new("cargo").current_dir(&d.root).args(["build", "--release", "-p", "rostation-app", "--target", "x86_64-unknown-freebsd"]).args(features)
        .env("ROSTATION_GEN", &d.gen).env("CARGO_ENCODED_RUSTFLAGS", "-Ctarget-cpu=btver2\x1f-Crelocation-model=pic"))?;

    // The shader compiler libraries take a minute to build, so tools/build-shaderc.sh does it once.
    let sc = d.build.join("shaderc");
    if !sc.join("libglslang.a").exists() { return Err("run tools/build-shaderc.sh first, see README.md".into()) }
    let native = d.root.join("native");
    let mut objs = vec![];
    // The Java side of Android: a virtual machine without bytecode and the classes the client asks for.
    let java = d.root.join("third_party/android_java");
    let (vm, classes) = (java.join("libjnivm"), java.join("cordial"));
    let mut list: Vec<(PathBuf, String, bool)> = vec![];
    for dir in [vm.join("src/jnivm"), vm.join("src/jnivm/internal"), classes.clone(), classes.join("jnivm_logger")] {
        let mut names: Vec<_> = fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".cpp")).collect();
        names.sort();
        list.extend(names.into_iter().map(|f| (dir.clone(), f, true)));
    }
    list.push((native.clone(), "java_glue.cpp".into(), true));
    fs::create_dir_all(d.build.join("java")).map_err(|e| e.to_string())?;
    let mut jobs = vec![];
    for (i, (dir, src, _)) in list.iter().enumerate() {
        let (src, o) = (dir.join(src), d.build.join(format!("java/{i:02}-{src}.o")));
        objs.push(o.clone());
        // These rarely change and take a minute, so an object newer than its source stays.
        let time = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
        if time(&o) > time(&src) { continue }
        let mut c = Command::new(llvm("clang++"));
        c.args(["--target=x86_64-pc-freebsd12-elf", "-march=btver2", "-fPIC", "-funwind-tables", "-O2", "-w", "-D_GNU_SOURCE", "-DHAVE_LOGGER", "-DEnableJNIVMGC", "-DJNIVM_FAKE_JNI_SYNTAX=0", "-std=c++17", "-isysroot"]).arg(&tc)
            .arg("-isystem").arg(tc.join("include/c++/v1")).arg("-isystem").arg(tc.join("include"));
        for i in [vm.join("include"), vm.join("src"), classes.join("jnivm_logger"), classes.clone()] { c.arg("-I").arg(i); }
        c.arg("-c").arg(&src).arg("-o").arg(&o);
        jobs.push(c);
    }
    let n = std::thread::available_parallelism().map_or(2, |n| n.get());
    while !jobs.is_empty() {
        let mut part: Vec<_> = jobs.split_off(jobs.len().saturating_sub(n));
        let running: Vec<_> = part.iter_mut().map(|c| c.spawn()).collect();
        for r in running { if !r.and_then(|mut p| p.wait()).map_err(|e| e.to_string())?.success() { return Err("the Java side did not compile".into()) } }
    }
    for (dir, src, cxx) in [(gl.join("src"), "ps4gl.cpp", true), (gl.join("src"), "ps4gl_heap.c", false),
        (native.clone(), "glsl_compiler.cpp", true), (native.clone(), "mesa_stubs.c", false), (native.clone(), "varargs.c", false)] {
        let o = d.build.join(format!("{src}.o"));
        let mut c = Command::new(llvm(if cxx { "clang++" } else { "clang" }));
        c.args(["--target=x86_64-pc-freebsd12-elf", "-march=btver2", "-fPIC", "-funwind-tables", "-O2", "-w", "-D_GNU_SOURCE", "-isysroot"]).arg(&tc);
        if cxx { c.arg("-std=c++17").arg("-isystem").arg(tc.join("include/c++/v1")); }
        c.arg("-isystem").arg(tc.join("include")).arg("-I").arg(gl.join("include")).arg("-I").arg(gl.join("src")).arg("-I").arg(&native).arg("-I").arg(sc.join("include"));
        run(c.arg("-c").arg(dir.join(src)).arg("-o").arg(&o))?;
        objs.push(o);
    }
    let elf = d.build.join(if selftest { "selftest.elf" } else { "rostation.elf" });
    run(Command::new(llvm("ld.lld")).args(["-m", "elf_x86_64", "-pie", "--gc-sections", "--eh-frame-hdr", "--script"]).arg(tc.join("link.x"))
        .arg("-o").arg(&elf).arg(format!("-L{}", tc.join("lib").display())).args(&objs)
        .arg(d.root.join("target/x86_64-unknown-freebsd/release/librostation_app.a"))
        .arg(sc.join("libglslang.a")).arg(sc.join("libpsbc.a"))
        .args(["-lc", "-lkernel", "-lc++", "-lSceVideoOut", "-lSceGnmDriver", "-lSceSystemService", "-lSceUserService", "-lScePad"])
        .args(selftest.then_some("-lSceNet"))
        .args(selftest.then_some("-lSceAudioOut"))
        .arg(tc.join("lib/crt1.o")))?;
    if selftest {
        let (fself, out) = (tc.join("bin").join(if cfg!(windows) { "windows/create-fself.exe" } else { "linux/create-fself" }), d.build.join("selftest"));
        fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        return run(Command::new(fself).arg(format!("-in={}", elf.display())).arg(format!("-out={}", out.join("app.oelf").display()))
            .arg(format!("-eboot={}", out.join("eboot.bin").display())).args(["--paid", "0x3800000000000011"]));
    }
    run(Command::new(python()).arg(gl.join("tools/mkpkg.py")).arg(&elf).args(["--title", "RoStation Probe", "--title-id", "RSTN00001", "--label", "ROSTATIONPROBE00", "--version", "01.10"])
        .arg("-o").arg(d.build.join("pkg")).env("DOTNET_SYSTEM_GLOBALIZATION_INVARIANT", "1"))
}

fn main() -> R {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    let build = root.join("build");
    let d = Dirs { gen: build.join("gen"), build, root };
    fs::create_dir_all(&d.gen).map_err(|e| e.to_string())?;
    match env::args().nth(1).as_deref() {
        Some("guest") => guest(&d),
        Some("pkg") => pkg(&d, false),
        // eboot.bin for shadPS4, without graphics
        Some("selftest") => pkg(&d, true),
        _ => Err("usage: cargo xtask guest | pkg | selftest".into()),
    }
}
