//! Save As: what to write, the vector geometry shared by the vector formats, SVG, and PDS (a
//! copy of the log). Images are in `raster`, PDF and PostScript in `pages`, CGM in `cgm`. Every
//! format can be limited to a vertical range (Vertical Crop) and includes the annotations.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use crate::cgm::CgmOptions;
use crate::raster::TiffKind;

use pds_core::scene::{Fill, Item, Pattern, Placed, Rgb, Scene, Stroke};
use pds_core::FontLibrary;
use tiny_skia::{PathSegment, Pixmap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Tiff,
    Gif,
    Svg,
    Pdf,
    Ps,
    Cgm,
    Pds,
}

impl Format {
    pub const ALL: [Format; 8] = [Format::Pdf, Format::Ps, Format::Tiff, Format::Png, Format::Gif, Format::Svg, Format::Cgm, Format::Pds];
    pub fn name(self) -> &'static str {
        match self {
            Format::Png => "PNG image",
            Format::Tiff => "TIFF image",
            Format::Svg => "SVG vector drawing",
            Format::Gif => "GIF image",
            Format::Ps => "PostScript",
            Format::Cgm => "CGM metafile",
            Format::Pdf => "PDF document (vector)",
            Format::Pds => "PDS log",
        }
    }
    pub fn is_image(self) -> bool {
        matches!(self, Format::Png | Format::Tiff | Format::Gif)
    }
    pub fn from_ext(ext: &str) -> Option<Format> {
        let ext = match ext {
            "tiff" => "tif",
            "eps" => "ps",
            e => e,
        };
        Format::ALL.into_iter().find(|f| f.ext() == ext)
    }
    pub fn ext(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Tiff => "tif",
            Format::Svg => "svg",
            Format::Gif => "gif",
            Format::Ps => "ps",
            Format::Cgm => "cgm",
            Format::Pdf => "pdf",
            Format::Pds => "pds",
        }
    }
}

/// What to write.
#[derive(Clone)]
pub struct Job {
    pub format: Format,
    pub scene: Arc<Scene>,
    pub overlay: Vec<Placed>,
    pub annots: Vec<crate::annot::Annot>,
    pub source: std::path::PathBuf,
    /// Page width in page units.
    pub width: f32,
    /// Vertical range in page units (the whole page unless cropped).
    pub y0: f32,
    pub y1: f32,
    /// Raster resolution.
    pub dpi: f32,
    pub crisp: bool,
    pub font_set: pds_core::FontSet,
    pub font_weight_px: f32,
    pub opts: Options,
}

/// Settings of the different formats.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub paper: Paper,
    pub tiff: TiffKind,
    /// Images: length of each file in page units (0 = everything in one) and how much of the
    /// one before it repeats.
    pub page_len: f32,
    pub overlap: f32,
    pub cgm: CgmOptions,
}

