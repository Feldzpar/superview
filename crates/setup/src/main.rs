//! Superview Setup: installs Superview for the current user (no administrator needed), with
//! shortcuts, .pds files opening in it, and an entry in Windows' "Installed apps" to remove it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{self, Color32, RichText, Vec2};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

static PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/superview.exe.z"));
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Where Windows lists installed programs (tests use another key).
fn key() -> String {
    std::env::var("SUPERVIEW_UNINSTALL_KEY").unwrap_or_else(|_| {
        "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Superview".into()
    })
}
const NO_WINDOW: u32 = 0x0800_0000;
const ACCENT: Color32 = Color32::from_rgb(15, 108, 189);

const USAGE: &str = "superview-setup [--quiet [folder]]   --quiet installs without a window: Start menu, desktop and .pds files";

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--quiet") {
        let mut s = Setup::defaults();
        s.launch = false;
        if let Some(d) = args.get(1) {
            s.dir = d.clone();
        }
        std::process::exit(match s.install() {
            Ok(exe) => {
                println!("{}", exe.display());
                0
            }
            Err(e) => {
                eprintln!("{e}\n{USAGE}");
                1
            }
        });
    }
    let viewport = egui::ViewportBuilder::default()
        .with_title("Superview Setup")
        .with_inner_size([520.0, 390.0])
        .with_resizable(false)
        .with_maximize_button(false);
    eframe::run_native(
        "Superview Setup",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(Setup::new(&cc.egui_ctx)))),
    )
}

enum Stage {
    Choose,
    Done(PathBuf),
}

struct Setup {
    dir: String,
    /// Where it is already installed.
    before: Option<String>,
    start_menu: bool,
    desktop: bool,
    pds: bool,
    launch: bool,
    stage: Stage,
    error: Option<String>,
    logo: Option<egui::TextureHandle>,
}

impl Setup {
    fn new(ctx: &egui::Context) -> Setup {
        fonts(ctx);
        ctx.set_theme(egui::Theme::Light);
        ctx.style_mut_of(egui::Theme::Light, |s| {
            s.spacing.item_spacing = Vec2::new(8.0, 8.0);
            s.spacing.button_padding = Vec2::new(14.0, 5.0);
            s.visuals.selection.bg_fill = ACCENT;
            s.visuals.panel_fill = Color32::WHITE;
        });
        let m = tiny_skia::Pixmap::decode_png(include_bytes!("../../superview/assets/logo.png"))
            .expect("the logo is a PNG");
        let img = egui::ColorImage::from_rgba_premultiplied(
            [m.width() as usize, m.height() as usize],
            m.data(),
        );
        Setup {
            logo: Some(ctx.load_texture("logo", img, egui::TextureOptions::LINEAR)),
            ..Setup::defaults()
        }
    }

