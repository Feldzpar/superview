//! CGM output (ISO 8632 version 1), in binary or clear text. Text is written as outlines.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use pds_core::scene::{Placed, Rgb, Stroke};
use pds_core::FontLibrary;

use crate::export::{io, ops, real_pattern, Job, Op, Progress, Seg};

/// What to put in the file besides the log.
#[derive(Clone, Debug, Default)]
pub struct CgmOptions {
    pub clear_text: bool,
    pub title: String,
    pub description: String,
    /// Moves the log to the right, in page units.
    pub shift_x: f32,
}

/// CGM coordinates per page unit.
const SCALE: f32 = 10.0;

/// One parameter of an element.
enum P<'a> {
    Int(i16),
    Enum(u16, &'a str),
    Vdc(i32),
    Pt(i32, i32),
    Color(Rgb),
    Str(&'a str),
    Real(f32),
    Colors(Vec<Rgb>),
    Pad,
}

struct Writer {
    text: bool,
    out: Vec<u8>,
}

impl Writer {
    fn put(&mut self, class: u16, id: u16, name: &str, ps: &[P]) {
        if self.text {
            let mut s = name.to_string();
            for p in ps {
                let _ = match p {
                    P::Int(v) => write!(s, " {v}"),
                    P::Vdc(v) => write!(s, " {v}"),
                    P::Enum(_, n) => write!(s, " {n}"),
                    P::Pt(x, y) => write!(s, " ({x},{y})"),
                    P::Color(c) => write!(s, " {} {} {}", c.0, c.1, c.2),
                    P::Str(t) => write!(s, " '{}'", t.replace('\'', "''")),
                    P::Real(v) => write!(s, " {v:.6}"),
                    P::Pad => Ok(()),
                    P::Colors(v) => v.iter().try_for_each(|c| write!(s, " {} {} {}", c.0, c.1, c.2)),
                };
            }
            // keep lines short enough for every reader
            let mut col = 0;
            for w in s.split(' ') {
                if col + w.len() > 78 {
                    self.out.extend(b"\n ");
                    col = 1;
                } else if col > 0 {
                    self.out.push(b' ');
                    col += 1;
                }
                self.out.extend(w.as_bytes());
                col += w.len();
            }
            self.out.extend(b";\n");
            return;
        }
        let mut b: Vec<u8> = vec![];
        for p in ps {
            match p {
                P::Int(v) => b.extend(v.to_be_bytes()),
                P::Enum(v, _) => b.extend(v.to_be_bytes()),
                P::Vdc(v) => b.extend(v.to_be_bytes()),
                P::Pt(x, y) => {
                    b.extend(x.to_be_bytes());
                    b.extend(y.to_be_bytes());
                }
                P::Color(c) => b.extend([c.0, c.1, c.2]),
                P::Str(t) => {
                    let t: Vec<u8> = t.chars().take(254).map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).collect();
                    b.push(t.len() as u8);
                    b.extend(t);
                }
                P::Real(v) => b.extend(v.to_be_bytes()),
                P::Pad => b.push(0),
                P::Colors(v) => b.extend(v.iter().flat_map(|c| [c.0, c.1, c.2])),
            }
        }
        let head = class << 12 | id << 5;
        if b.len() < 31 {
            self.out.extend((head | b.len() as u16).to_be_bytes());
            self.out.extend(&b);
        } else {
            self.out.extend((head | 31).to_be_bytes());
            let n = b.chunks(32000).count();
            for (i, part) in b.chunks(32000).enumerate() {
                let more = if i + 1 < n { 0x8000 } else { 0 };
                self.out.extend((more | part.len() as u16).to_be_bytes());
                self.out.extend(part);
            }
        }
        if self.out.len() % 2 == 1 {
            self.out.push(0);
        }
    }
}

