//! Image files: PNG, TIFF (LZW, PackBits, uncompressed, or black-and-white fax) and GIF. Long
//! logs can be cut into pages, each in its own numbered file.

use crate::sys::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use pds_core::{FontLibrary, Renderer, View};
use tiny_skia::Pixmap;

use crate::export::{io, Format, Job, Progress};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TiffKind {
    #[default]
    Lzw,
    /// CCITT group 4, black and white.
    G4,
    PackBits,
    None,
}

impl TiffKind {
    pub const ALL: [(TiffKind, &'static str); 4] =
        [(TiffKind::Lzw, "LZW"), (TiffKind::G4, "Fax G4 (black and white)"), (TiffKind::PackBits, "PackBits"), (TiffKind::None, "None")];
}

/// GIF files taller than this don't open in many programs (PDSView's limit too).
const GIF_MAX: u32 = 32766;

/// The output files: (path, first page unit, last page unit).
fn pages(job: &Job, out: &Path) -> Vec<(PathBuf, f32, f32)> {
    let zoom = job.dpi / 200.0;
    let mut len = if job.opts.page_len > 0.0 { job.opts.page_len } else { job.y1 - job.y0 };
    if job.format == Format::Gif {
        len = len.min(GIF_MAX as f32 / zoom);
    }
    let len = len.max(50.0);
    let step = (len - job.opts.overlap.max(0.0)).max(len * 0.1);
    let mut v = vec![];
    let mut a = job.y0;
    loop {
        let b = (a + len).min(job.y1);
        v.push((a, b));
        if b >= job.y1 - 0.5 {
            break;
        }
        a += step;
    }
    let n = v.len();
    let stem = out.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    v.into_iter()
        .enumerate()
        .map(|(i, (a, b))| (if n == 1 { out.to_path_buf() } else { out.with_file_name(format!("{stem}_{}.{}", i + 1, job.format.ext())) }, a, b))
        .collect()
}

/// Write the image file(s). Returns them.
pub fn write(job: &Job, out: &Path, progress: &Progress) -> Result<Vec<PathBuf>, String> {
    let all = pages(job, out);
    let n = all.len();
    let mut done = vec![];
    for (i, (path, a, b)) in all.into_iter().enumerate() {
        done.push(path.clone());
        let frac = |f: f32| progress.set((i as f32 + f) / n as f32);
        if let Err(e) = page(job, &path, a, b, progress, &frac) {
            for f in &done {
                let _ = crate::sys::fs::remove_file(f);
            }
            return Err(e);
        }
    }
    Ok(done)
}

fn page(job: &Job, out: &Path, y0: f32, y1: f32, progress: &Progress, frac: &dyn Fn(f32)) -> Result<(), String> {
    let zoom = job.dpi / 200.0;
    let w = (job.width * zoom).round().max(1.0) as u32;
    let h = ((y1 - y0) * zoom).round().max(1.0) as u32;
    let file = BufWriter::new(File::create(out).map_err(io)?);
    let mut sink: Box<dyn Sink> = match job.format {
        Format::Png => Box::new(Png::new(file, w, h, job.dpi)?),
        Format::Tiff => Box::new(Tiff::new(file, w, h, job.dpi, job.opts.tiff).map_err(io)?),
        _ => Box::new(Gif::new(file, w, h)?),
    };
    let mut fonts = FontLibrary::new(job.font_set);
    let mut r = Renderer::default();
    // smoothed edges would use up a GIF's 256 colours and break up in black and white
    r.anti_alias = !job.crisp && job.format != Format::Gif && !(job.format == Format::Tiff && job.opts.tiff == TiffKind::G4);
    r.font_weight_px = job.font_weight_px;
    // in strips, so long logs never sit in memory whole
    let mut y = 0u32;
    while y < h {
        if progress.cancelled() {
            return Err("cancelled".into());
        }
        let sh = 1024.min(h - y);
        let view = View { x0: 0.0, y0: y0 + y as f32 / zoom, zoom, width: w, height: sh };
        let mut pix = Pixmap::new(w, sh).ok_or("image too large")?;
        r.render(&job.scene, &mut fonts, &view, &mut pix);
        r.draw_items(&job.overlay, &mut fonts, &view, &mut pix);
        let rgb: Vec<u8> = pix.data().chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        sink.rows(&rgb)?;
        y += sh;
        frac(y as f32 / h as f32);
    }
    sink.finish()
}

/// Takes RGB rows, top to bottom.
trait Sink {
    fn rows(&mut self, rgb: &[u8]) -> Result<(), String>;
    fn finish(&mut self) -> Result<(), String>;
}

// --- PNG ---------------------------------------------------------------------------------

struct Png(Option<png::StreamWriter<'static, BufWriter<File>>>);

impl Png {
    fn new(file: BufWriter<File>, w: u32, h: u32, dpi: f32) -> Result<Png, String> {
        let mut enc = png::Encoder::new(file, w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let ppm = (dpi / 0.0254).round() as u32;
        enc.set_pixel_dims(Some(png::PixelDimensions { xppu: ppm, yppu: ppm, unit: png::Unit::Meter }));
        Ok(Png(Some(enc.write_header().map_err(io)?.into_stream_writer().map_err(io)?)))
    }
}

impl Sink for Png {
    fn rows(&mut self, rgb: &[u8]) -> Result<(), String> {
        self.0.as_mut().unwrap().write_all(rgb).map_err(io)
    }
    fn finish(&mut self) -> Result<(), String> {
        self.0.take().unwrap().finish().map_err(io)
    }
}

// --- TIFF --------------------------------------------------------------------------------

/// A minimal baseline TIFF writer; strips go to disk as they come.
struct Tiff {
    out: BufWriter<File>,
    w: u32,
    h: u32,
    dpi: f32,
    kind: TiffKind,
    pending: Vec<u8>,
    row: usize,
    offsets: Vec<u32>,
    counts: Vec<u32>,
}

const ROWS_PER_STRIP: u32 = 64;

impl Tiff {
    fn new(mut out: BufWriter<File>, w: u32, h: u32, dpi: f32, kind: TiffKind) -> std::io::Result<Self> {
        // header; the IFD offset is filled in by finish()
        out.write_all(&[b'I', b'I', 42, 0, 0, 0, 0, 0])?;
        Ok(Tiff { out, w, h, dpi, kind, pending: vec![], row: 0, offsets: vec![], counts: vec![] })
    }

    fn pos(&mut self) -> std::io::Result<u32> {
        let p = self.out.stream_position()?;
        u32::try_from(p).map_err(|_| std::io::Error::other("TIFF larger than 4 GB"))
    }

    fn strip(&mut self, rgb: &[u8]) -> std::io::Result<()> {
        let w = self.w as usize;
        let data = match self.kind {
            TiffKind::Lzw => weezl::encode::Encoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8).encode(rgb).map_err(std::io::Error::other)?,
            TiffKind::None => rgb.to_vec(),
            TiffKind::PackBits => rgb.chunks_exact(w * 3).flat_map(packbits).collect(),
            TiffKind::G4 => {
                let first = self.row;
                let rows: Vec<Vec<bool>> =
                    rgb.chunks_exact(w * 3).enumerate().map(|(y, r)| r.chunks_exact(3).enumerate().map(|(x, p)| is_black(p, x, first + y)).collect()).collect();
                g4(&rows, w)
            }
        };
        self.row += rgb.len() / (w * 3);
        let at = self.pos()?;
        self.out.write_all(&data)?;
        if data.len() % 2 == 1 {
            self.out.write_all(&[0])?; // keep word alignment
        }
        self.offsets.push(at);
        self.counts.push(data.len() as u32);
        Ok(())
    }

    fn end(&mut self) -> std::io::Result<()> {
        let rest = std::mem::take(&mut self.pending);
        if !rest.is_empty() {
            self.strip(&rest)?;
        }
        let n = self.offsets.len() as u32;
        // out-of-line values: bits per sample, offsets, counts, resolutions
        let bps_at = self.pos()?;
        for _ in 0..3 {
            self.out.write_all(&8u16.to_le_bytes())?;
        }
        let off_at = self.pos()?;
        for o in &self.offsets {
            self.out.write_all(&o.to_le_bytes())?;
        }
        let cnt_at = self.pos()?;
        for c in &self.counts {
            self.out.write_all(&c.to_le_bytes())?;
        }
        let res_at = self.pos()?;
        let dpi = self.dpi.round().max(1.0) as u32;
        for _ in 0..2 {
            self.out.write_all(&dpi.to_le_bytes())?;
            self.out.write_all(&1u32.to_le_bytes())?;
        }
        let ifd_at = self.pos()?;
        // a single offset/count is stored in the entry itself
        let (off_v, cnt_v) = if n == 1 { (self.offsets[0], self.counts[0]) } else { (off_at, cnt_at) };
        let mono = self.kind == TiffKind::G4;
        let compression = match self.kind {
            TiffKind::Lzw => 5,
            TiffKind::G4 => 4,
            TiffKind::PackBits => 32773,
            TiffKind::None => 1,
        };
        let entries: [(u16, u16, u32, u32); 13] = [
            (256, 4, 1, self.w),
            (257, 4, 1, self.h),
            if mono { (258, 3, 1, 1) } else { (258, 3, 3, bps_at) },
            (259, 3, 1, compression),
            (262, 3, 1, if mono { 0 } else { 2 }), // white is zero, or RGB
            (273, 4, n, off_v),
            (277, 3, 1, if mono { 1 } else { 3 }),
            (278, 4, 1, ROWS_PER_STRIP),
            (279, 4, n, cnt_v),
            (282, 5, 1, res_at),
            (283, 5, 1, res_at + 8),
            (284, 3, 1, 1),
            (296, 3, 1, 2), // inch
        ];
        self.out.write_all(&(entries.len() as u16).to_le_bytes())?;
        for (tag, typ, count, value) in entries {
            self.out.write_all(&tag.to_le_bytes())?;
            self.out.write_all(&typ.to_le_bytes())?;
            self.out.write_all(&count.to_le_bytes())?;
            if typ == 3 && count == 1 {
                self.out.write_all(&(value as u16).to_le_bytes())?;
                self.out.write_all(&[0, 0])?;
            } else {
                self.out.write_all(&value.to_le_bytes())?;
            }
        }
        self.out.write_all(&0u32.to_le_bytes())?;
        self.out.seek(SeekFrom::Start(4))?;
        self.out.write_all(&ifd_at.to_le_bytes())?;
        self.out.flush()
    }
}

impl Sink for Tiff {
    fn rows(&mut self, rgb: &[u8]) -> Result<(), String> {
        self.pending.extend_from_slice(rgb);
        let n = ROWS_PER_STRIP as usize * self.w as usize * 3;
        while self.pending.len() >= n {
            let rest = self.pending.split_off(n);
            let strip = std::mem::replace(&mut self.pending, rest);
            self.strip(&strip).map_err(io)?;
        }
        Ok(())
    }
    fn finish(&mut self) -> Result<(), String> {
        self.end().map_err(io)
    }
}

fn packbits(row: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    let run = |i: usize| row[i..].iter().take(128).take_while(|&&b| b == row[i]).count();
    let mut i = 0;
    while i < row.len() {
        let n = run(i);
        if n >= 3 {
            out.extend([(257 - n) as u8, row[i]]);
            i += n;
        } else {
            let a = i;
            while i < row.len() && i - a < 128 && run(i) < 3 {
                i += 1;
            }
            out.push((i - a - 1) as u8);
            out.extend_from_slice(&row[a..i]);
        }
    }
    out
}

/// Colours become a dot pattern as dark as they are.
fn is_black(p: &[u8], x: usize, y: usize) -> bool {
    const BAYER: [[u32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let lum = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
    lum < 250 && lum < BAYER[y % 4][x % 4] * 16 + 8
}

// CCITT T.4 run codes: (bits, length), white and black, 0-63 then multiples of 64 up to 1728.
#[rustfmt::skip]
const WHITE: [&str; 91] = [
    "00110101", "000111", "0111", "1000", "1011", "1100", "1110", "1111", "10011", "10100", "00111", "01000", "001000", "000011", "110100", "110101",
    "101010", "101011", "0100111", "0001100", "0001000", "0010111", "0000011", "0000100", "0101000", "0101011", "0010011", "0100100", "0011000", "00000010", "00000011", "00011010",
    "00011011", "00010010", "00010011", "00010100", "00010101", "00010110", "00010111", "00101000", "00101001", "00101010", "00101011", "00101100", "00101101", "00000100", "00000101", "00001010",
    "00001011", "01010010", "01010011", "01010100", "01010101", "00100100", "00100101", "01011000", "01011001", "01011010", "01011011", "01001010", "01001011", "00110010", "00110011", "00110100",
    "11011", "10010", "010111", "0110111", "00110110", "00110111", "01100100", "01100101", "01101000", "01100111", "011001100", "011001101", "011010010", "011010011", "011010100", "011010101",
    "011010110", "011010111", "011011000", "011011001", "011011010", "011011011", "010011000", "010011001", "010011010", "011000", "010011011",
];
#[rustfmt::skip]
const BLACK: [&str; 91] = [
    "0000110111", "010", "11", "10", "011", "0011", "0010", "00011", "000101", "000100", "0000100", "0000101", "0000111", "00000100", "00000111", "000011000",
    "0000010111", "0000011000", "0000001000", "00001100111", "00001101000", "00001101100", "00000110111", "00000101000", "00000010111", "00000011000", "000011001010", "000011001011", "000011001100", "000011001101", "000001101000", "000001101001",
    "000001101010", "000001101011", "000011010010", "000011010011", "000011010100", "000011010101", "000011010110", "000011010111", "000001101100", "000001101101", "000011011010", "000011011011", "000001010100", "000001010101", "000001010110", "000001010111",
    "000001100100", "000001100101", "000001010010", "000001010011", "000000100100", "000000110111", "000000111000", "000000100111", "000000101000", "000001011000", "000001011001", "000000101011", "000000101100", "000001011010", "000001100110", "000001100111",
    "0000001111", "000011001000", "000011001001", "000001011011", "000000110011", "000000110100", "000000110101", "0000001101100", "0000001101101", "0000001001010", "0000001001011", "0000001001100", "0000001001101", "0000001110010", "0000001110011", "0000001110100",
    "0000001110101", "0000001110110", "0000001110111", "0000001010010", "0000001010011", "0000001010100", "0000001010101", "0000001011010", "0000001011011", "0000001100100", "0000001100101",
];
/// 1792 and up, both colours.
const LONG: [&str; 13] = [
    "00000001000", "00000001100", "00000001101", "000000010010", "000000010011", "000000010100", "000000010101", "000000010110", "000000010111", "000000011100",
    "000000011101", "000000011110", "000000011111",
];

struct Bits {
    out: Vec<u8>,
    n: usize,
}

impl Bits {
    fn put(&mut self, code: &str) {
        for c in code.bytes() {
            if self.n % 8 == 0 {
                self.out.push(0);
            }
            if c == b'1' {
                *self.out.last_mut().unwrap() |= 0x80 >> (self.n % 8);
            }
            self.n += 1;
        }
    }
    fn run(&mut self, mut len: usize, black: bool) {
        let t = if black { &BLACK } else { &WHITE };
        while len >= 2560 {
            self.put(LONG[12]);
            len -= 2560;
        }
        if len >= 1792 {
            self.put(LONG[(len - 1792) / 64]);
        } else if len >= 64 {
            self.put(t[63 + len / 64]);
        }
        self.put(t[len % 64]);
    }
}

/// CCITT T.6 (group 4) encoding of one strip; true = black.
fn g4(rows: &[Vec<bool>], w: usize) -> Vec<u8> {
    let mut b = Bits { out: vec![], n: 0 };
    let blank = vec![false; w];
    let mut above = &blank;
    // next position after `from` where the colour differs from `c`
    let change = |row: &[bool], from: usize, c: bool| (from..w).find(|&i| row[i] != c).unwrap_or(w);
    for row in rows {
        let (mut a0, mut first, mut c) = (0usize, true, false);
        while a0 < w {
            let a1 = change(row, a0, c);
            // b1: the first change on the line above, right of a0, to the colour opposite a0's
            let mut b1 = if first { 0 } else { a0 + 1 };
            while b1 < w && !(above[b1] != c && (if b1 == 0 { false } else { above[b1 - 1] }) == c) {
                b1 += 1;
            }
            let b2 = change(above, b1, !c);
            if b2 < a1 {
                b.put("0001"); // pass
                a0 = b2;
                first = false;
                continue;
            }
            let d = a1 as i64 - b1 as i64;
            if d.abs() <= 3 {
                b.put(match d {
                    0 => "1",
                    1 => "011",
                    2 => "000011",
                    3 => "0000011",
                    -1 => "010",
                    -2 => "000010",
                    _ => "0000010",
                });
                a0 = a1;
                c = !c;
            } else {
                let a2 = change(row, a1, !c);
                b.put("001");
                b.run(a1 - a0, c);
                b.run(a2 - a1, !c);
                a0 = a2;
            }
            first = false;
        }
        above = row;
    }
    b.put("000000000001000000000001");
    b.out
}

// --- GIF ---------------------------------------------------------------------------------

struct Gif {
    out: BufWriter<File>,
    w: u32,
    h: u32,
    palette: Vec<[u8; 3]>,
    index: std::collections::HashMap<[u8; 3], u8>,
    pixels: Vec<u8>,
}

impl Gif {
    fn new(out: BufWriter<File>, w: u32, h: u32) -> Result<Gif, String> {
        if w > 65535 {
            return Err("a GIF can't be that wide; lower the resolution".into());
        }
        Ok(Gif { out, w, h, palette: vec![], index: Default::default(), pixels: vec![] })
    }
    fn color(&mut self, c: [u8; 3]) -> u8 {
        if let Some(&i) = self.index.get(&c) {
            return i;
        }
        let i = if self.palette.len() < 256 {
            self.palette.push(c);
            (self.palette.len() - 1) as u8
        } else {
            let dist = |p: &[u8; 3]| (0..3).map(|k| (p[k] as i32 - c[k] as i32).pow(2)).sum::<i32>();
            (0..256).min_by_key(|&i| dist(&self.palette[i])).unwrap_or(0) as u8
        };
        self.index.insert(c, i);
        i
    }
}

impl Sink for Gif {
    fn rows(&mut self, rgb: &[u8]) -> Result<(), String> {
        for p in rgb.chunks_exact(3) {
            let i = self.color([p[0], p[1], p[2]]);
            self.pixels.push(i);
        }
        Ok(())
    }
    fn finish(&mut self) -> Result<(), String> {
        let size = [(self.w as u16).to_le_bytes(), (self.h as u16).to_le_bytes()].concat();
        let mut head = b"GIF87a".to_vec();
        head.extend(&size);
        head.extend([0xf7, 0, 0]); // 256-colour table
        let mut table = self.palette.concat();
        table.resize(768, 0);
        head.extend(table);
        head.extend([b',', 0, 0, 0, 0]);
        head.extend(&size);
        head.extend([0, 8]);
        self.out.write_all(&head).map_err(io)?;
        let data = weezl::encode::Encoder::new(weezl::BitOrder::Lsb, 8).encode(&self.pixels).map_err(io)?;
        for block in data.chunks(255) {
            self.out.write_all(&[block.len() as u8]).map_err(io)?;
            self.out.write_all(block).map_err(io)?;
        }
        self.out.write_all(&[0, b';']).map_err(io)?;
        self.out.flush().map_err(io)
    }
}
