//! The fonts PDS files name (Bitstream Fontware: HEL, TIM, COU, GRE...).
//!
//! The original fonts are copyrighted and not part of the source. `assets/font_metrics.bin` has
//! only their character widths, and the glyphs are drawn with free look-alikes (Liberation
//! Sans/Serif/Mono, SIL Open Font License, assets/free) at those widths, so text lands exactly
//! where the original viewer put it. A build can use a pack of the original outlines instead
//! (`assets/original_fonts.bin`, same format, see `build.rs`) where one is licensed.

use std::collections::HashMap;
use std::sync::OnceLock;
use tiny_skia::{Path as SkPath, PathBuilder};

/// Outline resolution units per em.
pub const ORU: f32 = 2160.0;
/// Height used for vertical text justification (measured; see docs/PDS_FORMAT.md).
pub const ASCENT: f32 = 2050.0;

/// Bitstream character ids for the characters 0x90-0xff of PDS text.
const HIGH_IDS: [u16; 112] = [
    65535, 137, 39, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535,
    32, 162, 132, 131, 436, 427, 435, 144, 169, 564, 5510, 159, 486, 449, 565, 366,
    572, 452, 195, 196, 163, 534, 442, 136, 175, 194, 5524, 160, 186, 188, 190, 161,
    397, 399, 395, 391, 393, 147, 148, 183, 387, 389, 385, 383, 375, 377, 373, 371,
    225, 323, 329, 327, 331, 335, 333, 450, 149, 339, 337, 341, 343, 351, 424, 155,
    398, 400, 396, 392, 394, 151, 152, 184, 388, 390, 386, 384, 376, 378, 374, 372,
    426, 322, 328, 326, 330, 334, 332, 451, 153, 338, 336, 340, 342, 350, 425, 348,
];

/// The same for the characters 0x20-0xff of the Greek fonts.
const SYMBOL_IDS: [u16; 224] = [
    32, 33, 5153, 35, 5155, 37, 38, 1999, 40, 41, 5197, 43, 44, 449, 46, 47,
    48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63,
    4746, 498, 499, 519, 501, 502, 518, 500, 504, 506, 5258, 507, 508, 509, 510, 512,
    513, 505, 514, 515, 516, 517, 541, 521, 511, 520, 503, 91, 4957, 93, 4874, 95,
    1996, 522, 523, 545, 526, 5262, 544, 525, 529, 531, 5260, 532, 533, 534, 535, 537,
    538, 530, 539, 540, 542, 543, 5259, 547, 536, 546, 528, 123, 124, 125, 18282, 65535,
    65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535,
    65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535, 65535,
    65535, 6120, 570, 457, 135, 478, 133, 588, 589, 587, 590, 463, 459, 461, 460, 458,
    572, 452, 571, 456, 450, 695, 5039, 575, 451, 454, 453, 455, 423, 6121, 6122, 18283,
    5136, 18280, 18281, 5704, 2304, 2303, 5001, 465, 466, 4803, 4804, 4819, 4813, 4814, 464, 4893,
    4931, 5268, 8614, 8612, 8617, 5781, 476, 561, 486, 4901, 4902, 4849, 4833, 4843, 4840, 4825,
    6101, 5216, 9044, 9042, 9047, 5782, 5580, 8607, 5581, 5142, 8608, 5143, 5718, 5719, 5720, 5721,
    65535, 5215, 469, 470, 5085, 471, 5583, 8609, 5584, 5144, 8610, 5145, 5722, 5723, 5724, 65535,
];

