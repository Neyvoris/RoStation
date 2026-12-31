//! Needs the sample: run `cargo xtask guest` first.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use android_loader::{Error, Image};
use compat::host::{run, Mem};

fn sample() -> Vec<u8> {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../build/gen/libhello_android.so");
    std::fs::read(p).expect("build the sample first: cargo xtask guest")
}

#[test]
fn sample_runs_and_reacts_to_the_controller() {
    let o = run(&sample()).unwrap();
    assert!(o.log.iter().any(|l| l.contains("stopped")), "{:?}", o.log);
}

#[test]
fn missing_symbols_are_listed_not_ignored() {
    let so = sample();
    let img = Image::parse(&so).unwrap();
    match unsafe { img.load(&mut Mem, &|n| (!n.starts_with("egl")).then_some(1)) } {
        Err(Error::Missing(m)) => assert!(m.len() == 7 && m.iter().all(|n| n.starts_with("egl")), "{m:?}"),
        other => panic!("expected missing symbols, got {:?}", other.err()),
    }
}

#[test]
fn truncated_files_give_errors_not_crashes() {
    let so = sample();
    for n in (0..so.len()).step_by(97) {
        if let Ok(i) = Image::parse(&so[..n]) { let _ = i.symbols(); let _ = i.needed(); }
    }
}

/// The same C source linked with ordinary and with Android's packed relocations must load alike.
#[test]
fn packed_relocations_match_ordinary_ones() {
    let dir = std::env::temp_dir().join(format!("rostation-aps2-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let c = dir.join("t.c");
    let list = |n: &str, k: usize| (0..k).map(|i| format!("&{n}[{i}]")).collect::<Vec<_>>().join(",");
    std::fs::write(&c, format!("static int v[600]; int out[40]; extern int ext(void); int *a[600]={{{}}}; int *b[40]={{{}}}; int (*p)(void)=ext; int f(void){{return ext()+*a[1];}}", list("v", 600), list("out", 40))).unwrap();
    let clang = ["clang", "clang-19", "clang-18"].into_iter().find(|t| std::process::Command::new(t).arg("--version").output().is_ok()).expect("clang");
    let mut seen = vec![];
    for pack in ["none", "android", "android+relr"] {
        let so = dir.join(format!("{pack}.so"));
        let ok = std::process::Command::new(clang).args(["--target=x86_64-linux-android26", "-fPIC", "-shared", "-nostdlib", "-fuse-ld=lld",
            "-Wl,-z,max-page-size=16384", "-Wl,-z,separate-loadable-segments"]).arg(format!("-Wl,--pack-dyn-relocs={pack}")).arg("-o").arg(&so).arg(&c).status().unwrap();
        assert!(ok.success());
        let data = std::fs::read(&so).unwrap();
        let img = Image::parse(&data).unwrap();
        let lib = unsafe { img.load(&mut Mem, &|n| (n == "ext").then_some(0x1234)) }.unwrap();
        let at = |n: &str, i: usize| unsafe { (lib.symbol(n).unwrap() as *const usize).add(i).read() };
        let first = at("a", 0);
        assert!((0..600).all(|i| at("a", i) == first + i * 4), "{pack}");
        assert!((0..40).all(|i| at("b", i) == lib.symbol("out").unwrap() as usize + i * 4), "{pack}");
        assert_eq!(at("p", 0), 0x1234, "{pack}");
        seen.push(lib.relocations);
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(seen.iter().all(|&n| n == seen[0]), "{seen:?}");
}
