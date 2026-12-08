//! Ribbon building blocks: vector icons (drawn, so they stay sharp at any display scale),
//! large and small buttons, colour buttons and labelled groups.

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontFamily, FontId, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, WidgetInfo, WidgetType};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Open,
    Recent,
    Save,
    Export,
    Data,
    New,
    Section,
    Template,
    /// A page with the name of a file type.
    File(&'static str),
    Print,
    Ruler,
    Crop,
    Camera,
    FitWidth,
    ZoomIn,
    ZoomOut,
    Actual,
    PageSetup,
    Top,
    Bottom,
    Refresh,
    Pixels,
    Weight,
    Fonts,
    Status,
    Select,
    Line,
    Arrow,
    Rect,
    Text,
    Callout,
    LineColor,
    FillColor,
    PenWidth,
    Cut,
    Copy,
    Paste,
    Delete,
    ClearAll,
    Options,
    About,
    Exit,
    Undo,
    Redo,
    ToFront,
    ToBack,
    Pause,
    Play,
    LineStyle,
    Help,
    // window and panes
    Sun,
    Moon,
    Pin,
    Unpinned,
    Close,
    Objects,
    Properties,
    // objects
    Log,
    Well,
    Header,
    Remarks,
    Tools,
    Sketch,
    Title,
    Track,
    Curve,
    Shading,
    Dips,
    Table,
    Graph,
    Picture,
    // kinds of tools
    CableHead,
    Nuclear,
    Resistivity,
    Sonic,
    Imaging,
    Magnet,
    Sampling,
    Cased,
}

// the sizes of Microsoft Office's ribbon
const BIG_H: f32 = 70.0;
const SMALL_H: f32 = 22.0;
const LABEL_H: f32 = 17.0;
/// Width of a group that is folded into one button, and of the line after a group.
const FOLDED: f32 = 66.0;
const DIVIDER: f32 = 9.0;

/// Height of the ribbon below the tabs.
pub const BODY_H: f32 = BIG_H + LABEL_H;

/// The highlight colour used in icons and for active items.
pub fn accent(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(98, 171, 245) } else { Color32::from_rgb(24, 90, 189) }
}

fn text(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_gray(240) } else { Color32::from_gray(36) }
}

/// Draws on a 24 × 24 grid.
struct Pen<'a> {
    p: &'a Painter,
    o: Pos2,
    k: f32,
    st: Stroke,
    ac: Stroke,
}

impl Pen<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.o + vec2(x, y) * self.k
    }
    fn pts(&self, v: &[(f32, f32)]) -> Vec<Pos2> {
        v.iter().map(|&(x, y)| self.at(x, y)).collect()
    }
    fn line(&self, v: &[(f32, f32)]) {
        self.p.add(Shape::line(self.pts(v), self.st));
    }
    fn aline(&self, v: &[(f32, f32)]) {
        self.p.add(Shape::line(self.pts(v), self.ac));
    }
    fn closed(&self, v: &[(f32, f32)]) {
        self.p.add(Shape::closed_line(self.pts(v), self.st));
    }
    fn afill(&self, v: &[(f32, f32)]) {
        self.p.add(Shape::convex_polygon(self.pts(v), self.ac.color, Stroke::NONE));
    }
    fn r(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        Rect::from_min_max(self.at(x0, y0), self.at(x1, y1))
    }
    fn rect(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.p.rect_stroke(self.r(x0, y0, x1, y1), self.k, self.st, StrokeKind::Middle);
    }
    fn arect(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.p.rect_filled(self.r(x0, y0, x1, y1), 0.0, self.ac.color);
    }
    fn circle(&self, x: f32, y: f32, r: f32) {
        self.p.circle_stroke(self.at(x, y), r * self.k, self.st);
    }
    fn text(&self, x: f32, y: f32, size: f32, s: &str, c: Color32) {
        self.p.text(self.at(x, y), Align2::CENTER_CENTER, s, FontId::proportional(size * self.k), c);
    }
    /// Part of a circle, angles in degrees clockwise from east.
    fn arc(&self, x: f32, y: f32, r: f32, a0: f32, a1: f32) {
        let v: Vec<(f32, f32)> = (0..=24)
            .map(|i| {
                let a = (a0 + (a1 - a0) * i as f32 / 24.0).to_radians();
                (x + r * a.cos(), y + r * a.sin())
            })
            .collect();
        self.line(&v);
    }
    fn lens(&self) {
        self.circle(10.0, 10.0, 6.5);
        self.line(&[(15.0, 15.0), (21.0, 21.0)]);
    }
    fn page(&self) {
        self.closed(&[(5.0, 2.5), (14.0, 2.5), (19.0, 7.5), (19.0, 21.5), (5.0, 21.5)]);
        self.line(&[(14.0, 2.5), (14.0, 7.5), (19.0, 7.5)]);
    }
}

