//! Removing what Superview Setup installed. Windows' "Installed apps" runs `superview --uninstall`.
//! Setup lists what it made besides the program in `installed.txt`; a copy of Superview without
//! that list (one that was built or copied by hand) removes nothing.

use std::os::windows::process::CommandExt;
use std::process::Command;

/// Where Windows lists installed programs (Setup writes the same key; tests use another one).
fn key() -> String {
    std::env::var("SUPERVIEW_UNINSTALL_KEY").unwrap_or_else(|_| {
        "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Superview".into()
    })
}
const NO_WINDOW: u32 = 0x0800_0000;
const DETACHED: u32 = 0x0000_0008;

/// `quiet`: without asking or telling.
pub fn run(quiet: bool) -> i32 {
    let Ok(exe) = std::env::current_exe() else {
        return 1;
    };
    let Some(dir) = exe.parent().map(|d| d.to_path_buf()) else {
        return 1;
    };
    let list = dir.join("installed.txt");
    let Ok(text) = std::fs::read_to_string(&list) else {
        if quiet {
            eprintln!("not installed by Superview Setup: nothing removed");
            return 1;
        }
        rfd::MessageDialog::new().set_title("Superview").set_description("This copy of Superview was not installed by Superview Setup, so there is nothing to remove.").show();
        return 1;
    };
    let ask = if quiet {
        rfd::MessageDialogResult::Yes
    } else {
        rfd::MessageDialog::new()
        .set_title("Uninstall Superview")
        .set_description("Remove Superview from this computer?\n\nYour settings and your logs stay where they are.")
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
    };
    if ask != rfd::MessageDialogResult::Yes {
        return 1;
    }
    let _ = crate::shell::set(false);
    for p in text.lines().filter_map(|l| l.strip_prefix("file=")) {
        let _ = std::fs::remove_file(p);
    }
    let _ = Command::new("reg")
        .args(["delete", &key(), "/f"])
        .creation_flags(NO_WINDOW)
        .output();
    let _ = std::fs::remove_file(&list);
    // the program itself, once it has closed; the folder only if nothing else is in it
    let cmd = format!(
        "ping -n 3 127.0.0.1 >nul & del /f /q \"{}\" & rmdir \"{}\"",
        exe.display(),
        dir.display()
    );
    let _ = Command::new("cmd")
        .raw_arg(format!("/d /s /c \"{cmd}\""))
        .creation_flags(NO_WINDOW | DETACHED)
        .spawn();
    if !quiet {
        rfd::MessageDialog::new()
            .set_title("Superview")
            .set_description("Superview has been removed.")
            .show();
    }
    0
}
