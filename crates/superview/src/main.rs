//! Superview: a modern viewer for Schlumberger PDS log graphics, with PDSView's tools:
//! Save As (PDF, PostScript, TIFF, PNG, GIF, SVG, CGM, PDS), Print, Vertical Crop, Zoom / Width options, Font
//! Weight, Capture Window and annotations.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// the browser version has no command line, printing or Explorer
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

mod annot;
mod cgm;
mod create;
mod drive;
mod export;
mod extract;
mod pages;
mod panes;
mod print;
mod raster;
mod ribbon;
mod settings;
mod shell;
mod sys;
mod theme;
mod tree;
#[cfg(windows)]
mod uninstall;

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use annot::{Annot, Dash, Face, Head, Shape, Style, Tool, Width};
use eframe::egui::{self, Color32, ColorImage, Key, Pos2, Rect, Sense, Stroke as EStroke, TextureHandle, TextureOptions, Vec2};
use export::{Format, Job, Options, Paper, Progress};
use raster::TiffKind;
use pds_core::scene::{Placed, Rgb};
use ribbon::{column, drop_down, group, Button, Icon};
use pds_core::{render::View, FontLibrary, FontSet, Renderer, Scene};
use settings::{FontWeight, Settings, WidthMode, APP_NAME};
use sys::Instant;
use tiny_skia::Pixmap;

/// PDS page units per inch (1 unit = 1/200 inch).
const UNITS_PER_INCH: f32 = 200.0;

const USAGE: &str = "usage: superview --export <in.pds> <out.pdf|ps|tif|png|gif|svg|cgm|pds> [dpi] [from-in to-in] [options]
  paper=letter|letter-continuous|legal|a4|a4-continuous|WxH   PDF and PostScript (inches)
  margin=TOP,BOTTOM                                           PDF and PostScript (inches)
  tiff=lzw|g4|packbits|none
  page=INCHES overlap=INCHES                                  cut images into files
  title=TEXT description=TEXT encoding=binary|text shift=INCHES   CGM
or: superview --print <in.pds> <printer> [from-in to-in] [copies=N] [file=OUTPUT] [scale=PERCENT] [continuous=1]
or: superview --extract <in.pds> <out.csv|prn|las|dlis> [section=N] [from=X] [to=Y] [step=S] [channels=A,B] [las=3]
or: superview --create <template or template.json> [data.las|dlis|csv|pds ...] <out.pds>
or: superview --convert <in.pds>      (open it with the Save As dialog)
or: superview --shell on|off          (open .pds files with this program, as in Options)
or: superview --uninstall [--quiet]   (remove what Superview Setup installed)";

/// `name=value` options of the command line.
fn read_options(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let inches = |v: &str| v.trim().parse::<f32>().map(|i| i * UNITS_PER_INCH).map_err(|_| format!("not a number: {v}"));
    for (k, v) in args.iter().filter_map(|a| a.split_once('=')) {
        match k {
            "paper" => {
                let known = match v {
                    "letter" => Some(1),
                    "letter-continuous" => Some(2),
                    "legal" => Some(3),
                    "a4" => Some(4),
                    "a4-continuous" => Some(5),
                    _ => None,
                };
                (o.paper.w, o.paper.h) = match known {
                    Some(i) => (Paper::ALL[i].1 * UNITS_PER_INCH, Paper::ALL[i].2 * UNITS_PER_INCH),
                    None => {
                        let (w, h) = v.split_once('x').ok_or(format!("unknown paper {v}"))?;
                        (inches(w)?, inches(h)?)
                    }
                };
            }
            "margin" => {
                let (t, b) = v.split_once(',').unwrap_or((v, v));
                (o.paper.top, o.paper.bottom) = (inches(t)?, inches(b)?);
            }
            "tiff" => {
                o.tiff = match v {
                    "lzw" => TiffKind::Lzw,
                    "g4" => TiffKind::G4,
                    "packbits" => TiffKind::PackBits,
                    "none" => TiffKind::None,
                    _ => return Err(format!("unknown TIFF compression {v}")),
                }
            }
            "page" => o.page_len = inches(v)?,
            "overlap" => o.overlap = inches(v)?,
            "title" => o.cgm.title = v.into(),
            "description" => o.cgm.description = v.into(),
            "encoding" => o.cgm.clear_text = v == "text",
            "shift" => o.cgm.shift_x = inches(v)?,
            _ => return Err(format!("unknown option {k}")),
        }
    }
    Ok(o)
}

/// Convert without opening a window (like PDSView's PdsConvert). Returns the process exit code.
/// A log, its annotations, and whether it carries annotations inside.
fn read_log(path: &Path, bytes: &[u8], fonts: &mut FontLibrary) -> Result<(Scene, Vec<annot::Annot>, bool), String> {
    let (data, inside) = pds_core::write::split(bytes);
    let scene = pds_core::load(&data, fonts).map_err(|e| e.to_string())?;
    let has = inside.is_some();
    Ok((scene, annot::load(path, inside), has))
}

fn convert(all: &[String]) -> i32 {
    let args: Vec<&String> = all.iter().enumerate().filter(|(i, a)| *i < 2 || !a.contains('=')).map(|a| a.1).collect();
    let (Some(inp), Some(out)) = (args.first(), args.get(1)) else {
        eprintln!("{USAGE}");
        return 2;
    };
    let ext = Path::new(out).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let Some(format) = Format::from_ext(&ext) else {
        eprintln!("unknown output type .{ext}\n{USAGE}");
        return 2;
    };
    let opts = match read_options(&all[2..]) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return 2;
        }
    };
    let settings = Settings::load();
    let mut fonts = FontLibrary::new(settings.font_set);
    let (scene, annots, _) = match crate::sys::fs::read(inp).map_err(|e| e.to_string()).and_then(|b| read_log(Path::new(inp), &b, &mut fonts)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{inp}: {e}");
            return 1;
        }
    };
    let overlay: Vec<Placed> = annots.iter().flat_map(|a| a.items(&mut fonts)).collect();
    let dpi: f32 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(200.0);
    let range = match (args.get(3).and_then(|v| v.parse::<f32>().ok()), args.get(4).and_then(|v| v.parse::<f32>().ok())) {
        (Some(a), Some(b)) => (a * UNITS_PER_INCH, b * UNITS_PER_INCH),
        _ => (0.0, scene.height),
    };
    let width = settings.width.units().unwrap_or(scene.width);
    let job = Job {
        format,
        scene: Arc::new(scene),
        overlay,
        annots,
        source: PathBuf::from(inp),
        width,
        y0: range.0,
        y1: range.1,
        dpi,
        crisp: settings.crisp,
        font_set: settings.font_set,
        font_weight_px: settings.font_weight.stroke_px() * dpi / 200.0,
        opts,
    };
    match export::run(&job, Path::new(out), &Progress::default()) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{out}: {e}");
            1
        }
    }
}

/// Print without opening a window. Returns the process exit code.
fn print_file(all: &[String]) -> i32 {
    let opt = |k: &str| all.iter().filter_map(|a| a.split_once('=')).find(|a| a.0 == k).map(|a| a.1.to_string());
    let args: Vec<&String> = all.iter().enumerate().filter(|(i, a)| *i < 2 || !a.contains('=')).map(|a| a.1).collect();
    let (Some(inp), Some(name)) = (args.first(), args.get(1)) else {
        eprintln!("{USAGE}");
        return 2;
    };
    let run = || -> Result<usize, String> {
        let settings = Settings::load();
        let mut fonts = FontLibrary::new(settings.font_set);
        let path = Path::new(inp);
        let bytes = crate::sys::fs::read(path).map_err(|e| e.to_string())?;
        let (scene, annots, _) = read_log(path, &bytes, &mut fonts)?;
        let overlay = annots.iter().flat_map(|a| a.items(&mut fonts)).collect();
        let inch = |i: usize| args.get(i).and_then(|v| v.parse::<f32>().ok()).map(|v| v * UNITS_PER_INCH);
        let copies = opt("copies").and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
        let printer = print::Printer::named(name, copies, opt("file")).ok_or(format!("there is no printer called {name}"))?;
        let scale = opt("scale").and_then(|v| v.parse::<f32>().ok());
        let layout = print::Layout { fit_width: scale.is_none(), scale: scale.unwrap_or(100.0), continuous: opt("continuous").is_some() };
        let job = Job {
            format: Format::Png,
            width: settings.width.units().unwrap_or(scene.width),
            y0: inch(2).unwrap_or(0.0),
            y1: inch(3).unwrap_or(scene.height).min(scene.height),
            scene: Arc::new(scene),
            overlay,
            annots,
            source: path.into(),
            dpi: 0.0,
            crisp: settings.crisp,
            font_set: settings.font_set,
            font_weight_px: settings.font_weight.stroke_px(),
            opts: Options::default(),
        };
        printer.print(&job, layout, &path.file_name().unwrap_or_default().to_string_lossy(), &Progress::default())
    };
    match run() {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("{inp}: {e}");
            1
        }
    }
}

/// The page starts the browser version (`sys::web::sv_start`).
#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let mut args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--print") {
        std::process::exit(print_file(&args[2..]));
    }
    let to_convert = args.get(1).map(String::as_str) == Some("--convert");
    if to_convert {
        args.remove(1);
    }
    if args.get(1).map(String::as_str) == Some("--export") {
        std::process::exit(convert(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some("--extract") {
        std::process::exit(match extract::command(&args[2..]) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}\n{USAGE}");
                1
            }
        });
    }
    if args.get(1).map(String::as_str) == Some("--create") {
        std::process::exit(match create::command(&args[2..]) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}
{USAGE}");
                1
            }
        });
    }
    // for Superview Setup
    #[cfg(windows)]
    if args.get(1).map(String::as_str) == Some("--shell") {
        let on = args.get(2).map(String::as_str) != Some("off");
        std::process::exit(if shell::set(on).is_ok() { 0 } else { 1 });
    }
    #[cfg(windows)]
    if args.get(1).map(String::as_str) == Some("--uninstall") {
        std::process::exit(uninstall::run(args.get(2).map(String::as_str) == Some("--quiet")));
    }
    let file = args.get(1).map(PathBuf::from);
    let (w, h, maximized) = Settings::load().window;
    let viewport = egui::ViewportBuilder::default()
        .with_title(APP_NAME)
        .with_inner_size([w, h])
        .with_maximized(maximized)
        .with_min_inner_size([480.0, 320.0])
        // the ribbon has the name and the window buttons
        .with_decorations(false)
        .with_has_shadow(true)
        .with_drag_and_drop(true);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(APP_NAME, options, Box::new(move |cc| {
        theme::fonts(&cc.egui_ctx);
        let mut app = App::new(file);
        if to_convert && app.doc.is_some() {
            app.open_export(None);
        }
        Ok(Box::new(app))
    }))
}

// ---------------------------------------------------------------------------

struct Doc {
    path: PathBuf,
    scene: Arc<Scene>,
    /// The file carries annotations of its own.
    inside: bool,
    annots: Vec<Annot>,
    /// Drawing items for the annotations (rebuilt when they change).
    overlay: Vec<Placed>,
    /// Annotations as last saved, and the states before and after them for Undo and Redo.
    last: Vec<Annot>,
    undo: Vec<Vec<Annot>>,
    redo: Vec<Vec<Annot>>,
}

/// Follows a log that is still being written (PDSView's real-time display).
struct Live {
    paused: bool,
    /// Size and time of the file as it was read.
    stamp: Option<(u64, crate::sys::SystemTime)>,
    next: Instant,
    load: Option<(Instant, crate::sys::thread::JoinHandle<Option<Scene>>)>,
}

#[cfg(not(target_arch = "wasm32"))]
fn stamp(path: &Path) -> Option<(u64, crate::sys::SystemTime)> {
    let m = crate::sys::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()?))
}

#[cfg(target_arch = "wasm32")]
fn stamp(_: &Path) -> Option<(u64, sys::SystemTime)> {
    None
}

/// A save or print running on a worker thread.
struct Task {
    label: String,
    progress: Arc<Progress>,
    handle: crate::sys::thread::JoinHandle<Result<String, String>>,
}

/// What a press-and-drag on the log is doing.
enum Drag {
    None,
    /// Drawing a new shape from `start` (page units).
    Create { start: (f32, f32), cur: (f32, f32) },
    /// Moving the selected annotation.
    Move { last: (f32, f32) },
    /// Picking a vertical range for Vertical Crop.
    Crop { start: f32, cur: f32 },
    /// Moving the start or the stop mark of Vertical Crop.
    Mark { stop: bool },
}

/// Text being typed for a Text or Callout annotation.
struct TextPrompt {
    shape: Shape,
    text: String,
    /// Index of an annotation being edited (None = new).
    editing: Option<usize>,
}

struct ExportDialog {
    format: Format,
    dpi: f32,
    /// Vertical range in page units; None = the whole log.
    range: Option<(f32, f32)>,
    opts: Options,
}

struct PrintDialog {
    range: Option<(f32, f32)>,
    layout: print::Layout,
}

