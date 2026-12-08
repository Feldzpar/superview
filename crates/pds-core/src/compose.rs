//! Builds a PDS file from a [`Plan`] and data. Text and lines are ordinary drawing commands;
//! curves, shading and images are stored as data (DefVCurve, DefVArea, DefImage, FrameData), the
//! way logging systems write them, so that any PDS program shows them and the values can be read
//! back. Sizes and places follow wellsite logs, measured on the original files.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

use tiny_skia::Pixmap;

use crate::create::*;
use crate::data::{Channel, Section};
use crate::font::FontLibrary;
use crate::scene::{Fill, Item, Pattern, Placed, Rgb, Stroke};
use crate::stream::Token;
use crate::write::{int, ints, pad, rgb, text, Writer};
use crate::{text_item, text_width};

/// Page width: 8.25 inches.
pub const WIDTH: f32 = 1650.0;
/// Curve positions across a track are stored as fractions of this.
const FINE: f64 = 20000.0;
const B: &str = "HELB";
const N: &str = "HELN";
const ROW: f32 = 27.0;

pub struct Built {
    pub pds: Vec<u8>,
    /// Section of the plan, and where it is on the page.
    pub parts: Vec<(usize, f32, f32)>,
    /// What could not be drawn, for example curves the data does not have.
    pub notes: Vec<String>,
}

enum Op {
    Item(Item),
    Clip(Option<[f32; 4]>),
    /// Stretch of a data series in a track.
    Curve { series: usize, x: (f32, f32), y: (i64, i64), stroke: Stroke, wrap: bool },
    /// Shading; a bound is a series or a fixed x.
    Area { a: Result<usize, f32>, b: Result<usize, f32>, x: (f32, f32), y: (i64, i64), fill: Fill },
    Image { rows: usize, x: f32, w: f32, y: (i64, i64) },
    Wave { rows: usize, x: (f32, f32), y: (i64, i64), stroke: Stroke },
}

/// Samples of a curve: page row and place across the track.
struct Series {
    name: String,
    key: String,
    pts: Vec<(i64, i64)>,
    /// Stretches without gaps.
    runs: Vec<(i64, i64)>,
}

/// Samples of an array: colour numbers with their colours, or heights.
struct Rows {
    name: String,
    n: usize,
    palette: Vec<Rgb>,
    data: Vec<(i64, Vec<i16>)>,
}

struct Page<'a> {
    fonts: &'a mut FontLibrary,
    plan: &'a Plan,
    data: &'a [Section],
    y: f32,
    ops: Vec<Op>,
    series: Vec<Series>,
    rows: Vec<Rows>,
    notes: Vec<String>,
}

fn black(width: f32) -> Stroke {
    Stroke { color: Rgb::BLACK, width, dash: None }
}

fn plain(color: Rgb) -> Option<Fill> {
    Some(Fill { color, bg: None, pattern: None })
}

fn c3(c: Color) -> Rgb {
    Rgb(c[0], c[1], c[2])
}

/// Build the file. `only` keeps the preview quick while one section is edited.
pub fn build(plan: &Plan, data: &[Section], fonts: &mut FontLibrary, only: Option<usize>) -> Built {
    let mut done = vec![];
    let mut notes = vec![];
    let mut y = 0.0f32;
    let mut parts = vec![];
    for (i, part) in plan.parts.iter().enumerate().filter(|(i, p)| p.on && only.is_none_or(|o| o == *i)) {
        let mut p = Page { fonts: &mut *fonts, plan, data, y, ops: vec![], series: vec![], rows: vec![], notes: vec![] };
        match &part.kind {
            Kind::Header(h) => p.header(h),
            Kind::Remarks(r) => p.remarks(r),
            Kind::Tools(t) => p.tools(t),
            Kind::Sketch(s) => p.sketch(s),
            Kind::Banner(b) => p.banner(b),
            Kind::Log(l) => p.log(l),
            Kind::Table(t) => p.table(t),
            Kind::Graph(g) => p.graph(g),
            Kind::Picture(g) => p.picture(g),
            Kind::Comment(c) => p.comment(c),
            Kind::Copied(c) => p.copied(c),
            Kind::Footer(f) => p.footer(f),
        }
        let end = (p.y.ceil() + 12.0).max(y + 1.0);
        notes.extend(p.notes.iter().map(|n| format!("{}: {n}", part.name)));
        parts.push((i, y, end));
        done.push((p.ops, p.series, p.rows, y, end));
        y = end;
    }
    let mut w = Writer::new(fonts);
    w.cmd("PDSVersion", &[int(2), int(9), Token::Null, Token::List(vec![text("Superview")])]);
    w.cmd("LogDirectionDown", &[]);
    w.cmd("SetRGBModel", &[]);
    w.cmd("DefColorMax", &[int(255)]);
    w.cmd("SetHScale", &[int(0), int(WIDTH as i64)]);
    // everything is drawn in the order of its number
    w.cmd("LayerPriorities", &vec![int(0); 8]);
    w.cmd("PDSComment", &[text("#origin-begin#")]);
    for f in plan.well.iter().filter(|f| !f.value.trim().is_empty() && f.key.len() <= 6) {
        w.cmd("PDSComment", &[text(&format!("#origin-data#{}. {}:", f.key, f.value.trim().replace(':', "\\:")))]);
    }
    w.cmd("PDSComment", &[text("#origin-end#")]);
    for (ops, series, rows, from, to) in done {
        emit(&mut w, &ops, &series, &rows, from, to);
    }
    Built { pds: pad(w.b), parts, notes }
}

// --- writing ----------------------------------------------------------------------------------

/// Names of the current pen: line texture and tip.
fn pen(w: &mut Writer, s: &Stroke) -> (Token, Token) {
    w.pen(s);
    (text(&w.now["SetLineTexture"]), text(&w.now["SetPenTip"]))
}

fn emit(w: &mut Writer, ops: &[Op], series: &[Series], rows: &[Rows], from: f32, to: f32) {
    let full = [0.0, from, WIDTH + 1.0, to];
    let mut now = None;
    let mut clip = |w: &mut Writer, c: Option<[f32; 4]>| {
        let c = c.unwrap_or(full);
        if now != Some(c) {
            now = Some(c);
            w.cmd("SetHClip", &[int(c[0].round() as i64), int(c[2].round() as i64)]);
            w.cmd("SetVClip", &[int(c[1].round() as i64), int(c[3].round() as i64)]);
        }
    };
    clip(w, None);
    let mut used = vec![false; series.len()];
    let mut frames: Vec<(String, usize, bool)> = vec![];
    let mut n = 0;
    let (mut last, mut wanted) = (ops.len().max(1) as i64, None);
    last = last.max(1);
    let mut tracks: HashMap<String, String> = HashMap::new();
    for (i, op) in ops.iter().enumerate() {
        // numbers go up to 0x7ffff
        let order = if last < 0x7fff0 { i as i64 + 1 } else { i as i64 * 0x7fff0 / last + 1 };
        w.layer = order;
        let mut track = |w: &mut Writer, x: (f32, f32)| {
            let k = tracks.len();
            let (l, r) = (x.0.round() as i64, x.1.round() as i64);
            tracks
                .entry(format!("{l} {r}"))
                .or_insert_with(|| {
                    let name = format!("TR{k}");
                    w.cmd("DefTrack", &[text(&name), int(l), int(r)]);
                    name
                })
                .clone()
        };
        let mut define = |w: &mut Writer, s: usize, stroke: &Stroke| {
            if !std::mem::replace(&mut used[s], true) {
                let (tex, tip) = pen(w, stroke);
                w.cmd("DefVCurve", &[text(&series[s].name), int(1), int(147), rgb(stroke.color), tex, tip, text("P1"), int(0)]);
                frames.push((series[s].name.clone(), s, true));
            }
        };
        match op {
            Op::Clip(c) => wanted = *c,
            Op::Item(item) => {
                clip(w, wanted);
                w.item(item);
            }
            Op::Curve { series: s, x, y, stroke, wrap } => {
                clip(w, wanted);
                define(w, *s, stroke);
                let t = track(w, *x);
                let (tex, tip) = pen(w, stroke);
                let name = format!("PC{n}");
                n += 1;
                w.cmd("SetEntityPriority", &[int(order * 2)]);
                let cmd = if *wrap { "DefWrapVCurve" } else { "DefPrimaryVCurve" };
                w.cmd(cmd, &[text(&name), text(&series[*s].name), text(&t), int(0), int(FINE as i64), rgb(stroke.color), tex, tip, text("P1")]);
                w.cmd("EnableEntityAbs", &[text(&name), int(y.0)]);
                w.cmd("DisableEntityAbs", &[text(&name), int(y.1)]);
            }
            Op::Area { a, b, x, y, fill } => {
                clip(w, wanted);
                let t = track(w, *x);
                let thin = black(1.0);
                w.cmd("SetEntityPriority", &[int(order * 2)]);
                let mut bound = |w: &mut Writer, b: &Result<usize, f32>| match b {
                    Err(x) => int(x.round() as i64),
                    Ok(s) => {
                        define(w, *s, &thin);
                        let name = format!("PB{n}");
                        n += 1;
                        // bounds must be switched on; the pen SQ0 leaves no mark
                        w.cmd("DefPrimaryVCurve", &[text(&name), text(&series[*s].name), text(&t), int(0), int(FINE as i64), rgb(Rgb::BLACK), text("LT0"), text("SQ0"), text("P1")]);
                        w.cmd("EnableEntityAbs", &[text(&name), int(y.0)]);
                        w.cmd("DisableEntityAbs", &[text(&name), int(y.1)]);
                        text(&name)
                    }
                };
                let (p, q) = (bound(w, a), bound(w, b));
                w.pattern(fill.pattern.as_ref());
                let pat = text(&w.now["SetPattern"]);
                w.cmd("SetEntityPriority", &[int(order * 2)]);
                let name = format!("VA{n}");
                n += 1;
                w.cmd("DefVArea", &[text(&name), int(fill.bg.is_some() as i64), p, q, pat, rgb(fill.color), rgb(fill.bg.unwrap_or(Rgb::WHITE))]);
                w.cmd("EnableEntityAbs", &[text(&name), int(y.0)]);
                w.cmd("DisableEntityAbs", &[text(&name), int(y.1)]);
            }
            Op::Image { rows: r, x, w: wide, y } => {
                clip(w, wanted);
                let d = &rows[*r];
                let table = format!("CT{r}");
                w.cmd("DefColorTable", &[text(&table), text("RGB"), int(255), int(d.palette.len() as i64)]);
                w.cmd("SetColorTable", &[text(&table)]);
                for (k, c) in d.palette.iter().enumerate() {
                    w.cmd("DefColorEntry", &[int(k as i64), rgb(*c)]);
                }
                let (x0, x1) = (x.round() as i64, (x + wide).round() as i64);
                let t = track(w, (x0 as f32, x1 as f32));
                let (tex, tip) = pen(w, &black(1.0));
                w.cmd("DefHCurve", &[text(&d.name), int(d.n as i64), int(140), int(0), ints(&[x0, 0, x1, 3]), rgb(Rgb::BLACK), tex, tip, text("P1"), int(0)]);
                frames.push((d.name.clone(), *r, false));
                let name = format!("IM{n}");
                n += 1;
                w.cmd("DefImage", &[text(&name), int(4), int(order), int(x0), int(x1 - x0), text(&t), text(&d.name)]);
                w.cmd("EnableEntityAbs", &[text(&name), int(y.0)]);
                w.cmd("DisableEntityAbs", &[text(&name), int(y.1)]);
            }
            Op::Wave { rows: r, x, y, stroke } => {
                clip(w, wanted);
                let d = &rows[*r];
                let (tex, tip) = pen(w, stroke);
                w.cmd("SetEntityPriority", &[int(order * 2)]);
                w.cmd("DefHCurve", &[text(&d.name), int(d.n as i64), int(145), int(0), ints(&[x.0.round() as i64, -100, x.1.round() as i64, 100]), rgb(stroke.color), tex, tip, text("P1"), int(0)]);
                frames.push((d.name.clone(), *r, false));
                w.cmd("EnableEntityAbs", &[text(&d.name), int(y.0)]);
                w.cmd("DisableEntityAbs", &[text(&d.name), int(y.1)]);
            }
        }
    }
    for (k, (name, s, curve)) in frames.iter().enumerate() {
        let id = int(k as i64 + 1);
        let frame = text(&format!("FR{k}"));
        w.cmd("DefFrame", &[frame.clone(), int(1), Token::List(vec![text(name)])]);
        w.cmd("BindFrame", &[frame, id.clone()]);
        if *curve {
            for &(y, v) in &series[*s].pts {
                w.cmd("FrameData", &[id.clone(), int(y), Token::Str((v as i32).to_be_bytes().to_vec())]);
            }
        } else {
            let d = &rows[*s];
            for (y, v) in &d.data {
                let b = if d.palette.is_empty() { v.iter().flat_map(|v| v.to_be_bytes()).collect() } else { v.iter().map(|v| *v as u8).collect() };
                w.cmd("FrameData", &[id.clone(), int(*y), Token::Str(b)]);
            }
        }
    }
    w.cmd("RenderAbs", &[int(to as i64)]);
}

// --- drawing aids -----------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Align {
    Left,
    Mid,
    Right,
}