/// Draw `icon` inside `rect`. `swatch` is the current colour for the colour icons.
pub fn paint_icon(p: &Painter, rect: Rect, icon: Icon, color: Color32, accent: Color32, swatch: Option<Color32>) {
    let k = rect.width().min(rect.height()) / 24.0;
    let w = (1.15 * k).max(1.1);
    let d = Pen { p, o: rect.center() - vec2(12.0, 12.0) * k, k, st: Stroke::new(w, color), ac: Stroke::new(w * 1.15, accent) };
    match icon {
        Icon::Open => {
            d.line(&[(3.0, 19.5), (3.0, 4.5), (9.0, 4.5), (11.0, 7.0), (19.0, 7.0), (19.0, 10.5)]);
            d.closed(&[(3.0, 19.5), (6.5, 10.5), (22.0, 10.5), (18.5, 19.5)]);
        }
        Icon::Recent => {
            d.circle(12.0, 12.0, 9.0);
            d.aline(&[(12.0, 6.5), (12.0, 12.0), (16.0, 14.0)]);
        }
        Icon::Save => {
            d.closed(&[(3.5, 3.5), (17.0, 3.5), (20.5, 7.0), (20.5, 20.5), (3.5, 20.5)]);
            d.rect(7.5, 3.5, 15.5, 8.5);
            d.arect(7.0, 13.0, 17.0, 20.0);
        }
        Icon::Export => {
            d.page();
            d.aline(&[(12.0, 9.5), (12.0, 18.0)]);
            d.aline(&[(8.5, 14.5), (12.0, 18.0), (15.5, 14.5)]);
        }
        Icon::Data => {
            d.rect(3.0, 3.5, 21.0, 20.5);
            d.line(&[(3.0, 8.0), (21.0, 8.0)]);
            d.line(&[(9.0, 3.5), (9.0, 20.5)]);
            d.aline(&[(12.0, 10.5), (17.5, 12.5), (13.0, 15.0), (18.0, 18.0)]);
        }
        Icon::New => {
            d.page();
            d.aline(&[(12.0, 10.0), (12.0, 18.0)]);
            d.aline(&[(8.0, 14.0), (16.0, 14.0)]);
        }
        Icon::Section => {
            d.rect(4.0, 3.0, 20.0, 8.0);
            d.rect(4.0, 16.0, 20.0, 21.0);
            d.aline(&[(12.0, 9.0), (12.0, 15.0)]);
            d.aline(&[(9.0, 12.0), (15.0, 12.0)]);
        }
        Icon::Template => {
            d.rect(3.5, 3.5, 20.5, 20.5);
            d.line(&[(3.5, 8.5), (20.5, 8.5)]);
            d.aline(&[(8.5, 8.5), (8.5, 20.5)]);
            d.aline(&[(8.5, 14.5), (20.5, 14.5)]);
        }
        Icon::File(name) => {
            d.page();
            d.p.rect_filled(d.r(1.0, 11.0, 23.0, 19.0), 1.5 * k, d.ac.color);
            d.text(12.0, 15.1, 7.2, name, Color32::WHITE);
        }
        Icon::Print => {
            d.line(&[(7.0, 8.5), (7.0, 3.0), (17.0, 3.0), (17.0, 8.5)]);
            d.line(&[(7.0, 17.0), (3.0, 17.0), (3.0, 8.5), (21.0, 8.5), (21.0, 17.0), (17.0, 17.0)]);
            d.rect(7.0, 14.0, 17.0, 21.0);
            d.arect(16.5, 10.5, 18.5, 12.0);
        }
        Icon::Ruler => {
            d.rect(8.0, 2.5, 16.0, 21.5);
            for i in 0..5 {
                let y = 5.5 + i as f32 * 3.25;
                d.aline(&[(8.0, y), (if i % 2 == 0 { 12.5 } else { 11.0 }, y)]);
            }
        }
        Icon::Crop => {
            d.rect(6.0, 2.5, 18.0, 21.5);
            d.aline(&[(2.5, 8.0), (21.5, 8.0)]);
            d.aline(&[(2.5, 16.0), (21.5, 16.0)]);
        }
        Icon::Camera => {
            d.closed(&[(2.5, 7.0), (7.5, 7.0), (9.0, 4.0), (15.0, 4.0), (16.5, 7.0), (21.5, 7.0), (21.5, 19.5), (2.5, 19.5)]);
            d.p.circle_stroke(d.at(12.0, 13.0), 3.8 * k, d.ac);
        }
        Icon::FitWidth => {
            d.line(&[(3.0, 4.0), (3.0, 20.0)]);
            d.line(&[(21.0, 4.0), (21.0, 20.0)]);
            d.aline(&[(6.0, 12.0), (18.0, 12.0)]);
            d.aline(&[(9.0, 9.0), (6.0, 12.0), (9.0, 15.0)]);
            d.aline(&[(15.0, 9.0), (18.0, 12.0), (15.0, 15.0)]);
        }
        Icon::ZoomIn => {
            d.lens();
            d.aline(&[(7.0, 10.0), (13.0, 10.0)]);
            d.aline(&[(10.0, 7.0), (10.0, 13.0)]);
        }
        Icon::ZoomOut => {
            d.lens();
            d.aline(&[(7.0, 10.0), (13.0, 10.0)]);
        }
        Icon::Actual => {
            d.rect(2.5, 5.0, 21.5, 19.0);
            d.text(12.0, 12.0, 9.5, "1:1", accent);
        }
        Icon::PageSetup => {
            d.page();
            d.aline(&[(7.5, 14.0), (16.5, 14.0)]);
            d.aline(&[(9.5, 12.0), (7.5, 14.0), (9.5, 16.0)]);
            d.aline(&[(14.5, 12.0), (16.5, 14.0), (14.5, 16.0)]);
        }
        Icon::Top => {
            d.line(&[(5.0, 4.0), (19.0, 4.0)]);
            d.aline(&[(12.0, 20.0), (12.0, 8.0)]);
            d.aline(&[(7.5, 12.5), (12.0, 8.0), (16.5, 12.5)]);
        }
        Icon::Bottom => {
            d.line(&[(5.0, 20.0), (19.0, 20.0)]);
            d.aline(&[(12.0, 4.0), (12.0, 16.0)]);
            d.aline(&[(7.5, 11.5), (12.0, 16.0), (16.5, 11.5)]);
        }
        Icon::Refresh => {
            d.arc(12.0, 12.0, 8.0, -20.0, 280.0);
            d.afill(&[(11.5, 1.0), (17.0, 4.5), (11.5, 8.0)]);
        }
        Icon::Pixels => {
            d.rect(3.0, 3.0, 21.0, 21.0);
            for (x, y) in [(3.0, 15.0), (9.0, 9.0), (15.0, 3.0)] {
                d.arect(x, y, x + 6.0, y + 6.0);
            }
        }
        Icon::Weight => {
            d.text(7.0, 14.0, 13.0, "A", color);
            for o in [-0.5, 0.0, 0.5] {
                d.text(16.0 + o, 11.5, 19.0, "A", accent);
            }
        }
        Icon::Fonts => {
            d.text(8.5, 11.5, 19.0, "A", color);
            d.text(18.0, 13.5, 14.0, "a", accent);
        }
        Icon::Status => {
            d.rect(3.0, 4.0, 21.0, 20.0);
            d.arect(4.0, 15.5, 20.0, 19.0);
        }
        Icon::Select => d.closed(&[(6.0, 2.5), (6.0, 18.5), (10.2, 14.8), (12.8, 21.0), (15.4, 19.9), (12.8, 13.9), (18.0, 13.4)]),
        Icon::Line => d.aline(&[(4.0, 20.0), (20.0, 4.0)]),
        Icon::Arrow => {
            d.aline(&[(4.0, 20.0), (17.0, 7.0)]);
            d.afill(&[(21.0, 3.0), (18.5, 11.5), (12.5, 5.5)]);
        }
        Icon::Rect => {
            d.p.rect_stroke(d.r(3.5, 6.0, 20.5, 18.0), 0.0, d.ac, StrokeKind::Middle);
        }
        Icon::Text => {
            d.aline(&[(5.0, 7.5), (5.0, 4.5), (19.0, 4.5), (19.0, 7.5)]);
            d.aline(&[(12.0, 4.5), (12.0, 20.0)]);
            d.aline(&[(9.0, 20.0), (15.0, 20.0)]);
        }
        Icon::Callout => {
            d.closed(&[(3.0, 4.0), (21.0, 4.0), (21.0, 15.5), (12.0, 15.5), (7.0, 21.0), (7.0, 15.5), (3.0, 15.5)]);
            d.aline(&[(6.5, 8.0), (17.5, 8.0)]);
            d.aline(&[(6.5, 11.5), (14.0, 11.5)]);
        }
        Icon::LineColor => {
            d.closed(&[(5.0, 16.0), (6.0, 12.0), (15.5, 2.5), (18.5, 5.5), (9.0, 15.0)]);
            color_bar(&d, swatch);
        }
        Icon::FillColor => {
            d.closed(&[(3.5, 9.5), (10.5, 2.5), (17.5, 9.5), (10.5, 16.0)]);
            d.line(&[(3.5, 9.5), (17.5, 9.5)]);
            d.p.circle_filled(d.at(20.0, 14.0), 1.8 * k, accent);
            color_bar(&d, swatch);
        }
        Icon::PenWidth => {
            for (y, t) in [(5.5, 1.0), (11.5, 2.2), (18.5, 4.0)] {
                d.p.line_segment([d.at(3.0, y), d.at(21.0, y)], Stroke::new(t * k, color));
            }
        }
        Icon::Cut => {
            d.circle(6.5, 18.0, 3.0);
            d.circle(17.5, 18.0, 3.0);
            d.line(&[(8.2, 15.5), (17.0, 2.5)]);
            d.line(&[(15.8, 15.5), (7.0, 2.5)]);
        }
        Icon::Copy => {
            d.line(&[(7.5, 16.5), (3.5, 16.5), (3.5, 3.0), (14.5, 3.0), (14.5, 7.0)]);
            d.p.rect_stroke(d.r(8.5, 7.5, 20.5, 21.0), k, d.ac, StrokeKind::Middle);
        }
        Icon::Paste => {
            d.rect(4.5, 4.5, 19.5, 21.5);
            d.arect(8.5, 2.5, 15.5, 6.5);
            d.line(&[(8.0, 11.5), (16.0, 11.5)]);
            d.line(&[(8.0, 15.5), (16.0, 15.5)]);
        }
        Icon::Delete => {
            d.line(&[(4.0, 6.0), (20.0, 6.0)]);
            d.line(&[(9.0, 6.0), (9.0, 3.0), (15.0, 3.0), (15.0, 6.0)]);
            d.line(&[(5.5, 6.0), (6.5, 21.0), (17.5, 21.0), (18.5, 6.0)]);
            d.line(&[(10.0, 10.0), (10.0, 17.0)]);
            d.line(&[(14.0, 10.0), (14.0, 17.0)]);
        }
        Icon::ClearAll => {
            let red = Stroke::new(w * 1.3, Color32::from_rgb(220, 70, 60));
            d.rect(3.0, 3.0, 21.0, 21.0);
            d.p.line_segment([d.at(8.0, 8.0), d.at(16.0, 16.0)], red);
            d.p.line_segment([d.at(16.0, 8.0), d.at(8.0, 16.0)], red);
        }
        Icon::Options => {
            for (y, x) in [(6.0, 15.0), (12.0, 8.0), (18.0, 16.5)] {
                d.line(&[(3.0, y), (21.0, y)]);
                d.p.circle_filled(d.at(x, y), 2.6 * k, accent);
            }
        }
        Icon::About => {
            d.circle(12.0, 12.0, 9.0);
            d.text(12.0, 12.0, 13.0, "?", accent);
        }
        Icon::Undo => {
            d.arc(12.5, 14.0, 6.5, -160.0, 60.0);
            d.aline(&[(5.0, 5.5), (6.0, 11.5), (12.0, 10.5)]);
        }
        Icon::Redo => {
            d.arc(11.5, 14.0, 6.5, -20.0, -240.0);
            d.aline(&[(19.0, 5.5), (18.0, 11.5), (12.0, 10.5)]);
        }
        Icon::ToFront => {
            d.rect(3.0, 3.0, 14.0, 14.0);
            d.arect(9.0, 9.0, 21.0, 21.0);
        }
        Icon::ToBack => {
            d.arect(3.0, 3.0, 14.0, 14.0);
            d.p.rect_filled(d.r(9.0, 9.0, 21.0, 21.0), 0.0, color);
        }
        Icon::Pause => {
            d.arect(6.0, 4.0, 10.0, 20.0);
            d.arect(14.0, 4.0, 18.0, 20.0);
        }
        Icon::Play => d.afill(&[(7.0, 4.0), (19.0, 12.0), (7.0, 20.0)]),
        Icon::LineStyle => {
            d.line(&[(3.0, 6.0), (21.0, 6.0)]);
            for x in [3.0, 10.0, 17.0] {
                d.aline(&[(x, 12.0), (x + 4.0, 12.0)]);
            }
            for x in [3.5, 8.0, 12.5, 17.0] {
                d.line(&[(x, 18.0), (x + 2.0, 18.0)]);
            }
        }
        Icon::Help => {
            d.page();
            d.text(12.0, 14.5, 11.0, "?", accent);
        }
        Icon::Sun => {
            d.p.circle_filled(d.at(12.0, 12.0), 4.6 * k, accent);
            for i in 0..8 {
                let (s, c) = (i as f32 * 45.0).to_radians().sin_cos();
                d.line(&[(12.0 + 7.2 * c, 12.0 + 7.2 * s), (12.0 + 10.2 * c, 12.0 + 10.2 * s)]);
            }
        }
        Icon::Moon => {
            d.arc(11.0, 13.0, 8.5, 18.0, 252.0);
            d.arc(16.6, 7.6, 8.1, 178.0, 92.0);
        }
        Icon::Pin => {
            d.aline(&[(8.0, 3.0), (16.0, 3.0)]);
            d.aline(&[(9.5, 3.0), (9.5, 10.0), (6.5, 14.0), (17.5, 14.0), (14.5, 10.0), (14.5, 3.0)]);
            d.line(&[(12.0, 14.0), (12.0, 22.0)]);
        }
        Icon::Unpinned => {
            d.line(&[(3.0, 8.0), (3.0, 16.0)]);
            d.line(&[(3.0, 9.5), (10.0, 9.5), (14.0, 6.5), (14.0, 17.5), (10.0, 14.5), (3.0, 14.5)]);
            d.line(&[(14.0, 12.0), (22.0, 12.0)]);
        }
        Icon::Close => {
            d.line(&[(5.0, 5.0), (19.0, 19.0)]);
            d.line(&[(19.0, 5.0), (5.0, 19.0)]);
        }
        Icon::Objects => {
            d.arect(3.0, 3.0, 9.0, 8.0);
            d.line(&[(6.0, 8.0), (6.0, 18.5), (12.0, 18.5)]);
            d.line(&[(6.0, 12.0), (12.0, 12.0)]);
            d.rect(12.0, 9.5, 21.0, 14.5);
            d.rect(12.0, 16.5, 21.0, 21.5);
        }
        Icon::Properties => {
            d.rect(3.0, 3.0, 21.0, 21.0);
            for y in [8.0, 12.5, 17.0] {
                d.aline(&[(6.0, y), (10.0, y)]);
                d.line(&[(12.5, y), (18.0, y)]);
            }
        }
        Icon::Log => {
            d.page();
            d.aline(&[(9.0, 9.0), (13.0, 11.5), (8.5, 14.0), (14.5, 16.5), (10.0, 19.0)]);
        }
        Icon::Well => {
            // a derrick
            d.line(&[(5.0, 21.0), (10.5, 4.0), (13.5, 4.0), (19.0, 21.0)]);
            d.line(&[(6.8, 15.5), (17.2, 15.5)]);
            d.line(&[(8.8, 9.5), (15.2, 9.5)]);
            d.aline(&[(12.0, 4.0), (12.0, 22.0)]);
        }
        Icon::Header => {
            d.rect(4.0, 3.0, 20.0, 21.0);
            d.arect(4.0, 3.0, 20.0, 8.0);
            d.line(&[(4.0, 13.0), (20.0, 13.0)]);
            d.line(&[(12.0, 13.0), (12.0, 21.0)]);
        }
        Icon::Remarks => {
            d.page();
            for (y, x) in [(11.0, 16.5), (14.5, 16.5), (18.0, 13.0)] {
                d.aline(&[(7.5, y), (x, y)]);
            }
        }
        Icon::Tools => {
            d.line(&[(12.0, 1.5), (12.0, 4.0)]);
            d.rect(9.0, 4.0, 15.0, 10.0);
            d.arect(8.5, 10.0, 15.5, 14.0);
            d.rect(9.0, 14.0, 15.0, 20.0);
            d.line(&[(10.5, 20.0), (12.0, 22.5), (13.5, 20.0)]);
        }
        Icon::Sketch => {
            d.line(&[(4.0, 3.0), (4.0, 10.0)]);
            d.line(&[(20.0, 3.0), (20.0, 10.0)]);
            d.line(&[(7.5, 3.0), (7.5, 16.0)]);
            d.line(&[(16.5, 3.0), (16.5, 16.0)]);
            d.aline(&[(10.0, 16.0), (10.0, 21.5), (14.0, 21.5), (14.0, 16.0)]);
        }
        Icon::Title => {
            d.arect(3.0, 7.0, 21.0, 17.0);
            d.text(12.0, 12.0, 8.5, "Aa", Color32::WHITE);
        }
        Icon::Track => {
            d.rect(3.0, 3.0, 21.0, 21.0);
            d.line(&[(9.5, 3.0), (9.5, 21.0)]);
            d.line(&[(13.5, 3.0), (13.5, 21.0)]);
            d.aline(&[(6.0, 5.0), (7.5, 9.0), (5.0, 13.0), (7.5, 19.0)]);
            d.aline(&[(17.0, 5.0), (15.8, 10.0), (19.0, 14.0), (16.5, 19.0)]);
        }
        Icon::Curve => d.aline(&[(12.0, 2.5), (16.0, 6.0), (8.0, 10.0), (14.0, 13.5), (18.0, 16.0), (9.0, 19.0), (12.0, 21.5)]),
        Icon::Shading => {
            d.afill(&[(5.0, 3.0), (14.0, 3.0), (17.0, 9.0), (5.0, 9.0)]);
            d.afill(&[(5.0, 9.0), (17.0, 9.0), (10.0, 15.0), (5.0, 15.0)]);
            d.afill(&[(5.0, 15.0), (10.0, 15.0), (15.0, 21.0), (5.0, 21.0)]);
        }
        Icon::Dips => {
            for (x, y, a) in [(7.0f32, 7.0f32, -40.0f32), (16.0, 12.0, 20.0), (9.0, 18.0, -75.0)] {
                d.p.circle_filled(d.at(x, y), 2.6 * k, accent);
                let (s, c) = a.to_radians().sin_cos();
                d.aline(&[(x, y), (x + 6.5 * c, y + 6.5 * s)]);
            }
        }
        Icon::Table => {
            d.rect(3.0, 4.0, 21.0, 20.0);
            d.arect(3.0, 4.0, 21.0, 8.5);
            d.line(&[(3.0, 14.0), (21.0, 14.0)]);
            d.line(&[(10.0, 8.5), (10.0, 20.0)]);
        }
        Icon::Graph => {
            d.line(&[(4.0, 3.0), (4.0, 20.0), (21.0, 20.0)]);
            for (x, y) in [(8.0, 16.0), (11.0, 12.5), (13.5, 14.0), (15.5, 9.0), (19.0, 6.5)] {
                d.p.circle_filled(d.at(x, y), 1.7 * k, accent);
            }
        }
        Icon::Picture => {
            d.rect(3.0, 4.0, 21.0, 20.0);
            d.p.circle_filled(d.at(8.0, 9.0), 1.9 * k, accent);
            d.aline(&[(4.5, 18.0), (10.0, 13.0), (13.0, 15.5), (16.5, 11.0), (20.0, 15.0)]);
        }
        Icon::CableHead => {
            d.line(&[(12.0, 1.5), (12.0, 7.0)]);
            d.afill(&[(10.0, 7.0), (14.0, 7.0), (16.0, 12.0), (8.0, 12.0)]);
            d.rect(8.0, 12.0, 16.0, 17.0);
            d.rect(9.5, 17.0, 14.5, 22.0);
        }
        Icon::Nuclear => {
            d.p.circle_filled(d.at(12.0, 12.0), 2.1 * k, accent);
            for a in [-90.0f32, 30.0, 150.0] {
                let q = |r: f32, o: f32| {
                    let (s, c) = (a + o).to_radians().sin_cos();
                    (12.0 + r * c, 12.0 + r * s)
                };
                d.afill(&[q(4.0, -28.0), q(10.0, -30.0), q(10.6, -10.0), q(10.6, 10.0), q(10.0, 30.0), q(4.0, 28.0)]);
            }
        }
        Icon::Resistivity => {
            // a coil around the tool
            d.rect(9.5, 2.0, 14.5, 22.0);
            for y in [6.0, 10.0, 14.0, 18.0] {
                d.aline(&[(5.5, y + 1.2), (9.0, y - 0.8), (15.0, y - 0.8), (18.5, y + 1.2)]);
            }
        }
        Icon::Sonic => {
            d.rect(3.0, 5.0, 7.0, 19.0);
            for r in [5.0, 9.0, 13.0] {
                let v: Vec<(f32, f32)> = (-8..=8).map(|i| { let (s, c) = (i as f32 * 5.6).to_radians().sin_cos(); (7.0 + r * c, 12.0 + r * s) }).collect();
                d.aline(&v);
            }
        }
        Icon::Imaging => {
            d.circle(12.0, 12.0, 10.0);
            d.p.circle_filled(d.at(12.0, 12.0), 2.6 * k, color);
            for (x, y) in [(1.0f32, 0.0f32), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                d.line(&[(12.0, 12.0), (12.0 + x * 7.0, 12.0 + y * 7.0)]);
                let (cx, cy) = (12.0 + x * 7.6, 12.0 + y * 7.6);
                let (w, h) = (1.3 + y.abs() * 1.9, 1.3 + x.abs() * 1.9);
                d.arect(cx - w, cy - h, cx + w, cy + h);
            }
        }
        Icon::Magnet => {
            let u = |r: f32| (0..=12).map(move |i| { let (s, c) = (180.0 - i as f32 * 15.0f32).to_radians().sin_cos(); (12.0 + r * c, 12.0 + r * s) });
            let mut v = vec![(3.5, 3.0)];
            v.extend(u(8.5));
            v.extend([(20.5, 3.0), (15.5, 3.0)]);
            v.extend(u(3.5).collect::<Vec<_>>().into_iter().rev());
            v.push((8.5, 3.0));
            d.closed(&v);
            d.arect(3.5, 3.0, 8.5, 7.0);
            d.arect(15.5, 3.0, 20.5, 7.0);
        }
        Icon::Sampling => {
            let drop: Vec<(f32, f32)> = std::iter::once((12.0, 2.5))
                .chain((0..=16).map(|i| { let (s, c) = (-25.0 + i as f32 * 14.4f32).to_radians().sin_cos(); (12.0 + 6.8 * c, 14.5 + 6.8 * s) }))
                .collect();
            d.closed(&drop);
            d.aline(&[(9.0, 15.0), (10.0, 17.5), (12.5, 18.5)]);
        }
        Icon::Cased => {
            for x in [3.0, 18.0] {
                d.arect(x, 3.0, x + 3.0, 21.0);
            }
            d.line(&[(8.0, 3.0), (8.0, 21.0)]);
            d.line(&[(16.0, 3.0), (16.0, 21.0)]);
        }
        Icon::Exit => {
            d.line(&[(13.0, 3.5), (4.0, 3.5), (4.0, 20.5), (13.0, 20.5)]);
            d.aline(&[(9.0, 12.0), (21.0, 12.0)]);
            d.aline(&[(17.0, 8.0), (21.0, 12.0), (17.0, 16.0)]);
        }
    }
}

