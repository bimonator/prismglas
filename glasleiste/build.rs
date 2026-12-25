include!("../assets/icon.rs");

fn main() {
    embed_icon(concat!(env!("CARGO_MANIFEST_DIR"), "/.."), "");
}
