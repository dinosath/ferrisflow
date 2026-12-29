//! Bundles every package in `plugins/<name>/` as a built-in plugin, so no code names one.

use std::{env, fs, path::PathBuf};

fn entries(folder: &PathBuf) -> impl Iterator<Item = PathBuf> {
    println!("cargo:rerun-if-changed={}", folder.display());
    fs::read_dir(folder).expect("read the plugins folder").map(|entry| entry.expect("read a plugin").path())
}

fn main() {
    let folder = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../plugins");
    let mut packages: Vec<PathBuf> = entries(&folder)
        .filter(|path| path.is_dir())
        .flat_map(|plugin| entries(&plugin).collect::<Vec<_>>())
        .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
        .collect();
    packages.sort();
    let includes: String = packages
        .iter()
        .map(|path| format!("include_str!({:?}),\n", path.canonicalize().expect("resolve a package")))
        .collect();
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("bundled_plugins.rs");
    fs::write(out, format!("&[\n{includes}]\n")).expect("write the list of bundled plugins");
}