/// The current colour under a colour icon; crossed out when there is none.
fn color_bar(d: &Pen, swatch: Option<Color32>) {
    let r = d.r(3.0, 18.5, 21.0, 23.0);
    match swatch {
        Some(c) => {
            d.p.rect_filled(r, 0.0, c);
            d.p.rect_stroke(r, 0.0, Stroke::new(0.6, d.st.color), StrokeKind::Inside);
        }
        None => {
            d.p.rect_stroke(r, 0.0, Stroke::new(1.0, d.st.color), StrokeKind::Inside);
            d.p.line_segment([r.left_bottom(), r.right_top()], Stroke::new(1.0, Color32::from_rgb(220, 70, 60)));
        }
    }
}

fn background(ui: &Ui, resp: &Response, on: bool) {
    let g = Color32::from_gray;
    let dark = ui.visuals().dark_mode;
    let fill = if resp.is_pointer_button_down_on() {
        if dark { g(82) } else { g(214) }
    } else if resp.hovered() {
        if dark { g(66) } else { g(235) }
    } else if on {
        if dark { g(58) } else { g(228) }
    } else {
        return;
    };
    ui.painter().rect_filled(resp.rect, 4.0, fill);
    if on {
        ui.painter().rect_stroke(resp.rect, 4.0, Stroke::new(1.0, if dark { g(112) } else { g(190) }), StrokeKind::Inside);
    }
}