struct CropDialog {
    /// In inches from the top of the page.
    start_in: f32,
    stop_in: f32,
}

struct ZoomDialog {
    width: WidthMode,
    custom_in: f32,
    zoom_pct: f32,
}

/// Ribbon tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Home,
    Annotate,
    Extract,
    Create,
    View,
}

/// A log and the place it is viewed at.
struct Side {
    doc: Option<Doc>,
    x0: f32,
    y0: f32,
    zoom: f32,
    fit: bool,
}

struct App {
    settings: Settings,
    tab: Tab,
    objects: panes::Objects,
    /// When a tab was chosen (a double-click on it hides the ribbon).
    tab_at: f64,
    /// The colours have been set.
    themed: Option<egui::ThemePreference>,
    create: Option<create::Create>,
    /// The log of the Create tab, or the open log while that tab shows.
    other: Side,
    /// The Create tab's log is in view.
    creating: bool,
    /// Scripted input (tests only).
    driver: Option<drive::Driver>,
    /// Physical pixels per point, from the last frame.
    ppp: f32,
    fonts: FontLibrary,
    renderer: Renderer,
    doc: Option<Doc>,
    error: Option<String>,
    /// Page coordinate at the top-left of the view, and physical pixels per page unit.
    x0: f32,
    y0: f32,
    zoom: f32,
    fit_on_next_frame: bool,
    texture: Option<TextureHandle>,
    /// The last rendered view (also used by Capture Window).
    rendered: Option<View>,
    last_pixmap: Option<Pixmap>,
    last_render: Duration,
    cursor_page: Option<(f32, f32)>,
    view_rect: Rect,
    // annotation tools
    tool: Tool,
    style: Style,
    selected: Option<usize>,
    drag: Drag,
    clipboard: Option<Annot>,
    prompt: Option<TextPrompt>,
    crop_pick: bool,
    // dialogs
    export_dlg: Option<ExportDialog>,
    print_dlg: Option<PrintDialog>,
    extract: Option<extract::Extract>,
    /// Why the open log has no data to extract.
    no_data: Option<String>,
    crop_dlg: Option<CropDialog>,
    zoom_dlg: Option<ZoomDialog>,
    show_font_weight: bool,
    show_options: bool,
    show_about: bool,
    show_help: bool,
    live: Live,
    /// Explorer entries are installed (asked once, when Options opens).
    in_explorer: Option<bool>,
    show_print_length: bool,
    confirm_clear: bool,
    message: Option<String>,
    task: Option<Task>,
}

impl App {
    fn new(file: Option<PathBuf>) -> App {
        let settings = Settings::load();
        let mut renderer = Renderer::default();
        renderer.anti_alias = !settings.crisp;
        let mut app = App {
            fonts: FontLibrary::new(settings.font_set),
            settings,
            tab: Tab::Home,
            objects: panes::Objects::default(),
            tab_at: 0.0,
            themed: None,
            create: None,
            other: Side { doc: None, x0: 0.0, y0: 0.0, zoom: 1.0, fit: true },
            creating: false,
            driver: drive::Driver::from_env(),
            ppp: 1.0,
            renderer,
            doc: None,
            error: None,
            x0: 0.0,
            y0: 0.0,
            zoom: 1.0,
            fit_on_next_frame: true,
            texture: None,
            rendered: None,
            last_pixmap: None,
            last_render: Duration::ZERO,
            cursor_page: None,
            view_rect: Rect::NOTHING,
            tool: Tool::Select,
            style: Style::default(),
            selected: None,
            drag: Drag::None,
            clipboard: None,
            prompt: None,
            crop_pick: false,
            export_dlg: None,
            print_dlg: None,
            extract: None,
            no_data: None,
            crop_dlg: None,
            zoom_dlg: None,
            show_font_weight: false,
            show_options: false,
            show_about: false,
            show_help: false,
            live: Live { paused: false, stamp: None, next: Instant::now(), load: None },
            in_explorer: None,
            show_print_length: false,
            confirm_clear: false,
            message: None,
            task: None,
        };
        if let Some(f) = file {
            app.open(&f);
        }
        app
    }

    // --- files ---------------------------------------------------------------------