    fn defaults() -> Setup {
        let before = installed_at();
        let dir = before.clone().unwrap_or_else(|| {
            let base = std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| "C:\\".into());
            base.join("Programs")
                .join("Superview")
                .display()
                .to_string()
        });
        Setup {
            dir,
            before,
            start_menu: true,
            desktop: true,
            pds: true,
            launch: true,
            stage: Stage::Choose,
            error: None,
            logo: None,
        }
    }

    fn choose(&mut self, ui: &mut egui::Ui) {
        ui.label("Install in");
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.dir)
                    .desired_width(ui.available_width() - 90.0),
            );
            if ui.button("Browse…").clicked() {
                if let Some(p) = rfd::FileDialog::new()
                    .set_directory(&self.dir)
                    .pick_folder()
                {
                    // a folder of its own, unless it is one already
                    self.dir = if p.ends_with("Superview") {
                        p
                    } else {
                        p.join("Superview")
                    }
                    .display()
                    .to_string();
                }
            }
        });
        ui.add_space(6.0);
        ui.checkbox(&mut self.start_menu, "Add Superview to the Start menu");
        ui.checkbox(&mut self.desktop, "Put a shortcut on the desktop");
        ui.checkbox(&mut self.pds, "Open .pds files with Superview");
        ui.checkbox(&mut self.launch, "Start Superview when done");
        if let Some(e) = &self.error {
            ui.add_space(4.0);
            ui.colored_label(Color32::from_rgb(190, 30, 30), e);
        }
    }

    fn install(&self) -> Result<PathBuf, String> {
        let dir = PathBuf::from(self.dir.trim());
        if !dir.is_absolute() {
            return Err("Choose a full folder path, such as C:\\Programs\\Superview.".into());
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot make the folder: {e}"))?;
        let exe = dir.join("superview.exe");
        let data = miniz_oxide::inflate::decompress_to_vec(PACKED)
            .map_err(|_| "This setup file is damaged.".to_string())?;
        std::fs::write(&exe, &data).map_err(|e| match e.raw_os_error() {
            Some(32) | Some(5) if exe.exists() => {
                "Superview is open: close it, then click Install again.".to_string()
            }
            _ => format!("Cannot write {}: {e}", exe.display()),
        })?;
        // shortcuts made before go, in case they are not wanted now
        let list = dir.join("installed.txt");
        for p in std::fs::read_to_string(&list)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.strip_prefix("file="))
        {
            let _ = std::fs::remove_file(p);
        }
        let links = shortcuts(&exe, self.start_menu, self.desktop)?;
        let text: String = links.iter().map(|l| format!("file={l}\n")).collect();
        std::fs::write(&list, text).map_err(|e| format!("Cannot write {}: {e}", list.display()))?;
        if self.pds || self.before.is_some() {
            let _ = Command::new(&exe)
                .args(["--shell", if self.pds { "on" } else { "off" }])
                .creation_flags(NO_WINDOW)
                .status();
        }
        let uninstall = format!("\"{}\" --uninstall", exe.display());
        let kb = (data.len() / 1024).to_string();
        let values: [(&str, &str, &str); 9] = [
            ("DisplayName", "REG_SZ", "Superview"),
            ("DisplayVersion", "REG_SZ", VERSION),
            ("Publisher", "REG_SZ", "Superview"),
            ("DisplayIcon", "REG_SZ", &exe.display().to_string()),
            ("InstallLocation", "REG_SZ", &dir.display().to_string()),
            ("UninstallString", "REG_SZ", &uninstall),
            ("EstimatedSize", "REG_DWORD", &kb),
            ("NoModify", "REG_DWORD", "1"),
            ("NoRepair", "REG_DWORD", "1"),
        ];
        for (name, kind, value) in values {
            let ok = Command::new("reg")
                .args(["add", &key(), "/v", name, "/t", kind, "/d", value, "/f"])
                .creation_flags(NO_WINDOW)
                .output()
                .is_ok_and(|o| o.status.success());
            if !ok {
                return Err("Windows refused to list Superview in Installed apps.".into());
            }
        }
        Ok(exe)
    }
}

impl eframe::App for Setup {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let buttons = egui::Frame::NONE
            .fill(Color32::from_gray(243))
            .inner_margin(egui::Margin::symmetric(20, 12));
        egui::Panel::bottom("buttons")
            .frame(buttons)
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| match &self.stage {
                        Stage::Choose => {
                            if ui.add(accent_button("Install")).clicked() {
                                match self.install() {
                                    Ok(exe) => {
                                        self.error = None;
                                        if self.launch {
                                            let _ = Command::new(&exe)
                                                .current_dir(exe.parent().unwrap_or(Path::new(".")))
                                                .spawn();
                                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                        }
                                        self.stage = Stage::Done(exe);
                                    }
                                    Err(e) => self.error = Some(e),
                                }
                            }
                            if ui.button("Cancel").clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        }
                        Stage::Done(exe) => {
                            if ui.add(accent_button("Close")).clicked() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            if ui.button("Open Superview").clicked() {
                                let _ = Command::new(exe)
                                    .current_dir(exe.parent().unwrap_or(Path::new(".")))
                                    .spawn();
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        }
                    },
                );
            });
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(Color32::WHITE).inner_margin(egui::Margin::symmetric(24, 20))).show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(t) = &self.logo {
                    ui.add(egui::Image::new((t.id(), Vec2::splat(44.0))));
                }
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("Superview").size(24.0).family(egui::FontFamily::Name("semibold".into())).color(Color32::from_gray(30)));
                    ui.label(RichText::new(format!("Version {VERSION} · views, converts and creates PDS well logs")).color(Color32::from_gray(100)));
                });
            });
            ui.add_space(16.0);
            match &self.stage {
                Stage::Choose => self.choose(ui),
                Stage::Done(exe) => {
                    ui.label(RichText::new("Superview is installed.").size(16.0));
                    ui.label(format!("It is in {}.", exe.parent().unwrap_or(exe).display()));
                    ui.label("To remove it, open Settings › Apps › Installed apps and choose Superview.");
                }
            }
        });
    }
}

