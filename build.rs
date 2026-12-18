//! Embeds every file in assets/lang/ as a language: adding xx.json is all it takes.
use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=assets/lang");
    let dir = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/lang");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .expect("assets/lang")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let mut out = String::from("pub static FILES: &[(&str, &str)] = &[\n");
    for p in files {
        let code = p.file_stem().unwrap().to_str().unwrap();
        out += &format!("    ({code:?}, include_str!({:?})),\n", p.to_str().unwrap());
    }
    out += "];\n";
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("langs.rs"),
        out,
    )
    .unwrap();
}
