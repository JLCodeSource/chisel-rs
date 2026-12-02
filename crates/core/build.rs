//! Resolves `chisel_core::BUILD_VERSION` (see src/build_version.rs).

#[path = "src/build_version.rs"]
mod build_version;

use std::env;
use std::path::Path;

fn main() {
    // The marker cannot appear or vanish within one checkout or unpacked crate, so only
    // the stamp needs watching. (A rerun-if-changed on a missing file would rerun this,
    // and rebuild the crate, on every build.)
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=src/build_version.rs");
    println!("cargo::rerun-if-env-changed=CHISEL_BUILD_VERSION");

    let stamped = env::var("CHISEL_BUILD_VERSION").ok();
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    let crate_version = env::var("CARGO_PKG_VERSION").expect("cargo sets CARGO_PKG_VERSION");
    let packaged = build_version::is_packaged(Path::new(&manifest_dir));
    let version = build_version::build_version(stamped.as_deref(), packaged, &crate_version);
    println!("cargo::rustc-env=CHISEL_RESOLVED_VERSION={version}");
}