/// The id a character of PDS text has in the original fonts.
fn char_id(ch: u16, symbols: bool) -> u16 {
    match ch {
        0x20..=0xff if symbols => SYMBOL_IDS[ch as usize - 0x20],
        0x27 => 410,
        0x5e => 167,
        0x60 => 165,
        0x7e => 171,
        0x7f..=0x8f => 0xffff,
        0x90..=0xff => HIGH_IDS[ch as usize - 0x90],
        c => c,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CharEntry {
    pub width: u16,
    pub offset: u32,
    pub bcid: u16,
}

#[derive(Clone, Debug)]
pub enum Seg {
    Line(f32, f32),
    /// Circular arc to (x, y) with bulge b = tan(theta / 4); b > 0 turns left.
    Arc(f32, f32, f32),
}

#[derive(Clone, Debug)]
pub struct Contour {
    pub start: (f32, f32),
    pub segs: Vec<Seg>,
}

pub struct Font {
    pub name: String,
    pub chars: Vec<CharEntry>,
    by_bcid: HashMap<u16, usize>,
    symbols: bool,
    outlines: Vec<u16>,
    sorted_offsets: Vec<u32>,
}

fn u16le(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}
fn u32le(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}
fn s16(v: u16) -> i32 {
    v as i16 as i32
}
fn s14(v: u16) -> i32 {
    let v = (v & 0x3fff) as i32;
    if v & 0x2000 != 0 { v - 0x4000 } else { v }
}
fn s10(v: u16) -> i32 {
    let v = (v & 0x3ff) as i32;
    if v & 0x200 != 0 { v - 0x400 } else { v }
}

impl Font {
    fn new(name: String, chars: Vec<CharEntry>, outlines: Vec<u16>) -> Font {
        let by_bcid = chars.iter().enumerate().map(|(i, c)| (c.bcid, i)).collect();
        let mut sorted_offsets: Vec<u32> = chars.iter().map(|c| c.offset).collect();
        sorted_offsets.sort_unstable();
        sorted_offsets.dedup();
        Font { name, chars, symbols: false, by_bcid, outlines, sorted_offsets }
    }

    pub fn advance(&self, ch: u16) -> Option<u16> {
        self.by_bcid.get(&char_id(ch, self.symbols)).map(|&i| self.chars[i].width)
    }
    pub fn has(&self, ch: u16) -> bool {
        self.by_bcid.contains_key(&char_id(ch, self.symbols))
    }

    fn range(&self, idx: usize) -> (usize, usize) {
        let start = self.chars[idx].offset;
        let pos = self.sorted_offsets.partition_point(|&o| o <= start);
        let end = self.sorted_offsets.get(pos).copied().unwrap_or(self.outlines.len() as u32);
        (start as usize, end as usize)
    }

    /// Glyph outline in font units (y up).
    pub fn contours(&self, ch: u16) -> Option<Vec<Contour>> {
        let idx = *self.by_bcid.get(&char_id(ch, self.symbols))?;
        self.contours_by_index(idx, 0)
    }

    fn contours_by_index(&self, idx: usize, depth: u32) -> Option<Vec<Contour>> {
        if depth > 4 || idx >= self.chars.len() {
            return None;
        }
        let (start, end) = self.range(idx);
        let words = self.outlines.get(start..end)?;
        let composite = words.iter().any(|w| w >> 8 == 0xf4) && !words.iter().any(|w| w >> 8 == 0xf9);
        if composite {
            // f2 x y = place and f3 sx sy = scale (12 bit fraction) for the next part, f4 = the part
            let (mut k, mut out) = (0usize, Vec::new());
            let (mut at, mut size) = ((0.0f32, 0.0f32), (1.0f32, 1.0f32));
            let pair = |k: usize| Some((s16(*words.get(k + 1)?) as f32, s16(*words.get(k + 2)?) as f32));
            while k < words.len() {
                match words[k] >> 8 {
                    0xf5 | 0xf6 => k += 3,
                    0xf2 => { at = pair(k)?; k += 3; }
                    0xf3 => { size = pair(k).map(|s| (s.0 / 4096.0, s.1 / 4096.0))?; k += 3; }
                    0xf4 => {
                        let part = self.contours_by_index(*words.get(k + 1)? as usize, depth + 1)?;
                        let f = |x: f32, y: f32| (x * size.0 + at.0, y * size.1 + at.1);
                        out.extend(part.into_iter().map(|c| Contour {
                            start: f(c.start.0, c.start.1),
                            segs: c
                                .segs
                                .iter()
                                .map(|s| match *s {
                                    Seg::Line(x, y) => { let p = f(x, y); Seg::Line(p.0, p.1) }
                                    Seg::Arc(x, y, b) => { let p = f(x, y); Seg::Arc(p.0, p.1, b) }
                                })
                                .collect(),
                        }));
                        (at, size) = ((0.0, 0.0), (1.0, 1.0));
                        k += 2;
                    }
                    0xe3 => break,
                    _ => return None,
                }
            }
            return Some(out);
        }
        (start..end).filter(|&k| self.outlines[k] >> 8 == 0xf9).find_map(|k| self.parse_from(k, end))
    }

    /// Outline commands. Returns None unless the outline parses
    /// cleanly to the glyph's final end marker.
    fn parse_from(&self, mut i: usize, end: usize) -> Option<Vec<Contour>> {
        let w = &self.outlines;
        i += 1 + (w[i] & 0xff) as usize;
        let mut contours: Vec<Contour> = Vec::new();
        let (mut x, mut y) = (0i32, 0i32);
        let mut stack: Vec<(usize, u32)> = Vec::new();
        loop {
            if let Some(top) = stack.last() {
                if top.1 == 0 {
                    i = stack.pop().unwrap().0;
                    continue;
                }
            }
            if stack.is_empty() && i >= end {
                return None;
            }
            let v = *w.get(i)?;
            let hi = v >> 8;
            if hi == 0xe2 {
                let nn = (v & 0xff) as u32;
                if nn > 0 {
                    stack.push((i + 2, nn));
                    i = *w.get(i + 1)? as usize;
                } else {
                    i += 2;
                }
                continue;
            }
            if let Some(top) = stack.last_mut() {
                top.1 -= 1;
            }
            let push = |cs: &mut Vec<Contour>, s: Seg| cs.last_mut().map(|c| c.segs.push(s));
            if v & 0xe000 == 0xc000 {
                let w2 = *w.get(i + 1)?;
                let p = ((((v & 0x1c00) as u32) << 3) | ((w2 as u32 >> 3) & 0xff80)) as u16 as i16;
                x += s10(v);
                y += s10(w2);
                push(&mut contours, Seg::Arc(x as f32, y as f32, p as f32 / 65536.0))?;
                i += 2;
            } else if v & 0xc000 == 0x8000 {
                x += s14(v);
                y += s16(*w.get(i + 1)?);
                push(&mut contours, Seg::Line(x as f32, y as f32))?;
                i += 2;
            } else if v & 0xc000 == 0 {
                x += s14(v);
                push(&mut contours, Seg::Line(x as f32, y as f32))?;
                i += 1;
            } else if v & 0xc000 == 0x4000 {
                y += s14(v);
                push(&mut contours, Seg::Line(x as f32, y as f32))?;
                i += 1;
            } else if hi == 0xf0 {
                x = s16(*w.get(i + 1)?);
                y = s16(*w.get(i + 2)?);
                contours.push(Contour { start: (x as f32, y as f32), segs: vec![] });
                i += 3;
            } else if hi == 0xe1 {
                x += s16(*w.get(i + 1)?);
                y += s16(*w.get(i + 2)?);
                let b = s16(*w.get(i + 3)?) as f32 / 65536.0;
                push(&mut contours, Seg::Arc(x as f32, y as f32, b))?;
                i += 4;
            } else if hi == 0xe0 {
                x += s16(*w.get(i + 1)?);
                y += s16(*w.get(i + 2)?);
                push(&mut contours, Seg::Line(x as f32, y as f32))?;
                i += 3;
            } else if hi == 0xe3 {
                return if stack.is_empty() && i == end - 1 && !contours.is_empty() { Some(contours) } else { None };
            } else {
                return None;
            }
        }
    }

    /// Glyph as a tiny-skia path in font units with y flipped (y down).
    pub fn glyph_path(&self, ch: u16) -> Option<SkPath> {
        contours_to_path(&self.contours(ch)?)
    }
}

/// Convert contours (y up) to a y-down path; arcs become cubic Béziers.
pub fn contours_to_path(cs: &[Contour]) -> Option<SkPath> {
    let mut pb = PathBuilder::new();
    for c in cs {
        let (mut px, mut py) = c.start;
        pb.move_to(px, -py);
        for s in &c.segs {
            match *s {
                Seg::Line(x, y) => { pb.line_to(x, -y); px = x; py = y; }
                Seg::Arc(x, y, b) => { arc_to(&mut pb, (px, py), (x, y), b); px = x; py = y; }
            }
        }
        pb.close();
    }
    pb.finish()
}

/// Circular arc from p0 to p1 with bulge b = tan(theta/4) (b > 0: counter-clockwise in y-up space).
fn arc_to(pb: &mut PathBuilder, p0: (f32, f32), p1: (f32, f32), b: f32) {
    let b = -b; // the file counts the bulge the other way round (smooth letters on 200.pds)
    let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
    let chord = (dx * dx + dy * dy).sqrt();
    if b.abs() < 1e-6 || chord == 0.0 {
        pb.line_to(p1.0, -p1.1);
        return;
    }
    let theta = 4.0 * b.atan(); // signed turning angle
    let h = chord / 2.0;
    let r = h / (theta / 2.0).sin().abs();
    let (nx, ny) = (-dy / chord, dx / chord); // left normal
    let (mx, my) = ((p0.0 + p1.0) / 2.0, (p0.1 + p1.1) / 2.0);
    // b > 0 turns left (counter-clockwise), so the arc bulges to the right of the chord
    // and the centre lies to its left (verified visually against the original glyphs).
    let sag = b * h;
    let (ax, ay) = (mx - nx * sag, my - ny * sag);
    let sign = b.signum();
    let (cx, cy) = (ax + nx * r * sign, ay + ny * r * sign);
    let a0 = (p0.1 - cy).atan2(p0.0 - cx);
    let n = (theta.abs() / std::f32::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let phi = theta / n as f32;
    let k = 4.0 / 3.0 * (phi / 4.0).tan() * r;
    let mut a = a0;
    for _ in 0..n {
        let a1 = a + phi;
        let (sx, sy) = (cx + r * a.cos(), cy + r * a.sin());
        let (ex, ey) = (cx + r * a1.cos(), cy + r * a1.sin());
        // tangent directions (counter-clockwise = increasing angle); k carries the sign of phi
        let (t0x, t0y) = (-a.sin(), a.cos());
        let (t1x, t1y) = (-a1.sin(), a1.cos());
        pb.cubic_to(sx + k * t0x, -(sy + k * t0y), ex - k * t1x, -(ey - k * t1y), ex, -ey);
        a = a1;
    }
}

// ---------------------------------------------------------------------------
// Packed font file: "SVF1", count u32, then per font: key (u8 len + bytes), name (u16 len
// + bytes), chars (u32 count, then width u16, offset u32, bcid u16), outline words (u32
// count, then u16 each). Everything little-endian; outlines already decrypted.

impl Font {
    fn write(&self, key: &str, out: &mut Vec<u8>) {
        out.push(key.len() as u8);
        out.extend_from_slice(key.as_bytes());
        out.extend_from_slice(&(self.name.len() as u16).to_le_bytes());
        out.extend_from_slice(self.name.as_bytes());
        out.extend_from_slice(&(self.chars.len() as u32).to_le_bytes());
        for c in &self.chars {
            out.extend_from_slice(&c.width.to_le_bytes());
            out.extend_from_slice(&c.offset.to_le_bytes());
            out.extend_from_slice(&c.bcid.to_le_bytes());
        }
        out.extend_from_slice(&(self.outlines.len() as u32).to_le_bytes());
        for w in &self.outlines {
            out.extend_from_slice(&w.to_le_bytes());
        }
    }

    fn read(d: &[u8], at: &mut usize) -> Option<(String, Font)> {
        let take = |at: &mut usize, n: usize| -> Option<&[u8]> {
            let r = d.get(*at..*at + n)?;
            *at += n;
            Some(r)
        };
        let kl = take(at, 1)?[0] as usize;
        let key = String::from_utf8_lossy(take(at, kl)?).into_owned();
        let nl = u16le(take(at, 2)?, 0) as usize;
        let name = String::from_utf8_lossy(take(at, nl)?).into_owned();
        let nc = u32le(take(at, 4)?, 0) as usize;
        let mut chars = Vec::with_capacity(nc);
        for _ in 0..nc {
            let e = take(at, 8)?;
            chars.push(CharEntry { width: u16le(e, 0), offset: u32le(e, 2), bcid: u16le(e, 6) });
        }
        let nw = u32le(take(at, 4)?, 0) as usize;
        let w = take(at, 2 * nw)?;
        let outlines = (0..nw).map(|i| u16le(w, 2 * i)).collect();
        Some((key, Font::new(name, chars, outlines)))
    }
}

fn unpack(d: &[u8]) -> HashMap<String, Font> {
    let mut m = HashMap::new();
    if d.len() < 8 || &d[0..4] != b"SVF1" {
        return m;
    }
    let n = u32le(d, 4);
    let mut at = 8;
    for _ in 0..n {
        let Some((k, mut f)) = Font::read(d, &mut at) else { break };
        f.symbols = k.starts_with("GRE");
        m.insert(k, f);
    }
    m
}

/// The Bitstream fonts of PDSView, when this build has them (see `build.rs`); otherwise only
/// their character widths, so the free faces still put text exactly where PDSView did.
#[cfg(original_fonts)]
static ORIGINAL_PACK: &[u8] = include_bytes!("../assets/original_fonts.bin");
#[cfg(not(original_fonts))]
static ORIGINAL_PACK: &[u8] = include_bytes!("../assets/font_metrics.bin");

/// Whether this build draws text with PDSView's own Bitstream fonts.
pub const HAS_ORIGINAL_OUTLINES: bool = cfg!(original_fonts);

/// The character widths of a font pack, without the glyph outlines (`assets/font_metrics.bin`).
pub fn pack_metrics(pack: &[u8]) -> Vec<u8> {
    let fonts = unpack(pack);
    let mut keys: Vec<&String> = fonts.keys().collect();
    keys.sort();
    let mut out = b"SVF1".to_vec();
    out.extend_from_slice(&(keys.len() as u32).to_le_bytes());
    for k in keys {
        let f = &fonts[k];
        let chars = f.chars.iter().map(|c| CharEntry { width: c.width, offset: 0, bcid: c.bcid }).collect();
        Font::new(f.name.clone(), chars, vec![]).write(k, &mut out);
    }
    out
}

fn originals() -> &'static HashMap<String, Font> {
    static O: OnceLock<HashMap<String, Font>> = OnceLock::new();
    O.get_or_init(|| unpack(ORIGINAL_PACK))
}

// ---------------------------------------------------------------------------
// Free look-alikes (TrueType)

/// A TrueType face standing in for an original font: glyphs scaled to the original's
/// em (ORU units) and stretched horizontally by `stretch`.
pub struct TtFont {
    face: ttf_parser::Face<'static>,
    scale: f32,
    stretch: f32,
}

impl TtFont {
    fn new(data: &'static [u8], stretch: f32) -> Option<TtFont> {
        let face = ttf_parser::Face::parse(data, 0).ok()?;
        let scale = ORU / face.units_per_em() as f32;
        Some(TtFont { face, scale, stretch })
    }

    fn glyph_path(&self, ch: u16) -> Option<SkPath> {
        let c = char::from_u32(ch as u32)?;
        let g = self.face.glyph_index(c)?;
        let mut b = TtBuilder { pb: PathBuilder::new(), sx: self.scale * self.stretch, sy: self.scale };
        self.face.outline_glyph(g, &mut b)?;
        b.pb.finish()
    }
}

struct TtBuilder {
    pb: PathBuilder,
    sx: f32,
    sy: f32,
}

impl ttf_parser::OutlineBuilder for TtBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pb.move_to(x * self.sx, -y * self.sy);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.pb.line_to(x * self.sx, -y * self.sy);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.pb.quad_to(x1 * self.sx, -y1 * self.sy, x * self.sx, -y * self.sy);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.pb.cubic_to(x1 * self.sx, -y1 * self.sy, x2 * self.sx, -y2 * self.sy, x * self.sx, -y * self.sy);
    }
    fn close(&mut self) {
        self.pb.close();
    }
}

