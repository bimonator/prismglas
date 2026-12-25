// Shared by the build scripts (`include!`): puts the logo into the exe as icon 1. Needs `windres`, which comes with the GNU toolchain;
// without it the program is built all the same, just without an icon.
/// `more`: further lines for the resource script.
fn embed_icon(root: &str, more: &str) {
    let ico = std::path::Path::new(root).join("assets").join("prismglas.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("set by cargo"));
    let (rc, obj) = (out.join("icon.rc"), out.join("icon.o"));
    std::fs::write(&rc, format!("1 ICON \"{}\"\n{more}", ico.display().to_string().replace('\\', "/"))).expect("OUT_DIR is writable");
    match std::process::Command::new("windres").arg(&rc).arg("-O").arg("coff").arg("-o").arg(&obj).status() {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", obj.display()),
        r => println!("cargo:warning=no icon in the exe, windres: {r:?}"),
    }
}
