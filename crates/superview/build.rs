include!("../winres.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../winres.rs");
    windows_resources("assets/superview.ico", "Superview", "superview.exe");
}
