use compat::report;

const USAGE: &str = "compat report <file.apk|.xapk|.apks|.so>   list what the x86-64 code needs\ncompat run <libhello_android.so>            run our sample on this PC (Linux only)";

/// Names the console build answers besides android-runtime's own; kept in step with `symbol()` in crates/app.
const CONSOLE: &[&str] = &["pthread_create", "pthread_join", "memcpy", "memset", "memmove",
    "glClear", "glClearColor", "glEnable", "glDisable", "glScissor", "glViewport", "glGetError"];

fn main() -> Result<(), String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [cmd, file] = a.as_slice() else { return Err(USAGE.into()) };
    let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    match cmd.as_str() {
        "report" => {
            let (abis, libs) = report::open(data, file)?;
            print!("{}", report::render(&abis, &libs, &|n| android_runtime::NAMES.contains(&n) || CONSOLE.contains(&n)));
            Ok(())
        }
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        "run" => {
            let o = compat::host::run(&data)?;
            for l in o.log { println!("{l}") }
            println!("OK: {} frames, stick and button input reached the app, clean stop", o.frames);
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}