fn chevron(p: &Painter, c: Pos2, color: Color32) {
    p.add(Shape::line(vec![c + vec2(-3.2, -1.6), c + vec2(0.0, 1.6), c + vec2(3.2, -1.6)], Stroke::new(1.1, color)));
}

/// Text of the selected tab.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// A ribbon button.
pub struct Button<'a> {
    icon: Icon,
    label: &'a str,
    tip: &'a str,
    on: bool,
    menu: bool,
    swatch: Option<Color32>,
}

impl<'a> Button<'a> {
    pub fn new(icon: Icon, label: &'a str, tip: &'a str) -> Self {
        Button { icon, label, tip, on: false, menu: false, swatch: None }
    }
    /// Shown as pressed in (a toggle that is on, or the active tool).
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    /// Has a drop-down arrow.
    pub fn menu(mut self) -> Self {
        self.menu = true;
        self
    }
    pub fn swatch(mut self, c: Option<Color32>) -> Self {
        self.swatch = c;
        self
    }

    fn finish(&self, ui: &Ui, resp: Response) -> Response {
        let (label, on, enabled) = (self.label.to_string(), self.on, ui.is_enabled());
        resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, enabled, on, &label));
        if self.tip.is_empty() {
            return resp;
        }
        let tip = |ui: &mut Ui| {
            ui.set_max_width(260.0);
            ui.label(egui::RichText::new(self.label).font(semibold(12.5)));
            ui.label(self.tip);
        };
        resp.on_hover_ui(tip).on_disabled_hover_ui(tip)
    }

    /// Large: icon above the label, which has a word on each of two lines.
    pub fn big(self, ui: &mut Ui) -> Response {
        let font = FontId::proportional(12.0);
        let color = text(ui);
        let galley = ui.painter().layout_job({
            // broken at the space nearest the middle
            let mut label = self.label.to_string();
            let half = label.len() / 2;
            if let Some((i, _)) = self.label.match_indices(' ').min_by_key(|(i, _)| i.abs_diff(half)) {
                label.replace_range(i..i + 1, "\n");
            }
            let mut job = egui::text::LayoutJob::simple(label, font, color, f32::INFINITY);
            job.halign = egui::Align::Center;
            job
        });
        let two = galley.rows.len() > 1;
        // the arrow is on the second line, after the word that is there
        let tail = galley.rows.last().map(|r| r.row.size.x).unwrap_or(0.0);
        let extra = if self.menu && two { 12.0 } else { 0.0 };
        let wide = galley.size().x.max(tail + extra * 2.0);
        let (rect, resp) = ui.allocate_exact_size(vec2((wide + 10.0).max(44.0), BIG_H), Sense::click());
        background(ui, &resp, self.on);
        let icon = Rect::from_center_size(pos2(rect.center().x, rect.top() + 19.0), vec2(30.0, 30.0));
        paint_icon(ui.painter(), icon, self.icon, color, accent(ui), self.swatch);
        let x = rect.center().x;
        ui.painter().galley(pos2(x, rect.top() + 37.0), galley, color);
        if self.menu {
            let at = if two { pos2(x + tail / 2.0 + 7.0, rect.top() + 61.5) } else { pos2(x, rect.top() + 61.0) };
            chevron(ui.painter(), at, color);
        }
        self.finish(ui, resp)
    }

    /// Small: icon beside the label; three fit in a column.
    pub fn small(self, ui: &mut Ui) -> Response {
        let font = FontId::proportional(12.0);
        let color = text(ui);
        let galley = ui.painter().layout_no_wrap(self.label.to_string(), font, color);
        let extra = if self.menu { 12.0 } else { 0.0 };
        let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 32.0 + extra, SMALL_H), Sense::click());
        background(ui, &resp, self.on);
        let icon = Rect::from_center_size(pos2(rect.left() + 13.0, rect.center().y), vec2(16.0, 16.0));
        paint_icon(ui.painter(), icon, self.icon, color, accent(ui), self.swatch);
        ui.painter().galley(pos2(rect.left() + 26.0, rect.center().y - galley.size().y / 2.0), galley, color);
        if self.menu {
            chevron(ui.painter(), pos2(rect.right() - 8.0, rect.center().y), color);
        }
        self.finish(ui, resp)
    }

    /// A full-width row for drop-down menus, with the shortcut at the right.
    pub fn row(self, ui: &mut Ui, shortcut: &str) -> Response {
        let color = text(ui);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
        background(ui, &resp, self.on);
        let icon = Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), vec2(18.0, 18.0));
        paint_icon(ui.painter(), icon, self.icon, color, accent(ui), self.swatch);
        ui.painter().text(pos2(rect.left() + 38.0, rect.center().y), Align2::LEFT_CENTER, self.label, FontId::proportional(13.0), color);
        ui.painter().text(pos2(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, shortcut, FontId::proportional(11.5), ui.visuals().weak_text_color());
        self.finish(ui, resp)
    }
}