    fn open(&mut self, path: &Path) {
        if self.tab == Tab::Create {
            self.tab = Tab::Home;
            self.swap();
        }
        let t = Instant::now();
        self.live.stamp = stamp(path);
        self.live.load = None;
        match crate::sys::fs::read(path) {
            Err(e) => self.error = Some(format!("Couldn't read {}: {e}", path.display())),
            Ok(bytes) => match read_log(path, &bytes, &mut self.fonts) {
                Err(e) => self.error = Some(format!("{} isn't a readable PDS file: {e}", path.display())),
                Ok((scene, annots, inside)) => {
                    let mut doc = Doc { path: path.to_path_buf(), scene: Arc::new(scene), inside, last: annots.clone(), annots, overlay: vec![], undo: vec![], redo: vec![] };
                    doc.overlay = doc.annots.iter().flat_map(|a| a.items(&mut self.fonts)).collect();
                    self.doc = Some(doc);
                    self.no_data = None;
                    self.error = None;
                    self.x0 = 0.0;
                    self.y0 = 0.0;
                    self.fit_on_next_frame = true;
                    self.rendered = None;
                    self.selected = None;
                    self.settings.add_recent(path);
                    self.settings.save();
                    if self.settings.msg_after_load {
                        self.message = Some(format!("{} loaded in {:.1} s.", path.display(), t.elapsed().as_secs_f32()));
                    }
                }
            },
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn open_dialog(&mut self) {
        sys::web::pick();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn open_dialog(&mut self) {
        if let Some(p) = rfd::FileDialog::new().add_filter("PDS log graphics", &["pds", "PDS"]).add_filter("All files", &["*"]).pick_file() {
            self.open(&p);
        }
    }

    /// Re-read the file from disk (Display > Refresh).
    fn refresh(&mut self) {
        if let Some(p) = self.doc.as_ref().map(|d| d.path.clone()) {
            let (x0, y0, z) = (self.x0, self.y0, self.zoom);
            self.open(&p);
            (self.x0, self.y0, self.zoom) = (x0, y0, z);
            self.fit_on_next_frame = false;
        }
    }

    /// Look for new data in the file (once a second) and show it without losing the place.
    fn follow(&mut self, ctx: &egui::Context) {
        let Some(path) = self.doc.as_ref().map(|d| d.path.clone()) else { return };
        if let Some((t, h)) = &self.live.load {
            if !h.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            // leave the machine some rest between readings of a big file
            self.live.next = Instant::now() + (t.elapsed() * 3).max(Duration::from_secs(1));
            if let Some((_, h)) = self.live.load.take() {
                if let Ok(Some(scene)) = h.join() {
                    self.new_data(scene);
                }
            }
        }
        if self.live.paused {
            return;
        }
        if Instant::now() >= self.live.next && matches!(self.drag, Drag::None) && self.task.is_none() {
            self.live.next = Instant::now() + Duration::from_secs(1);
            let now = stamp(&path);
            if now.is_some() && now != self.live.stamp {
                self.live.stamp = now;
                let set = self.fonts.set;
                let load = crate::sys::thread::spawn(move || {
                    let bytes = crate::sys::fs::read(&path).ok()?;
                    let (data, _) = pds_core::write::split(&bytes);
                    pds_core::load(&data, &mut FontLibrary::new(set)).ok().filter(|s| s.height > 0.0)
                });
                self.live.load = Some((Instant::now(), load));
            }
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn new_data(&mut self, scene: Scene) {
        let view_h = self.view_rect.height() * self.ppp / self.zoom;
        let Some(doc) = &mut self.doc else { return };
        let (old, new, up) = (doc.scene.height, scene.height, scene.up);
        doc.scene = Arc::new(scene);
        self.rendered = None;
        if old == new {
            return;
        }
        if up {
            // new data comes in at the top, so everything else moves down
            doc.annots.iter_mut().for_each(|a| a.translate(0.0, new - old));
            if self.y0 > 1.0 {
                self.y0 += new - old;
            }
            if !doc.annots.is_empty() {
                self.annots_changed();
            }
        } else if self.y0 + view_h >= old - 1.0 {
            self.y0 += new - old;
        }
    }

    fn undo(&mut self, redo: bool) {
        let Some(doc) = &mut self.doc else { return };
        let (from, to) = if redo { (&mut doc.redo, &mut doc.undo) } else { (&mut doc.undo, &mut doc.redo) };
        let Some(state) = from.pop() else { return };
        to.push(std::mem::replace(&mut doc.annots, state));
        doc.last = doc.annots.clone();
        self.selected = None;
        self.annots_changed();
    }

    /// Bring the selected annotation to the front or send it to the back.
    fn restack(&mut self, front: bool) {
        let (Some(i), Some(doc)) = (self.selected, &mut self.doc) else { return };
        if i < doc.annots.len() {
            let a = doc.annots.remove(i);
            let to = if front { doc.annots.len() } else { 0 };
            doc.annots.insert(to, a);
            self.selected = Some(to);
            self.annots_changed();
        }
    }

    /// Annotations changed: rebuild their drawing and save them next to the log.
    fn annots_changed(&mut self) {
        let Some(doc) = &mut self.doc else { return };
        if doc.annots != doc.last {
            doc.undo.push(std::mem::replace(&mut doc.last, doc.annots.clone()));
            doc.redo.clear();
        }
        doc.overlay = doc.annots.iter().flat_map(|a| a.items(&mut self.fonts)).collect();
        if let Err(e) = annot::save(&annot::sidecar(&doc.path), &doc.annots, doc.inside) {
            self.message = Some(format!("Couldn't save the annotations: {e}"));
        }
        self.rendered = None;
    }

    fn page_width(&self) -> f32 {
        let file_w = self.doc.as_ref().map(|d| d.scene.width).unwrap_or(1650.0);
        self.settings.width.units().unwrap_or(file_w)
    }

    fn page_size(&self) -> (f32, f32) {
        (self.page_width(), self.doc.as_ref().map(|d| d.scene.height).unwrap_or(1650.0))
    }

    fn job(&self, format: Format, range: Option<(f32, f32)>, dpi: f32, opts: Options) -> Option<Job> {
        let doc = self.doc.as_ref()?;
        let (w, h) = self.page_size();
        let (y0, y1) = range.unwrap_or((0.0, h));
        Some(Job {
            format,
            scene: doc.scene.clone(),
            overlay: doc.overlay.clone(),
            annots: doc.annots.clone(),
            source: doc.path.clone(),
            width: w,
            y0: y0.max(0.0),
            y1: y1.min(h).max(y0 + 1.0),
            dpi,
            crisp: self.settings.crisp,
            font_set: self.settings.font_set,
            font_weight_px: self.settings.font_weight.stroke_px() * dpi / 200.0,
            opts,
        })
    }

    fn start_task(&mut self, label: String, work: impl FnOnce(&Progress) -> Result<String, String> + Send + 'static) {
        let progress = Arc::new(Progress::default());
        let p = progress.clone();
        let handle = crate::sys::thread::spawn(move || work(&p));
        self.task = Some(Task { label, progress, handle });
    }

    fn save_as(&mut self, d: &ExportDialog) {
        let Some(doc) = &self.doc else { return };
        let stem = doc.path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "log".into());
        let suffix = if d.range.is_some() { "_crop" } else { "" };
        let name = format!("{stem}{suffix}.{}", d.format.ext());
        #[cfg(target_arch = "wasm32")]
        {
            let Some(job) = self.job(d.format, d.range, d.dpi, d.opts.clone()) else { return };
            sys::fs::take_written();
            let done = export::run(&job, Path::new(&name), &Progress::default());
            match done {
                Ok(_) => sys::fs::take_written().iter().for_each(|f| sys::web::save(&f.to_string_lossy(), &sys::fs::read(f).unwrap_or_default())),
                Err(e) => self.message = Some(format!("Failed: {e}")),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.save_to(d, &name);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_to(&mut self, d: &ExportDialog, name: &str) {
        let Some(out) = rfd::FileDialog::new()
            .set_file_name(name)
            .add_filter(d.format.name(), &[d.format.ext()])
            .save_file()
        else {
            return;
        };
        let Some(job) = self.job(d.format, d.range, d.dpi, d.opts.clone()) else { return };
        let label = format!("Saving {}", out.display());
        self.start_task(label, move |p| export::run(&job, &out, p).map(|_| format!("Saved {}", out.display())));
    }

    fn print(&mut self, d: &PrintDialog) {
        if cfg!(target_arch = "wasm32") {
            self.message = Some("Printing needs the Windows app. Here, save a PDF and print that.".into());
            return;
        }
        let Some(job) = self.job(Format::Png, d.range, 0.0, Options::default()) else { return };
        let Some(printer) = print::Printer::choose() else { return };
        let title = self.doc.as_ref().and_then(|d| d.path.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let layout = d.layout;
        self.start_task(format!("Printing {title}"), move |p| printer.print(&job, layout, &title, p).map(|n| format!("Sent {n} page(s) to the printer.")));
    }

    /// Copy the visible part of the log to the clipboard (File > Capture Window).
    fn capture(&mut self, ctx: &egui::Context) {
        if let Some(pix) = &self.last_pixmap {
            let img = ColorImage::from_rgba_premultiplied([pix.width() as usize, pix.height() as usize], pix.data());
            ctx.copy_image(img);
            self.message = Some("The visible part of the log is on the clipboard.".into());
        }
    }

    fn set_font_set(&mut self, set: FontSet) {
        if self.fonts.set != set {
            self.fonts.set = set;
            self.settings.font_set = set;
            self.settings.save();
            self.renderer.clear_cache();
            self.rendered = None;
        }
    }

    // --- view ----------------------------------------------------------------------

    /// Keep some of the page in view.
    fn clamp(&mut self, view_w: f32, view_h: f32) {
        let (w, h) = self.page_size();
        let (vw, vh) = (view_w / self.zoom, view_h / self.zoom);
        let m = 40.0 / self.zoom;
        self.x0 = if vw >= w { (w - vw) / 2.0 } else { self.x0.clamp(-m, w - vw + m) };
        self.y0 = self.y0.clamp(-m, (h - vh + m).max(-m));
    }

    fn zoom_at(&mut self, factor: f32, anchor_px: Vec2) {
        self.fit_on_next_frame = false;
        let new = (self.zoom * factor).clamp(0.02, 40.0);
        let (px, py) = (self.x0 + anchor_px.x / self.zoom, self.y0 + anchor_px.y / self.zoom);
        self.zoom = new;
        self.x0 = px - anchor_px.x / new;
        self.y0 = py - anchor_px.y / new;
    }

    /// Page point -> screen point (egui points).
    fn to_screen(&self, p: (f32, f32), ppp: f32) -> Pos2 {
        self.view_rect.min + Vec2::new((p.0 - self.x0) * self.zoom / ppp, (p.1 - self.y0) * self.zoom / ppp)
    }

    fn zoom_pct(&self) -> f32 {
        // 100% = the log at true paper size on a 96-dpi screen
        self.zoom / self.ppp / (96.0 / UNITS_PER_INCH) * 100.0
    }

    /// Zoom around the middle of the view.
    fn zoom_center(&mut self, factor: f32) {
        self.zoom_at(factor, self.view_rect.size() * self.ppp / 2.0);
    }

    fn open_export(&mut self, range: Option<(f32, f32)>) {
        let mut opts = Options::default();
        opts.cgm.title = self.doc.as_ref().and_then(|d| d.path.file_stem()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        self.export_dlg = Some(ExportDialog { format: Format::Pdf, dpi: 200.0, range, opts });
    }

    fn open_print(&mut self, range: Option<(f32, f32)>) {
        self.print_dlg = Some(PrintDialog { range, layout: print::Layout::default() });
    }

    /// Read the open log's data when the Extract tab needs it.
    fn read_data(&mut self) {
        // coming from the Create tab, its log is still there for a frame
        if self.creating {
            return;
        }
        let Some(path) = self.doc.as_ref().map(|d| d.path.clone()) else { return };
        if self.no_data.is_some() || self.extract.as_ref().is_some_and(|e| e.path == path) {
            return;
        }
        match extract::read(&path) {
            Ok(log) => self.extract = Some(extract::Extract::new(path, log, self.extract.take())),
            Err(e) => self.no_data = Some(format!("No data to extract: {e}.")),
        }
    }

    fn save_data(&mut self) {
        let Some(d) = &self.extract else { return };
        let req = d.request();
        let name = format!("{}.{}", d.path.file_stem().unwrap_or_default().to_string_lossy(), req.format.ext());
        #[cfg(target_arch = "wasm32")]
        {
            sys::fs::take_written();
            match extract::save(&d.log, &req, Path::new(&name)) {
                Ok(_) => sys::fs::take_written().iter().for_each(|f| sys::web::save(&f.to_string_lossy(), &sys::fs::read(f).unwrap_or_default())),
                Err(e) => self.message = Some(format!("Failed: {e}")),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(out) = rfd::FileDialog::new().set_file_name(name).add_filter(req.format.label(), &[req.format.ext()]).save_file() {
            let log = d.log.clone();
            self.start_task(format!("Saving {}", out.display()), move |_| extract::save(&log, &req, &out).map(|n| format!("Saved {}", n.join(", "))));
        }
    }

    fn tab_extract(&mut self, ui: &mut egui::Ui) {
        let mut save = false;
        ui.add_enabled_ui(self.extract.is_some() && self.doc.is_some() && self.no_data.is_none(), |ui| {
            group(ui, "Output", |ui| {
                save = Button::new(Icon::Save, "Save Data", "Save the data with the settings below").big(ui).clicked();
                if let Some(e) = &mut self.extract {
                    if Button::new(Icon::Copy, "Copy Table", "Copy the table, ready to paste into Excel").big(ui).clicked() {
                        ui.ctx().copy_text(e.copy());
                    }
                }
            });
            group(ui, "Format", |ui| {
                for (f, tag, hint) in extract::FORMATS {
                    let on = self.extract.as_ref().is_some_and(|e| e.req.format == f);
                    if Button::new(Icon::File(tag), f.label(), hint).on(on).big(ui).clicked() {
                        if let Some(e) = &mut self.extract {
                            e.req.format = f;
                        }
                    }
                }
            });
        });
        if save {
            self.save_data();
        }
    }

    fn extract_view(&mut self, ui: &mut egui::Ui) {
        self.read_data();
        let note = match (&self.doc, &self.no_data) {
            (None, _) => Some("Open a PDS file to see its data".to_string()),
            (_, e) => e.clone(),
        };
        match (note, &mut self.extract) {
            (None, Some(e)) => {
                egui::CentralPanel::default().show(ui, |ui| e.table(ui));
            }
            (note, _) => {
                egui::CentralPanel::default().show(ui, |ui| ui.centered_and_justified(|ui| ui.label(egui::RichText::new(note.unwrap_or_default()).size(18.0))));
            }
        }
    }

    /// The Create tab has a log of its own; the open one waits in the meantime.
    fn swap(&mut self) {
        if self.creating == (self.tab == Tab::Create) {
            return;
        }
        self.creating ^= true;
        std::mem::swap(&mut self.doc, &mut self.other.doc);
        std::mem::swap(&mut self.x0, &mut self.other.x0);
        std::mem::swap(&mut self.y0, &mut self.other.y0);
        std::mem::swap(&mut self.zoom, &mut self.other.zoom);
        std::mem::swap(&mut self.fit_on_next_frame, &mut self.other.fit);
        self.rendered = None;
        self.selected = None;
        self.tool = Tool::Select;
        self.drag = Drag::None;
        self.live.stamp = self.doc.as_ref().and_then(|d| stamp(&d.path));
        self.live.load = None;
    }

    /// Show a newly built log.
    fn created(&mut self, scene: Result<Scene, String>) {
        let scene = match scene {
            Ok(s) => Arc::new(s),
            Err(e) => return self.message = Some(format!("The log can't be shown: {e}")),
        };
        // saving, printing and the rest work from a file
        let mut path = PathBuf::from("New log.pds");
        if cfg!(not(target_arch = "wasm32")) {
            path = std::env::temp_dir().join(APP_NAME).join(path);
            let _ = sys::fs::create_dir_all(path.parent().unwrap_or(&path));
        }
        if let Some(c) = &self.create {
            let _ = sys::fs::write(&path, &c.pds);
        }
        self.live.stamp = stamp(&path);
        self.rendered = None;
        match &mut self.doc {
            Some(d) => d.scene = scene,
            None => self.doc = Some(Doc { path, scene, inside: false, annots: vec![], overlay: vec![], last: vec![], undo: vec![], redo: vec![] }),
        }
    }

    fn save_created(&mut self) {
        let Some(c) = &self.create else { return };
        if !c.ready() {
            self.message = Some("The log is still being built. Try again in a moment.".into());
            return;
        }
        let name = format!("{}.pds", c.name());
        self.save_bytes(&name, "PDS log graphics", &c.pds.clone());
    }

    /// Ask for a place and save a file there.
    fn save_bytes(&mut self, name: &str, _kind: &str, bytes: &[u8]) {
        #[cfg(target_arch = "wasm32")]
        sys::web::save(name, bytes);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let ext = Path::new(name).extension().unwrap_or_default().to_string_lossy().to_string();
            let Some(out) = rfd::FileDialog::new().set_file_name(name).add_filter(_kind, &[ext]).save_file() else { return };
            self.message = Some(match std::fs::write(&out, bytes) {
                Ok(()) => {
                    if out.extension().is_some_and(|e| e.eq_ignore_ascii_case("pds")) {
                        self.settings.add_recent(&out);
                        self.settings.save();
                    }
                    format!("Saved {}", out.display())
                }
                Err(e) => format!("Couldn't save {}: {e}", out.display()),
            });
        }
    }

    fn tab_create(&mut self, ui: &mut egui::Ui) {
        let Some(c) = &mut self.create else { return };
        let mut save = false;
        group(ui, "Log", |ui| {
            let b = Button::new(Icon::New, "New", "Start a new log from a template").menu().big(ui);
            drop_down(&b, |ui| c.new_menu(ui));
            if Button::new(Icon::Data, "Load Data", "LAS, DLIS, CSV, other text tables, or a PDS log").big(ui).clicked() {
                (c.want, c.choose) = (create::Want::Data, true);
            }
            let b = Button::new(Icon::Section, "Add Section", "Header, remarks, tool string, well sketch, log, table, graph, picture...").menu().big(ui);
            drop_down(&b, |ui| c.add_menu(ui));
            if Button::new(Icon::Template, "Save Template", "Keep this log, or the selected section, as a template").big(ui).clicked() {
                c.start_naming();
            }
            column(ui, |ui| {
                for (redo, icon, name) in [(false, Icon::Undo, "Undo"), (true, Icon::Redo, "Redo")] {
                    ui.add_enabled_ui(c.can_undo(redo), |ui| {
                        if Button::new(icon, name, "").small(ui).clicked() {
                            c.undo(redo);
                        }
                    });
                }
            });
        });
        group(ui, "Tool String", |ui| {
            for (name, label, icon) in create::GROUPS {
                let b = Button::new(icon, label, name).menu().big(ui);
                ribbon::drop_wide(&b, 320.0, |ui| c.tool_menu(ui, name));
            }
            if Button::new(Icon::New, "Other", "A tool that is not in the lists").big(ui).clicked() {
                c.add_tool(None);
            }
        });
        let has_doc = self.doc.is_some();
        ui.add_enabled_ui(has_doc, |ui| {
            group(ui, "Output", |ui| {
                save = Button::new(Icon::Save, "Save PDS", "Save the new log as a PDS file (Ctrl+S)").big(ui).clicked();
                if Button::new(Icon::Export, "Save As", "Save as PDF, TIFF, PNG and other formats").big(ui).clicked() {
                    self.open_export(None);
                }
                if Button::new(Icon::Print, "Print", "Print the new log").big(ui).clicked() {
                    self.open_print(None);
                }
            });
            group(ui, "Zoom", |ui| {
                if Button::new(Icon::FitWidth, "Fit Width", "Fit the log to the window (Ctrl+0)").on(self.fit_on_next_frame).big(ui).clicked() {
                    self.fit_on_next_frame = true;
                }
                column(ui, |ui| {
                    if Button::new(Icon::ZoomIn, "Zoom In", "").small(ui).clicked() {
                        self.zoom_center(1.25);
                    }
                    if Button::new(Icon::ZoomOut, "Zoom Out", "").small(ui).clicked() {
                        self.zoom_center(0.8);
                    }
                });
            });
        });
        if save {
            self.save_created();
        }
    }

    /// A file for the Create tab.
    fn create_take(&mut self, path: &Path) {
        let Some(c) = &mut self.create else { return };
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        let done = sys::fs::read(path).map_err(|e| e.to_string()).and_then(|b| c.take(&name, &b, &mut self.fonts));
        if let Err(e) = done {
            self.message = Some(format!("{name}: {e}"));
        }
    }

    fn create_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let set = self.fonts.set;
        let Some(c) = &mut self.create else { return };
        if let Some(scene) = c.tick(&ctx, set) {
            self.created(scene);
        }
        let Some(c) = &mut self.create else { return };
        if let Some(y) = c.go.take() {
            self.y0 = y - 20.0;
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.log_view(ui));
        let Some(c) = &mut self.create else { return };
        if let Some((name, json)) = c.naming_dialog(&ctx) {
            self.save_bytes(&name, "Superview templates", json.as_bytes());
        }
        let Some(c) = &mut self.create else { return };
        // something of the open log
        if let (Some((i, in_view)), Some(d)) = (c.cut.take(), &self.other.doc) {
            let name = d.path.file_name().unwrap_or_default().to_string_lossy().to_string();
            if i == usize::MAX {
                match extract::read(&d.path) {
                    Ok(log) => c.add_data(&name, log),
                    Err(e) => self.message = Some(format!("{name}: {e}")),
                }
            } else {
                let h = self.view_rect.height() * self.ppp / self.other.zoom.max(0.001);
                let r = if in_view { (self.other.y0.max(0.0), (self.other.y0 + h).min(d.scene.height)) } else { (0.0, d.scene.height) };
                c.put_cut(i, name, pds_core::write::crop(&d.scene, r.0, r.1, &mut self.fonts));
            }
        }
        if std::mem::take(&mut c.choose) {
            #[cfg(target_arch = "wasm32")]
            sys::web::pick();
            #[cfg(not(target_arch = "wasm32"))]
            {
                let (name, ends) = c.want.filter();
                if let Some(p) = rfd::FileDialog::new().add_filter(name, ends).add_filter("All files", &["*"]).pick_file() {
                    self.create_take(&p);
                }
            }
        }
    }

    // --- menus ---------------------------------------------------------------------

    fn ribbon(&mut self, ui: &mut egui::Ui) {
        let wide = ui.ctx().content_rect().width();
        let native = cfg!(not(target_arch = "wasm32"));
        let row = Rect::from_min_size(ui.max_rect().min - Vec2::splat(6.0), Vec2::new(wide, 36.0));
        theme::move_window(ui, row);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.add_space(4.0);
            let (r, logo) = ui.allocate_exact_size(Vec2::new(22.0, 27.0), Sense::hover());
            theme::logo(ui, Rect::from_center_size(r.center(), Vec2::splat(19.0)));
            logo.on_hover_text(APP_NAME);
            if wide > 640.0 {
                let color = ui.visuals().strong_text_color();
                let g = ui.painter().layout_no_wrap(APP_NAME.into(), ribbon::semibold(14.5), color);
                let (r, _) = ui.allocate_exact_size(Vec2::new(g.size().x, 27.0), Sense::hover());
                ui.painter().galley(r.center() - g.size() / 2.0, g, color);
                ui.add_space(8.0);
            }
            // on a phone the tabs scroll sideways
            let room = (ui.available_width() - if native { 190.0 } else { 70.0 }).max(60.0);
            let hidden = egui::scroll_area::ScrollBarVisibility::AlwaysHidden;
            egui::ScrollArea::horizontal().id_salt("tabs").max_width(room).scroll_bar_visibility(hidden).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let file = ribbon::tab(ui, "File", false);
                    drop_down(&file, |ui| self.file_menu(ui));
                    for (t, name) in [(Tab::Home, "Home"), (Tab::Create, "Create"), (Tab::Extract, "Extract"), (Tab::Annotate, "Annotate"), (Tab::View, "View")] {
                        let tab = ribbon::tab(ui, name, self.tab == t && self.settings.show_ribbon);
                        let now = ui.input(|i| i.time);
                        if tab.double_clicked() && self.settings.show_ribbon && now - self.tab_at > 0.6 {
                            self.toggle_ribbon();
                        } else if tab.clicked() {
                            if self.tab != t || !self.settings.show_ribbon {
                                self.tab_at = now;
                            }
                            tab.scroll_to_me(None);
                            self.tab = t;
                            if !self.settings.show_ribbon {
                                self.toggle_ribbon();
                            }
                        }
                    }
                });
            });
            let rest = Vec2::new(ui.available_width(), 27.0);
            ui.allocate_ui_with_layout(rest, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                if native {
                    theme::window_buttons(ui);
                    ui.add_space(6.0);
                }
                if !self.settings.show_ribbon && ribbon::collapse_button(ui, false).clicked() {
                    self.toggle_ribbon();
                }
                let dark = ui.visuals().dark_mode;
                let (icon, tip) = if dark { (Icon::Sun, "Light colours") } else { (Icon::Moon, "Dark colours") };
                if ribbon::corner_button(ui, icon, tip).clicked() {
                    self.set_theme(if dark { egui::ThemePreference::Light } else { egui::ThemePreference::Dark });
                }
                // which log this is, if there is room
                let room = ui.available_width() - 24.0;
                let name = match &self.doc {
                    Some(d) if !self.creating => d.path.file_name().unwrap_or_default().to_string_lossy().to_string(),
                    _ => String::new(),
                };
                if room > 90.0 {
                    ui.add_space(12.0);
                    let text = egui::RichText::new(name).weak();
                    ui.add_sized([room - 12.0, 20.0], egui::Label::new(text).selectable(false).truncate());
                }
            });
        });
        if !self.settings.show_ribbon {
            return;
        }
        ui.add_space(2.0);
        let dark = ui.visuals().dark_mode;
        let shadow = egui::Shadow { offset: [0, 1], blur: 4, spread: 0, color: Color32::from_black_alpha(if dark { 90 } else { 40 }) };
        let card = egui::Frame::NONE.fill(theme::ribbon(dark).1).corner_radius(7.0).inner_margin(egui::Margin { left: 6, right: 4, top: 5, bottom: 2 }).shadow(shadow);
        card.show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let room = Vec2::new(ui.available_width() - 34.0, ribbon::BODY_H);
                ui.allocate_ui(room, |ui| {
                    ribbon::groups(ui, &format!("{:?}", self.tab), |ui| match self.tab {
                        Tab::Home => self.tab_home(ui),
                        Tab::Annotate => self.tab_annotate(ui),
                        Tab::Extract => self.tab_extract(ui),
                        Tab::Create => self.tab_create(ui),
                        Tab::View => self.tab_view(ui),
                    })
                });
                // the arrow in the corner
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    ui.vertical(|ui| {
                        ui.add_space(ribbon::BODY_H - 24.0);
                        if ribbon::collapse_button(ui, true).clicked() {
                            self.toggle_ribbon();
                        }
                    });
                });
            });
        });
    }

    fn set_theme(&mut self, t: egui::ThemePreference) {
        self.settings.theme = t;
        self.settings.save();
    }

    fn toggle_ribbon(&mut self) {
        self.settings.show_ribbon = !self.settings.show_ribbon;
        self.settings.save();
    }

    fn file_menu(&mut self, ui: &mut egui::Ui) {
        let has_doc = self.doc.is_some();
        if Button::new(Icon::Open, "Open…", "").row(ui, "Ctrl+O").clicked() {
            self.open_dialog();
        }
        ui.add_enabled_ui(has_doc, |ui| {
            if Button::new(Icon::Save, "Save annotations", "").row(ui, "Ctrl+S").clicked() {
                self.save_annots();
            }
            if Button::new(Icon::Export, "Save As…", "").row(ui, "Ctrl+Shift+S").clicked() {
                self.open_export(None);
            }
            if Button::new(Icon::Data, "Extract Data", "").row(ui, "").clicked() {
                self.tab = Tab::Extract;
            }
            if Button::new(Icon::Print, "Print…", "").row(ui, "Ctrl+P").clicked() {
                self.open_print(None);
            }
        });
        ui.separator();
        ui.weak("Recent files");
        if self.settings.recent.is_empty() {
            ui.label("(none)");
        }
        for p in self.settings.recent.clone() {
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if Button::new(Icon::Recent, &name, &p.display().to_string()).row(ui, "").clicked() {
                self.open(&p);
            }
        }
        ui.separator();
        if Button::new(Icon::Options, "Options…", "").row(ui, "").clicked() {
            self.show_options = true;
        }
        if Button::new(Icon::Help, "Help", "").row(ui, "F1").clicked() {
            self.show_help = true;
        }
        if Button::new(Icon::About, "About Superview…", "").row(ui, "").clicked() {
            self.show_about = true;
        }
        if cfg!(not(target_arch = "wasm32")) && Button::new(Icon::Exit, "Exit", "").row(ui, "").clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn tab_home(&mut self, ui: &mut egui::Ui) {
        let has_doc = self.doc.is_some();
        group(ui, "File", |ui| {
            if Button::new(Icon::Open, "Open", "Open a PDS file (Ctrl+O)").big(ui).clicked() {
                self.open_dialog();
            }
            let recent = Button::new(Icon::Recent, "Recent", "Files opened lately").menu().big(ui);
            drop_down(&recent, |ui| {
                if self.settings.recent.is_empty() {
                    ui.label("No recent files");
                }
                for p in self.settings.recent.clone() {
                    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    if Button::new(Icon::Recent, &name, &p.display().to_string()).row(ui, "").clicked() {
                        self.open(&p);
                    }
                }
            });
        });
        ui.add_enabled_ui(has_doc, |ui| {
            group(ui, "Output", |ui| {
                if Button::new(Icon::Export, "Save As", "Save as PDF, PostScript, TIFF, PNG, GIF, SVG, CGM or PDS (Ctrl+Shift+S)").big(ui).clicked() {
                    self.open_export(None);
                }
                if Button::new(Icon::Data, "Extract Data", "Save the curves as LAS, DLIS, CSV or PRN").big(ui).clicked() {
                    self.tab = Tab::Extract;
                }
                if Button::new(Icon::Print, "Print", "Print the log (Ctrl+P)").big(ui).clicked() {
                    self.open_print(None);
                }
                column(ui, |ui| {
                    if Button::new(Icon::Crop, "Vertical Crop", "Save or print only part of the log").small(ui).clicked() {
                        self.open_crop_dialog();
                    }
                    if Button::new(Icon::Camera, "Capture Window", "Copy the visible part of the log to the clipboard").small(ui).clicked() {
                        self.capture(ui.ctx());
                    }
                    if Button::new(Icon::Ruler, "Print Length", "How long the log is on paper (Ctrl+L)").small(ui).clicked() {
                        self.show_print_length = true;
                    }
                });
            });
            let more = ribbon::group_more(ui, "Zoom", "Zoom / Width Options (Ctrl+W)", |ui| {
                if Button::new(Icon::FitWidth, "Fit Width", "Fit the log to the window (Ctrl+0)").on(self.fit_on_next_frame).big(ui).clicked() {
                    self.fit_on_next_frame = true;
                }
                if Button::new(Icon::Actual, "Paper Size", "True paper size: one inch on the log is one inch on a standard screen").big(ui).clicked() {
                    let f = 100.0 / self.zoom_pct();
                    self.zoom_center(f);
                }
                column(ui, |ui| {
                    if Button::new(Icon::ZoomIn, "Zoom In", "Ctrl++, or Ctrl and the mouse wheel").small(ui).clicked() {
                        self.zoom_center(1.25);
                    }
                    if Button::new(Icon::ZoomOut, "Zoom Out", "Ctrl+−, or Ctrl and the mouse wheel").small(ui).clicked() {
                        self.zoom_center(0.8);
                    }
                    let pct = format!("{:.0}%", self.zoom_pct());
                    if Button::new(Icon::PageSetup, &pct, "Zoom / Width Options (Ctrl+W)").small(ui).clicked() {
                        self.open_zoom_dialog();
                    }
                });
            });
            if more {
                self.open_zoom_dialog();
            }
            group(ui, "Go To", |ui| {
                if Button::new(Icon::Top, "Top", "Start of the log (Home)").big(ui).clicked() {
                    self.y0 = f32::MIN;
                }
                if Button::new(Icon::Bottom, "Bottom", "End of the log (End)").big(ui).clicked() {
                    self.y0 = f32::MAX;
                }
            });
        });
    }

    fn tab_annotate(&mut self, ui: &mut egui::Ui) {
        let has_doc = self.doc.is_some();
        ui.add_enabled_ui(has_doc, |ui| {
            group(ui, "Draw", |ui| {
                for (t, icon, name, tip) in [
                    (Tool::Select, Icon::Select, "Select", "Select and move; double-click text to edit it (Esc)"),
                    (Tool::Line, Icon::Line, "Line", "Drag to draw a line"),
                    (Tool::Arrow, Icon::Arrow, "Arrow", "Drag to draw an arrow (Ctrl+A)"),
                    (Tool::Rect, Icon::Rect, "Rectangle", "Drag to draw a rectangle (Ctrl+R)"),
                    (Tool::Text, Icon::Text, "Text", "Click where the text starts (Ctrl+T)"),
                    (Tool::Callout, Icon::Callout, "Callout", "Press at the point, drag to where the box goes (Ctrl+B)"),
                ] {
                    if Button::new(icon, name, tip).on(self.tool == t).big(ui).clicked() {
                        self.tool = t;
                    }
                }
            });
            group(ui, "Style", |ui| {
                let mut st = self.style;
                let c32 = |c: Option<Rgb>| c.map(|c| Color32::from_rgb(c.0, c.1, c.2));
                let r = Button::new(Icon::LineColor, "Line", "Line and text colour").menu().swatch(c32(st.pen)).big(ui);
                drop_down(&r, |ui| palette(ui, Icon::LineColor, &mut st.pen, "No line"));
                let r = Button::new(Icon::FillColor, "Fill", "Fill colour").menu().swatch(c32(st.fill)).big(ui);
                drop_down(&r, |ui| palette(ui, Icon::FillColor, &mut st.fill, "No fill"));
                column(ui, |ui| {
                    ui.add_space(8.0);
                    let name = Width::ALL.iter().find(|w| w.0 == st.width).map(|w| w.1).unwrap_or("");
                    let r = Button::new(Icon::PenWidth, name, "Line width").menu().small(ui);
                    drop_down(&r, |ui| {
                        for (w, n) in Width::ALL {
                            if Button::new(Icon::PenWidth, n, "").on(st.width == w).row(ui, "").clicked() {
                                st.width = w;
                            }
                        }
                    });
                    ui.add_space(4.0);
                    let name = Head::ALL.iter().find(|h| h.0 == st.head).map(|h| h.1).unwrap_or("");
                    let r = Button::new(Icon::Arrow, name, "Arrow head").menu().small(ui);
                    drop_down(&r, |ui| {
                        for (h, n) in Head::ALL {
                            if Button::new(Icon::Arrow, n, "").on(st.head == h).row(ui, "").clicked() {
                                st.head = h;
                            }
                        }
                    });
                });
                column(ui, |ui| {
                    ui.add_space(8.0);
                    let name = Dash::ALL.iter().find(|d| d.0 == st.dash).map(|d| d.1).unwrap_or("");
                    let r = Button::new(Icon::LineStyle, name, "Line style").menu().small(ui);
                    drop_down(&r, |ui| {
                        for (d, n) in Dash::ALL {
                            if Button::new(Icon::LineStyle, n, "").on(st.dash == d).row(ui, "").clicked() {
                                st.dash = d;
                            }
                        }
                    });
                    ui.add_space(4.0);
                    let r = Button::new(Icon::Fonts, &format!("{} pt", st.size), "Font, size and colour of text").menu().small(ui);
                    drop_down(&r, |ui| {
                        for (f, n, _) in Face::ALL {
                            if Button::new(Icon::Fonts, n, "").on(st.face == f).row(ui, "").clicked() {
                                st.face = f;
                            }
                        }
                        if Button::new(Icon::Weight, "Bold", "").on(st.bold).row(ui, "").clicked() {
                            st.bold = !st.bold;
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            for s in annot::SIZES {
                                ui.selectable_value(&mut st.size, s, s.to_string());
                            }
                        });
                        ui.separator();
                        palette(ui, Icon::LineColor, &mut st.text, "Like the line");
                    });
                });
                if st != self.style {
                    self.style = st;
                    // restyle the selection too
                    if let Some(a) = self.selected.and_then(|i| self.doc.as_mut().and_then(|d| d.annots.get_mut(i))) {
                        a.style = st;
                        a.fit_box(&mut self.fonts);
                        self.annots_changed();
                    }
                }
            });
            group(ui, "Edit", |ui| {
                let sel = self.selected.is_some();
                let (can_undo, can_redo) = self.doc.as_ref().map(|d| (!d.undo.is_empty(), !d.redo.is_empty())).unwrap_or_default();
                column(ui, |ui| {
                    ui.add_space(8.0);
                    ui.add_enabled_ui(can_undo, |ui| {
                        if Button::new(Icon::Undo, "Undo", "Ctrl+Z").small(ui).clicked() {
                            self.undo(false);
                        }
                    });
                    ui.add_space(4.0);
                    ui.add_enabled_ui(can_redo, |ui| {
                        if Button::new(Icon::Redo, "Redo", "Ctrl+Y").small(ui).clicked() {
                            self.undo(true);
                        }
                    });
                });
                ui.add_enabled_ui(self.clipboard.is_some(), |ui| {
                    if Button::new(Icon::Paste, "Paste", "Ctrl+V").big(ui).clicked() {
                        self.paste();
                    }
                });
                column(ui, |ui| {
                    ui.add_enabled_ui(sel, |ui| {
                        if Button::new(Icon::Cut, "Cut", "Ctrl+X").small(ui).clicked() {
                            self.cut();
                        }
                        if Button::new(Icon::Copy, "Copy", "Ctrl+C").small(ui).clicked() {
                            self.copy();
                        }
                        if Button::new(Icon::Delete, "Delete", "Del").small(ui).clicked() {
                            self.delete_selected();
                        }
                    });
                });
                column(ui, |ui| {
                    ui.add_space(8.0);
                    ui.add_enabled_ui(sel, |ui| {
                        if Button::new(Icon::ToFront, "To Front", "Draw the selected annotation over the others").small(ui).clicked() {
                            self.restack(true);
                        }
                        ui.add_space(4.0);
                        if Button::new(Icon::ToBack, "To Back", "Draw the selected annotation under the others").small(ui).clicked() {
                            self.restack(false);
                        }
                    });
                });
                ui.add_enabled_ui(self.doc.as_ref().is_some_and(|d| !d.annots.is_empty()), |ui| {
                    if Button::new(Icon::ClearAll, "Clear All", "Delete every annotation on this log").big(ui).clicked() {
                        self.confirm_clear = true;
                    }
                });
            });
        });
    }

    fn tab_view(&mut self, ui: &mut egui::Ui) {
        ui.add_enabled_ui(self.doc.is_some(), |ui| {
            group(ui, "Page", |ui| {
                if Button::new(Icon::PageSetup, "Zoom / Width", "Page width and zoom (Ctrl+W)").big(ui).clicked() {
                    self.open_zoom_dialog();
                }
                if Button::new(Icon::Refresh, "Refresh", "Read the file again (F5)").big(ui).clicked() {
                    self.refresh();
                }
                let paused = self.live.paused;
                let (icon, name) = if paused { (Icon::Play, "Unpause") } else { (Icon::Pause, "Pause") };
                if Button::new(icon, name, "A log that is still being written is shown as it grows; Pause holds the picture").on(paused).big(ui).clicked() {
                    self.live.paused = !paused;
                }
            });
        });
        group(ui, "Drawing", |ui| {
            let crisp = self.settings.crisp;
            if Button::new(Icon::Pixels, "Crisp Pixels", "Draw like the original renderer: no smoothing").on(crisp).big(ui).clicked() {
                self.set_crisp(!crisp);
            }
            let r = Button::new(Icon::Weight, "Font Weight", "Heavier text (Ctrl+F)").menu().big(ui);
            drop_down(&r, |ui| {
                for (w, n) in [(FontWeight::Thin, "Thin (as drawn by the file)"), (FontWeight::Medium, "Medium"), (FontWeight::Bold, "Bold")] {
                    if Button::new(Icon::Weight, n, "").on(self.settings.font_weight == w).row(ui, "").clicked() {
                        self.settings.font_weight = w;
                        self.settings.save();
                        self.rendered = None;
                    }
                }
            });
            let r = Button::new(Icon::Fonts, "Fonts", "Which built-in fonts draw the text").menu().big(ui);
            drop_down(&r, |ui| {
                if !pds_core::font::HAS_ORIGINAL_OUTLINES {
                    ui.label("This build has the free fonts only: PDSView's own\nfonts are copyrighted and not included.");
                }
                for (f, n) in [(FontSet::Original, "Original (Bitstream)"), (FontSet::Free, "Free look-alikes (Liberation)")] {
                    let on = self.fonts.set == f || !pds_core::font::HAS_ORIGINAL_OUTLINES && f == FontSet::Free;
                    let usable = pds_core::font::HAS_ORIGINAL_OUTLINES || f == FontSet::Free;
                    if ui.add_enabled_ui(usable, |ui| Button::new(Icon::Fonts, n, "").on(on).row(ui, "")).inner.clicked() {
                        self.set_font_set(f);
                    }
                }
            });
        });
        group(ui, "Colours", |ui| {
            for (t, name, _) in theme::THEMES {
                let icon = match t {
                    egui::ThemePreference::Light => Icon::Sun,
                    egui::ThemePreference::Dark => Icon::Moon,
                    _ => Icon::Options,
                };
                if Button::new(icon, name, "Colours of the window; the log stays as it is printed").on(self.settings.theme == t).big(ui).clicked() {
                    self.set_theme(t);
                }
            }
        });
        group(ui, "Show", |ui| {
            for (i, icon, name, tip) in [(0, Icon::Objects, "Objects", "Keep the objects pane open at the left"), (1, Icon::Properties, "Properties", "Keep the properties pane open at the right")] {
                if Button::new(icon, name, tip).on(self.settings.pins[i]).big(ui).clicked() {
                    self.pin(i);
                }
            }
            if Button::new(Icon::Status, "Status Bar", "Position and file name at the bottom").on(self.settings.show_status).big(ui).clicked() {
                self.settings.show_status = !self.settings.show_status;
                self.settings.save();
            }
        });
    }

    fn save_annots(&mut self) {
        self.annots_changed();
        if self.message.is_none() {
            self.message = Some("Annotations saved next to the log (.annot).".into());
        }
    }

    fn set_crisp(&mut self, crisp: bool) {
        self.settings.crisp = crisp;
        self.renderer.anti_alias = !crisp;
        self.settings.save();
        self.rendered = None;
    }

    fn open_crop_dialog(&mut self) {
        let (_, h) = self.page_size();
        let vis = self.rendered.map(|v| v.page_rect()).unwrap_or([0.0, 0.0, 0.0, h]);
        self.crop_dlg = Some(CropDialog { start_in: vis[1].max(0.0) / UNITS_PER_INCH, stop_in: vis[3].min(h) / UNITS_PER_INCH });
    }

    fn open_zoom_dialog(&mut self) {
        let custom_in = match self.settings.width {
            WidthMode::Custom(i) => i,
            _ => self.page_width() / UNITS_PER_INCH,
        };
        self.zoom_dlg = Some(ZoomDialog { width: self.settings.width, custom_in, zoom_pct: self.zoom_pct() });
    }

    fn info_panel(&self, ui: &mut egui::Ui) {
        let Some(doc) = &self.doc else {
            ui.label("No file open.");
            return;
        };
        ui.heading(doc.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        let (w, h) = self.page_size();
        ui.label(format!("Page {:.2} × {:.2} in", w / UNITS_PER_INCH, h / UNITS_PER_INCH));
        ui.label(format!("{} drawing items, {} annotations", doc.scene.items.len(), doc.annots.len()));
        if !doc.scene.info.is_empty() {
            ui.separator();
            ui.strong("Header");
            egui::Grid::new("info").num_columns(2).striped(true).show(ui, |ui| {
                for (i, (k, v)) in doc.scene.info.iter().enumerate() {
                    // joined logs have the date of every part
                    if doc.scene.info[..i].iter().any(|o| o.0 == *k) {
                        continue;
                    }
                    let name = extract::WELL.iter().find(|w| w.0 == k).map(|w| w.1);
                    ui.label(name.unwrap_or(k));
                    ui.label(v);
                    ui.end_row();
                }
            });
        }
        if !doc.scene.warnings.is_empty() {
            ui.separator();
            ui.strong("Not yet supported in this file");
            for w in &doc.scene.warnings {
                ui.label(w);
            }
        }
    }

    // --- annotation editing --------------------------------------------------------

    fn copy(&mut self) {
        if let (Some(i), Some(doc)) = (self.selected, &self.doc) {
            self.clipboard = doc.annots.get(i).cloned();
        }
    }

    fn cut(&mut self) {
        self.copy();
        self.delete_selected();
    }

    fn paste(&mut self) {
        let Some(mut a) = self.clipboard.clone() else { return };
        let Some(doc) = &mut self.doc else { return };
        a.translate(20.0, 20.0);
        self.clipboard = Some(a.clone());
        doc.annots.push(a);
        self.selected = Some(doc.annots.len() - 1);
        self.annots_changed();
    }

    fn delete_selected(&mut self) {
        if let (Some(i), Some(doc)) = (self.selected.take(), &mut self.doc) {
            if i < doc.annots.len() {
                doc.annots.remove(i);
                self.annots_changed();
            }
        }
    }

    fn hit(&mut self, p: (f32, f32)) -> Option<usize> {
        let doc = self.doc.as_ref()?;
        let tol = 6.0 / self.zoom.max(1e-3) + 4.0;
        let mut best: Option<(usize, f32)> = None;
        for (i, a) in doc.annots.iter().enumerate() {
            let d = a.distance(p, &mut self.fonts);
            if d <= tol && best.is_none_or(|b| d <= b.1) {
                best = Some((i, d));
            }
        }
        best.map(|b| b.0)
    }

    fn finish_shape(&mut self, start: (f32, f32), end: (f32, f32)) {
        let tiny = ((end.0 - start.0).powi(2) + (end.1 - start.1).powi(2)).sqrt() < 4.0;
        let shape = match self.tool {
            Tool::Line if !tiny => Shape::Line { a: start, b: end },
            Tool::Arrow if !tiny => Shape::Arrow { a: start, b: end },
            Tool::Rect if !tiny => Shape::Rect { a: start, b: end },
            Tool::Text => {
                self.prompt = Some(TextPrompt { shape: Shape::Text { at: end, text: String::new() }, text: String::new(), editing: None });
                return;
            }
            Tool::Callout => {
                let b = (end.0 + 300.0, end.1 + 80.0);
                let tip = if tiny { (end.0 - 60.0, end.1 + 120.0) } else { start };
                self.prompt = Some(TextPrompt { shape: Shape::Callout { a: end, b, tip, text: String::new() }, text: String::new(), editing: None });
                return;
            }
            _ => return,
        };
        if let Some(doc) = &mut self.doc {
            doc.annots.push(Annot { shape, style: self.style });
            self.selected = Some(doc.annots.len() - 1);
        }
        self.annots_changed();
    }

    fn commit_prompt(&mut self, p: TextPrompt) {
        if p.text.trim().is_empty() {
            return;
        }
        let Some(doc) = &mut self.doc else { return };
        let mut a = Annot { shape: p.shape, style: p.editing.and_then(|i| doc.annots.get(i)).map(|a| a.style).unwrap_or(self.style) };
        if let Shape::Text { text, .. } | Shape::Callout { text, .. } = &mut a.shape {
            *text = p.text;
        }
        a.fit_box(&mut self.fonts);
        match p.editing {
            Some(i) if i < doc.annots.len() => doc.annots[i] = a,
            _ => {
                doc.annots.push(a);
                self.selected = Some(doc.annots.len() - 1);
            }
        }
        self.annots_changed();
    }

    // --- the log view --------------------------------------------------------------

    fn log_view(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        self.view_rect = rect;
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        let ppp = ui.ctx().pixels_per_point();
        let px = Vec2::new((rect.width() * ppp).round(), (rect.height() * ppp).round());
        if px.x < 2.0 || px.y < 2.0 {
            return;
        }
        if self.doc.is_none() {
            let [r, g, b, _] = theme::desk(ui.visuals().dark_mode);
            ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(r, g, b));
            let msg = self.error.clone().unwrap_or_else(|| "Open a PDS file, or drop one here".into());
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(18.0), ui.visuals().text_color());
            return;
        }
        if self.fit_on_next_frame {
            self.zoom = (px.x - 24.0).max(10.0) / self.page_width();
        }

        // --- navigation --------------------------------------------------------------
        let (scroll, zoom_delta, mods) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers));
        let hover = resp.hover_pos();
        if resp.hovered() {
            let anchor = hover.map(|p| (p - rect.min) * ppp).unwrap_or(px / 2.0);
            if zoom_delta != 1.0 {
                self.zoom_at(zoom_delta, anchor);
            } else if scroll != Vec2::ZERO {
                let (dx, dy) = if mods.shift { (scroll.y, scroll.x) } else { (scroll.x, scroll.y) };
                self.x0 -= dx * ppp / self.zoom;
                self.y0 -= dy * ppp / self.zoom;
            }
        }
        let page_at = |app: &App, p: Pos2| -> (f32, f32) {
            let d = (p - rect.min) * ppp;
            (app.x0 + d.x / app.zoom, app.y0 + d.y / app.zoom)
        };

        // the marks of Vertical Crop can be dragged
        let mark_at = |app: &App, p: Pos2| -> Option<bool> {
            let c = app.crop_dlg.as_ref()?;
            let d = |inch: f32| (app.to_screen((0.0, inch * UNITS_PER_INCH), ppp).y - p.y).abs();
            let (a, b) = (d(c.start_in), d(c.stop_in));
            (a.min(b) < 7.0).then_some(b < a)
        };

        // --- pointer: crop picking, annotation tools, or panning ----------------------
        let editing = self.prompt.is_none();
        if editing {
            if resp.drag_started() {
                // where the button went down, not where the drag was recognised
                if let Some(pos) = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()) {
                    let p = page_at(self, pos);
                    if let (Some(stop), false) = (mark_at(self, pos), self.crop_pick) {
                        self.drag = Drag::Mark { stop };
                    } else if self.crop_pick {
                        self.drag = Drag::Crop { start: p.1, cur: p.1 };
                    } else if self.tool == Tool::Select {
                        self.selected = self.hit(p);
                        self.drag = if self.selected.is_some() { Drag::Move { last: p } } else { Drag::None };
                    } else {
                        self.drag = Drag::Create { start: p, cur: p };
                    }
                }
            }
            if resp.dragged() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let p = page_at(self, pos);
                    match &mut self.drag {
                        Drag::Create { cur, .. } => *cur = p,
                        Drag::Crop { cur, .. } => *cur = p.1,
                        Drag::Mark { stop } => {
                            let h = self.doc.as_ref().map(|d| d.scene.height).unwrap_or(0.0);
                            let v = p.1.clamp(0.0, h) / UNITS_PER_INCH;
                            if let Some(c) = &mut self.crop_dlg {
                                if *stop { c.stop_in = v.max(c.start_in + 0.05) } else { c.start_in = v.min(c.stop_in - 0.05) }
                            }
                        }
                        Drag::Move { last } => {
                            let (dx, dy) = (p.0 - last.0, p.1 - last.1);
                            *last = p;
                            if let (Some(i), Some(doc)) = (self.selected, self.doc.as_mut()) {
                                if let Some(a) = doc.annots.get_mut(i) {
                                    a.translate(dx, dy);
                                }
                            }
                        }
                        Drag::None => {
                            let d = resp.drag_delta() * ppp;
                            self.x0 -= d.x / self.zoom;
                            self.y0 -= d.y / self.zoom;
                        }
                    }
                }
            }
            if resp.drag_stopped() {
                match std::mem::replace(&mut self.drag, Drag::None) {
                    Drag::Create { start, cur } => self.finish_shape(start, cur),
                    Drag::Move { .. } => self.annots_changed(),
                    Drag::Crop { start, cur } => {
                        self.crop_pick = false;
                        let (a, b) = (start.min(cur), start.max(cur));
                        self.crop_dlg = Some(CropDialog { start_in: a / UNITS_PER_INCH, stop_in: b / UNITS_PER_INCH });
                    }
                    Drag::None | Drag::Mark { .. } => {}
                }
            }
            if resp.clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let p = page_at(self, pos);
                    match self.tool {
                        Tool::Select => self.selected = self.hit(p),
                        Tool::Text | Tool::Callout => self.finish_shape(p, p),
                        _ => {}
                    }
                }
            }
            if resp.double_clicked() && self.tool == Tool::Select {
                if let (Some(i), Some(doc)) = (self.selected, &self.doc) {
                    if let Some(a) = doc.annots.get(i) {
                        if let Shape::Text { text, .. } | Shape::Callout { text, .. } = &a.shape {
                            self.prompt = Some(TextPrompt { shape: a.shape.clone(), text: text.clone(), editing: Some(i) });
                        }
                    }
                }
            }
        }

        let page_h = px.y / self.zoom;
        let typing = ui.ctx().egui_wants_keyboard_input();
        ui.input(|i| {
            if typing {
                return;
            }
            if i.key_pressed(Key::PageDown) || (i.key_pressed(Key::Space) && !i.modifiers.shift) {
                self.y0 += page_h * 0.9;
            }
            if i.key_pressed(Key::PageUp) || (i.key_pressed(Key::Space) && i.modifiers.shift) {
                self.y0 -= page_h * 0.9;
            }
            if i.key_pressed(Key::ArrowDown) {
                self.y0 += 40.0 / self.zoom;
            }
            if i.key_pressed(Key::ArrowUp) {
                self.y0 -= 40.0 / self.zoom;
            }
            if i.key_pressed(Key::Home) {
                self.y0 = f32::MIN;
            }
            if i.key_pressed(Key::End) {
                self.y0 = f32::MAX;
            }
        });
        self.clamp(px.x, px.y);
        self.cursor_page = hover.map(|p| page_at(self, p));

        // --- render only when the view changed -----------------------------------------
        self.renderer.font_weight_px = self.settings.font_weight.stroke_px() * ppp;
        let view = View { x0: self.x0, y0: self.y0, zoom: self.zoom, width: px.x as u32, height: px.y as u32 };
        let moving = matches!(self.drag, Drag::Move { .. });
        if self.rendered != Some(view) || self.texture.is_none() {
            let t = Instant::now();
            if let (Some(doc), Some(mut pix)) = (&self.doc, Pixmap::new(view.width, view.height)) {
                self.renderer.render(&doc.scene, &mut self.fonts, &view, &mut pix);
                if !moving {
                    self.renderer.draw_items(&doc.overlay, &mut self.fonts, &view, &mut pix);
                }
                let img = ColorImage::from_rgba_premultiplied([view.width as usize, view.height as usize], pix.data());
                match &mut self.texture {
                    Some(tex) => tex.set(img, TextureOptions::NEAREST),
                    None => self.texture = Some(ui.ctx().load_texture("log", img, TextureOptions::NEAREST)),
                }
                self.last_pixmap = Some(pix);
            }
            self.rendered = Some(view);
            self.last_render = t.elapsed();
        }
        let painter = ui.painter_at(rect);
        if let Some(tex) = &self.texture {
            painter.image(tex.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        // what lies around the paper
        let (w, h) = self.page_size();
        let [r, g, b, _] = theme::desk(ui.visuals().dark_mode);
        let desk = Color32::from_rgb(r, g, b);
        let (a, z) = (self.to_screen((-4.0, 0.0), ppp), self.to_screen((w + 4.0, h), ppp));
        for r in [
            Rect::from_min_max(rect.min, Pos2::new(a.x, rect.max.y)),
            Rect::from_min_max(Pos2::new(z.x, rect.min.y), rect.max),
            Rect::from_min_max(rect.min, Pos2::new(rect.max.x, a.y)),
            Rect::from_min_max(Pos2::new(rect.min.x, z.y), rect.max),
        ] {
            if r.is_positive() {
                painter.rect_filled(r, 0.0, desk);
            }
        }

        // --- live feedback, drawn with egui on top ---------------------------------------
        let sel_stroke = EStroke::new(1.5, Color32::from_rgb(0, 120, 255));
        if moving {
            // the annotation being moved, as an outline
            if let (Some(i), Some(doc)) = (self.selected, &self.doc) {
                if let Some(a) = doc.annots.get(i).cloned() {
                    let b = a.bounds(&mut self.fonts);
                    let r = Rect::from_min_max(self.to_screen((b[0], b[1]), ppp), self.to_screen((b[2], b[3]), ppp));
                    painter.rect_stroke(r.expand(3.0), 0.0, sel_stroke, egui::StrokeKind::Outside);
                }
            }
        } else if let (Some(i), Some(doc)) = (self.selected, &self.doc) {
            if let Some(a) = doc.annots.get(i).cloned() {
                let b = a.bounds(&mut self.fonts);
                let r = Rect::from_min_max(self.to_screen((b[0], b[1]), ppp), self.to_screen((b[2], b[3]), ppp));
                painter.rect_stroke(r.expand(4.0), 0.0, sel_stroke, egui::StrokeKind::Outside);
            }
        }
        match self.drag {
            Drag::Create { start, cur } => {
                let col = self.style.pen.map(|c| Color32::from_rgb(c.0, c.1, c.2)).unwrap_or(Color32::GRAY);
                let st = EStroke::new((self.style.width.units() * self.zoom / ppp).max(1.0), col);
                let (a, b) = (self.to_screen(start, ppp), self.to_screen(cur, ppp));
                match self.tool {
                    Tool::Rect => {
                        painter.rect_stroke(Rect::from_two_pos(a, b), 0.0, st, egui::StrokeKind::Middle);
                    }
                    Tool::Callout => {
                        painter.line_segment([a, b], st);
                    }
                    _ => {
                        painter.line_segment([a, b], st);
                    }
                }
            }
            Drag::Crop { start, cur } => {
                let (a, b) = (start.min(cur), start.max(cur));
                let r = Rect::from_min_max(Pos2::new(rect.min.x, self.to_screen((0.0, a), ppp).y), Pos2::new(rect.max.x, self.to_screen((0.0, b), ppp).y));
                painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(0, 120, 255, 40));
                painter.rect_stroke(r, 0.0, sel_stroke, egui::StrokeKind::Inside);
            }
            _ => {}
        }
        // the crop range while its dialog is open
        if let Some(c) = &self.crop_dlg {
            let (a, b) = (c.start_in * UNITS_PER_INCH, c.stop_in * UNITS_PER_INCH);
            let r = Rect::from_min_max(Pos2::new(rect.min.x, self.to_screen((0.0, a), ppp).y), Pos2::new(rect.max.x, self.to_screen((0.0, b), ppp).y));
            painter.rect_stroke(r, 0.0, EStroke::new(2.0, Color32::from_rgb(255, 120, 0)), egui::StrokeKind::Inside);
        }
        if self.crop_pick {
            painter.text(rect.center_top() + Vec2::new(0.0, 20.0), egui::Align2::CENTER_CENTER, "Drag over the log to choose the crop range", egui::FontId::proportional(16.0), Color32::from_rgb(0, 90, 200));
        }
        if resp.hovered() {
            let icon = if self.crop_pick || hover.is_some_and(|p| mark_at(self, p).is_some()) { egui::CursorIcon::ResizeVertical } else {
                match self.tool {
                    Tool::Select => egui::CursorIcon::Default,
                    Tool::Text => egui::CursorIcon::Text,
                    _ => egui::CursorIcon::Crosshair,
                }
            };
            ui.ctx().set_cursor_icon(icon);
        }
    }

    fn status_bar(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(doc) = &self.doc {
                ui.label(if self.creating { "New log".into() } else { doc.path.display().to_string() });
                ui.separator();
                if let Some((x, y)) = self.cursor_page {
                    ui.label(format!("x {:.2} in   {:.2} in down the page", x / UNITS_PER_INCH, y / UNITS_PER_INCH));
                    ui.separator();
                }
                ui.label(format!("drawn in {:.0} ms", self.last_render.as_secs_f64() * 1000.0));
                if self.tool != Tool::Select {
                    ui.separator();
                    ui.label("Esc: back to Select");
                }
            } else if let Some(e) = &self.error {
                ui.colored_label(Color32::from_rgb(200, 60, 40), e);
            }
        });
    }

    // --- dialogs -------------------------------------------------------------------

    fn dialogs(&mut self, ctx: &egui::Context) {
        let (_w, page_h) = self.page_size();
        let mid = self.view_rect.center();

        // Save As
        if let Some(mut d) = self.export_dlg.take() {
            let mut open = true;
            let mut go = false;
            egui::Window::new("Save As").open(&mut open).pivot(egui::Align2::CENTER_CENTER).default_pos(mid).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label("Format:");
                for f in Format::ALL {
                    ui.radio_value(&mut d.format, f, f.name());
                }
                ui.separator();
                format_options(ui, &mut d, self.page_width(), page_h);
                ui.separator();
                let mut crop = d.range.is_some();
                ui.vertical(|ui| {
                    if ui.checkbox(&mut crop, "Only part of the log (Vertical Crop)").changed() {
                        d.range = if crop { Some((0.0, page_h)) } else { None };
                    }
                    if let Some((a, b)) = &mut d.range {
                        ui.horizontal(|ui| {
                            let (mut ai, mut bi) = (*a / UNITS_PER_INCH, *b / UNITS_PER_INCH);
                            ui.label("from");
                            ui.add(egui::DragValue::new(&mut ai).range(0.0..=page_h / UNITS_PER_INCH).speed(0.1).suffix(" in"));
                            ui.label("to");
                            ui.add(egui::DragValue::new(&mut bi).range(0.0..=page_h / UNITS_PER_INCH).speed(0.1).suffix(" in"));
                            *a = ai * UNITS_PER_INCH;
                            *b = bi.max(ai + 0.05) * UNITS_PER_INCH;
                        });
                    }
                });
                ui.separator();
                go = ui.button("Save…").clicked();
            });
            if go {
                self.save_as(&d);
            } else if open {
                self.export_dlg = Some(d);
            }
        }

        // Print
        if let Some(mut d) = self.print_dlg.take() {
            let mut open = true;
            let mut go = false;
            egui::Window::new("Print").open(&mut open).pivot(egui::Align2::CENTER_CENTER).default_pos(mid).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.radio_value(&mut d.layout.fit_width, true, "Fit the log width to the paper");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut d.layout.fit_width, false, "Horizontal scale:");
                    ui.add_enabled(!d.layout.fit_width, egui::DragValue::new(&mut d.layout.scale).range(10.0..=400.0).suffix(" %"));
                });
                ui.label("100% = true size (1 inch on the log = 1 inch on paper).");
                ui.checkbox(&mut d.layout.continuous, "Continuous paper: one page as long as the log");
                ui.separator();
                let mut crop = d.range.is_some();
                if ui.checkbox(&mut crop, "Only part of the log (Vertical Crop)").changed() {
                    d.range = if crop { Some((0.0, page_h)) } else { None };
                }
                if let Some((a, b)) = &mut d.range {
                    ui.horizontal(|ui| {
                        let (mut ai, mut bi) = (*a / UNITS_PER_INCH, *b / UNITS_PER_INCH);
                        ui.label("from");
                        ui.add(egui::DragValue::new(&mut ai).range(0.0..=page_h / UNITS_PER_INCH).speed(0.1).suffix(" in"));
                        ui.label("to");
                        ui.add(egui::DragValue::new(&mut bi).range(0.0..=page_h / UNITS_PER_INCH).speed(0.1).suffix(" in"));
                        *a = ai * UNITS_PER_INCH;
                        *b = bi.max(ai + 0.05) * UNITS_PER_INCH;
                    });
                }
                ui.separator();
                ui.label("Copies and Print to File are in the next dialog.");
                go = ui.button("Choose printer and print…").clicked();
            });
            if go {
                self.print(&d);
            } else if open {
                self.print_dlg = Some(d);
            }
        }

        // Vertical Crop
        if let Some(mut d) = self.crop_dlg.take() {
            let mut open = true;
            let mut action = 0;
            egui::Window::new("Vertical Crop").open(&mut open).pivot(egui::Align2::CENTER_CENTER).default_pos(mid).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label("The part of the log between two positions, in inches from the top of the page:");
                egui::Grid::new("crop").num_columns(2).show(ui, |ui| {
                    ui.label("Start");
                    ui.add(egui::DragValue::new(&mut d.start_in).range(0.0..=page_h / UNITS_PER_INCH).speed(0.1).suffix(" in"));
                    ui.end_row();
                    ui.label("Stop");
                    ui.add(egui::DragValue::new(&mut d.stop_in).range(0.0..=page_h / UNITS_PER_INCH).speed(0.1).suffix(" in"));
                    ui.end_row();
                });
                ui.label(format!("Length {:.2} in", (d.stop_in - d.start_in).max(0.0)));
                ui.horizontal(|ui| {
                    if ui.button("Use the visible part").clicked() {
                        action = 3;
                    }
                    if ui.button("Pick on the log").clicked() {
                        action = 4;
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Save Cropped Log…").clicked() {
                        action = 1;
                    }
                    if ui.button("Print Cropped Log…").clicked() {
                        action = 2;
                    }
                });
            });
            if d.stop_in < d.start_in {
                std::mem::swap(&mut d.start_in, &mut d.stop_in);
            }
            let range = Some((d.start_in * UNITS_PER_INCH, d.stop_in.max(d.start_in + 0.05) * UNITS_PER_INCH));
            match action {
                1 => self.open_export(range),
                2 => self.print_dlg = Some(PrintDialog { range, layout: print::Layout::default() }),
                3 => {
                    if let Some(v) = self.rendered {
                        let r = v.page_rect();
                        d.start_in = r[1].max(0.0) / UNITS_PER_INCH;
                        d.stop_in = r[3].min(page_h) / UNITS_PER_INCH;
                    }
                    self.crop_dlg = Some(d);
                }
                4 => self.crop_pick = true,
                _ => {
                    if open {
                        self.crop_dlg = Some(d);
                    }
                }
            }
        }

        // Zoom / Width options
        if let Some(mut d) = self.zoom_dlg.take() {
            let mut open = true;
            let mut apply = false;
            egui::Window::new("Zoom / Width Options").open(&mut open).pivot(egui::Align2::CENTER_CENTER).default_pos(mid).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.strong("Page width");
                ui.radio_value(&mut d.width, WidthMode::Auto, "Determine width automatically (from the file)");
                ui.radio_value(&mut d.width, WidthMode::Wireline, "8.25 inch (wireline default)");
                ui.radio_value(&mut d.width, WidthMode::GeoQuest, "36 inch (GeoQuest default)");
                ui.horizontal(|ui| {
                    let custom = matches!(d.width, WidthMode::Custom(_));
                    if ui.radio(custom, "Custom:").clicked() {
                        d.width = WidthMode::Custom(d.custom_in);
                    }
                    if ui.add(egui::DragValue::new(&mut d.custom_in).range(1.0..=100.0).speed(0.1).suffix(" in")).changed() {
                        d.width = WidthMode::Custom(d.custom_in);
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("Zoom to:");
                    ui.add(egui::DragValue::new(&mut d.zoom_pct).range(2.0..=4000.0).suffix(" %"));
                    for v in [50.0, 100.0, 200.0, 400.0] {
                        if ui.small_button(format!("{v:.0}%")).clicked() {
                            d.zoom_pct = v;
                        }
                    }
                });
                ui.label("100% = true paper size on a standard screen.");
                ui.separator();
                apply = ui.button("OK").clicked();
            });
            if apply {
                self.settings.width = d.width;
                self.settings.save();
                let ppp = ctx.pixels_per_point();
                let target = d.zoom_pct / 100.0 * 96.0 / UNITS_PER_INCH * ppp;
                if (target - self.zoom).abs() > 1e-4 {
                    let c = self.view_rect.size() * ppp / 2.0;
                    self.zoom_at(target / self.zoom, c);
                }
                self.rendered = None;
            } else if open {
                self.zoom_dlg = Some(d);
            }
        }

        // Font Weight
        if self.show_font_weight {
            let mut open = true;
            egui::Window::new("Font Weight").open(&mut open).pivot(egui::Align2::CENTER_CENTER).default_pos(mid).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label("Default font setting:");
                let mut w = self.settings.font_weight;
                ui.radio_value(&mut w, FontWeight::Thin, "Thin (as drawn by the file)");
                ui.radio_value(&mut w, FontWeight::Medium, "Medium");
                ui.radio_value(&mut w, FontWeight::Bold, "Bold");
                if w != self.settings.font_weight {
                    self.settings.font_weight = w;
                    self.settings.save();
                    self.rendered = None;
                }
            });
            self.show_font_weight = open;
        }

        // Print Length
        if self.show_print_length {
            let mut open = true;
            egui::Window::new("Print Length").open(&mut open).pivot(egui::Align2::CENTER_CENTER).default_pos(mid).collapsible(false).resizable(false).show(ctx, |ui| {
                let inches = page_h / UNITS_PER_INCH;
                ui.label(format!("Printed length of the log at true size: {:.2} in", inches));
                ui.label(format!("= {:.2} ft = {:.3} m", inches / 12.0, inches * 0.0254));
                ui.separator();
                for (name, len) in [("Letter (11 in)", 11.0), ("A4 (11.69 in)", 11.69), ("Legal (14 in)", 14.0)] {
                    ui.label(format!("{name}: {} page(s)", (inches / len).ceil()));
                }
                ui.label(format!("Fanfold at 11 in per fold: {:.0} folds", (inches / 11.0).ceil()));
            });
            self.show_print_length = open;
        }

        // Options
        if self.show_options {
            let mut open = true;
            egui::Window::new("Options").open(&mut open).pivot(egui::Align2::CENTER_CENTER).default_pos(mid).collapsible(false).resizable(false).show(ctx, |ui| {
                if ui.checkbox(&mut self.settings.msg_after_load, "Display a message after a PDS file has been loaded").changed() {
                    self.settings.save();
                }
                if cfg!(windows) {
                    let mut on = *self.in_explorer.get_or_insert_with(shell::is_on);
                    if ui.checkbox(&mut on, "Explorer: offer Superview for .pds files, and Convert when right-clicking them").changed() {
                        match shell::set(on) {
                            Ok(()) => self.in_explorer = Some(on),
                            Err(e) => self.message = Some(format!("Couldn't change Explorer's menus: {e}")),
                        }
                    }
                }
                ui.label(format!("Settings file: %APPDATA%\\{APP_NAME}\\settings.txt"));
            });
            self.show_options = open;
        }

        // Help
        if self.show_help {
            let mut open = true;
            egui::Window::new("Superview Help").open(&mut open).pivot(egui::Align2::CENTER_CENTER).default_pos(mid).default_size([620.0, 560.0]).show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for l in include_str!("help.txt").lines() {
                        match (l.strip_prefix("# "), l.split_once(" = ")) {
                            (Some(h), _) => {
                                ui.add_space(6.0);
                                ui.heading(h);
                            }
                            (_, Some((k, v))) => {
                                ui.horizontal_top(|ui| {
                                    ui.allocate_ui_with_layout(egui::vec2(170.0, 18.0), egui::Layout::left_to_right(egui::Align::Min), |ui| {
                                        ui.set_min_width(170.0);
                                        ui.strong(k);
                                    });
                                    ui.add(egui::Label::new(v).wrap());
                                });
                            }
                            _ => {
                                ui.label(l);
                            }
                        }
                    }
                });
            });
            self.show_help = open;
        }

        // About
        if self.show_about {
            let mut open = true;
            egui::Window::new("About Superview").open(&mut open).pivot(egui::Align2::CENTER_CENTER).default_pos(mid).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.heading(APP_NAME);
                ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                ui.label("A viewer for PDS (Picture Description Standard) log graphics,");
                ui.label("reviving the capabilities of Schlumberger PDSView.");
                ui.separator();
                ui.label("Free fonts: Liberation Sans, Serif and Mono (SIL Open Font License).");
                ui.label("Original fonts: Bitstream Fontware from PDSView, for personal use.");
            });
            self.show_about = open;
        }

        // Clear All confirmation
        if self.confirm_clear {
            let m = egui::Modal::new(egui::Id::new("clear_all")).show(ctx, |ui| {
                ui.label("Delete all annotations on this log?");
                let mut r = None;
                ui.horizontal(|ui| {
                    if ui.button("Delete all").clicked() {
                        r = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        r = Some(false);
                    }
                });
                r
            });
            if let Some(yes) = m.inner {
                self.confirm_clear = false;
                if yes {
                    if let Some(doc) = &mut self.doc {
                        doc.annots.clear();
                    }
                    self.selected = None;
                    self.annots_changed();
                }
            } else if m.should_close() {
                self.confirm_clear = false;
            }
        }

        // text for a Text / Callout annotation
        if let Some(mut p) = self.prompt.take() {
            let mut result = None;
            let m = egui::Modal::new(egui::Id::new("enter_text")).show(ctx, |ui| {
                ui.label("Enter text:");
                let r = ui.add(egui::TextEdit::multiline(&mut p.text).desired_rows(3).desired_width(320.0));
                r.request_focus();
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() {
                        result = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        result = Some(false);
                    }
                });
            });
            match result {
                Some(true) => self.commit_prompt(p),
                Some(false) => {}
                None if m.should_close() => {}
                None => self.prompt = Some(p),
            }
        }

        // background save / print
        if let Some(t) = &self.task {
            let done = t.handle.is_finished();
            if done {
                let t = self.task.take().unwrap();
                self.message = Some(match t.handle.join() {
                    Ok(Ok(msg)) => msg,
                    Ok(Err(e)) if e == "cancelled" => "Cancelled.".into(),
                    Ok(Err(e)) => format!("Failed: {e}"),
                    Err(_) => "Failed: the worker stopped unexpectedly.".into(),
                });
            } else {
                let frac = t.progress.done.load(Ordering::Relaxed) as f32 / 1000.0;
                let cancel = t.progress.clone();
                let label = t.label.clone();
                egui::Modal::new(egui::Id::new("task")).show(ctx, |ui| {
                    ui.label(label);
                    ui.add(egui::ProgressBar::new(frac).show_percentage().desired_width(360.0));
                    if ui.button("Cancel").clicked() {
                        cancel.cancel.store(true, Ordering::Relaxed);
                    }
                });
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }

        // messages
        if let Some(msg) = self.message.clone() {
            let m = egui::Modal::new(egui::Id::new("message")).show(ctx, |ui| {
                ui.label(&msg);
                ui.button("OK").clicked()
            });
            if m.inner || m.should_close() {
                self.message = None;
            }
        }
    }

    fn shortcuts(&mut self, ui: &mut egui::Ui) {
        let typing = ui.ctx().egui_wants_keyboard_input() || self.prompt.is_some();
        let cmd = egui::Modifiers::COMMAND;
        if ui.input_mut(|i| i.consume_key(cmd, Key::F1)) {
            self.toggle_ribbon();
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F1)) {
            self.show_help = true;
        }
        if self.doc.is_some() && ui.input_mut(|i| i.consume_key(cmd | egui::Modifiers::SHIFT, Key::S)) {
            self.open_export(None);
        }
        let k = ui.input_mut(|i| {
            [
                i.consume_key(cmd, Key::O),
                i.consume_key(cmd, Key::Num0),
                i.consume_key(cmd, Key::Plus) || i.consume_key(cmd, Key::Equals),
                i.consume_key(cmd, Key::Minus),
                i.consume_key(cmd, Key::P),
                i.consume_key(cmd, Key::L),
                i.consume_key(cmd, Key::W),
                i.consume_key(cmd, Key::F),
                i.consume_key(egui::Modifiers::NONE, Key::F5),
                i.consume_key(cmd, Key::S),
            ]
        });
        if k[0] {
            self.open_dialog();
        }
        if k[1] {
            self.fit_on_next_frame = true;
        }
        let ppp = ui.ctx().pixels_per_point();
        let center = self.view_rect.size() * ppp / 2.0;
        if k[2] {
            self.zoom_at(1.25, center);
        }
        if k[3] {
            self.zoom_at(0.8, center);
        }
        if self.doc.is_some() {
            if k[4] {
                self.print_dlg = Some(PrintDialog { range: None, layout: print::Layout::default() });
            }
            if k[5] {
                self.show_print_length = true;
            }
            if k[6] {
                self.open_zoom_dialog();
            }
            if k[7] {
                self.show_font_weight = true;
            }
            if k[8] && !self.creating {
                self.refresh();
            }
            if k[9] {
                if self.creating { self.save_created() } else { self.save_annots() }
            }
        }
        if typing {
            return;
        }
        if let (true, Some(c)) = (self.creating, &mut self.create) {
            for (key, redo) in [(Key::Z, false), (Key::Y, true)] {
                if ui.input_mut(|i| i.consume_key(cmd, key)) {
                    c.undo(redo);
                }
            }
            return;
        }
        for (key, redo) in [(Key::Z, false), (Key::Y, true)] {
            if ui.input_mut(|i| i.consume_key(cmd, key)) {
                self.undo(redo);
            }
        }
        let k2 = ui.input_mut(|i| {
            [
                i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
                i.events.iter().any(|e| matches!(e, egui::Event::Cut)),
                i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))),
                i.consume_key(egui::Modifiers::NONE, Key::Delete),
                i.consume_key(egui::Modifiers::NONE, Key::Escape),
                i.consume_key(cmd, Key::A),
                i.consume_key(cmd, Key::R),
                i.consume_key(cmd, Key::T),
                i.consume_key(cmd, Key::B),
            ]
        });
        if k2[0] {
            self.copy();
        }
        if k2[1] {
            self.cut();
        }
        if k2[2] {
            self.paste();
        }
        if k2[3] {
            self.delete_selected();
        }
        if k2[4] {
            self.tool = Tool::Select;
            self.crop_pick = false;
            self.drag = Drag::None;
            // Esc also closes any open dialog
            self.export_dlg = None;
            self.print_dlg = None;
            self.crop_dlg = None;
            self.zoom_dlg = None;
            (self.show_font_weight, self.show_options, self.show_about, self.show_print_length, self.show_help) = (false, false, false, false, false);
        }
        for (hit, t) in [(k2[5], Tool::Arrow), (k2[6], Tool::Rect), (k2[7], Tool::Text), (k2[8], Tool::Callout)] {
            if hit {
                self.tool = t;
                self.tab = Tab::Annotate;
            }
        }
    }
}