impl Page<'_> {
    fn push(&mut self, i: Item) {
        self.ops.push(Op::Item(i));
    }
    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, w: f32) {
        self.push(Item::Line { a: (x0, y0 + 0.5), b: (x1, y1 + 0.5), stroke: black(w) });
    }
    fn boxed(&mut self, x: f32, y: f32, w: f32, h: f32, fill: Rgb, edge: f32) {
        self.push(Item::Rect { x, y: y + 0.5, w, h, fill: plain(fill), stroke: Some(black(edge)) });
    }
    fn solid(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgb) {
        self.push(Item::Rect { x, y, w, h, fill: plain(color), stroke: None });
    }
    fn width(&mut self, font: &str, size: f32, t: &str) -> f32 {
        text_width(self.fonts, font, size, t)
    }
    #[allow(clippy::too_many_arguments)]
    fn write(&mut self, font: &str, size: f32, x: f32, base: f32, align: Align, t: &str, color: Rgb) {
        if t.trim().is_empty() {
            return;
        }
        let x = match align {
            Align::Left => x,
            Align::Mid => x - self.width(font, size, t) / 2.0,
            Align::Right => x - self.width(font, size, t),
        };
        let item = text_item(self.fonts, font, size, x.round(), base + 0.5, t, color);
        self.push(item);
    }
    fn say(&mut self, font: &str, size: f32, x: f32, base: f32, t: &str) {
        self.write(font, size, x, base, Align::Left, t, Rgb::BLACK);
    }
    fn mid(&mut self, font: &str, size: f32, x: f32, base: f32, t: &str) {
        self.write(font, size, x, base, Align::Mid, t, Rgb::BLACK);
    }
    /// As much of a text as fits.
    fn cut(&mut self, font: &str, size: f32, t: &str, room: f32) -> String {
        let mut s = t.trim().to_string();
        while !s.is_empty() && self.width(font, size, &s) > room {
            s.pop();
        }
        s
    }
    fn wrap(&mut self, font: &str, size: f32, t: &str, room: f32) -> Vec<String> {
        let mut out = vec![];
        for para in t.lines() {
            let mut line = String::new();
            for word in para.split(' ') {
                let next = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                if !line.is_empty() && self.width(font, size, &next) > room {
                    out.push(std::mem::replace(&mut line, word.into()));
                } else {
                    line = next;
                }
            }
            out.push(line);
        }
        out
    }
    /// The service company: its logo, or its name.
    fn brand(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgb, turned: bool) {
        // inside a box of the page, or of the header's turned page (x along the page)
        let logo = self.plan.logo.as_ref().and_then(|l| Pixmap::decode_png(&l.png).ok());
        if let Some(mut pm) = logo {
            let k = (w / pm.width() as f32).min(h / pm.height() as f32);
            let (pw, ph) = (pm.width() as f32 * k, pm.height() as f32 * k);
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            if turned {
                pm = turn(&pm);
                let top = self.y;
                self.raster(&pm, WIDTH - cy - ph / 2.0, top + cx - pw / 2.0, ph, pw);
            } else {
                self.raster(&pm, cx - pw / 2.0, cy - ph / 2.0, pw, ph);
            }
            return;
        }
        let name = self.plan.get("SRVC").to_string();
        if name.is_empty() {
            return;
        }
        let size = (h * 0.9).min(60.0 * w / self.width(B, 60.0, &name).max(1.0)).floor().max(8.0);
        let len = self.width(B, size, &name);
        if turned {
            self.across(B, size, x + (w - len) / 2.0, y + h / 2.0 + size * 0.34, &name, color, false);
        } else {
            self.write(B, size, x + w / 2.0, y + h / 2.0 + size * 0.34, Align::Mid, &name, color);
        }
    }
    /// Text on the header's turned page: u along the paper, v from its right edge. `level` text
    /// stays the right way up on the paper.
    #[allow(clippy::too_many_arguments)]
    fn across(&mut self, font: &str, size: f32, u: f32, v: f32, t: &str, color: Rgb, level: bool) {
        if t.trim().is_empty() {
            return;
        }
        let mut item = text_item(self.fonts, font, size, (WIDTH - v).round(), (self.y + u).round() + 0.5, t, color);
        if let (Item::Text { angle, .. }, false) = (&mut item, level) {
            *angle = PI + FRAC_PI_2;
        }
        self.push(item);
    }
    fn rule(&mut self, u0: f32, v0: f32, u1: f32, v1: f32, w: f32) {
        let y = self.y;
        self.line(WIDTH - v0, y + u0, WIDTH - v1, y + u1, w);
    }

    /// A picture of any kind: few colours as they are, photographs with 240 colours.
    fn raster(&mut self, pm: &Pixmap, x: f32, y: f32, w: f32, h: f32) {
        let (nw, nh) = ((w.round() as usize).clamp(1, WIDTH as usize), (h.round() as usize).max(1));
        // average of the source pixels under each page unit, on white
        let (sw, sh) = (pm.width() as usize, pm.height() as usize);
        let px = pm.pixels();
        let mut out = Vec::with_capacity(nw * nh);
        for j in 0..nh {
            let (a, b) = (j * sh / nh, ((j + 1) * sh).div_ceil(nh));
            for i in 0..nw {
                let (c, d) = (i * sw / nw, ((i + 1) * sw).div_ceil(nw));
                let (mut s, mut n) = ([0u32; 3], 0);
                for r in a..b.max(a + 1).min(sh) {
                    for p in &px[r * sw + c..r * sw + d.max(c + 1).min(sw)] {
                        let white = 255 - p.alpha() as u32;
                        s = [s[0] + p.red() as u32 + white, s[1] + p.green() as u32 + white, s[2] + p.blue() as u32 + white];
                        n += 1;
                    }
                }
                out.push(s.map(|v| (v / n.max(1)) as u8));
            }
        }
        let palette = palette_of(&out);
        let mut near: HashMap<[u8; 3], i16> = HashMap::new();
        let mut find = |c: [u8; 3]| {
            *near.entry(c).or_insert_with(|| {
                let d = |p: &[u8; 3]| (0..3).map(|i| (p[i] as i32 - c[i] as i32).pow(2)).sum::<i32>();
                (0..palette.len()).min_by_key(|k| d(&palette[*k])).unwrap_or(0) as i16
            })
        };
        let y = y.round() as i64;
        let mut data: Vec<(i64, Vec<i16>)> = vec![];
        for (j, r) in out.chunks(nw).enumerate() {
            let r: Vec<i16> = r.iter().map(|c| find(*c)).collect();
            if data.last().is_none_or(|l| l.1 != r) {
                data.push((y + j as i64, r));
            }
        }
        let name = format!("PIC{}", self.rows.len());
        self.rows.push(Rows { name, n: nw, palette: palette.into_iter().map(c3).collect(), data });
        self.ops.push(Op::Image { rows: self.rows.len() - 1, x: x.round(), w: nw as f32, y: (y, y + nh as i64) });
    }
}

/// A quarter turn clockwise.
fn turn(pm: &Pixmap) -> Pixmap {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let mut out = Pixmap::new(h as u32, w as u32).expect("size");
    for y in 0..h {
        for x in 0..w {
            out.pixels_mut()[x * h + (h - 1 - y)] = pm.pixels()[y * w + x];
        }
    }
    out
}

/// At most 240 colours that stand for all of them (median cut).
fn palette_of(px: &[[u8; 3]]) -> Vec<[u8; 3]> {
    let mut count: HashMap<[u8; 3], u32> = HashMap::new();
    for p in px {
        *count.entry(*p).or_default() += 1;
    }
    if count.len() > 4096 {
        let mut coarse: HashMap<[u8; 3], u32> = HashMap::new();
        for (c, n) in count {
            *coarse.entry(c.map(|v| v & 0xf8 | v >> 5)).or_default() += n;
        }
        count = coarse;
    }
    let mut all: Vec<([u8; 3], u32)> = count.into_iter().collect();
    all.sort();
    if all.len() <= 240 {
        return all.into_iter().map(|c| c.0).collect();
    }
    let spread = |b: &Vec<([u8; 3], u32)>| {
        (0..3).map(|i| (b.iter().map(|c| c.0[i]).max().unwrap_or(0) - b.iter().map(|c| c.0[i]).min().unwrap_or(0), i)).max().unwrap_or((0, 0))
    };
    let mut boxes = vec![all];
    while boxes.len() < 240 {
        let weight = |b: &Vec<([u8; 3], u32)>| spread(b).0 as u64 * b.iter().map(|c| c.1 as u64).sum::<u64>();
        let Some(k) = (0..boxes.len()).filter(|k| boxes[*k].len() > 1).max_by_key(|k| weight(&boxes[*k])) else { break };
        let mut b = boxes.swap_remove(k);
        let i = spread(&b).1;
        b.sort_by_key(|c| c.0[i]);
        let half = b.iter().map(|c| c.1 as u64).sum::<u64>() / 2;
        let mut sum = 0;
        let at = b.iter().position(|c| { sum += c.1 as u64; sum >= half }).unwrap_or(0) + 1;
        let rest = b.split_off(at.min(b.len() - 1));
        boxes.push(b);
        boxes.push(rest);
    }
    let mean = |b: Vec<([u8; 3], u32)>| {
        let n = b.iter().map(|c| c.1 as u64).sum::<u64>().max(1);
        [0, 1, 2].map(|i| (b.iter().map(|c| c.0[i] as u64 * c.1 as u64).sum::<u64>() / n) as u8)
    };
    boxes.into_iter().map(mean).collect()
}

// --- header and footer ------------------------------------------------------------------------

/// Rows of the mud data table: where their lower line is, and their labels.
const TABLE: [(f32, &[(f32, &str)]); 24] = [
    (908.0, &[(38.0, "Logging Date")]),
    (940.0, &[(38.0, "Run Number")]),
    (972.0, &[(38.0, "Depth Driller")]),
    (1005.0, &[(38.0, "{SRVC} Depth")]),
    (1037.0, &[(38.0, "Bottom Log Interval")]),
    (1069.0, &[(38.0, "Top Log Interval")]),
    (1101.0, &[(38.0, "Casing Driller  Size @ Depth")]),
    (1133.0, &[(38.0, "Casing {SRVC}")]),
    (1165.0, &[(38.0, "Bit Size")]),
    (1197.0, &[(38.0, "Type Fluid In Hole")]),
    (1229.0, &[(47.0, "Density"), (250.0, "Viscosity")]),
    (1261.0, &[(47.0, "Fluid Loss"), (250.0, "PH")]),
    (1293.0, &[(47.0, "Source Of Sample")]),
    (1325.0, &[(38.0, "RM @ Measured Temperature")]),
    (1357.0, &[(38.0, "RMF @ Measured Temperature")]),
    (1389.0, &[(38.0, "RMC @ Measured Temperature")]),
    (1421.0, &[(38.0, "Source  RMF"), (250.0, "RMC")]),
    (1454.0, &[(38.0, "RM @ MRT"), (250.0, "RMF @ MRT")]),
    (1486.0, &[(38.0, "Maximum Recorded Temperatures")]),
    (1518.0, &[(38.0, "Circulation Stopped"), (360.0, "Time")]),
    (1550.0, &[(38.0, "Logger On Bottom"), (360.0, "Time")]),
    (1582.0, &[(38.0, "Unit Number"), (285.0, "Location")]),
    (1614.0, &[(38.0, "Recorded By")]),
    (1646.0, &[(38.0, "Witnessed By")]),
];

