//! PDF and PostScript. Both use the same page content (PDF operators); the PostScript file
//! starts with a prolog that defines them.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use pds_core::scene::{Fill, Pattern, Placed, Rgb};
use pds_core::FontLibrary;
use tiny_skia::Pixmap;

use crate::export::{io, ops, real_pattern, Job, Op, Progress, Seg};

/// Points per page unit.
const S: f32 = 72.0 / 200.0;
/// The longest page PDF allows, in page units.
const MAX_PAGE: f32 = 200.0 * 200.0;

struct PdfWriter {
    buf: Vec<u8>,
    offsets: Vec<usize>,
}

impl PdfWriter {
    fn new() -> PdfWriter {
        PdfWriter { buf: b"%PDF-1.5\n%\xe2\xe3\xcf\xd3\n".to_vec(), offsets: vec![0] }
    }
    /// Reserve an object number.
    fn alloc(&mut self) -> usize {
        self.offsets.push(0);
        self.offsets.len() - 1
    }
    fn obj(&mut self, id: usize, body: &str) {
        self.offsets[id] = self.buf.len();
        self.buf.extend_from_slice(format!("{id} 0 obj\n{body}\nendobj\n").as_bytes());
    }
    fn stream(&mut self, id: usize, dict: &str, data: &[u8]) {
        let z = miniz_oxide::deflate::compress_to_vec_zlib(data, 6);
        self.offsets[id] = self.buf.len();
        self.buf.extend_from_slice(format!("{id} 0 obj\n<< {dict} /Filter /FlateDecode /Length {} >>\nstream\n", z.len()).as_bytes());
        self.buf.extend_from_slice(&z);
        self.buf.extend_from_slice(b"\nendstream\nendobj\n");
    }
    fn finish(mut self, root: usize) -> Vec<u8> {
        let xref = self.buf.len();
        let mut x = format!("xref\n0 {}\n0000000000 65535 f \n", self.offsets.len());
        for o in &self.offsets[1..] {
            let _ = writeln!(x, "{o:010} 00000 n ");
        }
        let _ = write!(x, "trailer\n<< /Size {} /Root {root} 0 R >>\nstartxref\n{xref}\n%%EOF\n", self.offsets.len());
        self.buf.extend_from_slice(x.as_bytes());
        self.buf
    }
}

fn rgbf(c: Rgb) -> String {
    format!("{:.3} {:.3} {:.3}", c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0)
}

/// PostScript versions of the PDF operators the pages use.
const PROLOG: &str = "\
/bd{bind def}bind def
/m{moveto}bd/l{lineto}bd/c{curveto}bd/h{closepath}bd/n{newpath}bd/q{gsave}bd/Q{grestore}bd
/cm{6 array astore concat}bd/w{setlinewidth}bd/d{setdash}bd/J{setlinecap}bd/j{setlinejoin}bd/W{clip}bd
/re{4 2 roll moveto 1 index 0 rlineto 0 exch rlineto neg 0 rlineto closepath}bd
/fp null def/fc[0 0 0]def/sc[0 0 0]def
/rg{3 array astore/fc exch def/fp null def}bd/RG{3 array astore/sc exch def}bd
/cs{pop}bd/scn{load/fp exch def}bd
/F{fp null eq{fc aload pop setrgbcolor}{fp setpattern}ifelse}bd
/f{F fill}bd/f*{F eofill}bd/S{sc aload pop setrgbcolor stroke}bd
/B{gsave f grestore S}bd/B*{gsave f* grestore S}bd
";

/// A picture as PostScript: colour-key masked, so see-through pixels stay see-through.
fn ps_image(pix: &Pixmap) -> String {
    let used: std::collections::HashSet<[u8; 3]> = pix.data().chunks_exact(4).filter(|p| p[3] > 127).map(|p| [p[0], p[1], p[2]]).collect();
    let key = (0..=255u8).flat_map(|a| (0..=255u8).map(move |b| [254 - a % 2, a, b])).find(|k| !used.contains(k)).unwrap_or([1, 2, 3]);
    let rgb: Vec<u8> = pix.data().chunks_exact(4).flat_map(|p| if p[3] > 127 { [p[0], p[1], p[2]] } else { key }).collect();
    let data = miniz_oxide::deflate::compress_to_vec_zlib(&rgb, 6);
    let (w, h) = (pix.width(), pix.height());
    let mut s = format!(
        "/DeviceRGB setcolorspace\n<</ImageType 4/Width {w}/Height {h}/BitsPerComponent 8/Decode[0 1 0 1 0 1]/ImageMatrix[{w} 0 0 -{h} 0 {h}]/MaskColor[{} {} {}]/DataSource currentfile/ASCIIHexDecode filter/FlateDecode filter>>image\n",
        key[0], key[1], key[2]
    );
    for line in data.chunks(60) {
        s.extend(line.iter().map(|b| format!("{b:02x}")));
        s.push('\n');
    }
    s.push_str(">\n");
    s
}