fn accent_button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE))
        .fill(ACCENT)
        .min_size(Vec2::new(90.0, 0.0))
}

/// Segoe UI, as in Superview.
fn fonts(ctx: &egui::Context) {
    use egui::{FontData, FontFamily};
    let mut f = egui::FontDefinitions::default();
    let usual = f.families[&FontFamily::Proportional].clone();
    for (family, file) in [
        (FontFamily::Proportional, "segoeui.ttf"),
        (FontFamily::Name("semibold".into()), "seguisb.ttf"),
    ] {
        let mut list = usual.clone();
        if let Some(data) = std::env::var_os("WINDIR")
            .and_then(|d| std::fs::read(Path::new(&d).join("Fonts").join(file)).ok())
        {
            f.font_data
                .insert(file.into(), FontData::from_owned(data).into());
            list.insert(0, file.into());
        }
        f.families.insert(family, list);
    }
    ctx.set_fonts(f);
}

/// The folder of an earlier install.
fn installed_at() -> Option<String> {
    let o = Command::new("reg")
        .args(["query", &key(), "/v", "InstallLocation"])
        .creation_flags(NO_WINDOW)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&o.stdout);
    let line = text.lines().find(|l| l.contains("REG_SZ"))?;
    Some(line.split("REG_SZ").nth(1)?.trim().to_string()).filter(|d| !d.is_empty())
}

/// A shell folder in PowerShell; SUPERVIEW_LINKS puts every shortcut in one folder (tests).
fn folder(name: &str) -> String {
    match std::env::var("SUPERVIEW_LINKS") {
        Ok(d) => format!("'{}'", d.replace('\'', "''")),
        Err(_) => format!("([Environment]::GetFolderPath('{name}'))"),
    }
}

/// Makes the shortcuts; returns their paths.
fn shortcuts(exe: &Path, start_menu: bool, desktop: bool) -> Result<Vec<String>, String> {
    if !start_menu && !desktop {
        return Ok(vec![]);
    }
    let quote = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', "''"));
    let mut script = format!(
        "$ErrorActionPreference = 'Stop'\n$s = New-Object -ComObject WScript.Shell\nfunction New-Link($p) {{ $l = $s.CreateShortcut($p); $l.TargetPath = {}; $l.WorkingDirectory = {}; $l.IconLocation = {}; $l.Description = 'Views, converts and creates PDS well logs'; $l.Save(); $p }}\n",
        quote(exe),
        quote(exe.parent().unwrap_or(exe)),
        quote(exe)
    );
    if start_menu {
        script += &format!(
            "New-Link (Join-Path {} 'Superview.lnk')\n",
            folder("Programs")
        );
    }
    if desktop {
        script += &format!(
            "New-Link (Join-Path {} 'Superview.lnk')\n",
            folder("Desktop")
        );
    }
    use base64::Engine;
    let wide: Vec<u8> = script
        .encode_utf16()
        .flat_map(|c| c.to_le_bytes())
        .collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(wide);
    let o = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded,
        ])
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| format!("Cannot make the shortcuts: {e}"))?;
    if !o.status.success() {
        return Err(format!(
            "Cannot make the shortcuts: {}",
            String::from_utf8_lossy(&o.stderr)
                .lines()
                .next()
                .unwrap_or("")
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| l.ends_with(".lnk"))
        .collect())
}
