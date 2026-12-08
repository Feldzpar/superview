//! How the window looks: dark and light colours, the program's icon, and the window's own frame
//! (there is no title bar: the name and the window buttons are in the ribbon).

use eframe::egui::{self, pos2, vec2, Color32, CornerRadius, CursorIcon, Pos2, Rect, ResizeDirection, Sense, Shape, Stroke, StrokeKind, Theme, ThemePreference, Ui, ViewportCommand, Visuals};

pub const THEMES: [(ThemePreference, &str, &str); 3] = [
    (ThemePreference::Light, "Light", "light"),
    (ThemePreference::Dark, "Dark", "dark"),
    (ThemePreference::System, "Like the System", "system"),
];

pub fn apply(ctx: &egui::Context, theme: ThemePreference) {
    ctx.set_visuals_of(Theme::Dark, visuals(true));
    ctx.set_visuals_of(Theme::Light, visuals(false));
    ctx.set_theme(theme);
}

fn visuals(dark: bool) -> Visuals {
    let g = |r, g, b| Color32::from_rgb(r, g, b);
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    let n = Color32::from_gray;
    if dark {
        v.panel_fill = n(38);
        v.window_fill = n(44);
        v.extreme_bg_color = n(26);
        v.faint_bg_color = n(46);
        v.window_stroke = Stroke::new(1.0, n(72));
        v.selection.bg_fill = g(34, 78, 128);
        v.selection.stroke = Stroke::new(1.0, g(230, 241, 255));
        v.hyperlink_color = g(98, 171, 245);
        v.weak_text_color = Some(n(168));
    } else {
        v.panel_fill = n(250);
        v.window_fill = n(255);
        v.extreme_bg_color = n(255);
        v.faint_bg_color = n(241);
        v.window_stroke = Stroke::new(1.0, n(206));
        v.selection.bg_fill = g(199, 220, 247);
        v.selection.stroke = Stroke::new(1.0, g(12, 54, 112));
        v.hyperlink_color = g(24, 90, 189);
        v.weak_text_color = Some(n(97));
    }
    let w = &mut v.widgets;
    let (line, text, rest, hover, press) = if dark { (n(66), n(240), n(58), n(72), n(86)) } else { (n(218), n(36), n(236), n(226), n(212)) };
    w.noninteractive.bg_stroke = Stroke::new(1.0, line);
    w.noninteractive.fg_stroke = Stroke::new(1.0, text);
    for (s, fill) in [(&mut w.inactive, rest), (&mut w.hovered, hover), (&mut w.active, press), (&mut w.open, hover)] {
        s.bg_fill = fill;
        s.weak_bg_fill = fill;
        s.fg_stroke = Stroke::new(1.0, text);
        s.corner_radius = CornerRadius::same(4);
    }
    w.inactive.bg_stroke = Stroke::new(1.0, line);
    v
}

/// What surrounds the log's paper.
pub fn desk(dark: bool) -> [u8; 4] {
    if dark { [20, 20, 20, 255] } else { [214, 214, 214, 255] }
}

/// What the ribbon lies on, and the ribbon itself.
pub fn ribbon(dark: bool) -> (Color32, Color32) {
    if dark { (Color32::from_gray(24), Color32::from_gray(41)) } else { (Color32::from_gray(240), Color32::WHITE) }
}

/// Office's font where the system has it.
pub fn fonts(ctx: &egui::Context) {
    use egui::{FontData, FontFamily};
    let mut f = egui::FontDefinitions::default();
    let usual = f.families[&FontFamily::Proportional].clone();
    for (family, file) in [(FontFamily::Proportional, "segoeui.ttf"), (FontFamily::Name("semibold".into()), "seguisb.ttf")] {
        let mut list = usual.clone();
        #[cfg(windows)]
        if let Some(data) = std::env::var_os("WINDIR").and_then(|d| std::fs::read(std::path::Path::new(&d).join("Fonts").join(file)).ok()) {
            f.font_data.insert(file.into(), FontData::from_owned(data).into());
            list.insert(0, file.into());
        }
        #[cfg(not(windows))]
        let _ = (file, &mut list, FontData::from_static);
        f.families.insert(family, list);
    }
    ctx.set_fonts(f);
}

pub fn warn(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(240, 170, 70) } else { Color32::from_rgb(175, 90, 0) }
}