impl Page<'_> {
    fn header(&mut self, h: &Header) {
        let y0 = self.y;
        self.header_top();
        self.mud_table(&h.runs, 0);
        // frame
        for (a, b) in [((1251.0, 0.0), (2.0, 0.0)), ((2.0, 1646.0), (2.0, 0.0)), ((1251.0, 1646.0), (1251.0, 0.0)), ((1251.0, 1646.0), (2.0, 1646.0))] {
            self.rule(a.0, a.1, b.0, b.1, 3.0);
        }
        self.y = y0 + 1250.0;
        if h.more {
            for k in 0..27 {
                let v = 46.0 + k as f32 * 32.0;
                self.rule(1250.0, v, 2.0, v, 1.0);
            }
            for (k, u) in [440.0, 638.0, 834.0, 1030.0].into_iter().enumerate() {
                self.rule(u, 878.0, u, 0.0, 2.0);
                self.across(N, 24.0, u + 65.0, 34.0, &format!("Run {}", k + 1), Rgb::BLACK, false);
            }
            self.rule(1250.0, 878.0, 2.0, 878.0, 3.0);
            self.mud_table(&h.runs, 2);
            for (a, b) in [((1250.0, 0.0), (2.0, 0.0)), ((1250.0, 1646.0), (1250.0, 0.0)), ((1250.0, 1646.0), (2.0, 1646.0))] {
                self.rule(a.0, a.1, b.0, b.1, 3.0);
            }
            self.y = y0 + 2500.0;
        }
    }

    fn header_top(&mut self) {
        let y = self.y;
        self.solid(WIDTH - 383.0, y + 2.0, 383.0, 1249.0, Rgb::BLACK);
        self.brand(858.0, 25.0, 333.0, 90.0, Rgb::WHITE, true);
        let get = |s: &Self, k: &str| s.plan.get(k).to_string();
        for (u, v, label, key) in [(50.0, 170.0, "Company:", "CN"), (50.0, 268.0, "Well:", "WN"), (50.0, 317.0, "Field:", "FN"), (50.0, 366.0, "Rig:", "RIG"), (700.0, 366.0, "Country:", "NATI")] {
            self.across(N, 39.0, u, v, label, Rgb::WHITE, false);
            let at = if key == "NATI" { 870.0 } else { 270.0 };
            let room = if key == "RIG" { 420.0 } else { 1240.0 - at };
            let t = get(self, key);
            let t = self.cut(B, 41.0, &t, room);
            self.across(B, 41.0, at, v, &t, Rgb::WHITE, false);
        }
        for (v, key) in [(422.0, "TITLE"), (479.0, "DATE"), (536.0, "SYSTEM")] {
            let t = get(self, key);
            let t = self.cut(N, 39.0, &t, 960.0);
            self.across(N, 39.0, 270.0, v, &t, Rgb::BLACK, false);
        }
        let t = |s: &mut Self, u: f32, v: f32, t: &str| s.across(N, 24.0, u, v, t, Rgb::BLACK, false);
        for (u, v, s) in [
            (870.0, 581.0, "Elev.:"), (970.0, 581.0, "K.B."), (970.0, 620.0, "G.L."), (970.0, 659.0, "D.F."),
            (280.0, 704.0, "Permanent Datum:"), (870.0, 704.0, "Elev.:"),
            (280.0, 743.0, "Log Measured From:"), (990.0, 743.0, "above Perm. Datum"), (280.0, 782.0, "Drilling Measured From:"),
        ] {
            t(self, u, v, s);
        }
        for (u, v, k) in [
            (280.0, 583.0, "LOC"), (280.0, 621.0, "LOC2"), (280.0, 659.0, "LOC3"),
            (1065.0, 581.0, "EKB"), (1065.0, 620.0, "EGL"), (1065.0, 659.0, "EDF"),
            (588.0, 704.0, "PDAT"), (970.0, 704.0, "EPD"), (588.0, 743.0, "LMF"), (870.0, 743.0, "APD"), (588.0, 782.0, "DMF"),
        ] {
            let s = get(self, k);
            t(self, u, v, &s);
        }
        // the four boxes below: name over value, centred
        for (a, b, name, k) in [(226.0, 440.0, "Province:", "PROV"), (440.0, 834.0, "Max. Well Deviation", "DEVI"), (834.0, 1030.0, "Longitude", "LONG"), (1030.0, 1251.0, "Latitude", "LATI")] {
            let value = get(self, k);
            for (v, s) in [(835.0, name.to_string()), (866.0, value)] {
                let s = self.cut(N, 24.0, &s, b - a - 8.0);
                let u = (a + b) / 2.0 - self.width(N, 24.0, &s) / 2.0;
                t(self, u, v, &s);
            }
        }
        // the spine, read when the log is folded
        for (u, name, k) in [(40.0, "Rig:", "RIG"), (84.0, "Field:", "FN"), (126.0, "Location:", "LOC"), (170.0, "Well:", "WN"), (212.0, "Company:", "CN")] {
            self.across(N, 24.0, u, 866.0, name, Rgb::BLACK, true);
            let s = get(self, k);
            let s = self.cut(N, 24.0, &s, 340.0);
            self.across(N, 24.0, u, 736.0, &s, Rgb::BLACK, true);
        }
        self.across(N, 24.0, 250.0, 736.0, "LOCATION", Rgb::BLACK, true);
        for (u0, v0, u1, v1, w) in [
            (834.0, 551.0, 834.0, 670.0, 2.0), (1251.0, 552.0, 226.0, 552.0, 2.0), (1251.0, 670.0, 257.0, 670.0, 2.0),
            (570.0, 708.0, 835.0, 708.0, 1.0), (950.0, 708.0, 1151.0, 708.0, 1.0), (570.0, 747.0, 835.0, 747.0, 1.0), (570.0, 786.0, 835.0, 786.0, 1.0),
            (258.0, 798.0, 258.0, 551.0, 2.0), (1251.0, 798.0, 226.0, 798.0, 2.0), (226.0, 878.0, 226.0, 383.0, 2.0),
            (440.0, 878.0, 440.0, 797.0, 2.0), (834.0, 878.0, 834.0, 797.0, 2.0), (1030.0, 878.0, 1030.0, 797.0, 2.0), (1251.0, 878.0, 2.0, 878.0, 3.0),
        ] {
            self.rule(u0, v0, u1, v1, w);
        }
    }

    /// The lower table with two runs, beginning with run `first` (from 0).
    fn mud_table(&mut self, runs: &[Vec<Field>], first: usize) {
        let brand = self.plan.get("SRVC");
        let brand = if brand.is_empty() || brand.len() > 14 { "Logger".to_string() } else { brand.to_string() };
        for (i, (v, labels)) in TABLE.iter().enumerate() {
            let left = if (10..12).contains(&i) { 39.0 } else { 2.0 };
            self.rule(1251.0, *v, left, *v, 1.0);
            for (u, s) in labels.iter() {
                self.across(N, 24.0, *u, v - 7.0, &s.replace("{SRVC}", &brand), Rgb::BLACK, false);
            }
        }
        self.across(N, 24.0, 30.0, 1270.0, "MUD", Rgb::BLACK, true);
        let mut tick = |u: f32, from: usize, to: usize| {
            let a = if from == 0 { 878.0 } else { TABLE[from - 1].0 };
            self.rule(u, TABLE[to].0, u, a, 1.0);
        };
        tick(40.0, 10, 12);
        tick(220.0, 10, 11);
        tick(204.0, 16, 17);
        tick(330.0, 19, 20);
        tick(270.0, 21, 21);
        for c in [440.0, 834.0] {
            tick(c + 198.0, 10, 11);
            tick(c + 198.0, 16, 18);
            tick(c + 296.0, 18, 20);
            tick(c + 98.0, 21, 21);
        }
        self.rule(440.0, 1646.0, 440.0, 877.0, 2.0);
        self.rule(834.0, 1646.0, 834.0, 797.0, 2.0);
        for (k, c) in [440.0, 834.0].into_iter().enumerate() {
            for row in [6, 13, 14, 15] {
                self.across(N, 24.0, c + 205.0, TABLE[row].0 - 8.0, "@", Rgb::BLACK, false);
            }
            for u in [107.0, 304.0] {
                self.across(N, 24.0, c + u, TABLE[17].0 - 8.0, "@", Rgb::BLACK, false);
            }
            for f in runs.get(first + k).into_iter().flatten() {
                let Some((_, row, u)) = RUN.iter().find(|r| r.0 == f.key) else { continue };
                let s = self.plan.fill(&f.value);
                let s = self.cut(N, 24.0, &s, 390.0 - u);
                self.across(N, 24.0, c + u, TABLE[*row].0 - 7.0, &s, Rgb::BLACK, false);
            }
        }
    }

    fn footer(&mut self, f: &Footer) {
        let y = self.y + 60.0;
        self.boxed(4.0, y, 1645.0, 325.0, Rgb::BLACK, 3.0);
        self.brand(1275.0, y + 30.0, 340.0, 90.0, Rgb::WHITE, false);
        for (dy, label, key) in [(50.0, "Company:", "CN"), (148.0, "Well:", "WN"), (197.0, "Field:", "FN"), (246.0, "Rig:", "RIG"), (295.0, "Country:", "NATI")] {
            self.write(N, 39.0, 50.0, y + dy, Align::Left, label, Rgb::WHITE);
            let t = self.plan.get(key).to_string();
            let t = self.cut(B, 41.0, &t, 980.0);
            self.write(B, 41.0, 270.0, y + dy, Align::Left, &t, Rgb::WHITE);
        }
        let t = self.plan.fill(&f.text);
        let lines: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).collect();
        let h = lines.len().max(1) as f32 * 47.5 + 8.0;
        self.boxed(4.0, y + 325.0, 1645.0, h, Rgb::WHITE, 3.0);
        for (i, l) in lines.iter().enumerate() {
            self.say(N, 39.0, 270.0, y + 364.0 + i as f32 * 47.5, l);
        }
        self.y = y + 325.0 + h;
    }

    fn banner(&mut self, b: &Banner) {
        let y = self.y + 8.0;
        self.boxed(1.0, y, 1648.0, 396.0, Rgb::WHITE, 4.0);
        self.solid(3.0, y + 15.0, 1645.0, 368.0, Rgb::BLACK);
        if self.plan.logo.is_some() || !self.plan.get("SRVC").is_empty() {
            self.solid(93.0, y + 84.0, 322.0, 118.0, Rgb::WHITE);
        }
        self.brand(108.0, y + 92.0, 292.0, 102.0, Rgb(0, 63, 127), false);
        self.solid(463.0, y + 84.0, 800.0, 118.0, Rgb::WHITE);
        let t = self.plan.fill(&b.title);
        let lines: Vec<&str> = t.lines().collect();
        let first = y + 158.0 - (lines.len() as f32 - 1.0) * 27.5;
        for (i, l) in lines.iter().enumerate() {
            let l = self.cut(B, 44.0, l, 780.0);
            self.mid(B, 44.0, 863.0, first + i as f32 * 55.0, &l);
        }
        let s = self.plan.fill(&b.sub);
        self.write(N, 28.0, 863.0, y + 310.0, Align::Mid, &s, Rgb::WHITE);
        self.y = y + 400.0;
    }

    fn remarks(&mut self, r: &Remarks) {
        let y0 = self.y;
        let mut y = y0 + 4.0;
        self.line(4.0, y, 1651.0, y, 3.0);
        let mut t = r.disclaimer.clone();
        for (k, who) in [("SRVC", "the logging company"), ("CN", "the customer")] {
            if self.plan.get(k).is_empty() {
                t = t.replace(&format!("{{{k}}}"), who);
            }
        }
        let t = self.plan.fill(&t);
        if !t.trim().is_empty() {
            self.mid(N, 24.0, 827.0, y + 32.0, "DISCLAIMER");
            let lines = self.wrap(N, 24.0, &t.to_uppercase(), 1420.0);
            for (i, l) in lines.iter().enumerate() {
                self.say(N, 24.0, 114.0, y + 57.0 + i as f32 * 25.0, l);
            }
            y += 51.0 + lines.len() as f32 * 25.0;
            self.line(4.0, y, 1651.0, y, 2.0);
        }
        if r.services.iter().any(|s| !s.trim().is_empty()) {
            let n = r.services.iter().map(|s| s.lines().count()).max().unwrap_or(0).max(1);
            for (k, s) in r.services.iter().enumerate() {
                let x = 28.0 + 823.0 * k as f32;
                self.say(N, 24.0, x, y + 28.0, &format!("OTHER SERVICES{}", k + 1));
                for i in 0..n {
                    let l = format!("OS{}:    {}", i + 1, s.lines().nth(i).unwrap_or(""));
                    self.say(N, 24.0, x, y + 59.0 + i as f32 * 31.5, &l);
                }
            }
            y += (36.0 + n as f32 * 31.5).round();
            self.line(4.0, y, 1651.0, y, 2.0);
        }
        let text = self.plan.fill(&r.text);
        let mut lines = vec![self.plan.fill(&r.title)];
        lines.extend(self.wrap(N, 24.0, &text, 1600.0));
        lines.extend((0..r.spare).map(|_| String::new()));
        for l in lines {
            self.say(N, 24.0, 28.0, y + 24.0, &l);
            y += 32.0;
            self.line(4.0, y, 1651.0, y, 1.0);
        }
        if r.orders.iter().flatten().chain(&r.intervals).any(|s| !s.trim().is_empty()) {
            let top = y;
            self.line(4.0, y, 1651.0, y, 2.0);
            let n = r.intervals.iter().map(|s| s.lines().count()).max().unwrap_or(0).max(1);
            for (k, (o, list)) in r.orders.iter().zip(&r.intervals).enumerate() {
                let x = 823.0 * k as f32;
                self.mid(N, 24.0, x + 415.0, y + 32.0, &format!("RUN {}", k + 1));
                for (i, (name, v)) in ["SERVICE ORDER #:", "PROGRAM VERSION:", "FLUID LEVEL:"].into_iter().zip(o).enumerate() {
                    let b = y + 62.0 + i as f32 * 25.0;
                    self.say(N, 24.0, x + 28.0, b, name);
                    self.write(N, 24.0, x + 700.0, b, Align::Right, &self.plan.fill(v), Rgb::BLACK);
                }
                for (u, s) in [(199.0, "LOGGED  INTERVAL"), (494.0, "START"), (690.0, "STOP")] {
                    self.mid(N, 24.0, x + u, y + 142.0, s);
                }
                for (i, l) in list.lines().enumerate() {
                    for (u, s) in [199.0, 494.0, 690.0].into_iter().zip(l.split('|')) {
                        self.mid(N, 24.0, x + u, y + 170.0 + i as f32 * 25.0, s.trim());
                    }
                }
                let end = y + 147.0 + n as f32 * 25.0;
                self.line(x + 396.0, y + 118.0, x + 396.0, end, 1.0);
                self.line(x + 592.0, y + 118.0, x + 592.0, end, 1.0);
            }
            self.line(4.0, y + 118.0, 1651.0, y + 118.0, 2.0);
            for i in 0..=n {
                self.line(4.0, y + 147.0 + i as f32 * 25.0, 1651.0, y + 147.0 + i as f32 * 25.0, 1.0);
            }
            y += 147.0 + n as f32 * 25.0;
            self.line(827.0, top, 827.0, y, 2.0);
        }
        self.line(4.0, y, 1651.0, y, 3.0);
        self.line(4.0, y0 + 4.0, 4.0, y, 3.0);
        self.line(1650.0, y0 + 4.0, 1650.0, y, 3.0);
        self.y = y;
    }
}

// --- tools and well ---------------------------------------------------------------------------

