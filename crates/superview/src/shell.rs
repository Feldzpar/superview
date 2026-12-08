//! Explorer integration for the current user: "Open with Superview" for .pds files and a
//! "Convert with Superview" command in their right-click menu (as PDSView had). Only changed
//! when the user switches it on or off in Options.

use std::process::Command;

/// Registry key the entries go under (tests use another one).
fn root() -> String {
    std::env::var("SUPERVIEW_CLASSES").unwrap_or_else(|_| "HKCU\\Software\\Classes".into())
}

fn reg(args: &[&str]) -> bool {
    let mut c = Command::new("reg");
    c.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // no console window
    }
    c.output().is_ok_and(|o| o.status.success())
}

const PROG: &str = "Superview.pds";
const CONVERT: &str = "SystemFileAssociations\\.pds\\shell\\SuperviewConvert";

pub fn is_on() -> bool {
    reg(&["query", &format!("{}\\{PROG}", root())])
}

pub fn set(on: bool) -> Result<(), String> {
    let r = root();
    if !on {
        reg(&["delete", &format!("{r}\\{PROG}"), "/f"]);
        reg(&["delete", &format!("{r}\\{CONVERT}"), "/f"]);
        reg(&["delete", &format!("{r}\\.pds\\OpenWithProgids"), "/v", PROG, "/f"]);
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.display().to_string();
    let open = format!("\"{exe}\" \"%1\"");
    let convert = format!("\"{exe}\" --convert \"%1\"");
    let ok = reg(&["add", &format!("{r}\\{PROG}"), "/ve", "/d", "PDS log", "/f"])
        && reg(&["add", &format!("{r}\\{PROG}\\shell\\open\\command"), "/ve", "/d", &open, "/f"])
        && reg(&["add", &format!("{r}\\.pds\\OpenWithProgids"), "/v", PROG, "/t", "REG_NONE", "/f"])
        && reg(&["add", &format!("{r}\\{CONVERT}"), "/ve", "/d", "Convert with Superview...", "/f"])
        && reg(&["add", &format!("{r}\\{CONVERT}\\command"), "/ve", "/d", &convert, "/f"]);
    if ok { Ok(()) } else { Err("Windows refused the change".into()) }
}
