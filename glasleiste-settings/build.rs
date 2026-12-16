//! Embeds app.manifest (Common Controls v6 + PerMonitorV2 DPI) with windres, because this toolchain is
//! `x86_64-pc-windows-gnu` and cargo has no resource support. No windres on PATH: warn, app still runs
//! (old control look, DPI awareness is also set at runtime).
use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let src = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    fs::copy(src.join("app.manifest"), out.join("app.manifest")).unwrap();
    fs::write(out.join("app.rc"), "1 24 \"app.manifest\"\n").unwrap();
    let res = Command::new("windres")
        .current_dir(&out)
        .args(["--input", "app.rc", "--output", "app_res.o", "--output-format=coff"])
        .status();
    match res {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg-bins={}", out.join("app_res.o").display());
        }
        _ => println!("cargo:warning=windres failed or missing: manifest not embedded"),
    }
}
