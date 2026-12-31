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