/// Up to three small buttons stacked in a column.
pub fn column(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui);
    });
}

/// Which groups of a tab are folded into one button because the window is narrow.
#[derive(Clone, Default, PartialEq)]
struct Fit {
    /// Groups as they were drawn last, with their full widths.
    seen: Vec<(String, f32)>,
    folded: Vec<String>,
    /// `seen` of the frame before.
    last: Vec<(String, f32)>,
}

fn fit_id() -> egui::Id {
    egui::Id::new("ribbon groups")
}

/// Draw the groups of a tab; those at the right fold when there is no room for them.
pub fn groups(ui: &mut Ui, tab: &str, add: impl FnOnce(&mut Ui)) {
    let kept = egui::Id::new(("ribbon groups", tab));
    let mut f: Fit = ui.data(|d| d.get_temp(kept)).unwrap_or_default();
    let mut need: f32 = f.seen.iter().map(|g| g.1).sum();
    let mut folded = vec![];
    for (name, w) in f.seen.iter().rev() {
        if need > ui.available_width() && *w > FOLDED + 8.0 {
            need -= w - FOLDED;
            folded.push(name.clone());
        }
    }
    if folded != f.folded {
        ui.ctx().request_repaint();
    }
    f = Fit { seen: vec![], folded, last: f.seen };
    ui.data_mut(|d| d.insert_temp(fit_id(), f));
    egui::ScrollArea::horizontal().id_salt(("ribbon", tab)).auto_shrink([false, true]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            add(ui);
        });
    });
    let f: Fit = ui.data(|d| d.get_temp(fit_id())).unwrap_or_default();
    let first = ui.data(|d| d.get_temp::<Fit>(kept)).is_none_or(|o| o.seen != f.seen);
    if first {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(kept, f));
}