/// Cut a line into its dashes.
fn dashes(pts: &[(f32, f32)], dash: &[f32]) -> Vec<Vec<(f32, f32)>> {
    let total: f32 = dash.iter().sum();
    if total < 0.5 {
        return vec![pts.to_vec()];
    }
    let (mut out, mut cur) = (vec![], vec![pts[0]]);
    let (mut i, mut left, mut on) = (0, dash[0], true);
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        let mut at = 0.0;
        while len - at > left {
            at += left;
            let p = (a.0 + (b.0 - a.0) * at / len, a.1 + (b.1 - a.1) * at / len);
            if on {
                cur.push(p);
                out.push(std::mem::take(&mut cur));
            }
            on = !on;
            i = (i + 1) % dash.len();
            left = dash[i].max(0.01);
            cur = vec![p];
        }
        left -= len - at;
        if on {
            cur.push(b);
        }
    }
    if on && cur.len() > 1 {
        out.push(cur);
    }
    out
}

pub fn write(job: &Job, out: &Path, progress: &Progress) -> Result<(), String> {
    let o = &job.opts.cgm;
    let mut fonts = FontLibrary::new(job.font_set);
    let mut items: Vec<Placed> = job.scene.items.clone();
    items.extend(job.overlay.iter().cloned());
    let drawn = ops(&items, &mut fonts, job.y0, job.y1);
    let (w, h) = (job.width + o.shift_x, job.y1 - job.y0);
    let pt = |x: f32, y: f32| (((x + o.shift_x) * SCALE).round() as i32, ((job.y1 - y) * SCALE).round() as i32);
    let mm = 25.4 / 200.0 / SCALE;

    let mut f = Writer { text: o.clear_text, out: vec![] };
    f.put(0, 1, "BEGMF", &[P::Str(&o.title)]);
    f.put(1, 1, "MFVERSION", &[P::Int(1)]);
    f.put(1, 2, "MFDESC", &[P::Str(&o.description)]);
    if f.text {
        f.out.extend(b"MFELEMLIST 'DRAWINGPLUS';\nVDCTYPE INTEGER;\nINTEGERPREC -32768 32767;\nCOLRPREC 255;\nCOLRVALUEEXT 0 0 0 255 255 255;\nBEGMFDEFAULTS;\nVDCINTEGERPREC -2147483648 2147483647;\nENDMFDEFAULTS;\n");
    } else {
        f.put(1, 11, "", &[P::Int(1), P::Int(-1), P::Int(1)]);
        f.put(1, 3, "", &[P::Enum(0, "")]);
        f.put(1, 4, "", &[P::Int(16)]);
        f.put(1, 7, "", &[P::Int(8)]);
        f.put(1, 10, "", &[P::Color(Rgb(0, 0, 0)), P::Color(Rgb(255, 255, 255))]);
        // defaults: coordinates are 32-bit
        f.put(1, 12, "", &[P::Int(0x3022), P::Int(32)]);
    }
    f.put(0, 3, "BEGPIC", &[P::Str(&o.title)]);
    f.put(2, 1, "SCALEMODE", &[P::Enum(1, "METRIC"), P::Real(mm)]);
    f.put(2, 2, "COLRMODE", &[P::Enum(1, "DIRECT")]);
    f.put(2, 3, "LINEWIDTHMODE", &[P::Enum(0, "ABS")]);
    f.put(2, 6, "VDCEXT", &[P::Pt(0, 0), P::Pt((w * SCALE) as i32, (h * SCALE) as i32)]);
    f.put(2, 7, "BACKCOLR", &[P::Color(Rgb(255, 255, 255))]);
    f.put(0, 4, "BEGPICBODY", &[]);
    f.put(5, 30, "EDGEVIS", &[P::Enum(0, "OFF")]);

    // patterns first: their table belongs at the top of the picture
    let mut patterns: HashMap<String, i16> = HashMap::new();
    let key = |fl: &pds_core::scene::Fill| real_pattern(fl).map(|p| format!("{:?}{:?}{:?}", p.rows, fl.color, fl.bg));
    for d in &drawn {
        let Op::Path { fill: Some(fl), .. } = &d.op else { continue };
        let (Some(k), Some(p)) = (key(fl), real_pattern(fl)) else { continue };
        if patterns.contains_key(&k) {
            continue;
        }
        let id = patterns.len() as i16 + 1;
        let bg = fl.bg.unwrap_or(Rgb::WHITE);
        let cells: Vec<Rgb> = (0..p.h).flat_map(|y| (0..p.w).map(move |x| (x, y))).map(|(x, y)| if p.bit(x, y) { fl.color } else { bg }).collect();
        f.put(5, 32, "PATTABLE", &[P::Int(id), P::Int(p.w as i16), P::Int(p.h as i16), P::Int(if o.clear_text { 255 } else { 0 }), P::Colors(cells)]);
        patterns.insert(k, id);
    }

    let mut clip: Option<[f32; 4]> = None;
    f.put(3, 6, "CLIP", &[P::Enum(0, "OFF")]);
    let n = drawn.len().max(1);
    for (i, d) in drawn.iter().enumerate() {
        if i % 20000 == 0 {
            progress.set(i as f32 / n as f32);
            if progress.cancelled() {
                return Err("cancelled".into());
            }
        }
        // everything stays inside the exported range
        let c = d.clip.unwrap_or([0.0, job.y0, job.width, job.y1]);
        let c = [c[0].max(0.0), c[1].max(job.y0), c[2].min(job.width), c[3].min(job.y1)];
        if clip != Some(c) {
            let (a, b) = (pt(c[0], c[3]), pt(c[2], c[1]));
            f.put(3, 5, "CLIPRECT", &[P::Pt(a.0, a.1), P::Pt(b.0, b.1)]);
            if clip.is_none() {
                f.put(3, 6, "CLIP", &[P::Enum(1, "ON")]);
            }
            clip = Some(c);
        }
        match &d.op {
            Op::Image { x, y, w, h, pixmap } => {
                let (iw, ih) = (pixmap.width() as usize, pixmap.height() as usize);
                let (cx, cy) = (w / iw as f32, h / ih as f32);
                // a cell array per opaque run, as tall as the run stays the same
                let row = |r: usize| &pixmap.pixels()[r * iw..(r + 1) * iw];
                let runs = |r: usize| {
                    let (mut v, mut s) = (vec![], None);
                    for k in 0..=iw {
                        let on = k < iw && row(r)[k].alpha() > 127;
                        match (on, s) {
                            (true, None) => s = Some(k),
                            (false, Some(a)) => {
                                v.push((a, k));
                                s = None;
                            }
                            _ => {}
                        }
                    }
                    v
                };
                let mut r0 = 0;
                while r0 < ih {
                    let shape = runs(r0);
                    let mut r1 = r0 + 1;
                    while r1 < ih && runs(r1) == shape {
                        r1 += 1;
                    }
                    for &(a, b) in &shape {
                        let cells: Vec<Rgb> = (r0..r1).flat_map(|r| row(r)[a..b].iter().map(|p| Rgb(p.red(), p.green(), p.blue()))).collect();
                        let (x0, x1, yt, yb) = (x + a as f32 * cx, x + b as f32 * cx, y + r0 as f32 * cy, y + r1 as f32 * cy);
                        // corners P (first cell), Q (last cell), R (end of the first row)
                        let (p, q, e) = (pt(x0, yt), pt(x1, yb), pt(x1, yt));
                        let mut ps = vec![P::Pt(p.0, p.1), P::Pt(q.0, q.1), P::Pt(e.0, e.1), P::Int((b - a) as i16), P::Int((r1 - r0) as i16)];
                        ps.push(P::Int(if o.clear_text { 255 } else { 0 }));
                        if o.clear_text {
                            ps.push(P::Colors(cells));
                        } else {
                            // packed, each row starting on a word
                            ps.push(P::Enum(1, ""));
                            for line in cells.chunks(b - a) {
                                ps.push(P::Colors(line.to_vec()));
                                if (b - a) % 2 == 1 {
                                    ps.push(P::Pad);
                                }
                            }
                        }
                        f.put(4, 9, "CELLARRAY", &ps);
                    }
                    r0 = r1;
                }
            }
            Op::Path { subs, fill, stroke, .. } => {
                let flat: Vec<(Vec<(f32, f32)>, bool)> = subs.iter().map(|(s, close)| (flatten(s), *close)).filter(|s| s.0.len() > 1).collect();
                if let Some(fl) = fill {
                    match key(fl).and_then(|k| patterns.get(&k)) {
                        Some(&id) => {
                            let p = real_pattern(fl).unwrap();
                            f.put(5, 22, "INTSTYLE", &[P::Enum(2, "PAT")]);
                            f.put(5, 25, "PATINDEX", &[P::Int(id)]);
                            let (pw, ph) = ((p.w as f32 * SCALE) as i32, (p.h as f32 * SCALE) as i32);
                            f.put(5, 33, "PATSIZE", &[P::Vdc(0), P::Vdc(ph), P::Vdc(pw), P::Vdc(0)]);
                            let r = pt(0.0, (job.y1 / p.h as f32).floor() * p.h as f32);
                            f.put(5, 31, "FILLREFPT", &[P::Pt(r.0, r.1)]);
                        }
                        None => {
                            f.put(5, 22, "INTSTYLE", &[P::Enum(1, "SOLID")]);
                            f.put(5, 23, "FILLCOLR", &[P::Color(fl.color)]);
                        }
                    }
                    if flat.len() == 1 {
                        let ps: Vec<P> = flat[0].0.iter().map(|p| pt(p.0, p.1)).map(|p| P::Pt(p.0, p.1)).collect();
                        f.put(4, 7, "POLYGON", &ps);
                    } else if !flat.is_empty() {
                        let mut ps = vec![];
                        for (pts, _) in &flat {
                            for (i, p) in pts.iter().enumerate() {
                                let p = pt(p.0, p.1);
                                ps.push(P::Pt(p.0, p.1));
                                ps.push(if i + 1 == pts.len() { P::Enum(2, "CLOSEINVIS") } else { P::Enum(0, "INVIS") });
                            }
                        }
                        f.put(4, 8, "POLYGONSET", &ps);
                    }
                }
                if let Some(Stroke { color, width, dash }) = stroke {
                    f.put(5, 3, "LINEWIDTH", &[P::Vdc((width.max(0.5) * SCALE) as i32)]);
                    f.put(5, 4, "LINECOLR", &[P::Color(*color)]);
                    for (mut pts, close) in flat {
                        if close {
                            pts.push(pts[0]);
                        }
                        let lines = match dash {
                            Some(d) if !d.is_empty() => dashes(&pts, d),
                            _ => vec![pts],
                        };
                        for l in lines {
                            let ps: Vec<P> = l.iter().map(|p| pt(p.0, p.1)).map(|p| P::Pt(p.0, p.1)).collect();
                            f.put(4, 1, "LINE", &ps);
                        }
                    }
                }
            }
        }
    }
    f.put(0, 5, "ENDPIC", &[]);
    f.put(0, 2, "ENDMF", &[]);
    crate::sys::fs::write(out, f.out).map_err(io)
}

fn flatten(segs: &[Seg]) -> Vec<(f32, f32)> {
    let mut v: Vec<(f32, f32)> = vec![];
    for s in segs {
        match *s {
            Seg::M(x, y) | Seg::L(x, y) => v.push((x, y)),
            Seg::C(a, b, c, d, e, g) => {
                let p = *v.last().unwrap_or(&(a, b));
                for i in 1..=5 {
                    let t = i as f32 / 5.0;
                    let u = 1.0 - t;
                    let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                    v.push((k[0] * p.0 + k[1] * a + k[2] * c + k[3] * e, k[0] * p.1 + k[1] * b + k[2] * d + k[3] * g));
                }
            }
        }
    }
    v
}
