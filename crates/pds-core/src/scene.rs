//! Display list produced by the interpreter, in PDS page units
//! (x: 0..width, y grows down the page; 1 unit = 1/200 inch).

use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const BLACK: Rgb = Rgb(0, 0, 0);
    pub const WHITE: Rgb = Rgb(255, 255, 255);
}

#[derive(Clone, Debug)]
pub struct Stroke {
    pub color: Rgb,
    pub width: f32,
    /// On/off lengths in page units (from DefLineTexture); None = solid.
    pub dash: Option<Arc<[f32]>>,
}

/// A 1-bit fill pattern (DefPattern): rows of up to 32 bits, MSB = leftmost pixel.
#[derive(Clone, Debug)]
pub struct Pattern {
    pub w: u32,
    pub h: u32,
    pub rows: Arc<[u32]>,
}

impl Pattern {
    pub fn is_solid(&self) -> bool {
        let mask = if self.w >= 32 { u32::MAX } else { (1u32 << self.w) - 1 } << (32 - self.w.min(32));
        self.rows.iter().all(|r| r & mask == mask)
    }
    pub fn bit(&self, x: u32, y: u32) -> bool {
        let r = self.rows[(y % self.h) as usize];
        (r >> (31 - (x % self.w))) & 1 == 1
    }
}

#[derive(Clone, Debug)]
pub struct Fill {
    pub color: Rgb,
    /// Colour for the pattern's unset bits (None = transparent). DefVArea uses its colour B.
    pub bg: Option<Rgb>,
    /// None or a solid pattern = plain fill.
    pub pattern: Option<Pattern>,
}

#[derive(Clone, Debug)]
pub enum Item {
    Line { a: (f32, f32), b: (f32, f32), stroke: Stroke },
    Polyline { pts: Vec<(f32, f32)>, stroke: Stroke, clip_x: (f32, f32) },
    Polygon { pts: Vec<(f32, f32)>, fill: Option<Fill>, stroke: Option<Stroke> },
    Rect { x: f32, y: f32, w: f32, h: f32, fill: Option<Fill>, stroke: Option<Stroke> },
    /// Glyphs of `font` along a baseline from (x, base) in direction `angle` (radians,
    /// counter-clockwise on the page); `scale` = page units per font unit.
    /// `wide` stretches glyphs along the baseline (1.0 = normal; SelectFont width class 'W' = 1.2).
    Text { font: String, x: f32, base: f32, angle: f32, scale: f32, wide: f32, glyphs: Vec<(u16, f32)>, color: Rgb, text: String },
    /// A raster (DefImage) stretched over x..x+w, y..y+h; its first row is at the top (y).
    /// Pixels are premultiplied RGBA; unset cells are transparent.
    Image { x: f32, y: f32, w: f32, h: f32, pixmap: Arc<tiny_skia::Pixmap> },
}

#[derive(Clone, Debug)]
pub struct Placed {
    pub layer: i32,
    pub item: Item,
    /// Bounding box in page units: x0, y0, x1, y1.
    pub bbox: [f32; 4],
    /// Clip rectangle in page units (SetHClip/SetVClip): x0, y0, x1, y1.
    pub clip: Option<[f32; 4]>,
}

#[derive(Default, Debug)]
pub struct Scene {
    pub width: f32,
    pub height: f32,
    pub items: Vec<Placed>,
    pub warnings: Vec<String>,
    pub info: Vec<(String, String)>,
    /// The log was plotted upwards (its first data is at the bottom of the page).
    pub up: bool,
    /// Where a combined log starts its page coordinates again: byte offset of the command, and
    /// the row (from the top of the stream) that is 0 from then on.
    pub restarts: Vec<(usize, f32)>,
}

fn pts_bbox(pts: &[(f32, f32)], pad: f32) -> [f32; 4] {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for p in pts {
        b = [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)];
    }
    [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad]
}

impl Item {
    pub fn bbox(&self) -> [f32; 4] {
        match self {
            Item::Line { a, b, stroke } => pts_bbox(&[*a, *b], stroke.width / 2.0 + 1.0),
            Item::Polyline { pts, stroke, clip_x } => {
                let b = pts_bbox(pts, stroke.width / 2.0 + 1.0);
                [clip_x.0.max(b[0]), b[1], clip_x.1.min(b[2]), b[3]]
            }
            Item::Polygon { pts, stroke, .. } => pts_bbox(pts, stroke.as_ref().map(|s| s.width / 2.0).unwrap_or(0.0) + 1.0),
            Item::Rect { x, y, w, h, stroke, .. } => {
                let s = stroke.as_ref().map(|s| s.width / 2.0).unwrap_or(0.0) + 1.0;
                [x - s, y - s, x + w + s, y + h + s]
            }
            Item::Image { x, y, w, h, .. } => [*x, *y, x + w, y + h],
            Item::Text { x, base, scale, wide, glyphs, .. } => {
                // generous box that covers any rotation
                let em = scale * wide.max(1.0) * crate::font::ORU;
                let len = glyphs.last().map(|g| g.1 + em).unwrap_or(em) + em;
                [x - len, base - len, x + len, base + len]
            }
        }
    }
}