/// A labelled ribbon group, followed by a divider.
pub fn group(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    group_more(ui, title, "", add);
}

/// A group with a button in its corner that opens a dialog; true when it was clicked.
pub fn group_more(ui: &mut Ui, title: &str, tip: &str, add: impl FnOnce(&mut Ui)) -> bool {
    let mut f: Fit = ui.data(|d| d.get_temp(fit_id())).unwrap_or_default();
    let folded = f.folded.iter().any(|g| g == title);
    let mut more = false;
    if folded {
        let old = f.last.iter().find(|g| g.0 == title).map(|g| g.1).unwrap_or(FOLDED);
        f.seen.push((title.into(), old));
        ui.data_mut(|d| d.insert_temp(fit_id(), f));
        more = fold(ui, title, tip, add);
    } else {
        let w = body(ui, title, tip, add, &mut more) + DIVIDER;
        f.seen.push((title.into(), w));
        ui.data_mut(|d| d.insert_temp(fit_id(), f));
    }
    let (r, _) = ui.allocate_exact_size(vec2(DIVIDER, BODY_H), Sense::hover());
    ui.painter().vline(r.center().x, r.y_range().shrink(4.0), ui.visuals().widgets.noninteractive.bg_stroke);
    more
}

/// The content of a group above its name; gives its width.
fn body(ui: &mut Ui, title: &str, tip: &str, add: impl FnOnce(&mut Ui), more: &mut bool) -> f32 {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(1.0, 0.0);
        let r = ui
            .horizontal_top(|ui| {
                ui.set_min_height(BIG_H);
                add(ui);
            })
            .response
            .rect;
        let galley = ui.painter().layout_no_wrap(title.to_string(), FontId::proportional(11.0), ui.visuals().weak_text_color());
        let side = if tip.is_empty() { 0.0 } else { 18.0 };
        let (lr, _) = ui.allocate_exact_size(vec2(r.width().max(galley.size().x + side * 2.0), LABEL_H), Sense::hover());
        let at = pos2(lr.center().x - galley.size().x / 2.0, lr.center().y - galley.size().y / 2.0 + 1.0);
        ui.painter().galley(at, galley, Color32::PLACEHOLDER);
        if !tip.is_empty() {
            let b = Rect::from_min_size(lr.right_top() - vec2(16.0, -1.0), vec2(16.0, 16.0));
            let resp = ui.interact(b, ui.id().with("more"), Sense::click());
            background(ui, &resp, false);
            let (c, st) = (b.center(), Stroke::new(1.0, ui.visuals().weak_text_color()));
            let p = ui.painter();
            p.add(Shape::line(vec![c + vec2(-3.5, 1.0), c + vec2(-3.5, -3.5), c + vec2(1.0, -3.5)], st));
            p.line_segment([c + vec2(-1.0, -1.0), c + vec2(3.5, 3.5)], st);
            p.add(Shape::line(vec![c + vec2(3.5, 0.0), c + vec2(3.5, 3.5), c + vec2(0.0, 3.5)], st));
            *more = resp.on_hover_text(tip).clicked();
        }
        lr.width()
    })
    .inner
}

