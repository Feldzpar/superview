include!("../winres.rs");

/// Packs the program it installs: target/release/superview.exe, or SUPERVIEW_EXE.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../winres.rs");
    println!("cargo:rerun-if-env-changed=SUPERVIEW_EXE");
    windows_resources("../superview/assets/superview.ico", "Superview Setup", "superview-setup.exe");
    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let exe = std::env::var_os("SUPERVIEW_EXE").map(Into::into).unwrap_or_else(|| manifest.join("../../target/release/superview.exe"));
    println!("cargo:rerun-if-changed={}", exe.display());
    let data = std::fs::read(&exe).unwrap_or_else(|e| panic!("{}: {e}. Build Superview first: cargo build --release -p superview", exe.display()));
    let packed = miniz_oxide::deflate::compress_to_vec(&data, 9);
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(out.join("superview.exe.z"), packed).unwrap();
}
