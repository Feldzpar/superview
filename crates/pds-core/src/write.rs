//! Writing PDS: a cropped log is drawn again as a flat PDS file, and annotations are added to a
//! log as a block of ordinary drawing commands in a context of their own (as PDSView does), so
//! that any PDS program shows them.

use std::collections::HashMap;

use crate::font::{FontLibrary, ORU};
use crate::opcodes::OPCODES;
use crate::scene::{Fill, Item, Pattern, Placed, Rgb, Scene, Stroke};
use crate::stream::{Reader, Token};

const BEGIN: &str = "@SVANNOT-BEGIN";
const LINE: &str = "@SVANNOT ";
const END: &str = "@SVANNOT-END";

pub(crate) fn int(v: i64) -> Token {
    Token::Int(v)
}
pub(crate) fn text(s: &str) -> Token {
    // Windows-1252 text, one byte per character
    Token::Str(s.chars().map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).collect())
}
pub(crate) fn ints(v: &[i64]) -> Token {
    Token::List(v.iter().map(|&x| Token::Int(x)).collect())
}
pub(crate) fn rgb(c: Rgb) -> Token {
    ints(&[c.0 as i64, c.1 as i64, c.2 as i64])
}

fn put(b: &mut Vec<u8>, t: &Token) {
    match t {
        Token::Int(v) if (-15..=15).contains(v) => b.push((v + 0xef) as u8),
        Token::Int(v) => {
            let n = (1..4usize).find(|n| (-(1i64 << (8 * n - 1))..1i64 << (8 * n - 1)).contains(v)).unwrap_or(4);
            b.push(0x8f + n as u8);
            b.extend(&(*v as i32).to_be_bytes()[4 - n..]);
        }
        Token::Str(s) => {
            match s.len() {
                n @ 1..=8 => b.push(0x97 + n as u8),
                n @ 0..=255 => b.extend([0x84, n as u8]),
                n => {
                    b.push(0x85);
                    b.extend((n.min(65535) as u16).to_be_bytes());
                }
            }
            b.extend(&s[..s.len().min(65535)]);
        }
        Token::List(v) => {
            if v.len() < 128 {
                b.extend([0x82, v.len() as u8]);
            } else {
                b.push(0x83);
                b.extend((v.len() as u16).to_be_bytes());
            }
            v.iter().for_each(|t| put(b, t));
        }
        _ => b.push(0xff),
    }
}

/// Appends commands to a PDS stream and keeps track of the pens and fonts already defined.
pub(crate) struct Writer<'f> {
    pub(crate) b: Vec<u8>,
    pub(crate) ops: HashMap<&'static str, u16>,
    pub(crate) fonts: &'f mut FontLibrary,
    /// What each kind of definition is called in this file, and what is selected now.
    pub(crate) defs: HashMap<String, String>,
    pub(crate) now: HashMap<&'static str, String>,
    /// Height of an up plot (its rows are counted from the bottom), None = down plot.
    pub(crate) up: Option<f32>,
    pub(crate) y0: f32,
    pub(crate) layer: i64,
}

impl<'f> Writer<'f> {
    pub(crate) fn new(fonts: &'f mut FontLibrary) -> Self {
        let ops = OPCODES.iter().map(|o| (o.1, o.0)).collect();
        Writer { b: vec![], ops, fonts, defs: HashMap::new(), now: HashMap::new(), up: None, y0: 0.0, layer: 0 }
    }

    pub(crate) fn cmd(&mut self, name: &str, args: &[Token]) {
        let c = self.ops[name];
        match c {
            0..=0x7f => self.b.push(c as u8),
            0x80..=0xff => self.b.extend([1, (c - 0x80) as u8]),
            _ => {
                self.b.push(2);
                self.b.extend(c.to_be_bytes());
            }
        }
        args.iter().for_each(|a| put(&mut self.b, a));
    }

    /// Select `value` with `set` if it is not selected already.
    pub(crate) fn set(&mut self, set: &'static str, value: &str, arg: Token) {
        if self.now.get(set).map(String::as_str) != Some(value) {
            self.now.insert(set, value.to_string());
            self.cmd(set, &[arg]);
        }
    }