/// How a tool is drawn: `x` is its axis, `y` its top and `h` its height.
pub fn tool_items(shape: Shape, x: f32, y: f32, h: f32) -> Vec<Item> {
    let mut d = Drawing(vec![]);
    let grey = |s: &mut Drawing, x: f32, y: f32, w: f32, h: f32| {
        s.push(Item::Rect { x, y: y + 0.5, w, h, fill: Some(Fill { color: Rgb(127, 127, 127), bg: Some(Rgb::WHITE), pattern: Some(dots()) }), stroke: Some(black(2.0)) })
    };
    let white = |s: &mut Drawing, x: f32, y: f32, w: f32, h: f32| s.boxed(x, y, w, h, Rgb::WHITE, 2.0);
    match shape {
        Shape::Head => {
            d.line(x - 15.0, y, x + 15.0, y, 2.0);
            white(&mut d, x - 3.0, y + 4.0, 6.0, h * 0.12);
            grey(&mut d, x - 8.0, y + h * 0.16, 16.0, h * 0.36);
            grey(&mut d, x - 13.0, y + h * 0.52, 26.0, h * 0.28);
            grey(&mut d, x - 16.0, y + h * 0.8, 32.0, h * 0.2);
        }
        Shape::Cartridge => {
            d.boxed(x - 17.0, y, 34.0, h, Rgb(191, 191, 191), 2.0);
            d.solid(x - 17.0, y, 34.0, 4.0, Rgb::BLACK);
        }
        Shape::Sonde => {
            white(&mut d, x - 17.0, y, 34.0, h);
            d.solid(x - 17.0, y, 34.0, 8.0, Rgb::BLACK);
            d.solid(x - 17.0, y + h - 6.0, 34.0, 6.0, Rgb::BLACK);
        }
        Shape::Pad => {
            white(&mut d, x - 20.0, y, 40.0, h);
            d.solid(x - 20.0, y + h * 0.12, 40.0, 4.0, Rgb::BLACK);
            grey(&mut d, x + 8.0, y + h * 0.35, 14.0, h * 0.3);
            d.boxed(x + 18.0, y + h * 0.68, 12.0, h * 0.2, Rgb(127, 127, 127), 2.0);
            // backup arm
            let p = [(-20.0, 0.42), (-74.0, 0.8), (-80.0, 0.79), (-26.0, 0.41)].map(|(dx, k)| (x + dx, y + h * k));
            d.push(Item::Polygon { pts: p.to_vec(), fill: plain(Rgb(95, 95, 95)), stroke: Some(black(1.0)) });
        }
        Shape::Bow => {
            white(&mut d, x - 16.0, y, 32.0, h);
            let arc = (0..=24).map(|i| { let a = i as f32 / 24.0; (x - 16.0 - 48.0 * (a * PI).sin(), y + h * (0.15 + 0.7 * a)) }).collect();
            d.push(Item::Polyline { pts: arc, stroke: black(2.0), clip_x: (0.0, WIDTH) });
            for k in [0.13, 0.83] {
                d.solid(x - 16.0, y + h * k, 32.0, 12.0, Rgb::BLACK);
            }
        }
        Shape::Windows => {
            white(&mut d, x - 16.0, y, 32.0, h);
            for k in [0.2, 0.45, 0.7] {
                grey(&mut d, x - 8.0, y + h * k, 16.0, (h * 0.12).max(8.0));
            }
        }
        Shape::Array => {
            grey(&mut d, x - 20.0, y, 40.0, h);
            let n = (h / 40.0).clamp(3.0, 12.0) as i32;
            for k in 1..n {
                d.solid(x - 20.0, y + h * k as f32 / n as f32, 40.0, 6.0, Rgb::BLACK);
            }
        }
        Shape::Platform => {
            d.0.extend(tool_items(Shape::Bow, x, y, (h * 0.5).round()));
            d.0.extend(tool_items(Shape::Pad, x, y + (h * 0.5).round(), h - (h * 0.5).round()));
        }
        Shape::Imager => {
            white(&mut d, x - 16.0, y, 32.0, h);
            d.solid(x - 16.0, y + h * 0.12, 32.0, 6.0, Rgb::BLACK);
            for s in [-1.0, 1.0] {
                for (from, to) in [(0.4, 0.55), (0.92, 0.78)] {
                    d.push(Item::Line { a: (x + s * 16.0, y + h * from), b: (x + s * 38.0, y + h * to), stroke: black(3.0) });
                }
                grey(&mut d, if s < 0.0 { x - 46.0 } else { x + 34.0 }, y + h * 0.55, 12.0, h * 0.23);
            }
        }
        Shape::Nose => {
            white(&mut d, x - 17.0, y, 34.0, (h - 12.0).max(4.0));
            let p = vec![(x - 17.0, y + h - 12.0), (x + 17.0, y + h - 12.0), (x + 6.0, y + h), (x - 6.0, y + h)];
            d.push(Item::Polygon { pts: p, fill: plain(Rgb::BLACK), stroke: None });
        }
    }
    d.0
}

struct Drawing(Vec<Item>);

impl Drawing {
    fn push(&mut self, i: Item) {
        self.0.push(i);
    }
    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, w: f32) {
        self.push(Item::Line { a: (x0, y0 + 0.5), b: (x1, y1 + 0.5), stroke: black(w) });
    }
    fn boxed(&mut self, x: f32, y: f32, w: f32, h: f32, fill: Rgb, edge: f32) {
        self.push(Item::Rect { x, y: y + 0.5, w, h, fill: plain(fill), stroke: Some(black(edge)) });
    }
    fn solid(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgb) {
        self.push(Item::Rect { x, y, w, h, fill: plain(color), stroke: None });
    }
}

/// Grey dots, as on cartridges.
fn dots() -> Pattern {
    Pattern { w: 4, h: 2, rows: vec![0x8888_8888 & 0xf000_0000, 0x2222_2222 & 0xf000_0000].into() }
}

impl Page<'_> {
    fn tools(&mut self, t: &Tools) {
        let y0 = self.y + 4.0;
        self.line(4.0, y0, 1651.0, y0, 3.0);
        self.mid(N, 46.0, 827.0, y0 + 42.0, "EQUIPMENT   DESCRIPTION");
        self.mid(N, 32.0, 415.0, y0 + 81.0, "RUN 1");
        self.mid(N, 32.0, 1240.0, y0 + 81.0, "RUN 2");
        let mut y = y0 + 92.0;
        self.line(4.0, y, 1651.0, y, 2.0);
        let top = y;
        if !t.surface.trim().is_empty() {
            self.mid(N, 32.0, 415.0, y + 31.0, "SURFACE  EQUIPMENT");
            let n = t.surface.lines().count().div_ceil(3);
            for (i, l) in t.surface.lines().enumerate() {
                self.say(N, 26.0, 20.0 + (i / n.max(1)) as f32 * 240.0, y + 62.0 + (i % n.max(1)) as f32 * 25.0, l.trim());
            }
            y += 74.0 + n as f32 * 25.0;
            self.line(4.0, y, 828.0, y, 3.0);
        }
        self.mid(N, 32.0, 415.0, y + 30.0, "DOWNHOLE  EQUIPMENT");
        let start = y + 80.0;
        let mut end = start;
        for run in [1, 2] {
            let list: Vec<&Tool> = t.tools.iter().filter(|t| t.run.clamp(1, 2) == run).collect();
            if list.is_empty() {
                continue;
            }
            end = end.max(self.string(t, &list, if run == 1 { 0.0 } else { 823.0 }, start));
        }
        self.line(827.0, top, 827.0, end, 2.0);
        self.line(4.0, end, 1651.0, end, 3.0);
        if t.table {
            end = self.about_tools(t, end);
        }
        self.line(4.0, y0, 4.0, end, 3.0);
        self.line(1650.0, y0, 1650.0, end, 3.0);
        self.y = end;
    }

    /// What every tool is and does; returns where the list ends.
    fn about_tools(&mut self, t: &Tools, start: f32) -> f32 {
        let mut rows: Vec<(String, String, String)> = vec![];
        for tool in &t.tools {
            let (kind, text) = crate::catalog::describe(tool);
            let name = tool.name.trim().to_string();
            if !(kind.is_empty() && text.is_empty()) && !rows.iter().any(|r| r.0 == name && r.2 == text) {
                rows.push((name, kind, text));
            }
        }
        if rows.is_empty() {
            return start;
        }
        self.mid(N, 32.0, 827.0, start + 32.0, "TOOL  DESCRIPTIONS");
        let mut y = start + 44.0;
        self.line(4.0, y, 1651.0, y, 2.0);
        let first = y;
        for (name, kind, text) in rows {
            let cells = [(B, 18.0, name, 210.0), (N, 248.0, kind, 350.0), (N, 618.0, text, 1015.0)];
            let mut tall = 1;
            for (font, x, t, room) in cells {
                let lines = self.wrap(font, 26.0, &t, room);
                tall = tall.max(lines.len());
                for (i, l) in lines.iter().enumerate() {
                    self.say(font, 26.0, x, y + 28.0 + i as f32 * 28.0, l);
                }
            }
            y += 12.0 + tall as f32 * 28.0;
            self.line(4.0, y, 1651.0, y, 1.0);
        }
        for x in [236.0, 606.0] {
            self.line(x, first, x, y, 1.0);
        }
        self.line(4.0, y, 1651.0, y, 3.0);
        y
    }

    /// One tool string; returns where it ends.
    fn string(&mut self, t: &Tools, list: &[&Tool], x: f32, start: f32) -> f32 {
        let total: f64 = list.iter().map(|t| t.length.max(0.0)).sum();
        let sensors = |t: &Tool| -> Vec<(String, f64)> {
            t.sensors.lines().filter_map(|l| l.trim().rsplit_once(' ').and_then(|(n, v)| Some((n.trim().to_string(), v.parse().ok()?)))).collect()
        };
        // long strings are drawn smaller, but every tool has room for its texts
        let per = (1900.0 / total.max(0.1)).min(140.0) as f32;
        let (mut y, mut above) = (start, total);
        for tool in list {
            let s = sensors(tool);
            let parts: Vec<&str> = tool.parts.lines().filter(|l| !l.trim().is_empty()).collect();
            let kind = if t.kinds { crate::catalog::describe(tool).0 } else { String::new() };
            let kind: Vec<String> = self.wrap(N, 24.0, &kind, 235.0).into_iter().filter(|l| !l.is_empty()).collect();
            let below = y + 53.0 + kind.len() as f32 * 24.0;
            let h = (tool.length as f32 * per).max(60.0).max((parts.len() + kind.len()) as f32 * 24.0 + 34.0).max(s.len() as f32 * 26.0 + 8.0).round();
            let name = self.cut(N, 32.0, &tool.name, 240.0);
            self.say(N, 32.0, x + 20.0, y + 24.0, &name);
            for (i, k) in kind.iter().enumerate() {
                self.say(N, 24.0, x + 20.0, y + 50.0 + i as f32 * 24.0, k);
            }
            for (i, p) in parts.iter().enumerate() {
                self.say(N, 26.0, x + 20.0, below + i as f32 * 24.0, p.trim());
            }
            self.write(N, 32.0, x + 811.0, y + 24.0, Align::Right, &format!("{above:.2}"), Rgb::BLACK);
            above -= tool.length.max(0.0);
            self.tool(tool.shape, x + 529.0, y, h);
            // sensors: name, tick at its height, depth from tool zero
            let mut last = y - 20.0;
            for (n, up) in s {
                let at = y + h - (up / tool.length.max(0.01)).clamp(0.0, 1.0) as f32 * h;
                let row = at.max(last + 26.0);
                last = row;
                self.write(N, 26.0, x + 431.0, row + 8.0, Align::Right, &n, Rgb::BLACK);
                self.line(x + 580.0, at, x + 622.0, row, 1.0);
                self.say(N, 26.0, x + 631.0, row + 8.0, &format!("{:.2}", above + up));
            }
            if !tool.standoff.trim().is_empty() {
                for dy in [h * 0.1, h * 0.75] {
                    self.solid(x + 496.0, y + dy, 14.0, 30.0, Rgb::BLACK);
                    self.solid(x + 549.0, y + dy, 14.0, 30.0, Rgb::BLACK);
                }
                self.write(N, 26.0, x + 811.0, y + 53.0, Align::Right, &tool.standoff, Rgb::BLACK);
                self.write(N, 26.0, x + 811.0, y + 77.0, Align::Right, "Standoff", Rgb::BLACK);
            }
            y += h + 22.0;
        }
        y -= 22.0;
        self.line(x + 436.0, y, x + 622.0, y, 1.0);
        self.mid(N, 26.0, x + 529.0, y + 28.0, "TOOL ZERO");
        let mut notes = vec!["MEASUREMENTS RELATIVE TO TOOL ZERO".to_string(), format!("ALL LENGTHS IN {}", if t.unit.eq_ignore_ascii_case("ft") { "FEET" } else { "METERS" })];
        if !t.diameter.trim().is_empty() {
            notes.insert(0, format!("MAXIMUM STRING DIAMETER {}", t.diameter.trim()));
        }
        for (i, n) in notes.iter().enumerate() {
            self.mid(N, 26.0, x + 415.0, y + 76.0 + i as f32 * 28.0, n);
        }
        y + 90.0 + notes.len() as f32 * 28.0
    }

    fn tool(&mut self, shape: Shape, x: f32, y: f32, h: f32) {
        tool_items(shape, x, y, h).into_iter().for_each(|i| self.push(i));
    }

    fn sketch(&mut self, s: &Sketch) {
        let y0 = self.y + 10.0;
        let t = self.plan.fill(&s.title);
        self.mid("TIMN", 54.0, 825.0, y0 + 60.0, &t);
        let (top, head) = (y0 + 124.0, y0 + 225.0);
        let end = head + s.height.max(300.0);
        self.boxed(16.0, top, 1498.0, end - top, Rgb::WHITE, 4.0);
        self.line(16.0, head, 1514.0, head, 4.0);
        for (x, w, from) in [(353.0, 4.0, top), (415.0, 1.0, head), (477.0, 1.0, head), (566.0, 4.0, top), (964.0, 4.0, top), (1052.0, 1.0, head), (1114.0, 1.0, head), (1177.0, 4.0, top)] {
            self.line(x, from, x, end, w);
        }
        for (x, t) in [(184.0, "Production String"), (765.0, "Well Schematic"), (1345.0, "Casing String")] {
            self.mid("HLVN", 32.0, x, top + 60.0, t);
        }
        let unit = format!("({})", s.unit.trim());
        for (x, dy, t, size) in [
            (415.0, 31.0, "(in)", 18.0), (520.0, 31.0, unit.as_str(), 18.0), (384.0, 82.0, "OD", 18.0), (446.0, 82.0, "ID", 18.0), (520.0, 82.0, "MD", 21.0),
            (1008.0, 31.0, unit.as_str(), 18.0), (1114.0, 31.0, "(in)", 18.0), (1008.0, 82.0, "MD", 21.0), (1083.0, 82.0, "OD", 18.0), (1145.0, 82.0, "ID", 18.0),
        ] {
            self.mid("HLVN", size, x, top + dy, t);
        }
        // depths are spread so that every mark has room, like on the originals
        let mut marks: Vec<f64> = s.pipes.iter().flat_map(|p| [p.top, p.bottom]).filter(|d| d.is_finite()).collect();
        marks.sort_by(f64::total_cmp);
        marks.dedup();
        let (lo, hi) = (marks.first().copied().unwrap_or(0.0), marks.last().copied().unwrap_or(1.0));
        let n = marks.len().max(2) as f64 - 1.0;
        let room = (end - head - 50.0) as f64;
        let place = |d: f64| -> f32 {
            let k = marks.partition_point(|m| *m < d).min(marks.len().saturating_sub(1));
            let even = if k == 0 || marks[k] == d { k as f64 } else { k as f64 - 1.0 + (d - marks[k - 1]) / (marks[k] - marks[k - 1]) } / n;
            head + 22.0 + (room * (0.6 * (d - lo) / (hi - lo).max(1e-6) + 0.4 * even)) as f32
        };
        let widest = s.pipes.iter().map(|p| p.od).fold(1.0, f64::max);
        let half = |od: f64| (od / widest * 150.0).max(18.0) as f32;
        let cx = 765.0;
        let mut labels: Vec<(bool, f32, String, f64, f64, String)> = vec![];
        for p in &s.pipes {
            let (a, b, r) = (place(p.top), place(p.bottom), half(p.od));
            let name = |d: &str| if p.name.trim().is_empty() { d.to_string() } else { p.name.trim().to_string() };
            let left = matches!(p.what, What::Tubing | What::Packer);
            match p.what {
                What::Casing | What::Tubing => {
                    for s in [-1.0, 1.0] {
                        self.line(cx + s * r, a, cx + s * r, b, if left { 3.0 } else { 2.0 });
                        if !left {
                            let shoe = vec![(cx + s * r, b - 14.0), (cx + s * r, b), (cx + s * (r + 14.0), b)];
                            self.push(Item::Polygon { pts: shoe, fill: plain(Rgb::BLACK), stroke: None });
                        }
                    }
                    labels.push((left, a, name(if left { "Tubing" } else { "Casing String" }), p.top, p.od, String::new()));
                    labels.push((left, b, if left { "Tubing End".into() } else { "Casing Shoe".into() }, p.bottom, p.od, String::new()));
                }
                What::Hole => {
                    let steps = ((b - a) / 10.0).max(1.0) as i32;
                    for s in [-1.0, 1.0] {
                        let pts = (0..=steps).map(|i| (cx + s * r + if i % 2 == 0 { -6.0 } else { 6.0 }, a + (b - a) * i as f32 / steps as f32)).collect();
                        self.push(Item::Polyline { pts, stroke: black(2.0), clip_x: (0.0, WIDTH) });
                    }
                    labels.push((false, a, name("Borehole Segment"), p.top, p.od, String::new()));
                    labels.push((false, b, "TD".into(), p.bottom, p.od, String::new()));
                }
                What::Perforation => {
                    let steps = ((b - a) / 14.0).max(1.0) as i32;
                    for i in 0..=steps {
                        let y = a + (b - a) * i as f32 / steps as f32;
                        for s in [-1.0, 1.0] {
                            self.push(Item::Line { a: (cx + s * r, y), b: (cx + s * (r + 26.0), y), stroke: Stroke { color: Rgb(255, 0, 0), width: 3.0, dash: None } });
                        }
                    }
                    labels.push((false, a, name("Perforations"), p.top, p.od, String::new()));
                }
                What::Packer => {
                    let inner = half(if p.id > 0.0 { p.id } else { p.od * 0.5 });
                    for s in [-1.0, 1.0] {
                        let (x0, x1) = (cx + s * inner, cx + s * r);
                        self.boxed(x0.min(x1), a, (x1 - x0).abs(), (b - a).max(22.0), Rgb(95, 95, 95), 2.0);
                    }
                    labels.push((true, a, name("Packer"), p.top, p.od, String::new()));
                }
                What::Plug => {
                    let fill = Fill { color: Rgb(127, 127, 127), bg: Some(Rgb::WHITE), pattern: Some(dots()) };
                    self.push(Item::Rect { x: cx - r, y: a + 0.5, w: 2.0 * r, h: (b - a).max(22.0), fill: Some(fill), stroke: Some(black(2.0)) });
                    labels.push((false, a, name("Plug"), p.top, p.od, String::new()));
                }
            }
            if let Some(l) = labels.last_mut() {
                if p.id > 0.0 {
                    l.5 = format!("{:.3}", p.id);
                }
            }
        }
        labels.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut last = (false, f32::MIN);
        for (left, y, name, depth, od, id) in labels {
            let y = if last.0 == left { y.max(last.1 + 20.0) } else { y };
            last = (left, y);
            let (md, x_od, x_id, x_name) = if left { (520.0, 384.0, 446.0, 184.0) } else { (1008.0, 1083.0, 1145.0, 1345.0) };
            self.mid("HLVN", 21.0, md, y + 6.0, &format!("{depth:.1}"));
            self.mid("HLVN", 16.0, x_od, y + 5.0, &format!("{od:.3}"));
            self.mid("HLVN", 16.0, x_id, y + 5.0, &id);
            let name = self.cut("HLVN", 18.0, &name, 320.0);
            self.mid("HLVN", 18.0, x_name, y + 5.0, &name);
        }
        let t = self.plan.fill(&s.note);
        self.mid("TIMN", 54.0, 825.0, end + 140.0, &t);
        self.y = end + if t.trim().is_empty() { 20.0 } else { 190.0 };
    }
}

