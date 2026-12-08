//! PDSView's Bitstream fonts are copyrighted and not part of the source. A build uses them when
//! `assets/original_fonts.bin` exists (a pack of the original outlines, where licensed),
//! and otherwise draws text with the free Liberation fonts at the original character widths.
fn main() {
    println!("cargo::rustc-check-cfg=cfg(original_fonts)");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=assets/original_fonts.bin");
    if std::path::Path::new("assets/original_fonts.bin").exists() {
        println!("cargo:rustc-cfg=original_fonts");
    }
}