    /// The name given to a definition; `true` the first time it is asked for.
    pub(crate) fn named(&mut self, kind: &str, key: String) -> (String, bool) {
        let n = self.defs.len();
        let mut new = false;
        let name = self
            .defs
            .entry(format!("{kind}{key}"))
            .or_insert_with(|| {
                new = true;
                format!("SV{kind}{n}")
            })
            .clone();
        (name, new)
    }

    /// Finished page to file coordinates: elements sit half a unit below their row.
    fn pt(&self, p: (f32, f32)) -> (i64, i64) {
        let v = match self.up {
            Some(h) => h - p.1 + 0.5 - self.y0,
            None => p.1 - self.y0 - 0.5,
        };
        (p.0.round() as i64, v.round() as i64)
    }

    fn pos(&mut self, x: i64, v: i64) {
        self.cmd("SetPosAbs", &[int(x), int(v)]);
    }

    fn color(&mut self, c: Rgb) {
        self.set("SetColorMix", &format!("{c:?}"), rgb(c));
    }

    pub(crate) fn pen(&mut self, s: &Stroke) {
        self.color(s.color);
        let w = s.width.round().max(1.0) as i64;
        let (tip, new) = self.named("T", w.to_string());
        if new {
            self.cmd("DefRectTip", &[text(&tip), int(w), int(w)]);
        }
        self.set("SetPenTip", &tip, text(&tip));
        let dash: Vec<i64> = s.dash.as_ref().map(|d| d.iter().map(|v| v.round() as i64).collect()).unwrap_or(vec![99999, 0]);
        let (tex, new) = self.named("L", format!("{dash:?}"));
        if new {
            self.cmd("DefLineTexture", &[text(&tex), ints(&dash)]);
        }
        self.set("SetLineTexture", &tex, text(&tex));
    }

    pub(crate) fn pattern(&mut self, p: Option<&Pattern>) {
        let solid = Pattern { w: 32, h: 1, rows: vec![u32::MAX].into() };
        let p = p.unwrap_or(&solid);
        // the reader lays patterns from the page origin, one row down and 15 bits to the right
        let (w, n) = (p.w.clamp(1, 32), p.h.max(1));
        let y0 = self.y0.round() as u32;
        let rows: Vec<i64> = (0..n)
            .map(|k| {
                let r = p.rows[((k + 1 + y0) % n) as usize] >> (32 - w);
                let d = 15 % w;
                let r = if d == 0 { r } else { (r << d | r >> (w - d)) & (u32::MAX >> (32 - w)) };
                (r << (32 - w)) as i32 as i64
            })
            .collect();
        // other programs draw only patterns that are 32 bits wide, and at least 8 rows high
        let (mut w, mut rows) = (w, rows);
        if 32 % w == 0 {
            let wide = |r: &i64| (0..32 / w).fold(0u32, |v, k| v | (*r as u32) >> (k * w)) as i32 as i64;
            rows = rows.iter().map(wide).collect();
            w = 32;
        }
        while rows.len() < 8 {
            rows.extend_from_within(..);
        }
        let n = rows.len();
        let (name, new) = self.named("P", format!("{w} {rows:?}"));
        if new {
            self.cmd("DefPattern", &[text(&name), int(n as i64), int(w as i64), ints(&rows)]);
        }
        self.set("SetPattern", &name, text(&name));
    }

    /// Fill a shape: `draw` writes the command for one colour.
    fn fill(&mut self, f: &Fill, draw: &dyn Fn(&mut Self, Rgb)) {
        if let (Some(bg), Some(_)) = (f.bg, &f.pattern) {
            self.pattern(None);
            draw(self, bg);
        }
        self.pattern(f.pattern.as_ref());
        draw(self, f.color);
    }

    fn path(&mut self, cmd: &str, color: Option<Rgb>, pts: &[(i64, i64)], close: bool) {
        let Some((first, rest)) = pts.split_first() else { return };
        self.pos(first.0, first.1);
        let mut a = vec![int(self.layer)];
        a.extend(color.map(rgb));
        self.cmd(cmd, &a);
        for &(x, v) in rest {
            self.cmd("AddVertexAbs", &[int(x), int(v)]);
        }
        self.cmd(if close { "BoundaryEnd" } else { "EndPolyline" }, &[]);
    }

