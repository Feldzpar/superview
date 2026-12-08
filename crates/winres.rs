// Shared by the build scripts (`include!`): puts the icon and the version into a Windows program.
// Uses rc.exe from the Windows SDK; without it the program is built without them.

fn windows_resources(icon: &str, description: &str, file: &str) {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let icon = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join(icon);
    println!("cargo:rerun-if-changed={}", icon.display());
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let parts: Vec<&str> = version.split('.').collect();
    let numbers = format!("{},{},{},0", parts[0], parts[1], parts[2]);
    let rc = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "FileDescription", "{description}"
      VALUE "ProductName", "Superview"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "{file}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = icon.display().to_string().replace('\\', "\\\\")
    );
    std::fs::write(out.join("app.rc"), rc).unwrap();
    let Some(tool) = rc_exe() else {
        println!("cargo:warning=rc.exe of the Windows SDK not found: the program has no icon");
        return;
    };
    let res = out.join("app.res");
    let ok = std::process::Command::new(tool).arg("/nologo").arg("/fo").arg(&res).arg(out.join("app.rc")).status().is_ok_and(|s| s.success());
    if ok {
        println!("cargo:rustc-link-arg-bins={}", res.display());
    } else {
        println!("cargo:warning=rc.exe failed: the program has no icon");
    }
}

/// The newest x64 rc.exe of the Windows SDK.
fn rc_exe() -> Option<std::path::PathBuf> {
    let kits = std::path::Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut found: Vec<std::path::PathBuf> = std::fs::read_dir(kits).ok()?.flatten().map(|e| e.path().join("x64").join("rc.exe")).filter(|p| p.exists()).collect();
    found.sort();
    found.pop().or_else(|| Some(kits.join("x64").join("rc.exe")).filter(|p| p.exists()))
}
