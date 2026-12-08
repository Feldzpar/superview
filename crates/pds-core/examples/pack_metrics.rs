//! Keep only the character widths of a font pack (no glyph outlines):
//! cargo run --release -p pds-core --example pack_metrics -- original_fonts.bin crates/pds-core/assets/font_metrics.bin
fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("usage: pack_metrics <fonts.bin> <out.bin>");
        std::process::exit(2);
    }
    let packed = pds_core::font::pack_metrics(&std::fs::read(&a[1]).expect("read"));
    std::fs::write(&a[2], &packed).expect("write");
    println!("{} bytes", packed.len());
}