    pub(crate) fn item(&mut self, item: &Item) {
        match item {
            Item::Line { a, b, stroke } => {
                self.pen(stroke);
                // both end pixels are drawn, so a line is one pixel shorter in the file
                let (mut a, mut b) = (*a, *b);
                if a.1 == b.1 {
                    if a.0 > b.0 { a.0 -= 1.0 } else { b.0 -= 1.0 }
                } else if a.0 == b.0 {
                    let d = if a.1 > b.1 { -0.5 } else { 0.5 };
                    a.1 += d;
                    b.1 -= d;
                }
                let (mut a, mut b) = (self.pt(a), self.pt(b));
                // the reader lifts these by one row
                if self.up.is_none() && a.1 == b.1 && stroke.width.round() as i64 % 2 == 0 {
                    a.1 += 1;
                    b.1 += 1;
                }
                self.pos(a.0, a.1);
                let l = int(self.layer);
                self.cmd("DrawLineAbs", &[l, int(b.0), int(b.1)]);
            }
            Item::Polyline { pts, stroke, .. } => {
                self.pen(stroke);
                let mut p: Vec<_> = pts.iter().map(|&p| self.pt(p)).collect();
                p.dedup();
                if p.len() == 1 {
                    p.push(p[0]);
                }
                self.path("DrawBoundary", None, &p, false);
            }
            Item::Polygon { pts, fill, stroke } => {
                let p: Vec<_> = pts.iter().map(|&p| self.pt(p)).collect();
                if let Some(f) = fill {
                    self.fill(f, &|w, c| w.path("FillBoundary", Some(c), &p, true));
                }
                if let Some(s) = stroke {
                    self.pen(s);
                    self.path("DrawBoundary", None, &p, true);
                }
            }
            Item::Rect { x, y, w, h, fill: Some(f), stroke: None } => {
                // whole pixels, of which the last column and row are drawn as well
                let (x0, x1) = (x.round() as i64, (x + w).round() as i64);
                let (r0, r1) = (y.round() as i64, (y + h).round() as i64);
                let v = match self.up {
                    Some(up) => up.round() as i64 - r1 + 1 - self.y0 as i64,
                    None => r0 - self.y0 as i64,
                };
                self.pos(x0, v);
                let a = [int(self.layer), int((x1 - x0 - 1).max(0)), int((r1 - r0 - 1).max(0))];
                self.fill(f, &|w, c| w.cmd("FillRect", &[a[0].clone(), a[1].clone(), a[2].clone(), rgb(c)]));
            }
            Item::Rect { x, y, w, h, fill, stroke } => {
                // a box with an even edge sits one row higher in the reader
                let lift = self.up.is_none() && stroke.as_ref().is_some_and(|s| s.width.round() as i64 % 2 == 0);
                let k = if lift { 1.0 } else { 0.0 };
                let (a, b) = (self.pt((*x, y + k)), self.pt((x + w, y + h + k)));
                let (rx, rv, rw, rh) = (a.0, a.1.min(b.1), b.0 - a.0, (b.1 - a.1).abs());
                let l = int(self.layer);
                self.pos(rx, rv);
                if let Some(f) = fill {
                    self.fill(f, &|w, c| w.cmd("FillRect", &[l.clone(), int(rw), int(rh), rgb(c)]));
                }
                if let Some(s) = stroke {
                    self.pen(s);
                    self.cmd("DrawRect", &[l, int(rw), int(rh)]);
                }
            }
            Item::Image { x, y, w, h, pixmap } => self.image((*x, *y, *w, *h), pixmap),
            Item::Text { font, x, base, angle, scale, wide, glyphs, color, text } => {
                self.text(font, (*x, *base), *angle, *scale, *wide, glyphs, *color, text)
            }
        }
    }