// --- logs -------------------------------------------------------------------------------------

/// Fill patterns, as rows of eight dots.
pub const PATTERNS: [(&str, &[u8]); 12] = [
    ("Solid", &[]),
    ("Sand", &[0b1000_0000, 0, 0b0000_1000, 0]),
    ("Dense dots", &[0b1010_1010, 0b0101_0101]),
    ("Light dots", &[0b1000_1000, 0b0010_0010]),
    ("Shale", &[0b1111_0000, 0, 0, 0, 0b0000_1111, 0, 0, 0]),
    ("Silt", &[0b1110_0100, 0, 0, 0, 0b0100_1110, 0, 0, 0]),
    ("Limestone", &[0b1111_1111, 0b1000_0000, 0b1000_0000, 0b1000_0000, 0b1111_1111, 0b0000_1000, 0b0000_1000, 0b0000_1000]),
    ("Dolomite", &[0b1111_1111, 0b0000_0001, 0b0000_0010, 0b0000_0100, 0b1111_1111, 0b0001_0000, 0b0010_0000, 0b0100_0000]),
    ("Anhydrite", &[0b1000_0001, 0b0100_0010, 0b0010_0100, 0b0001_1000, 0b0001_1000, 0b0010_0100, 0b0100_0010, 0b1000_0001]),
    ("Lines", &[0b1111_1111, 0, 0, 0]),
    ("Slashes", &[0b1000_0000, 0b0100_0000, 0b0010_0000, 0b0001_0000, 0b0000_1000, 0b0000_0100, 0b0000_0010, 0b0000_0001]),
    ("Upright lines", &[0b1000_1000]),
];

/// Colour scales for images, from low to high.
pub const PALETTES: [(&str, &[Color]); 5] = [
    ("Bronze", &[[0, 0, 0], [92, 46, 10], [191, 115, 30], [245, 190, 90], [255, 255, 235]]),
    ("Gray", &[[255, 255, 255], [0, 0, 0]]),
    ("Gray, reversed", &[[0, 0, 0], [255, 255, 255]]),
    ("Rainbow", &[[0, 0, 160], [0, 160, 255], [0, 200, 80], [255, 240, 0], [255, 120, 0], [200, 0, 0]]),
    ("Blue to red", &[[0, 60, 200], [255, 255, 255], [210, 0, 0]]),
];

fn pattern(name: &str) -> Option<Pattern> {
    let rows = PATTERNS.iter().find(|p| p.0 == name)?.1;
    (!rows.is_empty()).then(|| Pattern { w: 8, h: rows.len() as u32, rows: rows.iter().map(|r| (*r as u32) << 24).collect::<Vec<_>>().into() })
}

fn colors(name: &str) -> Vec<Rgb> {
    let p = PALETTES.iter().find(|p| p.0 == name).unwrap_or(&PALETTES[0]).1;
    (0..32)
        .map(|k| {
            let t = k as f32 / 31.0 * (p.len() - 1) as f32;
            let i = (t as usize).min(p.len() - 2);
            let m = |c: usize| (p[i][c] as f32 + (p[i + 1][c] as f32 - p[i][c] as f32) * (t - i as f32)).round() as u8;
            Rgb(m(0), m(1), m(2))
        })
        .collect()
}

fn dash(d: Dash) -> Option<Arc<[f32]>> {
    match d {
        Dash::Solid => None,
        Dash::Dots => Some(vec![6.0, 6.0].into()),
        Dash::Dashes => Some(vec![22.0, 10.0].into()),
        Dash::Long => Some(vec![47.0, 10.0].into()),
    }
}

