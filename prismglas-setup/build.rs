//! Turns every file of the payload folder (PRISMGLAS_PAYLOAD, made by scripts/build-setup.ps1) into an embedded entry.
use std::path::Path;

include!("../assets/icon.rs");

fn walk(root: &Path, dir: &Path, out: &mut String) {
    for e in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let p = e.unwrap().path();
        if p.is_dir() {
            walk(root, &p, out);
        } else {
            out.push_str(&format!("({:?}, include_bytes!({:?})),\n", p.strip_prefix(root).unwrap().to_str().unwrap(), p.to_str().unwrap()));
        }
    }
}

fn main() {
    // Not number 1: the toolchain brings a manifest of its own under that. The setup asks for this one (`modern_controls`).
    let controls = concat!(env!("CARGO_MANIFEST_DIR"), "/controls.manifest").replace('\\', "/");
    println!("cargo:rerun-if-changed={controls}");
    embed_icon(concat!(env!("CARGO_MANIFEST_DIR"), "/.."), &format!("2 24 \"{controls}\"\n"));
    println!("cargo:rerun-if-env-changed=PRISMGLAS_PAYLOAD");
    let root = std::env::var("PRISMGLAS_PAYLOAD").expect("build with scripts/build-setup.ps1");
    println!("cargo:rerun-if-changed={root}");
    let mut s = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    walk(Path::new(&root), Path::new(&root), &mut s);
    s.push_str("];\n");
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("files.rs"), s).unwrap();
}
