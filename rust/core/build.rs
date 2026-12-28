// Keep one source of truth for the Python and Rust message catalogs.
use std::{env, fs, path::PathBuf};
fn main() {
    let dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../paurubot/i18n");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut output = String::new();
    for lang in ["fa", "en"] {
        let mut files: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                let name = p.file_name().unwrap().to_str().unwrap();
                name.starts_with(&format!("{lang}.")) && name.ends_with(".json")
            })
            .collect();
        files.sort();
        let base = dir.join(format!("{lang}.json"));
        files.retain(|p| p != &base);
        files.insert(0, base);
        output += &format!("const {}:&[&str]=&[", lang.to_uppercase());
        for p in files {
            output += &format!("include_str!({p:?}),");
        }
        output += "];\n";
    }
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("messages.rs"),
        output,
    )
    .unwrap();
}