/// A group folded into one button that shows it below.
fn fold(ui: &mut Ui, title: &str, tip: &str, add: impl FnOnce(&mut Ui)) -> bool {
    let id = egui::Id::new(("folded group", title));
    // until which frame it is open: not after another tab was shown
    let now = ui.ctx().cumulative_frame_nr();
    let mut open = ui.data(|d| d.get_temp::<u64>(id)).is_some_and(|f| f >= now);
    let icon = match title {
        "File" => Icon::Open,
        "Output" => Icon::Save,
        "Zoom" => Icon::ZoomIn,
        "Go To" => Icon::Top,
        "Draw" => Icon::Line,
        "Style" => Icon::LineColor,
        "Edit" => Icon::Copy,
        "Format" => Icon::Data,
        "Log" => Icon::New,
        "Tool String" => Icon::Tools,
        "Page" => Icon::PageSetup,
        "Drawing" => Icon::Fonts,
        "Colours" => Icon::Sun,
        _ => Icon::Properties,
    };
    let (enabled, ctx) = (ui.is_enabled(), ui.ctx().clone());
    let r = ui.add_enabled_ui(true, |ui| Button::new(icon, title, "").menu().on(open).big(ui)).inner;
    let mut more = false;
    if r.clicked() {
        open ^= true;
    } else if open {
        let wide = ctx.content_rect().width() - 24.0;
        egui::Area::new(id).order(egui::Order::Middle).fixed_pos(r.rect.left_bottom() + vec2(0.0, LABEL_H + 8.0)).constrain(true).show(&ctx, |ui| {
            egui::Frame::menu(ui.style()).show(ui, |ui| {
                if !enabled {
                    ui.disable();
                }
                egui::ScrollArea::horizontal().max_width(wide).show(ui, |ui| {
                    body(ui, title, tip, add, &mut more);
                });
            });
        });
        // a click anywhere closes it, unless it opened one of the group's menus
        if ctx.input(|i| i.pointer.primary_clicked() || i.key_pressed(egui::Key::Escape)) && !egui::Popup::is_any_open(&ctx) {
            open = false;
        }
    }
    ui.data_mut(|d| d.insert_temp(id, if open { now + 1 } else { 0 }));
    more
}

