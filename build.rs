//! Records the target triple, so `apkg self-update` can pick the matching
//! release archive.

fn main() {
    let target = std::env::var("TARGET").expect("cargo sets TARGET for build scripts");
    println!("cargo:rustc-env=APKG_TARGET={target}");
    println!("cargo:rerun-if-changed=build.rs");
}