macro_rules! free_font {
    ($f:literal) => {
        include_bytes!(concat!("../assets/free/", $f))
    };
}

/// [family][style]: family 0 sans, 1 serif, 2 mono; style 0 regular, 1 bold, 2 italic, 3 bold italic.
static FREE_DATA: [[&[u8]; 4]; 3] = [
    [
        free_font!("LiberationSans-Regular.ttf"),
        free_font!("LiberationSans-Bold.ttf"),
        free_font!("LiberationSans-Italic.ttf"),
        free_font!("LiberationSans-BoldItalic.ttf"),
    ],
    [
        free_font!("LiberationSerif-Regular.ttf"),
        free_font!("LiberationSerif-Bold.ttf"),
        free_font!("LiberationSerif-Italic.ttf"),
        free_font!("LiberationSerif-BoldItalic.ttf"),
    ],
    [
        free_font!("LiberationMono-Regular.ttf"),
        free_font!("LiberationMono-Bold.ttf"),
        free_font!("LiberationMono-Italic.ttf"),
        free_font!("LiberationMono-BoldItalic.ttf"),
    ],
];

/// Faces: indices 0..12 as FREE_DATA (family * 4 + style), then 12 = mono narrowed to the
/// 0.5 em pitch of Letter Gothic (HELF*).
fn free_faces() -> &'static Vec<Option<TtFont>> {
    static F: OnceLock<Vec<Option<TtFont>>> = OnceLock::new();
    F.get_or_init(|| {
        let mut v: Vec<Option<TtFont>> = FREE_DATA.iter().flatten().map(|d| TtFont::new(d, 1.0)).collect();
        // Liberation Mono is 0.6 em per character; Letter Gothic 12 pitch is 0.5 em
        v.push(TtFont::new(FREE_DATA[2][0], 0.5 / 0.6));
        v
    })
}