/// A ribbon tab header.
pub fn tab(ui: &mut Ui, label: &str, on: bool) -> Response {
    let color = text(ui);
    // as wide selected as not
    let bold = ui.painter().layout_no_wrap(label.to_string(), semibold(13.5), color);
    let w = bold.size().x;
    let galley = if on { bold } else { ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.5), color) };
    let (rect, resp) = ui.allocate_exact_size(vec2(w + 20.0, 27.0), Sense::click());
    ui.painter().galley(rect.center() - galley.size() / 2.0 - vec2(0.0, 1.0), galley, color);
    if on || resp.hovered() {
        let c = if on { accent(ui) } else { ui.visuals().weak_text_color().gamma_multiply(0.6) };
        let half = if on { w / 2.0 } else { w / 2.0 - 2.0 };
        let line = Rect::from_center_size(pos2(rect.center().x, rect.bottom() - 2.0), vec2(half * 2.0, 2.5));
        ui.painter().rect_filled(line, 1.5, c);
    }
    let name = label.to_string();
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, on, &name));
    resp
}

/// A small icon at the right end of the tabs.
pub fn corner_button(ui: &mut Ui, icon: Icon, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 27.0), Sense::click());
    background(ui, &resp, false);
    paint_icon(ui.painter(), Rect::from_center_size(rect.center(), vec2(17.0, 17.0)), icon, text(ui), accent(ui), None);
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, tip));
    resp.on_hover_text(tip)
}

/// The arrow that collapses or expands the ribbon.
pub fn collapse_button(ui: &mut Ui, expanded: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::click());
    background(ui, &resp, false);
    let (c, d) = (rect.center(), if expanded { 2.5 } else { -2.5 });
    ui.painter().add(Shape::line(vec![c + vec2(-5.0, d), c + vec2(0.0, -d), c + vec2(5.0, d)], Stroke::new(1.2, text(ui))));
    let name = if expanded { "Collapse the ribbon (Ctrl+F1)" } else { "Expand the ribbon (Ctrl+F1)" };
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
    resp.on_hover_text(name)
}

/// A drop-down panel under a button.
pub fn drop_down(resp: &Response, add: impl FnOnce(&mut Ui)) {
    drop_wide(resp, 260.0, add);
}

pub fn drop_wide(resp: &Response, width: f32, add: impl FnOnce(&mut Ui)) {
    egui::Popup::menu(resp).width(width).show(|ui| {
        ui.set_max_width(width);
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui);
    });
}