    /// Rasters become rows of small boxes.
    fn image(&mut self, (x, y, w, h): (f32, f32, f32, f32), pm: &tiny_skia::Pixmap) {
        let (pw, ph) = (pm.width() as usize, pm.height() as usize);
        let px = pm.pixels();
        let mut r = 0;
        while r < ph {
            let row = &px[r * pw..(r + 1) * pw];
            let mut e = r + 1;
            while e < ph && px[e * pw..(e + 1) * pw] == *row {
                e += 1;
            }
            let at = |k: usize| y + k as f32 * h / ph as f32;
            let col = |k: usize| x + k as f32 * w / pw as f32;
            let mut c = 0;
            while c < pw {
                let (p, a) = (row[c], c);
                while c < pw && row[c] == p {
                    c += 1;
                }
                if p.alpha() > 0 {
                    let fill = Some(Fill { color: Rgb(p.red(), p.green(), p.blue()), bg: None, pattern: None });
                    self.item(&Item::Rect { x: col(a), y: at(r), w: col(c) - col(a), h: at(e) - at(r), fill, stroke: None });
                }
            }
            r = e;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, font: &str, at: (f32, f32), angle: f32, scale: f32, wide: f32, glyphs: &[(u16, f32)], color: Rgb, txt: &str) {
        let Some(&(last, end)) = glyphs.last() else { return };
        let em = scale * ORU;
        let class = if wide > 1.1 { ("W", 1.2) } else if wide < 0.9 { ("C", 0.8) } else { ("", 1.0f32) };
        // SelectFont gives a whole-pixel em of 1.3 times the size; sizes are whole numbers,
        // positive in page units or negative in points
        let mut adv = 0.0;
        if let Some(f) = self.fonts.get(font) {
            adv = txt.chars().map(|c| if f.has(c as u16) { c as u16 } else { 32 }).map(|c| f.advance(c).unwrap_or(0) as f32).sum::<f32>();
            adv -= f.advance(last).unwrap_or(0) as f32;
        }
        let trailing = txt.ends_with(' ');
        let units = |s: i64| if s < 0 { -s as f32 * 200.0 / 72.0 } else { s as f32 };
        let off = |s: i64| if trailing { 0.0 } else { (adv * units(s) * 1.3 / ORU * class.1 - end).abs() };
        let cost = |s: i64| ((units(s) * 1.3).floor() - em.floor()).abs() * 3.0 + off(s);
        let guess = (em / 1.3).round() as i64;
        let pts = (em / 1.3 * 0.36).round() as i64;
        let size = (guess - 2..=guess + 2).chain(-pts - 1..=-pts + 1).filter(|s| *s != 0 && *s > -90).min_by(|a, b| cost(*a).total_cmp(&cost(*b))).unwrap_or(10);
        let known = font.len() >= 4;
        // text squeezed or stretched by its context has no matching font: draw the letters
        if !known || (wide - class.1).abs() > 0.06 || (units(size) * 1.3 - em).abs() > 2.5 {
            return self.outlines(font, at, angle, scale, wide, glyphs, color);
        }
        let (fam, rest) = font.split_at(3);
        let (pitch, rest) = if rest.len() > 1 && rest.starts_with('F') { (-2, &rest[1..]) } else { (-1, rest) };
        let deg = (angle.to_degrees().round() as i64).rem_euclid(360);
        let n = self.defs.keys().filter(|k| k.starts_with("F ")).count() as i64 + 1;
        let key = format!("F {font} {size} {deg} {}", class.0);
        let id = match self.defs.get(&key).and_then(|s| s.parse::<i64>().ok()) {
            Some(id) => id,
            // font numbers go up to 99
            None => {
                let id = (n - 1) % 99 + 1;
                if n > 99 {
                    self.defs.retain(|k, v| !(k.starts_with("F ") && *v == id.to_string()));
                    self.defs.insert(format!("F used {n}"), "0".into());
                }
                self.defs.insert(key, id.to_string());
                let style = format!("{rest}{}", class.0);
                self.cmd("SelectFont", &[text(fam), int(size), int(deg), int(deg), int(pitch), text(&style), int(0), int(id)]);
                self.now.remove("SetFont");
                id
            }
        };
        self.set("SetFont", &id.to_string(), int(id));
        self.color(color);
        let l = int(self.layer);
        let piece = |w: &mut Self, along: f32, t: &str| {
            let (x, y) = (at.0 + along * angle.cos(), at.1 - along * angle.sin());
            let lift = if w.up.is_some() { 0.0 } else { 0.75 * angle.cos().abs() + 0.5 * (1.0 - angle.cos().abs()) };
            let (x, v) = w.pt((x, y + lift));
            w.pos(x, v);
            w.cmd("TextRel", &[l.clone(), int(0), int(0), text(t)]);
        };
        if off(size) < 1.5 {
            piece(self, 0.0, txt);
        } else {
            for &(c, along) in glyphs {
                piece(self, along, &char::from_u32(c as u32).unwrap_or(' ').to_string());
            }
        }
    }

    /// Letters as filled shapes.
    #[allow(clippy::too_many_arguments)]
    fn outlines(&mut self, font: &str, at: (f32, f32), angle: f32, scale: f32, wide: f32, glyphs: &[(u16, f32)], color: Rgb) {
        let (c, s) = (angle.cos(), angle.sin());
        for &(ch, adv) in glyphs {
            let Some(path) = self.fonts.get(font).and_then(|f| f.glyph_path(ch)) else { continue };
            let mut all: Vec<(i64, i64)> = vec![];
            let mut home = None;
            for pts in contours(&path) {
                let mut q: Vec<_> = pts
                    .iter()
                    .map(|&(x, y)| {
                        let (gx, gy) = (x * scale * wide + adv, y * scale);
                        self.pt((at.0 + gx * c + gy * s, at.1 - gx * s + gy * c + 0.5))
                    })
                    .collect();
                q.push(q[0]);
                // contours joined by lines there and back, which enclose nothing
                let h = *home.get_or_insert(q[0]);
                all.extend(q);
                all.push(h);
            }
            self.pattern(None);
            self.path("FillBoundary", Some(color), &all, true);
        }
    }

    fn items(&mut self, items: &[Placed], page: Option<[f32; 4]>) {
        let n = items.len().max(1) as i64;
        // drawing is ordered by its layer number, so clipped items can come last, in groups
        let mut groups: Vec<(Option<[i64; 4]>, Vec<usize>)> = vec![(None, vec![])];
        let mut index: HashMap<Option<[i64; 4]>, usize> = HashMap::from([(None, 0)]);
        for (i, it) in items.iter().enumerate() {
            let mut clip = it.clip;
            if let Item::Polyline { clip_x, .. } = &it.item {
                if it.item.bbox()[0] > it.bbox[0] || clip_x.0 > -1e6 || clip_x.1 < 1e6 {
                    let c = clip.unwrap_or([-1e9, -1e9, 1e9, 1e9]);
                    clip = Some([c[0].max(clip_x.0), c[1], c[2].min(clip_x.1), c[3]]);
                }
            }
            if let Some(p) = page {
                if it.bbox[3] < p[1] || it.bbox[1] > p[3] {
                    continue;
                }
                if it.bbox[1] < p[1] || it.bbox[3] > p[3] || clip.is_some() {
                    let c = clip.unwrap_or(p);
                    clip = Some([c[0].max(p[0]), c[1].max(p[1]), c[2].min(p[2]), c[3].min(p[3])]);
                }
            }
            let key = clip.map(|c| {
                let (a, b) = (self.pt((c[0], c[1])), self.pt((c[2], c[3])));
                [a.0, a.1.min(b.1), b.0, a.1.max(b.1)]
            });
            if key.is_some_and(|k| k[0] > k[2] || k[1] > k[3]) {
                continue;
            }
            let g = *index.entry(key).or_insert_with(|| {
                groups.push((key, vec![]));
                groups.len() - 1
            });
            groups[g].1.push(i);
        }
        for (clip, list) in groups {
            if let Some(c) = clip {
                self.cmd("SetHClip", &[int(c[0]), int(c[2])]);
                self.cmd("SetVClip", &[int(c[1]), int(c[3])]);
            }
            for i in list {
                self.layer = if n < 0x7fff0 { i as i64 + 1 } else { i as i64 * 0x7fff0 / n + 1 };
                self.item(&items[i].item);
            }
        }
    }
}

/// Glyph outline as straight-sided contours.
fn contours(path: &tiny_skia::Path) -> Vec<Vec<(f32, f32)>> {
    use tiny_skia::PathSegment::*;
    let mut out: Vec<Vec<(f32, f32)>> = vec![];
    for s in path.segments() {
        let from = out.last().and_then(|c| c.last()).copied().unwrap_or((0.0, 0.0));
        let mut curve = |f: &dyn Fn(f32) -> (f32, f32)| {
            if let Some(c) = out.last_mut() {
                c.extend((1..=6).map(|k| f(k as f32 / 6.0)));
            }
        };
        match s {
            MoveTo(p) => out.push(vec![(p.x, p.y)]),
            LineTo(p) => curve(&|t| if t == 1.0 { (p.x, p.y) } else { from }),
            QuadTo(a, p) => curve(&|t| {
                let u = 1.0 - t;
                (u * u * from.0 + 2.0 * u * t * a.x + t * t * p.x, u * u * from.1 + 2.0 * u * t * a.y + t * t * p.y)
            }),
            CubicTo(a, b, p) => curve(&|t| {
                let u = 1.0 - t;
                let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                (k[0] * from.0 + k[1] * a.x + k[2] * b.x + k[3] * p.x, k[0] * from.1 + k[1] * a.y + k[2] * b.y + k[3] * p.y)
            }),
            Close => {}
        }
    }
    out.iter_mut().for_each(|c| c.dedup());
    out.retain(|c| c.len() > 2);
    out
}

pub(crate) fn pad(mut b: Vec<u8>) -> Vec<u8> {
    b.resize(b.len().div_ceil(512) * 512, 0);
    b
}

/// Part of a log as a PDS file of its own (PDSView's Vertical Crop).
pub fn crop(scene: &Scene, y0: f32, y1: f32, fonts: &mut FontLibrary) -> Vec<u8> {
    let (y0, y1) = (y0.floor().max(0.0), y1.ceil().min(scene.height));
    let mut w = Writer::new(fonts);
    w.y0 = y0;
    w.cmd("PDSVersion", &[int(2), int(9), Token::Null, Token::List(vec![text("Superview crop")])]);
    w.cmd("LogDirectionDown", &[]);
    w.cmd("SetRGBModel", &[]);
    w.cmd("DefColorMax", &[int(255)]);
    w.cmd("SetHScale", &[int(0), int(scene.width.round() as i64)]);
    for (k, v) in &scene.info {
        w.cmd("PDSComment", &[text(&format!("#origin-data#SV. {} :{}", v.replace(':', "\\:"), k))]);
    }
    w.items(&scene.items, Some([0.0, y0, scene.width, y1]));
    w.cmd("RenderAbs", &[int((y1 - y0) as i64)]);
    pad(w.b)
}

/// The log without annotations added by `embed`, and the annotations' own descriptions.
pub fn split(data: &[u8]) -> (std::borrow::Cow<'_, [u8]>, Option<Vec<String>>) {
    let tag = BEGIN.as_bytes();
    let mut lines = vec![];
    let mut out: Vec<u8> = vec![];
    let mut done = 0;
    let mut p = 0;
    while let Some(k) = data[p..].windows(tag.len()).position(|w| w[0] == tag[0] && w == tag) {
        let at = p + k;
        p = at + tag.len();
        // the block is whole messages, from the PDSComment that carries the tag to its end
        let block = (2..6).filter_map(|back| at.checked_sub(back)).filter(|s| *s >= done).find_map(|start| {
            let mut r = Reader::new(data);
            r.p = start;
            if !matches!(r.message(), Ok(Some(m)) if m.name() == "PDSComment" && m.text(0) == BEGIN) {
                return None;
            }
            let mut found = vec![];
            while let Ok(Some(m)) = r.message() {
                if m.name() == "PDSComment" {
                    let t = m.text(0);
                    if t == END {
                        return Some((start, r.p, found));
                    }
                    if let Some(l) = t.strip_prefix(LINE) {
                        // these are stored as UTF-8
                        found.push(String::from_utf8(l.chars().map(|c| c as u8).collect()).unwrap_or_default());
                    }
                }
            }
            None
        });
        if let Some((start, end, found)) = block {
            out.extend(&data[done..start]);
            lines.extend(found);
            (done, p) = (end, end);
        }
    }
    if done == 0 {
        return (data.into(), None);
    }
    out.extend(&data[done..]);
    (out.into(), Some(lines))
}

/// Add annotations to a log: `items` draws them, `lines` describes them so that they can be
/// edited again. Existing ones are replaced; none at all gives the plain log back.
pub fn embed(data: &[u8], items: &[Placed], lines: &[String], scene: &Scene, fonts: &mut FontLibrary) -> Result<Vec<u8>, String> {
    let clean = split(data).0.into_owned();
    if lines.is_empty() {
        return Ok(clean);
    }
    // the place: after the opening commands, while everything is still at its start
    let mut r = Reader::new(&clean);
    let (mut up, mut told) = (None, false);
    let (mut at, mut opening) = (0, true);
    let (mut max, mut model) = (4, "SetCMYModel");
    while up.is_none() || opening {
        let Ok(Some(m)) = r.message() else { break };
        let n = m.name();
        match n {
            "LogDirectionUp" | "LogDirectionDown" => {
                up = up.or(Some(n == "LogDirectionUp"));
                told |= opening;
            }
            "DefColorMax" if opening => max = m.int(0),
            "SetRGBModel" | "SetCMYModel" | "SetBWModel" | "SetHLSModel" if opening => model = n,
            "PDSVersion" | "PDSComment" | "PDSNop" | "ClearPicture" | "DefColorMax" | "SetRGBModel" | "SetCMYModel" | "SetBWModel" | "SetHLSModel" => {}
            _ => opening = false,
        }
        if opening {
            at = r.p;
        }
    }
    if at == 0 {
        return Err("this log has no opening section that annotations could be added to".into());
    }
    let up = up.unwrap_or(false);
    // graphics drawn ahead are dropped where a combined log starts a new section, so every
    // section gets the annotations that lie on it
    let mut blocks = vec![(at, 0.0f32)];
    for &(offset, s) in &scene.restarts {
        let mut r = Reader::new(&clean);
        r.p = offset;
        if offset > at && r.message().is_ok() {
            blocks.push((r.p, s));
        }
    }
    let rows = |p: &Placed| if up { (scene.height - p.bbox[3], scene.height - p.bbox[1]) } else { (p.bbox[1], p.bbox[3]) };
    let mut out = clean[..at].to_vec();
    for (k, &(from, start)) in blocks.iter().enumerate() {
        let (to, end) = blocks.get(k + 1).copied().unwrap_or((clean.len(), f32::MAX));
        let here: Vec<Placed> = items.iter().filter(|p| rows(p).1 >= start && rows(p).0 < end).cloned().collect();
        if k == 0 || !here.is_empty() {
            let mut w = Writer::new(fonts);
            w.up = up.then_some(scene.height);
            w.y0 = start;
            w.cmd("PDSComment", &[text(BEGIN)]);
            if k == 0 {
                for l in lines {
                    w.cmd("PDSComment", &[Token::Str([LINE.as_bytes(), l.as_bytes()].concat())]);
                }
            }
            if k > 0 || !told {
                w.cmd(if up { "LogDirectionUp" } else { "LogDirectionDown" }, &[]);
            }
            w.cmd("DefContext", &[text("SVAnnotations")]);
            w.cmd("SetContext", &[text("SVAnnotations")]);
            w.cmd("ContextPriority", &[int(100)]);
            w.cmd("SetRGBModel", &[]);
            w.cmd("DefColorMax", &[int(255)]);
            w.items(&here, None);
            w.cmd("SetContextToParent", &[]);
            w.cmd("DelContext", &[text("SVAnnotations")]);
            w.cmd("DefColorMax", &[int(max)]);
            w.cmd(model, &[]);
            w.cmd("PDSComment", &[text(END)]);
            out.extend(w.b);
        }
        out.extend(&clean[from..to]);
    }
    Ok(out)
}
