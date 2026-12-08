//! Annotations drawn over a log (PDSView's Annotate menu): lines, arrows, rectangles, text
//! and callout boxes. Coordinates are page units on the finished page (1/200 inch, y down).
//! They are kept in a small text file next to the log: `<log file>.annot`.

use std::path::{Path, PathBuf};

use pds_core::scene::{Fill, Item, Placed, Rgb, Stroke};
use pds_core::FontLibrary;

/// The annotation colours PDSView offers.
pub const COLORS: [(&str, Rgb); 7] = [
    ("Black", Rgb(0, 0, 0)),
    ("Red", Rgb(255, 0, 0)),
    ("Green", Rgb(0, 160, 0)),
    ("Blue", Rgb(0, 0, 255)),
    ("Cyan", Rgb(0, 200, 200)),
    ("Magenta", Rgb(220, 0, 220)),
    ("Yellow", Rgb(255, 220, 0)),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Line,
    Arrow,
    Rect,
    Text,
    Callout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    Thin,
    Medium,
    Thick,
}

impl Width {
    pub const ALL: [(Width, &'static str); 3] = [(Width::Thin, "Thin"), (Width::Medium, "Medium"), (Width::Thick, "Thick")];
    /// Pen width in page units.
    pub fn units(self) -> f32 {
        match self {
            Width::Thin => 2.0,
            Width::Medium => 4.0,
            Width::Thick => 8.0,
        }
    }
    fn code(self) -> &'static str {
        match self {
            Width::Thin => "thin",
            Width::Medium => "medium",
            Width::Thick => "thick",
        }
    }
    fn parse(s: &str) -> Width {
        match s {
            "medium" => Width::Medium,
            "thick" => Width::Thick,
            _ => Width::Thin,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Head {
    None,
    Start,
    End,
    FilledStart,
    FilledEnd,
}

impl Head {
    pub const ALL: [(Head, &'static str); 5] = [
        (Head::None, "No arrow head"),
        (Head::Start, "Start of line"),
        (Head::End, "End of line"),
        (Head::FilledStart, "Filled start of line"),
        (Head::FilledEnd, "Filled end of line"),
    ];
    fn code(self) -> &'static str {
        match self {
            Head::None => "none",
            Head::Start => "start",
            Head::End => "end",
            Head::FilledStart => "fstart",
            Head::FilledEnd => "fend",
        }
    }
    fn parse(s: &str) -> Head {
        match s {
            "start" => Head::Start,
            "end" => Head::End,
            "fstart" => Head::FilledStart,
            "fend" => Head::FilledEnd,
            _ => Head::None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dash {
    Solid,
    Dashed,
    Dotted,
    DashDot,
}

impl Dash {
    pub const ALL: [(Dash, &'static str); 4] = [(Dash::Solid, "Solid"), (Dash::Dashed, "Dashed"), (Dash::Dotted, "Dotted"), (Dash::DashDot, "Dash-dot")];
    /// On and off lengths in page units.
    fn lengths(self) -> Option<std::sync::Arc<[f32]>> {
        match self {
            Dash::Solid => None,
            Dash::Dashed => Some(vec![24.0, 12.0].into()),
            Dash::Dotted => Some(vec![4.0, 10.0].into()),
            Dash::DashDot => Some(vec![24.0, 10.0, 4.0, 10.0].into()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Sans,
    Serif,
    Mono,
}

impl Face {
    pub const ALL: [(Face, &'static str, &'static str); 3] = [(Face::Sans, "Swiss (Helvetica)", "HEL"), (Face::Serif, "Dutch (Times)", "TIM"), (Face::Mono, "Courier", "COU")];
}

/// Text sizes in points.
pub const SIZES: [u8; 8] = [6, 8, 10, 12, 14, 18, 24, 36];

/// Pen and fill used for new annotations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    /// None = no line.
    pub pen: Option<Rgb>,
    /// None = no fill.
    pub fill: Option<Rgb>,
    pub width: Width,
    pub head: Head,
    pub dash: Dash,
    /// Text colour; None = the line colour.
    pub text: Option<Rgb>,
    pub face: Face,
    pub bold: bool,
    pub size: u8,
}

impl Style {
    /// PDS font name.
    pub fn font(&self) -> String {
        let f = Face::ALL.iter().find(|f| f.0 == self.face).map(|f| f.2).unwrap_or("HEL");
        format!("{f}{}", if self.bold { "B" } else { "N" })
    }
    /// Height of the em in page units: a whole PDS font size (26 = 12 pt) times 1.3.
    pub fn em(&self) -> f32 {
        (self.size as f32 * 26.0 / 12.0).round() * 1.3
    }
    fn code(&self) -> String {
        let n = |i: Option<usize>| i.unwrap_or(0);
        let dash = n(Dash::ALL.iter().position(|d| d.0 == self.dash));
        let face = n(Face::ALL.iter().position(|f| f.0 == self.face));
        format!("{dash},{},{face},{},{}", rgb_code(self.text), self.bold as u8, self.size)
    }
    /// Read what `code` wrote; older files have nothing here.
    fn extend(mut self, s: &str) -> Style {
        let f: Vec<&str> = s.split(',').collect();
        if f.len() == 5 {
            self.dash = f[0].parse().ok().and_then(|i: usize| Dash::ALL.get(i)).map(|d| d.0).unwrap_or(Dash::Solid);
            self.text = rgb_parse(f[1]);
            self.face = f[2].parse().ok().and_then(|i: usize| Face::ALL.get(i)).map(|d| d.0).unwrap_or(Face::Sans);
            self.bold = f[3] == "1";
            self.size = f[4].parse().unwrap_or(12).clamp(4, 96);
        }
        self
    }
}

impl Default for Style {
    fn default() -> Self {
        Style { pen: Some(Rgb(255, 0, 0)), fill: None, width: Width::Medium, head: Head::FilledEnd, dash: Dash::Solid, text: None, face: Face::Sans, bold: false, size: 12 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Line { a: (f32, f32), b: (f32, f32) },
    Arrow { a: (f32, f32), b: (f32, f32) },
    Rect { a: (f32, f32), b: (f32, f32) },
    /// Text with its baseline starting at `at`.
    Text { at: (f32, f32), text: String },
    /// A box with text, and a leader line from the box to `tip`.
    Callout { a: (f32, f32), b: (f32, f32), tip: (f32, f32), text: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annot {
    pub shape: Shape,
    pub style: Style,
}

fn norm(a: (f32, f32), b: (f32, f32)) -> (f32, f32, f32, f32) {
    (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
}

fn placed(item: Item) -> Placed {
    let bbox = item.bbox();
    Placed { layer: i32::MAX, item, bbox, clip: None }
}

fn head_poly(from: (f32, f32), to: (f32, f32), size: f32) -> Vec<(f32, f32)> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len = (dx * dx + dy * dy).sqrt().max(1e-3);
    let (ux, uy) = (dx / len, dy / len);
    let (bx, by) = (to.0 - ux * size, to.1 - uy * size);
    let (nx, ny) = (-uy * size * 0.45, ux * size * 0.45);
    vec![(bx + nx, by + ny), to, (bx - nx, by - ny)]
}

impl Annot {
    /// The drawing items for this annotation.
    pub fn items(&self, fonts: &mut FontLibrary) -> Vec<Placed> {
        let st = &self.style;
        let (font, em) = (st.font(), st.em());
        let stroke = st.pen.map(|c| Stroke { color: c, width: st.width.units(), dash: st.dash.lengths() });
        let fill = st.fill.map(|c| Fill { color: c, bg: None, pattern: None });
        let mut out = vec![];
        let text_color = st.text.or(st.pen).unwrap_or(Rgb::BLACK);
        match &self.shape {
            Shape::Line { a, b } => {
                if let Some(s) = stroke {
                    out.push(placed(Item::Line { a: *a, b: *b, stroke: s }));
                }
            }
            Shape::Arrow { a, b } => {
                if let Some(s) = stroke.clone() {
                    out.push(placed(Item::Line { a: *a, b: *b, stroke: s.clone() }));
                    let size = 10.0 + st.width.units() * 3.0;
                    let s = Stroke { dash: None, ..s };
                    let (head, filled) = match st.head {
                        Head::None => (None, false),
                        Head::Start => (Some(head_poly(*b, *a, size)), false),
                        Head::End => (Some(head_poly(*a, *b, size)), false),
                        Head::FilledStart => (Some(head_poly(*b, *a, size)), true),
                        Head::FilledEnd => (Some(head_poly(*a, *b, size)), true),
                    };
                    if let Some(pts) = head {
                        if filled {
                            let f = Fill { color: s.color, bg: None, pattern: None };
                            out.push(placed(Item::Polygon { pts, fill: Some(f), stroke: Some(s) }));
                        } else {
                            out.push(placed(Item::Polyline { pts, stroke: s, clip_x: (f32::MIN, f32::MAX) }));
                        }
                    }
                }
            }
            Shape::Rect { a, b } => {
                let (x0, y0, x1, y1) = norm(*a, *b);
                out.push(placed(Item::Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0, fill, stroke }));
            }
            Shape::Text { at, text } => {
                for (i, line) in text.lines().enumerate() {
                    let base = at.1 + i as f32 * em * 1.2;
                    out.push(placed(pds_core::text_item(fonts, &font, em, at.0, base, line, text_color)));
                }
            }
            Shape::Callout { a, b, tip, text } => {
                let (x0, y0, x1, y1) = norm(*a, *b);
                // leader line from the nearest point of the box edge to the tip
                let (cx, cy) = (tip.0.clamp(x0, x1), tip.1.clamp(y0, y1));
                if let Some(s) = stroke.clone() {
                    out.push(placed(Item::Line { a: (cx, cy), b: *tip, stroke: s }));
                }
                let box_fill = fill.or(Some(Fill { color: Rgb::WHITE, bg: None, pattern: None }));
                out.push(placed(Item::Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0, fill: box_fill, stroke }));
                for (i, line) in text.lines().enumerate() {
                    let base = y0 + 8.0 + em * (0.8 + i as f32 * 1.2);
                    out.push(placed(pds_core::text_item(fonts, &font, em, x0 + 8.0, base, line, text_color)));
                }
            }
        }
        out
    }

    /// Bounding box in page units.
    pub fn bounds(&self, fonts: &mut FontLibrary) -> [f32; 4] {
        match &self.shape {
            Shape::Line { a, b } | Shape::Arrow { a, b } | Shape::Rect { a, b } => {
                let (x0, y0, x1, y1) = norm(*a, *b);
                [x0, y0, x1, y1]
            }
            Shape::Text { at, text } => {
                let w = text.lines().map(|l| pds_core::text_width(fonts, &self.style.font(), self.style.em(), l)).fold(0.0, f32::max);
                let em = self.style.em();
                let n = text.lines().count().max(1) as f32;
                [at.0, at.1 - em, at.0 + w, at.1 + (n - 1.0) * em * 1.2 + em * 0.3]
            }
            Shape::Callout { a, b, tip, .. } => {
                let (x0, y0, x1, y1) = norm(*a, *b);
                [x0.min(tip.0), y0.min(tip.1), x1.max(tip.0), y1.max(tip.1)]
            }
        }
    }

    /// Distance from a page point to the annotation (0 inside filled or text shapes).
    pub fn distance(&self, p: (f32, f32), fonts: &mut FontLibrary) -> f32 {
        let seg = |a: (f32, f32), b: (f32, f32)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l2 = dx * dx + dy * dy;
            let t = if l2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let (qx, qy) = (a.0 + t * dx, a.1 + t * dy);
            ((p.0 - qx).powi(2) + (p.1 - qy).powi(2)).sqrt()
        };
        let inside = |b: [f32; 4]| p.0 >= b[0] && p.0 <= b[2] && p.1 >= b[1] && p.1 <= b[3];
        match &self.shape {
            Shape::Line { a, b } | Shape::Arrow { a, b } => seg(*a, *b),
            Shape::Rect { a, b } => {
                let (x0, y0, x1, y1) = norm(*a, *b);
                if self.style.fill.is_some() && inside([x0, y0, x1, y1]) {
                    return 0.0;
                }
                [seg((x0, y0), (x1, y0)), seg((x1, y0), (x1, y1)), seg((x1, y1), (x0, y1)), seg((x0, y1), (x0, y0))]
                    .into_iter()
                    .fold(f32::MAX, f32::min)
            }
            Shape::Text { .. } => {
                if inside(self.bounds(fonts)) { 0.0 } else { f32::MAX }
            }
            Shape::Callout { a, b, tip, .. } => {
                let (x0, y0, x1, y1) = norm(*a, *b);
                if inside([x0, y0, x1, y1]) {
                    return 0.0;
                }
                let (cx, cy) = (tip.0.clamp(x0, x1), tip.1.clamp(y0, y1));
                seg((cx, cy), *tip)
            }
        }
    }

    /// Size a callout's box to its text.
    pub fn fit_box(&mut self, fonts: &mut FontLibrary) {
        let (font, em) = (self.style.font(), self.style.em());
        if let Shape::Callout { a, b, text, .. } = &mut self.shape {
            let w = text.lines().map(|l| pds_core::text_width(fonts, &font, em, l)).fold(0.0, f32::max);
            let n = text.lines().count().max(1) as f32;
            *b = (a.0 + w + 16.0, a.1 + 16.0 + em * (0.3 + 1.2 * n));
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        let mv = |p: &mut (f32, f32)| {
            p.0 += dx;
            p.1 += dy;
        };
        match &mut self.shape {
            Shape::Line { a, b } | Shape::Arrow { a, b } | Shape::Rect { a, b } => {
                mv(a);
                mv(b);
            }
            Shape::Text { at, .. } => mv(at),
            Shape::Callout { a, b, tip, .. } => {
                mv(a);
                mv(b);
                mv(tip);
            }
        }
    }
}

// --- file format: one annotation per line, tab separated ------------------------------

fn rgb_code(c: Option<Rgb>) -> String {
    match c {
        Some(Rgb(r, g, b)) => format!("{r:02x}{g:02x}{b:02x}"),
        None => "-".into(),
    }
}

fn rgb_parse(s: &str) -> Option<Rgb> {
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n")
}

fn unesc(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn sidecar(log: &Path) -> PathBuf {
    let mut s = log.as_os_str().to_owned();
    s.push(".annot");
    PathBuf::from(s)
}

pub fn to_lines(annots: &[Annot]) -> Vec<String> {
    let mut lines = vec![];
    for a in annots {
        let st = &a.style;
        let head = format!("{}\t{}\t{}\t{}\t{}", rgb_code(st.pen), rgb_code(st.fill), st.width.code(), st.head.code(), st.code());
        let pt = |p: (f32, f32)| format!("{:.2},{:.2}", p.0, p.1);
        let line = match &a.shape {
            Shape::Line { a, b } => format!("line\t{head}\t{}\t{}", pt(*a), pt(*b)),
            Shape::Arrow { a, b } => format!("arrow\t{head}\t{}\t{}", pt(*a), pt(*b)),
            Shape::Rect { a, b } => format!("rect\t{head}\t{}\t{}", pt(*a), pt(*b)),
            Shape::Text { at, text } => format!("text\t{head}\t{}\t{}", pt(*at), esc(text)),
            Shape::Callout { a, b, tip, text } => format!("callout\t{head}\t{}\t{}\t{}\t{}", pt(*a), pt(*b), pt(*tip), esc(text)),
        };
        lines.push(line);
    }
    lines
}

/// Save next to the log. `keep` leaves an empty file behind when there are no annotations, so that
/// deleted ones do not come back from inside the log.
pub fn save(path: &Path, annots: &[Annot], keep: bool) -> std::io::Result<()> {
    if annots.is_empty() && !keep {
        return match crate::sys::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let mut out = String::from("# Superview annotations, page units (1/200 inch)\n");
    for l in to_lines(annots) {
        out += &l;
        out.push('\n');
    }
    crate::sys::fs::write(path, out)
}

/// The annotations of a log: from the file next to it, or else those saved inside it.
pub fn load(log: &Path, inside: Option<Vec<String>>) -> Vec<Annot> {
    match (crate::sys::fs::read_to_string(sidecar(log)), inside) {
        (Ok(text), _) => parse(&text),
        (_, Some(lines)) => parse(&lines.join("\n")),
        _ => vec![],
    }
}

fn parse(text: &str) -> Vec<Annot> {
    let pt = |s: &str| -> Option<(f32, f32)> {
        let (x, y) = s.split_once(',')?;
        Some((x.parse().ok()?, y.parse().ok()?))
    };
    let mut out = vec![];
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 7 {
            continue;
        }
        let style = Style { pen: rgb_parse(f[1]), fill: rgb_parse(f[2]), width: Width::parse(f[3]), head: Head::parse(f[4]), ..Style::default() }.extend(f[5]);
        let g = |i: usize| f.get(i).copied().unwrap_or("");
        let shape = match f[0] {
            "line" => pt(g(6)).zip(pt(g(7))).map(|(a, b)| Shape::Line { a, b }),
            "arrow" => pt(g(6)).zip(pt(g(7))).map(|(a, b)| Shape::Arrow { a, b }),
            "rect" => pt(g(6)).zip(pt(g(7))).map(|(a, b)| Shape::Rect { a, b }),
            "text" => pt(g(6)).map(|at| Shape::Text { at, text: unesc(g(7)) }),
            "callout" => match (pt(g(6)), pt(g(7)), pt(g(8))) {
                (Some(a), Some(b), Some(tip)) => Some(Shape::Callout { a, b, tip, text: unesc(g(9)) }),
                _ => None,
            },
            _ => None,
        };
        if let Some(shape) = shape {
            out.push(Annot { shape, style });
        }
    }
    out
}