/// Which free face stands in for an original font name (family prefix + style letters).
fn free_face_for(name: &str) -> usize {
    if name.starts_with("HELF") {
        return 12;
    }
    let (family, rest) = if let Some(r) = name.strip_prefix("COU") {
        (2, r)
    } else if let Some(r) = name.strip_prefix("TIM") {
        (1, r)
    } else {
        (0, name.get(3..).unwrap_or(""))
    };
    let style = match (rest.contains('B'), rest.contains('I')) {
        (false, false) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (true, true) => 3,
    };
    family * 4 + style
}

// ---------------------------------------------------------------------------

/// Which built-in fonts draw the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontSet {
    /// The original Bitstream fonts.
    Original,
    /// Free look-alikes with the original character widths.
    Free,
}

/// A font as the interpreter and renderer use it.
#[derive(Clone, Copy)]
pub enum AnyFont {
    Bit(&'static Font),
    /// A free face drawing the glyphs, with the original font giving the widths.
    Free(&'static TtFont, &'static Font),
}

impl AnyFont {
    pub fn has(&self, ch: u16) -> bool {
        match self {
            AnyFont::Bit(f) | AnyFont::Free(_, f) => f.has(ch),
        }
    }
    pub fn advance(&self, ch: u16) -> Option<u16> {
        match self {
            AnyFont::Bit(f) | AnyFont::Free(_, f) => f.advance(ch),
        }
    }
    /// Glyph outline in ORU units, y down.
    pub fn glyph_path(&self, ch: u16) -> Option<SkPath> {
        match self {
            AnyFont::Bit(f) => f.glyph_path(ch),
            AnyFont::Free(t, _) => t.glyph_path(ch),
        }
    }
}

/// The built-in fonts, looked up by PDS font file name (e.g. "HELN", "COUB").
pub struct FontLibrary {
    pub set: FontSet,
    used: std::collections::BTreeSet<String>,
}

impl FontLibrary {
    pub fn new(set: FontSet) -> FontLibrary {
        FontLibrary { set, used: Default::default() }
    }

    pub fn get(&mut self, name: &str) -> Option<AnyFont> {
        let orig = originals().get(name)?;
        let free = || free_faces().get(free_face_for(name)).and_then(Option::as_ref);
        let f = match self.set {
            _ if !HAS_ORIGINAL_OUTLINES => AnyFont::Free(free()?, orig),
            FontSet::Original => AnyFont::Bit(orig),
            FontSet::Free if orig.symbols || name.starts_with("CYR") => AnyFont::Bit(orig),
            FontSet::Free => match free() {
                Some(t) => AnyFont::Free(t, orig),
                None => AnyFont::Bit(orig),
            },
        };
        self.used.insert(name.to_string());
        Some(f)
    }

    /// Font names used so far.
    pub fn loaded(&self) -> Vec<String> {
        self.used.iter().cloned().collect()
    }

    /// Number of original fonts built in.
    pub fn builtin_count() -> usize {
        originals().len()
    }
}