/// Shortest form of a limit.
fn short(v: f64) -> String {
    let s = format!("{:.4}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Limits for values without a scale of their own.
fn limits(v: impl Iterator<Item = f32>) -> (f64, f64) {
    let mut v: Vec<f32> = v.filter(|v| v.is_finite()).collect();
    if v.is_empty() {
        return (0.0, 1.0);
    }
    v.sort_by(f32::total_cmp);
    let (a, b) = (v[v.len() / 100] as f64, v[v.len() - 1 - v.len() / 100] as f64);
    let (a, b) = if a == b { (a - 0.5, b + 0.5) } else { (a, b) };
    let step = nice((b - a) / 5.0);
    ((a / step).floor() * step, (b / step).ceil() * step)
}

/// The next 1, 2 or 5 times a power of ten.
fn nice(v: f64) -> f64 {
    let p = 10f64.powf(v.abs().max(1e-12).log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|k| k * p).find(|k| *k >= v.abs() * 0.999).unwrap_or(p)
}

/// Where a value lies between two limits.
fn place(v: f64, l: f64, r: f64, log: bool) -> f64 {
    if log { (v / l).ln() / (r / l).ln() } else { (v - l) / (r - l) }
}

/// Index units in a page unit.
fn per_unit(unit: &str, scale: f64) -> f64 {
    match unit {
        "ft" => 2400.0 / scale,
        _ => 200.0 / 0.0254 / scale,
    }
}

/// What a log's data is: limits and spacing are known once, then used by every trace.
struct Depths {
    top: f64,
    bottom: f64,
    k: f64,
    y: f64,
}

impl Depths {
    fn row(&self, d: f64) -> i64 {
        (self.y + (d - self.top) * self.k).round() as i64
    }
    fn within(&self, d: f64) -> bool {
        d >= self.top - 1e-6 && d <= self.bottom + 1e-6
    }
}

/// A trace with its data.
struct Shown<'t, 'd> {
    t: &'t Trace,
    c: &'d Channel,
    track: usize,
    left: f64,
    right: f64,
    log: bool,
}

impl<'a> Page<'a> {
    /// The loaded data a section shows.
    fn source(&mut self, name: &str, wants: &[&str]) -> Option<&'a Section> {
        let data = self.data;
        if !name.trim().is_empty() {
            let s = data.iter().find(|s| s.name == name);
            if s.is_none() {
                self.notes.push(format!("the data \"{name}\" is not loaded"));
            }
            return s;
        }
        let score = |s: &&Section| wants.iter().filter(|w| find(s, w).is_some()).count();
        let best = data.iter().rev().max_by_key(|s| score(s));
        if best.is_none() {
            self.notes.push("no data is loaded".into());
        }
        best
    }

    /// A channel of a section. Unless one was chosen (`only`), the others help out: DLIS files
    /// keep the channels of one pass in several frames.
    fn find(&self, sec: &Section, only: &str, list: &str) -> Option<&'a Channel> {
        let data = self.data;
        let own = data.iter().find(|s| std::ptr::eq(*s, sec)).and_then(|s| find(s, list));
        own.or_else(|| data.iter().filter(|s| only.trim().is_empty() && s.unit == sec.unit).find_map(|s| find(s, list)))
    }

    fn log(&mut self, l: &Log) {
        let wants: Vec<&str> = l.tracks.iter().flat_map(|t| &t.traces).map(|t| t.channel.as_str()).collect();
        let empty = Section { name: String::new(), unit: "m".into(), y: (0.0, 0.0), channels: vec![] };
        let sec = self.source(&l.data, &wants);
        let sec: &Section = sec.unwrap_or(&empty);
        let mut shown: Vec<Shown> = vec![];
        for (i, track) in l.tracks.iter().enumerate() {
            for t in &track.traces {
                let Some(c) = self.find(sec, &l.data, &t.channel) else {
                    // the templates name more curves than any log has
                    if t.channel.split(',').count() == 1 && !sec.channels.is_empty() && !t.channel.trim().is_empty() {
                        self.notes.push(format!("the data has no {}", t.channel));
                    }
                    continue;
                };
                let (mut left, mut right) = (t.left, t.right);
                if left == right {
                    (left, right) = match c.scale {
                        Some(s) if c.dim == 1 => (s.0, s.1),
                        _ => limits(c.data.iter().step_by((c.data.len() / 2000).max(1)).flat_map(|d| d.1.iter().copied())),
                    };
                }
                // colour numbers of another log, whose colours ran the other way
                if t.left == t.right && t.draw == Draw::Image {
                    let p = colors(&t.palette);
                    let level = |c: Rgb| c.0 as i32 + c.1 as i32 + c.2 as i32;
                    let light = level(p[0]) > level(p[p.len() - 1]);
                    if c.desc.ends_with(if light { "dark to light" } else { "light to dark" }) {
                        (left, right) = (right, left);
                    }
                }
                // other units (kg/m3, percent): nothing would be on the scale
                if c.dim == 1 && left != right && t.draw == Draw::Curve {
                    let (lo, hi) = (left.min(right), left.max(right));
                    let inside = c.data.iter().filter(|d| (lo..=hi).contains(&(d.1[0] as f64))).count();
                    if inside * 50 < c.data.len() {
                        self.notes.push(format!("{} is not between {} and {}, so its scale comes from its values", c.name, short(left), short(right)));
                        (left, right) = limits(c.data.iter().map(|d| d.1[0]));
                    }
                }
                let log = track.grid == Grid::Log && left > 0.0 && right > 0.0 && c.dim == 1;
                shown.push(Shown { t, c, track: i, left, right, log });
            }
        }
        // the whole range of the curves, in whole depth units
        let full = shown.iter().filter(|s| !s.c.data.is_empty()).fold((f64::MAX, f64::MIN), |r, s| (r.0.min(s.c.data[0].0), r.1.max(s.c.data[s.c.data.len() - 1].0)));
        let full = if full.0 > full.1 && sec.channels.iter().any(|c| !c.data.is_empty()) {
            self.notes.push("the data has none of its curves: choose them in its tracks".into());
            sec.range()
        } else if full.0 > full.1 {
            (0.0, 100.0)
        } else { (full.0.floor(), full.1.ceil()) };
        let (top, bottom) = (l.top.unwrap_or(full.0), l.bottom.unwrap_or(full.1));
        let (top, bottom) = if bottom > top { (top, bottom) } else { (top, top + 10.0) };
        let k = per_unit(&sec.unit, l.scale.clamp(1.0, 100000.0));

        let y = self.y + 4.0;
        self.boxed(0.0, y, 1650.0, 38.0, Rgb::WHITE, 3.0);
        self.say(B, 26.0, 0.0, y + 28.0, &format!(" Format: {}       Vertical Scale:   1:{}", self.plan.fill(&l.format), l.scale));
        let date = self.plan.get("DATE").to_string();
        if !date.is_empty() {
            self.write(B, 26.0, 1640.0, y + 28.0, Align::Right, &format!("Date: {date}"), Rgb::BLACK);
        }
        let head = self.heads(l, &shown, y + 39.0, true);
        let d = Depths { top, bottom, k, y: head.round() as f64 };
        let end = d.row(bottom) as f32;
        self.ops.push(Op::Clip(Some([0.0, head, WIDTH + 1.0, end])));
        for draw in [Draw::Image, Draw::Fill] {
            for i in (0..shown.len()).filter(|i| shown[*i].t.draw == draw) {
                let t = &l.tracks[shown[i].track];
                self.ops.push(Op::Clip(Some([t.left, head, t.right + 1.0, end])));
                match draw {
                    Draw::Image => self.image(&shown[i], t, &d),
                    _ => self.shading(&shown[i], &shown, t, &d, sec, &l.data),
                }
            }
        }
        self.ops.push(Op::Clip(Some([0.0, head, WIDTH + 1.0, end])));
        self.grid(l, &shown, &d, &sec.unit);
        for s in &shown {
            let t = &l.tracks[s.track];
            match s.t.draw {
                Draw::Curve => self.curve(s, t, &d),
                Draw::Wave => self.waves(s, t, &d),
                Draw::Dips => self.dips(s, t, &d, sec, &l.data),
                _ => {}
            }
        }
        self.ops.push(Op::Clip(None));
        for n in &l.notes {
            if !d.within(n.depth) {
                continue;
            }
            let t = self.plan.fill(&n.text);
            let w = self.width(N, 32.0, &t) + 24.0;
            let x = n.x.clamp(0.0, (WIDTH - w).max(0.0)).round();
            let y = d.row(n.depth) as f32 - 24.0;
            self.push(Item::Rect { x, y, w, h: 48.0, fill: plain(Rgb(255, 255, 191)), stroke: Some(Stroke { color: Rgb(127, 127, 127), width: 1.0, dash: None }) });
            self.write(N, 32.0, x + 12.0, y + 35.0, Align::Left, &t, Rgb(0, 0, 255));
        }
        self.line(0.0, end, WIDTH + 1.0, end, 2.0);
        self.y = if l.repeat { self.heads(l, &shown, end, false) } else { end };
    }

    /// The names and scales of the curves, stacked on their tracks. Returns where they end.
    fn heads(&mut self, l: &Log, shown: &[Shown], y: f32, above: bool) -> f32 {
        struct Cell {
            h: f32,
            lines: Vec<String>,
        }
        let mut cells: Vec<Vec<(usize, Cell)>> = l.tracks.iter().map(|_| vec![]).collect();
        for (i, s) in shown.iter().enumerate() {
            let t = &l.tracks[s.track];
            let room = t.right - t.left - 8.0;
            let desc = if s.t.name.trim().is_empty() { title(s.c) } else { s.t.name.trim().to_string() };
            let text = if s.t.draw == Draw::Fill { desc } else if desc.is_empty() || desc == s.c.name { s.c.name.clone() } else { format!("{desc} ({})", s.c.name) };
            let mut lines = self.wrap(B, 26.0, &text, room);
            if s.t.draw == Draw::Fill {
                let o = if s.t.other == "left" || s.t.other == "right" { format!("{} edge", s.t.other) } else { names(&s.t.other).next().unwrap_or("").into() };
                lines.push(format!("From {} to {o}", s.c.name));
            }
            let h = match s.t.draw {
                Draw::Fill => 40.0 + 30.0 * lines.len() as f32,
                // narrow tracks have no room for the limits side by side
                _ if room < 200.0 => 93.0 + 30.0 * lines.len() as f32,
                _ => 63.0 + 30.0 * lines.len() as f32,
            };
            cells[s.track].push((i, Cell { h, lines }));
        }
        let tall = cells.iter().map(|c| c.iter().map(|c| c.1.h).sum::<f32>()).fold(60.0, f32::max);
        self.boxed(0.0, y, 1650.0, tall, Rgb::WHITE, 1.0);
        for (t, list) in l.tracks.iter().zip(&cells) {
            let mut at = if above { y + tall - list.iter().map(|c| c.1.h).sum::<f32>() } else { y };
            let order: Vec<&(usize, Cell)> = if above { list.iter().collect() } else { list.iter().rev().collect() };
            let (x, w) = (t.left, t.right - t.left);
            for (i, cell) in order {
                let s = &shown[*i];
                let color = c3(s.t.color);
                let mid = x + w / 2.0;
                if s.t.draw == Draw::Fill {
                    let fill = Fill { color, bg: pattern(&s.t.pattern).map(|_| Rgb::WHITE), pattern: pattern(&s.t.pattern) };
                    self.push(Item::Rect { x, y: at + 0.5, w, h: cell.h, fill: Some(fill), stroke: Some(black(1.0)) });
                    let lines: Vec<String> = cell.lines.clone();
                    let wide = lines.iter().map(|l| self.width(B, 26.0, l)).fold(0.0, f32::max) + 18.0;
                    self.solid((mid - wide / 2.0).round(), at + 16.0, wide.min(w - 4.0).round(), 30.0 * lines.len() as f32 + 2.0, Rgb::WHITE);
                    for (k, l) in lines.iter().enumerate() {
                        self.mid(B, 26.0, mid, at + 40.0 + 30.0 * k as f32, l);
                    }
                    at += cell.h;
                    continue;
                }
                self.boxed(x, at, w, cell.h, Rgb::WHITE, 1.0);
                for (k, l) in cell.lines.iter().enumerate() {
                    self.write(B, 26.0, mid, at + 29.0 + 30.0 * k as f32, Align::Mid, l, color);
                }
                let ly = at + 7.0 + 30.0 * cell.lines.len() as f32;
                match s.t.draw {
                    Draw::Image => {
                        let p = colors(&s.t.palette);
                        for (k, c) in p.iter().enumerate() {
                            let (a, b) = (x + 4.0 + (w - 8.0) * k as f32 / 32.0, x + 4.0 + (w - 8.0) * (k + 1) as f32 / 32.0);
                            self.solid(a.round(), ly - 4.0, b.round() - a.round(), 12.0, *c);
                        }
                    }
                    Draw::Dips => self.tadpole((x + 40.0, ly + 1.0), 60.0, true, Rgb::BLACK),
                    _ => self.push(Item::Line { a: (x, ly + 0.5), b: (x + w + 1.0, ly + 0.5), stroke: Stroke { color, width: s.t.width.max(1.0), dash: dash(s.t.dash) } }),
                }
                let unit = s.c.unit.trim();
                let unit = if unit.is_empty() { "----" } else { unit };
                let narrow = w - 8.0 < 200.0;
                let base = ly + 25.0;
                self.write(B, 26.0, mid, base, Align::Mid, &format!("({unit})"), color);
                let lim = base + if narrow { 30.0 } else { 0.0 };
                self.write(B, 26.0, x + 5.0, lim, Align::Left, &short(s.left), color);
                self.write(B, 26.0, x + w - 5.0, lim, Align::Right, &short(s.right), color);
                at += cell.h;
            }
        }
        y + tall
    }

    fn grid(&mut self, l: &Log, shown: &[Shown], d: &Depths, unit: &str) {
        let (y0, y1) = (d.row(d.top) as f32, d.row(d.bottom) as f32);
        // lines across: thin, medium, and heavy ones with numbers
        let feet = unit == "ft";
        let (a, b, c) = match (l.scale, feet) {
            (s, false) if s <= 50.0 => (0.2, 1.0, 5.0),
            (s, false) if s <= 250.0 => (1.0, 5.0, 25.0),
            (s, false) if s <= 600.0 => (2.0, 10.0, 50.0),
            (s, false) if s <= 1200.0 => (10.0, 50.0, 50.0),
            (s, true) if s <= 50.0 => (0.5, 2.0, 10.0),
            (s, true) if s <= 300.0 => (2.0, 10.0, 50.0),
            (s, true) if s <= 700.0 => (10.0, 50.0, 100.0),
            (s, true) if s <= 1300.0 => (50.0, 100.0, 100.0),
            (s, _) => {
                let n = nice(s / 100.0);
                (n, n * 5.0, n * 5.0)
            }
        };
        let every = |v: f64, n: f64| (v / n - (v / n).round()).abs() < 1e-6;
        for k in (d.top / a - 1e-6).ceil() as i64..=(d.bottom / a + 1e-6).floor() as i64 {
            let v = k as f64 * a;
            let y = d.row(v) as f32;
            let w = if every(v, c) { 3.0 } else if every(v, b) { 2.0 } else { 1.0 };
            for t in &l.tracks {
                match t.grid {
                    Grid::Linear | Grid::Log => self.line(t.left, y, t.right, y, w),
                    Grid::Depth if every(v, c) => {
                        let s = short(v);
                        self.mid(N, 28.0, (t.left + t.right) / 2.0, y, &s);
                    }
                    Grid::Depth if w > 1.0 => {
                        self.line(t.left, y, t.left + 14.0, y, 2.0);
                        self.line(t.right - 14.0, y, t.right, y, 2.0);
                    }
                    _ => {}
                }
            }
        }
        // lines down
        for (i, t) in l.tracks.iter().enumerate() {
            let w = t.right - t.left;
            let mut v = |x: f32, w: f32| self.line(x.round(), y0, x.round(), y1, w);
            match t.grid {
                Grid::Linear => (1..10).for_each(|k| v(t.left + w * k as f32 / 10.0, if k == 5 { 4.0 } else { 2.0 })),
                Grid::Log => {
                    let (l, r) = shown.iter().find(|s| s.track == i && s.log).map(|s| (s.left, s.right)).unwrap_or((0.2, 2000.0));
                    let (lo, hi) = (l.min(r), l.max(r));
                    for p in lo.log10().floor() as i32..=hi.log10().ceil() as i32 {
                        for m in 1..10 {
                            let x = m as f64 * 10f64.powi(p);
                            if x > lo * 1.0001 && x < hi * 0.9999 {
                                v(t.left + w * place(x, l, r, true) as f32, if m == 1 { 4.0 } else { 2.0 });
                            }
                        }
                    }
                }
                _ => {}
            }
            if t.grid != Grid::None {
                v(t.left, 6.0);
                v(t.right, 6.0);
            } else {
                v(t.left, 2.0);
                v(t.right, 2.0);
            }
        }
    }

    /// The data of a curve on a scale, as one series for everything that draws it.
    fn series(&mut self, c: &Channel, left: f64, right: f64, log: bool, d: &Depths) -> usize {
        let key = format!("{} {left} {right} {log}", c.name);
        if let Some(i) = self.series.iter().position(|s| s.key == key) {
            return i;
        }
        let mut name = format!("{}-out", c.name.trim());
        let mut k = 2;
        while self.series.iter().any(|s| s.name == name) {
            name = format!("{}_{k}-out", c.name.trim());
            k += 1;
        }
        let gap = c.spacing().max(1e-9) * 3.0;
        let (mut pts, mut runs): (Vec<(i64, i64)>, Vec<(i64, i64)>) = (vec![], vec![]);
        let mut last = None;
        for (x, v) in &c.data {
            let v = v.first().copied().unwrap_or(f32::NAN) as f64;
            if !d.within(*x) || !v.is_finite() || (log && v <= 0.0) {
                if d.within(*x) {
                    last = None;
                }
                continue;
            }
            let y = d.row(*x);
            // positions count from one, as in the files of logging units
            let p = (place(v, left, right, log) * FINE).clamp(-1e9, 1e9).round() as i64 + 1;
            match (runs.last_mut(), last) {
                (Some(r), Some(l)) if x - l <= gap => r.1 = y,
                _ => runs.push((y, y)),
            }
            last = Some(*x);
            pts.push((y, p));
        }
        runs.retain(|r| r.1 > r.0);
        self.series.push(Series { name, key, pts, runs });
        self.series.len() - 1
    }

    fn curve(&mut self, s: &Shown, t: &Track, d: &Depths) {
        if s.c.dim != 1 {
            return;
        }
        let stroke = Stroke { color: c3(s.t.color), width: s.t.width.clamp(1.0, 20.0), dash: dash(s.t.dash) };
        let i = self.series(s.c, s.left, s.right, s.log, d);
        for y in self.series[i].runs.clone() {
            self.ops.push(Op::Curve { series: i, x: (t.left, t.right), y, stroke: stroke.clone(), wrap: s.t.wrap });
        }
    }

    fn shading(&mut self, s: &Shown, shown: &[Shown], t: &Track, d: &Depths, sec: &Section, only: &str) {
        // both bounds on the scales they are drawn on
        let bound = |me: &mut Self, list: &str| -> Option<Result<usize, f32>> {
            match list.trim() {
                "left" => return Some(Err(t.left)),
                "right" => return Some(Err(t.right)),
                _ => {}
            }
            let c = me.find(sec, only, list)?;
            let on = |x: &&Shown| x.t.draw == Draw::Curve && x.c.name == c.name;
            let like = shown.iter().filter(|x| x.track == s.track).find(on).or_else(|| shown.iter().find(on));
            let (l, r, log) = match like {
                Some(x) => (x.left, x.right, x.log),
                None => {
                    let u = trace(c);
                    let (l, r) = if u.left == u.right { limits(c.data.iter().map(|d| d.1[0])) } else { (u.left, u.right) };
                    (l, r, t.grid == Grid::Log && l > 0.0 && r > 0.0)
                }
            };
            Some(Ok(me.series(c, l, r, log, d)))
        };
        let (Some(a), Some(b)) = (bound(self, &s.c.name), bound(self, &s.t.other)) else { return };
        // a fixed border on the left is the left bound
        let (a, b) = if s.t.other.trim() == "left" { (b, a) } else { (a, b) };
        let whole = vec![(d.row(d.top), d.row(d.bottom))];
        let runs = |b: &Result<usize, f32>| b.as_ref().map(|i| self.series[*i].runs.clone()).unwrap_or(whole.clone());
        let (p, q) = (runs(&a), runs(&b));
        let pat = pattern(&s.t.pattern);
        let fill = Fill { color: c3(s.t.color), bg: pat.as_ref().map(|_| Rgb::WHITE), pattern: pat };
        for x in &p {
            for y in &q {
                let r = (x.0.max(y.0), x.1.min(y.1));
                if r.1 > r.0 {
                    self.ops.push(Op::Area { a, b, x: (t.left, t.right), y: r, fill: fill.clone() });
                }
            }
        }
    }

    /// Rows of an array that fall on different rows of the page, and their stretches.
    fn array<'d>(c: &'d Channel, d: &Depths) -> Vec<(i64, &'d Vec<f32>)> {
        let mut out: Vec<(i64, &Vec<f32>)> = vec![];
        for (x, v) in c.data.iter().filter(|x| d.within(x.0)) {
            let y = d.row(*x);
            if out.last().is_none_or(|l| l.0 < y) {
                out.push((y, v));
            }
        }
        out
    }

    fn name_rows(&self, c: &Channel) -> String {
        let n = self.rows.iter().filter(|r| r.name.starts_with(&format!("{}-", c.name)) || r.name.starts_with(&format!("{}_", c.name))).count();
        if n == 0 { format!("{}-out", c.name) } else { format!("{}_{}-out", c.name, n + 1) }
    }

    fn image(&mut self, s: &Shown, t: &Track, d: &Depths) {
        let src = Self::array(s.c, d);
        let Some((first, last)) = src.first().zip(src.last()).map(|(a, b)| (a.0, b.0)) else { return };
        let mut palette = colors(&s.t.palette);
        palette.push(Rgb::WHITE);
        let gap = (s.c.spacing() * d.k * 3.0).max(3.0) as i64;
        let blank = vec![32i16; s.c.dim];
        let mut data: Vec<(i64, Vec<i16>)> = vec![];
        for (i, (y, v)) in src.iter().enumerate() {
            let level = |v: &f32| if v.is_finite() { (place(*v as f64, s.left, s.right, false) * 31.0).round().clamp(0.0, 31.0) as i16 } else { 32 };
            let mut row: Vec<i16> = v.iter().map(level).collect();
            row.resize(s.c.dim, 32);
            data.push((*y, row));
            if src.get(i + 1).is_some_and(|n| n.0 - y > gap) {
                data.push((y + gap / 3, blank.clone()));
            }
        }
        let name = self.name_rows(s.c);
        self.rows.push(Rows { name, n: s.c.dim, palette, data });
        let end = (last + gap / 3).min(d.row(d.bottom));
        self.ops.push(Op::Image { rows: self.rows.len() - 1, x: t.left, w: t.right - t.left, y: (first, end) });
    }

    fn waves(&mut self, s: &Shown, t: &Track, d: &Depths) {
        if s.c.dim < 2 {
            return;
        }
        // one wave for at least every 10 units of paper, as high as three of them
        let mut src = Self::array(s.c, d);
        let mut last = i64::MIN / 2;
        src.retain(|r| {
            let keep = r.0 >= last + 10;
            if keep {
                last = r.0;
            }
            keep
        });
        let Some((first, last)) = src.first().zip(src.last()).map(|(a, b)| (a.0, b.0)) else { return };
        let big = s.left.abs().max(s.right.abs()).max(1e-9);
        let step = if src.len() > 1 { (last - first) as f64 / (src.len() - 1) as f64 } else { 20.0 };
        // the first waves would reach into the heading
        src.retain(|r| r.0 as f64 >= first as f64 + step * 1.5);
        let data = src.iter().map(|(y, v)| (*y, v.iter().map(|v| (if v.is_finite() { *v as f64 / big * step * 1.5 } else { 0.0 }).clamp(-400.0, 400.0).round() as i16).collect())).collect();
        let name = self.name_rows(s.c);
        self.rows.push(Rows { name, n: s.c.dim, palette: vec![], data });
        let stroke = Stroke { color: c3(s.t.color), width: s.t.width.clamp(1.0, 20.0), dash: None };
        self.ops.push(Op::Wave { rows: self.rows.len() - 1, x: (t.left, t.right), y: (first, last + 1), stroke });
    }

    fn tadpole(&mut self, at: (f32, f32), azimuth: f32, good: bool, color: Rgb) {
        let a = azimuth.to_radians();
        let stroke = Stroke { color, width: 2.0, dash: None };
        self.push(Item::Line { a: (at.0 + 7.0 * a.sin(), at.1 - 7.0 * a.cos()), b: (at.0 + 24.0 * a.sin(), at.1 - 24.0 * a.cos()), stroke: stroke.clone() });
        let ring = (0..20).map(|i| { let a = i as f32 * TAU / 20.0; (at.0 + 7.0 * a.cos(), at.1 + 7.0 * a.sin()) }).collect();
        self.push(Item::Polygon { pts: ring, fill: plain(if good { color } else { Rgb::WHITE }), stroke: Some(stroke) });
    }

    fn dips(&mut self, s: &Shown, t: &Track, d: &Depths, sec: &Section, only: &str) {
        let Some(az) = self.find(sec, only, &s.t.other) else {
            self.notes.push(format!("{} needs a channel with the azimuth", s.c.name));
            return;
        };
        self.ops.push(Op::Clip(Some([t.left, d.row(d.top) as f32, t.right + 1.0, d.row(d.bottom) as f32])));
        for (x, v) in s.c.data.iter().filter(|x| d.within(x.0)) {
            let k = az.data.partition_point(|a| a.0 < x - 1e-4);
            let Some(a) = az.data.get(k).filter(|a| (a.0 - x).abs() < 0.02) else { continue };
            let (v, a) = (v[0] as f64, a.1[0]);
            if v.is_finite() && a.is_finite() {
                let px = t.left + (t.right - t.left) * place(v, s.left, s.right, false) as f32;
                self.tadpole((px, d.row(*x) as f32 + 0.5), a, true, c3(s.t.color));
            }
        }
        self.ops.push(Op::Clip(None));
    }
}