fn inches(ui: &mut egui::Ui, v: &mut f32, max: f32) -> bool {
    let mut i = *v / UNITS_PER_INCH;
    let r = ui.add(egui::DragValue::new(&mut i).range(0.0..=max).speed(0.05).max_decimals(2).suffix(" in")).changed();
    if r {
        *v = i * UNITS_PER_INCH;
    }
    r
}

/// The part of the Save As dialog that depends on the format.
fn format_options(ui: &mut egui::Ui, d: &mut ExportDialog, width: f32, page_h: f32) {
    let o = &mut d.opts;
    match d.format {
        f if f.is_image() => {
            ui.horizontal(|ui| {
                ui.label("Resolution:");
                for v in [72.0, 100.0, 150.0, 200.0, 300.0, 600.0] {
                    ui.selectable_value(&mut d.dpi, v, format!("{v:.0}"));
                }
                ui.add(egui::DragValue::new(&mut d.dpi).range(20.0..=1200.0).suffix(" dpi"));
            });
            if f == Format::Tiff {
                ui.horizontal(|ui| {
                    ui.label("Compression:");
                    for (k, n) in TiffKind::ALL {
                        ui.selectable_value(&mut o.tiff, k, n);
                    }
                });
            }
            let mut cut = o.page_len > 0.0;
            if ui.checkbox(&mut cut, "Cut into pages (one numbered file each)").changed() {
                o.page_len = if cut { 11.0 * UNITS_PER_INCH } else { 0.0 };
            }
            if cut {
                ui.horizontal(|ui| {
                    ui.label("Page height");
                    inches(ui, &mut o.page_len, 1000.0);
                    o.page_len = o.page_len.max(UNITS_PER_INCH);
                    ui.label("Vertical overlap");
                    inches(ui, &mut o.overlap, o.page_len / UNITS_PER_INCH / 2.0);
                });
            }
            let len = d.range.map(|r| r.1 - r.0).unwrap_or(page_h);
            let h = if cut { o.page_len.min(len) } else { len };
            ui.label(format!("{:.0} × {:.0} pixels", width * d.dpi / UNITS_PER_INCH, h * d.dpi / UNITS_PER_INCH));
            if f == Format::Gif && h * d.dpi / UNITS_PER_INCH > 32766.0 {
                ui.label("Too tall for one GIF (32766 pixels): it will be split into several.");
            }
        }
        Format::Pdf | Format::Ps => {
            let name = |p: &Paper| {
                Paper::ALL.iter().find(|a| (a.1 * UNITS_PER_INCH - p.w).abs() < 1.0 && (a.2 * UNITS_PER_INCH - p.h).abs() < 1.0).map(|a| a.0).unwrap_or("Custom")
            };
            egui::ComboBox::from_label("Paper").width(190.0).selected_text(name(&o.paper)).show_ui(ui, |ui| {
                for (n, w, h) in Paper::ALL {
                    if ui.selectable_label(name(&o.paper) == n, n).clicked() {
                        (o.paper.w, o.paper.h) = (w * UNITS_PER_INCH, h * UNITS_PER_INCH);
                    }
                }
            });
            egui::Grid::new("paper").num_columns(4).show(ui, |ui| {
                ui.label("Width");
                inches(ui, &mut o.paper.w, 100.0);
                ui.label("Height");
                inches(ui, &mut o.paper.h, 200.0);
                ui.end_row();
                ui.label("Top margin");
                inches(ui, &mut o.paper.top, 5.0);
                ui.label("Bottom margin");
                inches(ui, &mut o.paper.bottom, 5.0);
                ui.end_row();
            });
            ui.label("Width 0 = the log's width, height 0 = one long page.");
        }
        Format::Svg => {
            ui.label("Vector output; large logs make large files.");
        }
        Format::Cgm => {
            egui::Grid::new("cgm").num_columns(2).show(ui, |ui| {
                ui.label("Picture title");
                ui.text_edit_singleline(&mut o.cgm.title);
                ui.end_row();
                ui.label("Description");
                ui.text_edit_singleline(&mut o.cgm.description);
                ui.end_row();
                ui.label("Encoding");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut o.cgm.clear_text, false, "Binary");
                    ui.selectable_value(&mut o.cgm.clear_text, true, "Clear text");
                });
                ui.end_row();
                ui.label("Horizontal offset");
                inches(ui, &mut o.cgm.shift_x, 50.0);
                ui.end_row();
            });
        }
        _ => {
            ui.label("A PDS file any PDS program can open, with your annotations in it.");
        }
    }
}

