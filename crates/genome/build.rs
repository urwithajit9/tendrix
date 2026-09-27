//! Generates `tendrix_genome::v1` from `genome/tendrix/v1/*.proto` (PRO-002).
//!
//! The `.proto` files are the source of truth (PRO-001) and live outside this
//! crate so the firmware (`micropb`), the app (Dart) and the Console
//! (TypeScript) generate from the same files at the same tag (DEC-021).

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let genome = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../genome")
        .canonicalize()?;
    let protos = [genome.join("tendrix/v1/hub.proto")];

    for p in &protos {
        println!("cargo:rerun-if-changed={}", p.display());
    }
    println!("cargo:rerun-if-changed=build.rs");

    std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?);

    let mut cfg = prost_build::Config::new();
    // The generated code is checked by the same strict workspace lints as
    // everything else, and prost's output does not satisfy them.
    cfg.type_attribute(".", "#[allow(clippy::doc_markdown)]");
    cfg.compile_protos(&protos, &[genome])?;
    Ok(())
}