/// What a curve is called in full.
fn title(c: &Channel) -> String {
    const NAMES: [(&str, &str); 30] = [
        ("GR", "Gamma Ray"), ("CGR", "Computed Gamma Ray"), ("SP", "Spontaneous Potential"), ("CALI", "Caliper"), ("C2", "Caliper 2"), ("BS", "Bit Size"), ("TENS", "Tension"),
        ("AHT90", "Deep Resistivity"), ("AHT60", "60 Inch Resistivity"), ("AHT30", "Medium Resistivity"), ("AHT20", "20 Inch Resistivity"), ("AHT10", "Shallow Resistivity"),
        ("RXOZ", "Flushed Zone Resistivity"), ("RHOZ", "Formation Density"), ("NPHI", "Neutron Porosity"), ("PEFZ", "Photoelectric Factor"), ("HDRA", "Density Correction"),
        ("DTCO", "Delta-T Compressional"), ("DTSM", "Delta-T Shear"), ("DPHZ", "Density Porosity"), ("PHIE", "Effective Porosity"), ("PHIT", "Total Porosity"), ("SW", "Water Saturation"),
        ("VCL", "Volume of Clay"), ("KINT", "Permeability"), ("POTA", "Potassium"), ("THOR", "Thorium"), ("URAN", "Uranium"), ("CBL", "CBL Amplitude"), ("DEVI", "Hole Deviation"),
    ];
    let d = c.desc.trim();
    if !d.is_empty() && d.len() < 48 && !d.eq_ignore_ascii_case(&c.name) && !d.contains("no scale") {
        // "Gamma Ray (GR)" already holds the name
        return d.strip_suffix(&format!("({})", c.name)).unwrap_or(d).trim().to_string();
    }
    known(&c.name).and_then(|u| names(u.names).next()).and_then(|n| NAMES.iter().find(|k| k.0 == n)).map(|k| k.1.to_string()).unwrap_or_default()
}

// --- tables, graphs, pictures -----------------------------------------------------------------

