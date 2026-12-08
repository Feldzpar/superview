//! User settings, kept as `key=value` lines in %APPDATA%\Superview\settings.txt.

use std::path::PathBuf;

use eframe::egui::ThemePreference;
use pds_core::FontSet;

use crate::theme::THEMES;

pub const APP_NAME: &str = "Superview";
const MAX_RECENT: usize = 8;

/// The page width used for display and output ("Zoom / Width options" in PDSView).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WidthMode {
    /// The width the file sets up (SetHScale), 8.25 in for wireline logs.
    Auto,
    /// 8.25 inch (wireline default).
    Wireline,
    /// 36 inch (GeoQuest default).
    GeoQuest,
    /// A width in inches.
    Custom(f32),
}

impl WidthMode {
    /// Page width in PDS units (1/200 inch), or None for the file's own width.
    pub fn units(self) -> Option<f32> {
        match self {
            WidthMode::Auto => None,
            WidthMode::Wireline => Some(8.25 * 200.0),
            WidthMode::GeoQuest => Some(36.0 * 200.0),
            WidthMode::Custom(inches) => Some(inches.max(0.5) * 200.0),
        }
    }
}

/// Extra weight for text ("Font Weight" in PDSView).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FontWeight {
    Thin,
    Medium,
    Bold,
}

impl FontWeight {
    /// Outline stroke added to glyphs, in screen pixels.
    pub fn stroke_px(self) -> f32 {
        match self {
            FontWeight::Thin => 0.0,
            FontWeight::Medium => 0.5,
            FontWeight::Bold => 1.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub font_set: FontSet,
    pub recent: Vec<PathBuf>,
    pub width: WidthMode,
    pub font_weight: FontWeight,
    pub crisp: bool,
    /// Panes that stay open: objects, properties.
    pub pins: [bool; 2],
    pub theme: ThemePreference,
    /// The ribbon is expanded (otherwise only its tabs show).
    pub show_ribbon: bool,
    pub show_status: bool,
    /// Options dialog: tell the user when a file has finished loading.
    pub msg_after_load: bool,
    /// Window width and height, and whether it was maximised.
    pub window: (f32, f32, bool),
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            font_set: FontSet::Original,
            recent: vec![],
            width: WidthMode::Auto,
            font_weight: FontWeight::Thin,
            crisp: false,
            pins: [true; 2],
            theme: ThemePreference::System,
            show_ribbon: true,
            show_status: true,
            msg_after_load: false,
            window: (1200.0, 900.0, false),
        }
    }
}

fn path() -> Option<PathBuf> {
    user_file("settings.txt")
}

/// A file the program keeps for the user. In the browser it must be a `.txt` file.
pub fn user_file(name: &str) -> Option<PathBuf> {
    if cfg!(target_arch = "wasm32") {
        return Some(name.into());
    }
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(APP_NAME).join(name))
}

fn flag(v: &str) -> bool {
    v == "1" || v.eq_ignore_ascii_case("true")
}

impl Settings {
    pub fn load() -> Settings {
        let mut s = Settings::default();
        let text = path().and_then(|p| crate::sys::fs::read_to_string(p).ok()).unwrap_or_default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k.trim() {
                "fonts" => s.font_set = if v == "free" { FontSet::Free } else { FontSet::Original },
                "recent" => {
                    let p = PathBuf::from(v);
                    if !s.recent.contains(&p) && s.recent.len() < MAX_RECENT {
                        s.recent.push(p);
                    }
                }
                "width" => {
                    s.width = match v {
                        "wireline" => WidthMode::Wireline,
                        "geoquest" => WidthMode::GeoQuest,
                        _ => v.strip_prefix("custom:").and_then(|n| n.parse().ok()).map(WidthMode::Custom).unwrap_or(WidthMode::Auto),
                    }
                }
                "font_weight" => {
                    s.font_weight = match v {
                        "medium" => FontWeight::Medium,
                        "bold" => FontWeight::Bold,
                        _ => FontWeight::Thin,
                    }
                }
                "crisp" => s.crisp = flag(v),
                "pins" => v.split(',').zip(&mut s.pins).for_each(|(v, p)| *p = flag(v)),
                "theme" => s.theme = THEMES.iter().find(|t| t.2 == v).map(|t| t.0).unwrap_or(s.theme),
                "show_ribbon" => s.show_ribbon = flag(v),
                "show_status" => s.show_status = flag(v),
                "window" => {
                    let f: Vec<f32> = v.split(',').filter_map(|n| n.parse().ok()).collect();
                    if let [w, h, m] = f[..] {
                        s.window = (w.clamp(480.0, 10000.0), h.clamp(320.0, 10000.0), m != 0.0);
                    }
                }
                "msg_after_load" => s.msg_after_load = flag(v),
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        let b = |v: bool| if v { "1" } else { "0" };
        let mut out = String::new();
        out += &format!("fonts={}\n", if self.font_set == FontSet::Free { "free" } else { "original" });
        out += &format!(
            "width={}\n",
            match self.width {
                WidthMode::Auto => "auto".to_string(),
                WidthMode::Wireline => "wireline".to_string(),
                WidthMode::GeoQuest => "geoquest".to_string(),
                WidthMode::Custom(i) => format!("custom:{i}"),
            }
        );
        out += &format!(
            "font_weight={}\n",
            match self.font_weight {
                FontWeight::Thin => "thin",
                FontWeight::Medium => "medium",
                FontWeight::Bold => "bold",
            }
        );
        out += &format!("crisp={}\nshow_ribbon={}\nshow_status={}\nmsg_after_load={}\n",
            b(self.crisp), b(self.show_ribbon), b(self.show_status), b(self.msg_after_load));
        out += &format!("pins={},{}\ntheme={}\n", b(self.pins[0]), b(self.pins[1]), THEMES.iter().find(|t| t.0 == self.theme).map(|t| t.2).unwrap_or("system"));
        out += &format!("window={},{},{}\n", self.window.0, self.window.1, self.window.2 as u8);
        for r in &self.recent {
            out += &format!("recent={}\n", r.display());
        }
        let _ = crate::sys::fs::create_dir_all(p.parent().unwrap());
        let _ = crate::sys::fs::write(p, out);
    }

    /// Put a file at the top of the recent list.
    pub fn add_recent(&mut self, file: &std::path::Path) {
        let file = file.to_path_buf();
        self.recent.retain(|p| *p != file);
        self.recent.insert(0, file);
        self.recent.truncate(MAX_RECENT);
    }
}