/// PDSView's colour palette, with a "none" choice.
fn palette(ui: &mut egui::Ui, icon: Icon, value: &mut Option<Rgb>, none: &str) {
    for (name, c) in annot::COLORS {
        if Button::new(icon, name, "").swatch(Some(Color32::from_rgb(c.0, c.1, c.2))).on(*value == Some(c)).row(ui, "").clicked() {
            *value = Some(c);
        }
    }
    if Button::new(icon, none, "").on(value.is_none()).row(ui, "").clicked() {
        *value = None;
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(d) = &mut self.driver {
            d.frame(ctx, raw);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dropped: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if self.tab == Tab::Create {
            self.create.get_or_insert_with(create::Create::new);
        }
        self.swap();
        if let Some(p) = dropped.first() {
            if self.creating { self.create_take(p) } else { self.open(p) }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let files = ui.input(|i| i.raw.dropped_files.clone());
            if let Some((f, b)) = files.iter().find_map(|f| Some((f, f.bytes.as_ref()?))) {
                sys::web::sv_open(f.name.clone(), b.to_vec());
            }
            if let Some(p) = sys::web::opened() {
                if self.creating { self.create_take(&p) } else { self.open(&p) }
            }
        }
        self.shortcuts(ui);
        self.follow(&ctx);
        if ctx.input(|i| i.viewport().close_requested()) && self.driver.is_none() {
            let (rect, max) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().maximized.unwrap_or(false)));
            if let Some(r) = rect {
                let (w, h) = if max { (self.settings.window.0, self.settings.window.1) } else { (r.width(), r.height()) };
                self.settings.window = (w, h, max);
                self.settings.save();
            }
        }

        let title = match &self.doc {
            Some(d) => format!("{} — {APP_NAME}", d.path.file_name().unwrap_or_default().to_string_lossy()),
            None => APP_NAME.to_string(),
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));

        self.ppp = ctx.pixels_per_point();
        if self.themed != Some(self.settings.theme) {
            theme::apply(&ctx, self.settings.theme);
            self.themed = Some(self.settings.theme);
        }
        let back = egui::Frame::NONE.fill(theme::ribbon(ui.visuals().dark_mode).0).inner_margin(egui::Margin { left: 6, right: 6, top: 4, bottom: 7 });
        egui::Panel::top("ribbon").frame(back).show_separator_line(false).show(ui, |ui| self.ribbon(ui));
        if self.settings.show_status {
            egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        }
        self.side_panes(ui);
        let room = ui.available_rect_before_wrap();
        if self.tab == Tab::Extract {
            self.extract_view(ui);
        } else if self.creating {
            self.create_view(ui);
        } else {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.log_view(ui));
        }
        self.show_fly(&ctx, room);
        self.dialogs(&ctx);
        theme::frame(&ctx);
    }
}