/// The program's icon, the same as in the taskbar.
pub fn logo(ui: &Ui, r: Rect) {
    let id = egui::Id::new("logo");
    let t: egui::TextureHandle = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| {
        let m = tiny_skia::Pixmap::decode_png(include_bytes!("../assets/logo.png")).expect("the logo is a PNG");
        let img = egui::ColorImage::from_rgba_premultiplied([m.width() as usize, m.height() as usize], m.data());
        let t = ui.ctx().load_texture("logo", img, egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)));
        ui.data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    ui.painter().image(t.id(), r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
}

/// Empty room in the top row moves the window, like a title bar.
pub fn move_window(ui: &Ui, row: Rect) {
    if cfg!(target_arch = "wasm32") {
        return;
    }
    let r = ui.interact(row, ui.id().with("title bar"), Sense::click_and_drag());
    if r.double_clicked() {
        toggle_max(ui.ctx());
    } else if r.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

fn is_max(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

fn toggle_max(ctx: &egui::Context) {
    ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_max(ctx)));
}

/// Minimise, maximise and close; from right to left.
pub fn window_buttons(ui: &mut Ui) {
    let max = is_max(ui.ctx());
    for (what, name) in [(0, "Close"), (1, if max { "Restore" } else { "Maximise" }), (2, "Minimise")] {
        let (r, resp) = ui.allocate_exact_size(vec2(40.0, 27.0), Sense::click());
        let mut color = ui.visuals().text_color();
        if resp.hovered() {
            let fill = if what == 0 { Color32::from_rgb(200, 45, 40) } else { ui.visuals().widgets.hovered.bg_fill };
            ui.painter().rect_filled(r, 0.0, fill);
            if what == 0 {
                color = Color32::WHITE;
            }
        }
        let (c, st) = (r.center(), Stroke::new(1.2, color));
        let p = ui.painter();
        match what {
            0 => {
                p.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], st);
                p.line_segment([c + vec2(5.0, -5.0), c + vec2(-5.0, 5.0)], st);
            }
            1 => {
                let d = if max { 2.0 } else { 0.0 };
                p.rect_stroke(Rect::from_min_max(c + vec2(-5.0, -5.0 + d), c + vec2(5.0 - d, 5.0)), 1.0, st, StrokeKind::Middle);
                if max {
                    p.add(Shape::line(vec![c + vec2(-2.5, -5.0), c + vec2(5.0, -5.0), c + vec2(5.0, 2.5)], st));
                }
            }
            _ => {
                p.line_segment([c + vec2(-5.0, 0.0), c + vec2(5.0, 0.0)], st);
            }
        }
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
        if resp.on_hover_text(name).clicked() {
            match what {
                0 => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
                1 => toggle_max(ui.ctx()),
                _ => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
            }
        }
    }
}

/// The edges of the window change its size.
pub fn frame(ctx: &egui::Context) {
    if cfg!(target_arch = "wasm32") || is_max(ctx) {
        return;
    }
    let r = ctx.content_rect();
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("frame")));
    p.rect_stroke(r, 0.0, ctx.global_style().visuals.window_stroke, StrokeKind::Inside);
    let Some(at) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let near = |a: f32, b: f32| (a - b).abs() < 5.0;
    let corner = |c: Pos2| (at - c).length() < 12.0;
    let (n, s, w, e) = (near(at.y, r.top()), near(at.y, r.bottom()), near(at.x, r.left()), near(at.x, r.right()));
    let (dir, icon) = match () {
        _ if corner(pos2(r.left(), r.top())) => (ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest),
        _ if corner(pos2(r.right(), r.top())) => (ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast),
        _ if corner(pos2(r.left(), r.bottom())) => (ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest),
        _ if corner(pos2(r.right(), r.bottom())) => (ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast),
        _ if n => (ResizeDirection::North, CursorIcon::ResizeNorth),
        _ if s => (ResizeDirection::South, CursorIcon::ResizeSouth),
        _ if w => (ResizeDirection::West, CursorIcon::ResizeWest),
        _ if e => (ResizeDirection::East, CursorIcon::ResizeEast),
        _ => return,
    };
    if ctx.input(|i| i.pointer.any_down() && !i.pointer.any_pressed()) {
        return; // something is being dragged past the edge
    }
    ctx.set_cursor_icon(icon);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}