/// The tile of a fill pattern, pattern space y up.
fn tile(p: &Pattern, fl: &Fill, ps: bool) -> String {
    let (set, rect) = if ps { ("setrgbcolor", "rectfill") } else { ("rg", "re") };
    let mut t = String::new();
    if let Some(bg) = fl.bg {
        let _ = writeln!(t, "{} {set} 0 0 {} {} {rect}{}", rgbf(bg), p.w, p.h, if ps { "" } else { " f" });
    }
    let _ = write!(t, "{} {set} ", rgbf(fl.color));
    for y in 0..p.h {
        for x in 0..p.w {
            if p.bit(x, y) {
                let _ = write!(t, "{x} {} 1 1 {rect} ", p.h - 1 - y);
            }
        }
    }
    if !ps {
        t.push('f');
    }
    t
}

pub fn write(job: &Job, out: &Path, progress: &Progress, ps: bool) -> Result<(), String> {
    let mut fonts = FontLibrary::new(job.font_set);
    let mut items: Vec<Placed> = job.scene.items.clone();
    items.extend(job.overlay.iter().cloned());
    // the log sits in the middle of the paper, made smaller if it is too wide
    let paper = job.opts.paper;
    let pw = if paper.w > 0.0 { paper.w } else { job.width };
    let k = (pw / job.width).min(1.0);
    let ox = (pw - job.width * k) / 2.0;
    let room = if paper.h > 0.0 { paper.h } else { MAX_PAGE } - paper.top - paper.bottom;
    let len = (room / k).max(50.0);
    let n_pages = ((job.y1 - job.y0) / len - 1e-4).ceil().max(1.0) as usize;

    let mut pdf = PdfWriter::new();
    let catalog = pdf.alloc();
    let pages = pdf.alloc();
    let mut kids = vec![];
    let mut doc = format!("%!PS-Adobe-3.0\n%%Creator: Superview\n%%LanguageLevel: 3\n%%Pages: {n_pages}\n%%EndComments\n{PROLOG}%%EndProlog\n");
    for pg in 0..n_pages {
        if progress.cancelled() {
            return Err("cancelled".into());
        }
        let py0 = job.y0 + pg as f32 * len;
        let py1 = (py0 + len).min(job.y1);
        let ph = if paper.h > 0.0 { paper.h } else { paper.top + paper.bottom + (py1 - py0) * k };
        let drawn = ops(&items, &mut fonts, py0, py1);
        let mut c = String::new();
        // page units, y down, with this page's range starting below the top margin
        let sk = S * k;
        let origin = (ph - paper.top) * S + py0 * sk;
        let _ = writeln!(c, "{sk} 0 0 {} {} {} cm 0 J 0 j", -sk, ox * S, origin);
        let _ = writeln!(c, "0 {py0} {} {} re W n 1 1 1 rg 0 {py0} {} {} re f", job.width, py1 - py0, job.width, py1 - py0);
        let mut images: Vec<(String, usize)> = vec![];
        let mut patterns: HashMap<String, String> = HashMap::new();
        let mut pattern_ids: Vec<(String, usize)> = vec![];
        let mut setup = String::new();
        for d in &drawn {
            let _ = writeln!(c, "q");
            if let Some(cl) = d.clip {
                let (x0, y0, x1, y1) = (cl[0].max(-1e5), cl[1].max(py0 - 10.0), cl[2].min(1e5), cl[3].min(py1 + 10.0));
                if x1 > x0 && y1 > y0 {
                    let _ = writeln!(c, "{x0} {y0} {} {} re W n", x1 - x0, y1 - y0);
                }
            }
            match &d.op {
                Op::Image { x, y, w, h, pixmap } => {
                    // image space is the unit square, y up; flip it into our y-down space
                    let _ = writeln!(c, "{w} 0 0 {} {x} {} cm", -h, y + h);
                    if ps {
                        c += &ps_image(pixmap);
                    } else {
                        let img = pdf.alloc();
                        let smask = pdf.alloc();
                        let name = format!("Im{img}");
                        let (iw, ih) = (pixmap.width(), pixmap.height());
                        let rgb: Vec<u8> = pixmap.data().chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
                        let alpha: Vec<u8> = pixmap.data().chunks_exact(4).map(|p| p[3]).collect();
                        pdf.stream(smask, &format!("/Type /XObject /Subtype /Image /Width {iw} /Height {ih} /ColorSpace /DeviceGray /BitsPerComponent 8 /Interpolate false"), &alpha);
                        pdf.stream(img, &format!("/Type /XObject /Subtype /Image /Width {iw} /Height {ih} /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask {smask} 0 R /Interpolate false"), &rgb);
                        let _ = writeln!(c, "/{name} Do");
                        images.push((name, img));
                    }
                }
                Op::Path { subs, fill, even_odd, stroke } => {
                    let mut path = String::new();
                    for (segs, close) in subs {
                        for sg in segs {
                            let _ = match *sg {
                                Seg::M(x, y) => write!(path, "{x:.2} {y:.2} m "),
                                Seg::L(x, y) => write!(path, "{x:.2} {y:.2} l "),
                                Seg::C(a, b, cc, dd, e, g) => write!(path, "{a:.2} {b:.2} {cc:.2} {dd:.2} {e:.2} {g:.2} c "),
                            };
                        }
                        if *close {
                            path.push_str("h ");
                        }
                    }
                    if path.is_empty() {
                        let _ = writeln!(c, "Q");
                        continue;
                    }
                    if let Some(fl) = fill {
                        match real_pattern(fl) {
                            None => {
                                let _ = write!(c, "{} rg ", rgbf(fl.color));
                            }
                            Some(p) => {
                                // patterns sit in the page's default space (y up), offset so the
                                // tiles fall where the screen has them
                                let next = patterns.len();
                                let name = patterns.entry(format!("{:?}{:?}{:?}", p.rows, fl.color, fl.bg)).or_insert_with(|| {
                                    let name = format!("P{next}");
                                    let matrix = format!("{sk} 0 0 {sk} {} {}", ox * S, origin.rem_euclid(p.h as f32 * sk));
                                    let dict = format!("/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 {} {}] /XStep {} /YStep {}", p.w, p.h, p.w, p.h);
                                    let cell = tile(p, fl, ps);
                                    if ps {
                                        let _ = writeln!(setup, "/{name} <<{dict} /PaintProc{{pop {cell}}}>>[{matrix}]makepattern def");
                                    } else {
                                        let id = pdf.alloc();
                                        pdf.stream(id, &format!("/Type /Pattern {dict} /Resources << >> /Matrix [{matrix}]"), cell.as_bytes());
                                        pattern_ids.push((name.clone(), id));
                                    }
                                    name
                                });
                                let _ = write!(c, "/Pattern cs /{name} scn ");
                            }
                        }
                    }
                    if let Some(st) = stroke {
                        let _ = write!(c, "{} RG {} w ", rgbf(st.color), st.width.max(0.5));
                        if let Some(dash) = &st.dash {
                            let v: Vec<String> = dash.iter().map(|d| format!("{}", d.max(0.01))).collect();
                            let _ = write!(c, "[{}] 0 d ", v.join(" "));
                        }
                    }
                    let paint = match (fill.is_some(), stroke.is_some(), *even_odd) {
                        (true, true, true) => "B*",
                        (true, true, false) => "B",
                        (true, false, true) => "f*",
                        (true, false, false) => "f",
                        (false, true, _) => "S",
                        (false, false, _) => "n",
                    };
                    let _ = writeln!(c, "{path}{paint}");
                }
            }
            let _ = writeln!(c, "Q");
        }
        progress.set((pg + 1) as f32 / n_pages as f32 * 0.95);
        if ps {
            let _ = write!(doc, "%%Page: {0} {0}\n<</PageSize[{1:.2} {2:.2}]>>setpagedevice\nsave\n{setup}{c}restore showpage\n", pg + 1, pw * S, ph * S);
            continue;
        }
        let content = pdf.alloc();
        pdf.stream(content, "", c.as_bytes());
        let mut res = String::new();
        for (kind, list) in [("XObject", &images), ("Pattern", &pattern_ids)] {
            if !list.is_empty() {
                let _ = write!(res, "/{kind} << ");
                res.extend(list.iter().map(|(n, id)| format!("/{n} {id} 0 R ")));
                res += ">> ";
            }
        }
        let page = pdf.alloc();
        pdf.obj(page, &format!("<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 {:.2} {:.2}] /Contents {content} 0 R /Resources << {res}>> >>", pw * S, ph * S));
        kids.push(page);
    }
    if ps {
        doc += "%%EOF\n";
        return crate::sys::fs::write(out, doc).map_err(io);
    }
    let kids_s: Vec<String> = kids.iter().map(|k| format!("{k} 0 R")).collect();
    pdf.obj(pages, &format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids_s.join(" "), kids.len()));
    pdf.obj(catalog, &format!("<< /Type /Catalog /Pages {pages} 0 R >>"));
    crate::sys::fs::write(out, pdf.finish(catalog)).map_err(io)
}