impl Page<'_> {
    fn table(&mut self, t: &Table) {
        let y0 = self.y + 6.0;
        let mut y = y0;
        let ttl = self.plan.fill(&t.title);
        if !ttl.trim().is_empty() {
            self.mid(B, 39.0, 825.0, y + 50.0, &ttl);
            y += 76.0;
        }
        let split = |s: &str| -> Vec<String> { s.split('|').map(|c| c.trim().to_string()).collect() };
        let text = self.plan.fill(&t.rows);
        let rows: Vec<Vec<String>> = text.lines().map(split).collect();
        let head = split(&self.plan.fill(&t.head));
        let has_head = head.iter().any(|h| !h.is_empty());
        let n = rows.iter().map(Vec::len).max().unwrap_or(1).max(if has_head { head.len() } else { 1 });
        // columns as wide as their texts, spread over the page
        let mut w = vec![40.0f32; n];
        for (i, h) in head.iter().enumerate().take(n) {
            w[i] = w[i].max(self.width(B, 32.0, h));
        }
        for r in rows.iter().filter(|r| r.len() > 1) {
            for (i, c) in r.iter().enumerate() {
                w[i] = w[i].max(self.width(B, 26.0, c));
            }
        }
        let sum: f32 = w.iter().sum();
        let room = 1590.0 - 20.0 * n as f32;
        let k = if sum > room { room / sum } else { 1.0 };
        let spare = ((room - sum * k) / n as f32).max(0.0) + 20.0;
        let mut x = vec![30.0f32];
        for w in &w {
            x.push(x.last().unwrap() + w * k + spare);
        }
        let numeric: Vec<bool> = (0..n)
            .map(|i| {
                let v: Vec<&String> = rows.iter().filter(|r| r.len() > 1).filter_map(|r| r.get(i)).filter(|c| !c.is_empty()).collect();
                v.iter().filter(|c| c.parse::<f64>().is_ok()).count() * 2 > v.len().max(1)
            })
            .collect();
        let put = |s: &mut Self, i: usize, y: f32, size: f32, t: &str| {
            let t = s.cut(B, size, t, w[i] * k + spare - 8.0);
            if numeric[i] { s.write(B, size, x[i] + w[i] * k, y, Align::Right, &t, Rgb::BLACK) } else { s.say(B, size, x[i], y, &t) }
        };
        let lines_from = y;
        if has_head {
            for (i, h) in head.iter().enumerate().take(n) {
                put(self, i, y + 34.0, 32.0, h);
            }
            y += 52.0;
            if t.lines {
                self.line(4.0, y, 1651.0, y, 2.0);
            }
        }
        let step = if t.lines { 34.0 } else { ROW };
        for r in &rows {
            if r.len() == 1 && !r[0].is_empty() && n > 1 {
                self.say(B, 26.0, x[0] + if t.lines { 0.0 } else { 100.0 }, y + 23.0, &r[0]);
            } else {
                for (i, c) in r.iter().enumerate() {
                    put(self, i, y + if t.lines { 25.0 } else { 21.0 }, 26.0, c);
                }
            }
            y += step;
            if t.lines {
                self.line(4.0, y, 1651.0, y, 1.0);
            }
        }
        if t.lines {
            for x in &x[1..n] {
                self.line((x - 12.0).round(), lines_from, (x - 12.0).round(), y, 1.0);
            }
            self.line(4.0, lines_from, 1651.0, lines_from, 2.0);
        } else {
            y += 14.0;
        }
        for (a, b, c, d) in [(4.0, y0, 1651.0, y0), (4.0, y, 1651.0, y), (4.0, y0, 4.0, y), (1650.0, y0, 1650.0, y)] {
            self.line(a, b, c, d, 3.0);
        }
        self.y = y;
    }

    fn comment(&mut self, c: &Comment) {
        let y0 = self.y + 6.0;
        let mut y = y0;
        let t = self.plan.fill(&c.title);
        if !t.trim().is_empty() {
            self.mid(B, 39.0, 825.0, y + 50.0, &t);
            y += 72.0;
        }
        let text = self.plan.fill(&c.text);
        for l in self.wrap(N, 28.0, &text, 1560.0) {
            self.say(N, 28.0, 40.0, y + 28.0, &l);
            y += 33.0;
        }
        y += 18.0;
        if c.boxed {
            for (a, b, c, d) in [(4.0, y0, 1651.0, y0), (4.0, y, 1651.0, y), (4.0, y0, 4.0, y), (1650.0, y0, 1650.0, y)] {
                self.line(a, b, c, d, 3.0);
            }
        }
        self.y = y;
    }

    fn picture(&mut self, p: &Picture) {
        let mut y = self.y + 8.0;
        let t = self.plan.fill(&p.title);
        if !t.trim().is_empty() {
            self.mid(B, 39.0, 825.0, y + 50.0, &t);
            y += 70.0;
        }
        match Pixmap::decode_png(&p.png) {
            Ok(pm) => {
                let w = if p.width > 0.0 { p.width } else { pm.width() as f32 }.clamp(8.0, 1640.0);
                let h = w * pm.height() as f32 / pm.width() as f32;
                self.raster(&pm, ((WIDTH - w) / 2.0).round(), y, w, h);
                y += h;
            }
            Err(_) if p.png.is_empty() => self.notes.push("no picture chosen yet".into()),
            Err(e) => self.notes.push(format!("the picture can't be read: {e}")),
        }
        self.y = y + 10.0;
    }

    fn copied(&mut self, c: &Copied) {
        if c.pds.is_empty() {
            self.notes.push("no log chosen yet".into());
            return;
        }
        match crate::load(&c.pds, self.fonts) {
            Ok(s) => {
                let dy = self.y.round();
                for p in &s.items {
                    let Placed { item, clip, .. } = p;
                    let mut item = item.clone();
                    shift(&mut item, dy);
                    self.ops.push(Op::Clip(clip.map(|c| [c[0], (c[1] + dy).max(dy), c[2], (c[3] + dy).min(dy + s.height)])));
                    self.push(item);
                }
                self.ops.push(Op::Clip(None));
                self.y = dy + s.height;
            }
            Err(e) => self.notes.push(format!("the copied part can't be read: {e}")),
        }
    }

    fn graph(&mut self, g: &Graph) {
        let y0 = self.y + 8.0;
        let t = self.plan.fill(&g.title);
        self.mid(B, 39.0, 825.0, y0 + 46.0, &t);
        let (w, h) = (g.width.clamp(200.0, 1440.0).round(), g.height.clamp(200.0, 4000.0).round());
        let (x0, top) = (((WIDTH - w) / 2.0 + 40.0).round(), y0 + 74.0);
        // the points: channels against each other, or typed in
        let mut pts: Vec<(f64, f64)> = vec![];
        let (mut nx, mut ny) = (g.x.channel.clone(), g.y.channel.clone());
        let single = matches!(g.plot, Plot::Histogram | Plot::Rose);
        if !g.values.trim().is_empty() {
            for l in g.values.lines() {
                let v: Vec<f64> = l.split(['|', ',', '\t', ' ', ';']).filter_map(|v| v.trim().parse().ok()).collect();
                match v[..] {
                    [a, b, ..] => pts.push((a, b)),
                    [a] if single => pts.push((a, 0.0)),
                    _ => {}
                }
            }
        } else {
            let wants: Vec<&str> = if single { vec![g.x.channel.as_str()] } else { vec![g.x.channel.as_str(), g.y.channel.as_str()] };
            let sec = self.source(&g.data, &wants);
            let cx = sec.and_then(|s| self.find(s, &g.data, &g.x.channel));
            let cy = sec.and_then(|s| self.find(s, &g.data, &g.y.channel));
            let name = |c: &Channel| if c.unit.trim().is_empty() { c.name.clone() } else { format!("{} ({})", c.name, c.unit.trim()) };
            nx = cx.map(name).unwrap_or(nx);
            ny = cy.map(name).unwrap_or(ny);
            let range = |d: f64| g.top.is_none_or(|t| d >= t) && g.bottom.is_none_or(|b| d <= b);
            match (cx, cy) {
                (Some(a), _) if single => pts = a.data.iter().filter(|d| range(d.0)).map(|d| (d.1[0] as f64, 0.0)).collect(),
                (Some(a), Some(b)) => {
                    let step = b.spacing().max(1e-9);
                    pts = a.data.iter().filter(|d| range(d.0)).filter_map(|d| Some((d.1[0] as f64, b.value(d.0, step, step)?[0] as f64))).collect();
                }
                _ if sec.is_some() => self.notes.push(format!("the data has no {}", if cx.is_none() { &g.x.channel } else { &g.y.channel })),
                _ => {}
            }
        }
        pts.retain(|p| p.0.is_finite() && p.1.is_finite());
        let axis = |a: &Axis, v: Vec<f32>| if a.from != a.to { (a.from, a.to) } else { limits(v.into_iter()) };
        let color = c3(g.color);
        if g.plot == Plot::Rose {
            let r = w.min(h) / 2.0 - 30.0;
            let c = (825.0, top + r + 30.0);
            let mut n = [0usize; 36];
            pts.iter().for_each(|p| n[(p.0.rem_euclid(360.0) / 10.0) as usize % 36] += 1);
            let most = *n.iter().max().unwrap_or(&1) as f32;
            let at = |r: f32, deg: f32| (c.0 + r * deg.to_radians().sin(), c.1 - r * deg.to_radians().cos());
            for (i, n) in n.iter().enumerate().filter(|n| *n.1 > 0) {
                let q = r * (*n as f32 / most.max(1.0)).sqrt();
                let mut p = vec![c];
                p.extend((0..=4).map(|k| at(q, i as f32 * 10.0 + k as f32 * 2.5)));
                self.push(Item::Polygon { pts: p, fill: plain(color), stroke: Some(black(1.0)) });
            }
            for k in [0.5, 1.0] {
                self.push(Item::Polygon { pts: (0..72).map(|i| at(r * k, i as f32 * 5.0)).collect(), fill: None, stroke: Some(black(if k == 1.0 { 2.0 } else { 1.0 })) });
            }
            for (deg, s) in [(0.0, "N"), (90.0, "E"), (180.0, "S"), (270.0, "W")] {
                let (p, q) = (at(r, deg), at(r + 18.0, deg));
                self.push(Item::Line { a: c, b: p, stroke: black(1.0) });
                self.mid(B, 26.0, q.0, q.1 + 9.0, s);
            }
            self.mid(N, 26.0, 825.0, c.1 + r + 64.0, &format!("{nx}   {} samples", pts.len()));
            self.y = c.1 + r + 80.0;
            return;
        }
        let x = axis(&g.x, pts.iter().map(|p| p.0 as f32).collect());
        let log_x = g.x.log && x.0 > 0.0 && x.1 > 0.0;
        let bins = 30;
        let mut bars = vec![0usize; bins];
        if g.plot == Plot::Histogram {
            for p in &pts {
                let k = place(p.0, x.0, x.1, log_x) * bins as f64;
                if k >= 0.0 && k < bins as f64 {
                    bars[k as usize] += 1;
                }
            }
            ny = "Samples".into();
        }
        let y = if g.plot == Plot::Histogram { (0.0, (*bars.iter().max().unwrap_or(&1)).max(1) as f64 * 1.05) } else { axis(&g.y, pts.iter().map(|p| p.1 as f32).collect()) };
        let log_y = g.y.log && y.0 > 0.0 && y.1 > 0.0 && g.plot != Plot::Histogram;
        let bottom = top + h;
        self.boxed(x0, top, w, h, Rgb::WHITE, 2.0);
        let ticks = |a: (f64, f64), log: bool| -> Vec<(f64, bool)> {
            let (lo, hi) = (a.0.min(a.1), a.0.max(a.1));
            if log {
                let p = lo.log10().floor() as i32..=hi.log10().ceil() as i32;
                return p.flat_map(|p| (1..10).map(move |m| (m as f64 * 10f64.powi(p), m == 1))).filter(|t| t.0 >= lo * 0.9999 && t.0 <= hi * 1.0001).collect();
            }
            let s = nice((hi - lo) / 10.0);
            ((lo / s - 1e-6).ceil() as i64..=(hi / s + 1e-6).floor() as i64).map(|k| (k as f64 * s, true)).collect()
        };
        for (v, named) in ticks(x, log_x) {
            let p = (x0 + w * place(v, x.0, x.1, log_x) as f32).round();
            self.line(p, top, p, bottom, 1.0);
            if named {
                self.mid(N, 24.0, p, bottom + 30.0, &short(v));
            }
        }
        for (v, named) in ticks(y, log_y) {
            let p = (bottom - h * place(v, y.0, y.1, log_y) as f32).round();
            self.line(x0, p, x0 + w, p, 1.0);
            if named {
                self.write(N, 24.0, x0 - 10.0, p + 8.0, Align::Right, &short(v), Rgb::BLACK);
            }
        }
        self.mid(B, 28.0, x0 + w / 2.0, bottom + 68.0, &nx);
        let len = self.width(B, 28.0, &ny);
        let mut name = text_item(self.fonts, B, 28.0, x0 - 110.0, (top + h / 2.0 + len / 2.0).round() + 0.5, &ny, Rgb::BLACK);
        if let Item::Text { angle, .. } = &mut name {
            *angle = FRAC_PI_2;
        }
        self.push(name);
        self.ops.push(Op::Clip(Some([x0, top, x0 + w, bottom])));
        let to = |p: &(f64, f64)| (x0 + w * place(p.0, x.0, x.1, log_x) as f32, bottom - h * place(p.1, y.0, y.1, log_y) as f32);
        match g.plot {
            Plot::Histogram => {
                for (i, n) in bars.iter().enumerate().filter(|b| *b.1 > 0) {
                    let (a, b) = ((x0 + w * i as f32 / bins as f32).round(), (x0 + w * (i + 1) as f32 / bins as f32).round());
                    let t = (bottom - h * place(*n as f64, y.0, y.1, false) as f32).round();
                    self.boxed(a, t, b - a, bottom - t, color, 1.0);
                }
            }
            Plot::Lines => {
                let pts: Vec<_> = pts.iter().map(to).collect();
                if pts.len() > 1 {
                    self.push(Item::Polyline { pts, stroke: Stroke { color, width: 3.0, dash: None }, clip_x: (x0, x0 + w) });
                }
            }
            _ => {
                // points in the same place are drawn once
                let mut seen = std::collections::HashSet::new();
                for p in pts.iter().map(to) {
                    let (a, b) = (p.0.round(), p.1.round());
                    if a >= x0 && a <= x0 + w && b >= top && b <= bottom && seen.insert((a as i32 / 2, b as i32 / 2)) {
                        self.solid(a - 2.0, b - 2.0, 5.0, 5.0, color);
                    }
                }
            }
        }
        self.ops.push(Op::Clip(None));
        self.y = bottom + 90.0;
    }
}

/// Move an item down the page.
fn shift(i: &mut Item, dy: f32) {
    match i {
        Item::Line { a, b, .. } => {
            a.1 += dy;
            b.1 += dy;
        }
        Item::Polyline { pts, .. } | Item::Polygon { pts, .. } => pts.iter_mut().for_each(|p| p.1 += dy),
        Item::Rect { y, .. } | Item::Image { y, .. } => *y += dy,
        Item::Text { base, .. } => *base += dy,
    }
}