/// Paper for PDF and PostScript, in page units. A width of 0 is the log's own width, a height of
/// 0 one continuous sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Paper {
    pub w: f32,
    pub h: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Paper {
    /// PDSView's paper choices, sizes in inches (0 = the log's own width / one long sheet).
    pub const ALL: [(&'static str, f32, f32); 6] = [
        ("Continuous, log width", 0.0, 0.0),
        ("Letter", 8.5, 11.0),
        ("Letter width, continuous", 8.5, 0.0),
        ("Legal", 8.5, 14.0),
        ("A4", 8.27, 11.69),
        ("A4 width, continuous", 8.27, 0.0),
    ];
}

/// Progress shared with the UI: fraction done in thousandths, and a cancel flag.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU32,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn set(&self, f: f32) {
        self.done.store((f.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

pub fn run(job: &Job, out: &Path, progress: &Progress) -> Result<(), String> {
    let r = match job.format {
        Format::Png | Format::Tiff | Format::Gif => crate::raster::write(job, out, progress).map(|_| ()),
        Format::Cgm => crate::cgm::write(job, out, progress),
        Format::Ps => crate::pages::write(job, out, progress, true),
        Format::Svg => svg(job, out, progress),
        Format::Pdf => crate::pages::write(job, out, progress, false),
        Format::Pds => pds(job, out),
    };
    if progress.cancelled() {
        let _ = crate::sys::fs::remove_file(out);
        return Err("cancelled".into());
    }
    progress.set(1.0);
    r
}

pub fn io<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

// --- PDS -------------------------------------------------------------------------------

/// The log itself, or the chosen part of it, with the annotations inside the file.
fn pds(job: &Job, out: &Path) -> Result<(), String> {
    use pds_core::write;
    let mut fonts = pds_core::FontLibrary::new(job.font_set);
    let whole = job.y0 <= 0.5 && job.y1 >= job.scene.height - 0.5;
    let mut annots = job.annots.clone();
    let data = if whole {
        let data = crate::sys::fs::read(&job.source).map_err(io)?;
        let items: Vec<Placed> = annots.iter().flat_map(|a| a.items(&mut fonts)).collect();
        write::embed(&data, &items, &crate::annot::to_lines(&annots), &job.scene, &mut fonts)?
    } else {
        annots.retain(|a| {
            let b = a.bounds(&mut fonts);
            b[1] < job.y1 && b[3] > job.y0
        });
        annots.iter_mut().for_each(|a| a.translate(0.0, -job.y0.floor().max(0.0)));
        let items: Vec<Placed> = annots.iter().flat_map(|a| a.items(&mut fonts)).collect();
        let part = write::crop(&job.scene, job.y0, job.y1, &mut fonts);
        write::embed(&part, &items, &crate::annot::to_lines(&annots), &job.scene, &mut fonts)?
    };
    // never leave half a log behind, also when it is saved over itself
    let mut tmp = out.as_os_str().to_owned();
    tmp.push(".part");
    crate::sys::fs::write(&tmp, data).map_err(io)?;
    crate::sys::fs::rename(&tmp, out).map_err(io)?;
    // a file of annotations left by an earlier log of this name must not win over these
    let side = crate::annot::sidecar(out);
    if side.exists() {
        crate::annot::save(&side, &annots, true).map_err(io)?;
    }
    Ok(())
}

// --- vector: shared geometry -----------------------------------------------------------

/// One drawing operation in page units (y down), ready for SVG or PDF.
pub enum Op {
    /// Subpaths of points; `close` per subpath.
    Path { subs: Vec<(Vec<Seg>, bool)>, fill: Option<Fill>, even_odd: bool, stroke: Option<Stroke> },
    Image { x: f32, y: f32, w: f32, h: f32, pixmap: Arc<Pixmap> },
}

#[derive(Clone, Copy)]
pub enum Seg {
    M(f32, f32),
    L(f32, f32),
    C(f32, f32, f32, f32, f32, f32),
}

pub struct Drawn {
    pub op: Op,
    pub clip: Option<[f32; 4]>,
}

fn poly(pts: &[(f32, f32)], close: bool) -> Vec<(Vec<Seg>, bool)> {
    let mut v = Vec::with_capacity(pts.len());
    for (i, p) in pts.iter().enumerate() {
        v.push(if i == 0 { Seg::M(p.0, p.1) } else { Seg::L(p.0, p.1) });
    }
    vec![(v, close)]
}

/// Turn items into vector operations (glyphs become outline paths).
pub fn ops(items: &[Placed], fonts: &mut FontLibrary, y0: f32, y1: f32) -> Vec<Drawn> {
    let mut out = vec![];
    for p in items {
        if p.bbox[3] < y0 || p.bbox[1] > y1 {
            continue;
        }
        let mut clip = p.clip;
        let op = match &p.item {
            Item::Line { a, b, stroke } => Op::Path { subs: poly(&[*a, *b], false), fill: None, even_odd: false, stroke: Some(stroke.clone()) },
            Item::Polyline { pts, stroke, clip_x } => {
                if clip_x.0 > f32::MIN / 2.0 {
                    let c = clip.unwrap_or([f32::MIN, f32::MIN, f32::MAX, f32::MAX]);
                    clip = Some([c[0].max(clip_x.0), c[1], c[2].min(clip_x.1), c[3]]);
                }
                Op::Path { subs: poly(pts, false), fill: None, even_odd: false, stroke: Some(stroke.clone()) }
            }
            Item::Polygon { pts, fill, stroke } => Op::Path { subs: poly(pts, true), fill: fill.clone(), even_odd: true, stroke: stroke.clone() },
            Item::Rect { x, y, w, h, fill, stroke } => {
                let pts = [(*x, *y), (x + w, *y), (x + w, y + h), (*x, y + h)];
                Op::Path { subs: poly(&pts, true), fill: fill.clone(), even_odd: false, stroke: stroke.clone() }
            }
            Item::Image { x, y, w, h, pixmap } => Op::Image { x: *x, y: *y, w: *w, h: *h, pixmap: pixmap.clone() },
            Item::Text { font, x, base, angle, scale, wide, glyphs, color, .. } => {
                let Some(f) = fonts.get(font) else { continue };
                let (c, sn) = (angle.cos(), angle.sin());
                let mut subs = vec![];
                for &(ch, adv) in glyphs {
                    let Some(path) = f.glyph_path(ch) else { continue };
                    let (ox, oy) = (x + adv * c, base - adv * sn);
                    let sw = scale * wide;
                    let t = |px: f32, py: f32| (ox + sw * c * px + scale * sn * py, oy - sw * sn * px + scale * c * py);
                    let mut cur: Vec<Seg> = vec![];
                    let mut last = (0.0, 0.0);
                    for seg in path.segments() {
                        match seg {
                            PathSegment::MoveTo(p) => {
                                if !cur.is_empty() {
                                    subs.push((std::mem::take(&mut cur), true));
                                }
                                let q = t(p.x, p.y);
                                cur.push(Seg::M(q.0, q.1));
                                last = (p.x, p.y);
                            }
                            PathSegment::LineTo(p) => {
                                let q = t(p.x, p.y);
                                cur.push(Seg::L(q.0, q.1));
                                last = (p.x, p.y);
                            }
                            PathSegment::QuadTo(c1, p) => {
                                // quadratic -> cubic
                                let c1a = (last.0 + 2.0 / 3.0 * (c1.x - last.0), last.1 + 2.0 / 3.0 * (c1.y - last.1));
                                let c2a = (p.x + 2.0 / 3.0 * (c1.x - p.x), p.y + 2.0 / 3.0 * (c1.y - p.y));
                                let (a, b, e) = (t(c1a.0, c1a.1), t(c2a.0, c2a.1), t(p.x, p.y));
                                cur.push(Seg::C(a.0, a.1, b.0, b.1, e.0, e.1));
                                last = (p.x, p.y);
                            }
                            PathSegment::CubicTo(c1, c2, p) => {
                                let (a, b, e) = (t(c1.x, c1.y), t(c2.x, c2.y), t(p.x, p.y));
                                cur.push(Seg::C(a.0, a.1, b.0, b.1, e.0, e.1));
                                last = (p.x, p.y);
                            }
                            PathSegment::Close => {
                                if !cur.is_empty() {
                                    subs.push((std::mem::take(&mut cur), true));
                                }
                            }
                        }
                    }
                    if !cur.is_empty() {
                        subs.push((cur, true));
                    }
                }
                Op::Path { subs, fill: Some(Fill { color: *color, bg: None, pattern: None }), even_odd: true, stroke: None }
            }
        };
        out.push(Drawn { op, clip });
    }
    out
}

/// Patterns that are not plain colour.
pub fn real_pattern(f: &Fill) -> Option<&Pattern> {
    f.pattern.as_ref().filter(|p| !p.is_solid())
}

fn png_bytes(pix: &Pixmap) -> Vec<u8> {
    let mut buf = vec![];
    {
        let mut enc = png::Encoder::new(&mut buf, pix.width(), pix.height());
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        if let Ok(mut w) = enc.write_header() {
            // stored premultiplied; alpha is 0 or 255, so the colour bytes are unchanged
            let _ = w.write_image_data(pix.data());
        }
    }
    buf
}

// --- SVG -------------------------------------------------------------------------------

fn hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

fn svg(job: &Job, out: &Path, progress: &Progress) -> Result<(), String> {
    use base64::Engine;
    let mut fonts = FontLibrary::new(job.font_set);
    let mut items: Vec<Placed> = job.scene.items.clone();
    items.extend(job.overlay.iter().cloned());
    let drawn = ops(&items, &mut fonts, job.y0, job.y1);
    let (w, h) = (job.width, job.y1 - job.y0);
    let mut f = BufWriter::new(crate::sys::fs::File::create(out).map_err(io)?);
    let mut defs = String::new();
    let mut pats: HashMap<String, String> = HashMap::new();
    let mut clips: HashMap<[i32; 4], String> = HashMap::new();
    let mut body = String::new();
    let n = drawn.len().max(1);
    for (i, d) in drawn.iter().enumerate() {
        if i % 20000 == 0 {
            progress.set(i as f32 / n as f32 * 0.9);
            if progress.cancelled() {
                return Err("cancelled".into());
            }
        }
        let clip_attr = match d.clip {
            None => String::new(),
            Some(c) => {
                let key = [c[0].max(-1e6) as i32, c[1].max(-1e6) as i32, c[2].min(1e6) as i32, c[3].min(1e6) as i32];
                let id = clips.len();
                let name = clips
                    .entry(key)
                    .or_insert_with(|| {
                        let _ = write!(defs, "<clipPath id=\"c{id}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/></clipPath>", key[0], key[1], key[2] - key[0], key[3] - key[1]);
                        format!("c{id}")
                    })
                    .clone();
                format!(" clip-path=\"url(#{name})\"")
            }
        };
        match &d.op {
            Op::Image { x, y, w, h, pixmap } => {
                let data = base64::engine::general_purpose::STANDARD.encode(png_bytes(pixmap));
                let _ = write!(body, "<image x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" preserveAspectRatio=\"none\" style=\"image-rendering:pixelated\" href=\"data:image/png;base64,{data}\"{clip_attr}/>");
            }
            Op::Path { subs, fill, even_odd, stroke } => {
                let mut dstr = String::new();
                for (segs, close) in subs {
                    for s in segs {
                        let _ = match *s {
                            Seg::M(x, y) => write!(dstr, "M{x:.2} {y:.2}"),
                            Seg::L(x, y) => write!(dstr, "L{x:.2} {y:.2}"),
                            Seg::C(a, b, c, d, e, g) => write!(dstr, "C{a:.2} {b:.2} {c:.2} {d:.2} {e:.2} {g:.2}"),
                        };
                    }
                    if *close {
                        dstr.push('Z');
                    }
                }
                let mut attrs = String::new();
                match fill {
                    None => attrs.push_str(" fill=\"none\""),
                    Some(fl) => match real_pattern(fl) {
                        None => {
                            let _ = write!(attrs, " fill=\"{}\"", hex(fl.color));
                        }
                        Some(p) => {
                            let key = format!("{:?}{:?}{:?}", p.rows, fl.color, fl.bg);
                            let id = pats.len();
                            let name = pats
                                .entry(key)
                                .or_insert_with(|| {
                                    let _ = write!(defs, "<pattern id=\"p{id}\" patternUnits=\"userSpaceOnUse\" width=\"{}\" height=\"{}\">", p.w, p.h);
                                    if let Some(bg) = fl.bg {
                                        let _ = write!(defs, "<rect width=\"{}\" height=\"{}\" fill=\"{}\"/>", p.w, p.h, hex(bg));
                                    }
                                    let _ = write!(defs, "<path fill=\"{}\" d=\"", hex(fl.color));
                                    for yy in 0..p.h {
                                        for xx in 0..p.w {
                                            if p.bit(xx, yy) {
                                                let _ = write!(defs, "M{xx} {yy}h1v1h-1Z");
                                            }
                                        }
                                    }
                                    defs.push_str("\"/></pattern>");
                                    format!("p{id}")
                                })
                                .clone();
                            let _ = write!(attrs, " fill=\"url(#{name})\"");
                        }
                    },
                }
                if *even_odd && fill.is_some() {
                    attrs.push_str(" fill-rule=\"evenodd\"");
                }
                if let Some(s) = stroke {
                    let _ = write!(attrs, " stroke=\"{}\" stroke-width=\"{}\"", hex(s.color), s.width.max(0.5));
                    if let Some(dash) = &s.dash {
                        let v: Vec<String> = dash.iter().map(|d| format!("{}", d.max(0.01))).collect();
                        let _ = write!(attrs, " stroke-dasharray=\"{}\"", v.join(" "));
                    }
                }
                let _ = write!(body, "<path d=\"{dstr}\"{attrs}{clip_attr}/>");
            }
        }
        body.push('\n');
    }
    // 1 unit = 1/200 inch
    write!(
        f,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}in\" height=\"{}in\" viewBox=\"0 {} {} {}\">\n<defs>{defs}</defs>\n<rect x=\"0\" y=\"{}\" width=\"{w}\" height=\"{h}\" fill=\"white\"/>\n<g stroke-linecap=\"butt\">\n{body}</g>\n</svg>\n",
        w / 200.0, h / 200.0, job.y0, w, h, job.y0
    )
    .map_err(io)?;
    f.flush().map_err(io)?;
    Ok(())
}
