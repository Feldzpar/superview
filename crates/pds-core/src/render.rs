//! Rasterizes the visible part of a scene with tiny-skia, at the output's exact
//! resolution (like PDSView, the log is redrawn from vectors on every zoom/scroll).

use std::collections::HashMap;

use tiny_skia::{
    Color, FillRule, FilterQuality, LineCap, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Shader, SpreadMode,
    Stroke as SkStroke, StrokeDash, Transform,
};

use crate::font::FontLibrary;
use crate::scene::{Fill, Item, Pattern, Rgb, Scene, Stroke};

/// Which part of the page to draw: top-left page coordinate and pixels per page unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub x0: f32,
    pub y0: f32,
    pub zoom: f32,
    pub width: u32,
    pub height: u32,
}

impl View {
    pub fn tx(&self, x: f32) -> f32 {
        (x - self.x0) * self.zoom
    }
    pub fn ty(&self, y: f32) -> f32 {
        (y - self.y0) * self.zoom
    }
    pub fn page_rect(&self) -> [f32; 4] {
        [self.x0, self.y0, self.x0 + self.width as f32 / self.zoom, self.y0 + self.height as f32 / self.zoom]
    }
}

pub struct Renderer {
    glyphs: HashMap<(String, u16), Option<tiny_skia::Path>>,
    /// Minimum on-screen line width in pixels, so hairlines stay visible when zoomed out.
    pub min_line_px: f32,
    /// Smooth edges (true) or the original's crisp pixels (false).
    pub anti_alias: bool,
    /// Extra text weight: an outline stroke of this many output pixels ("Font Weight").
    pub font_weight_px: f32,
}

impl Default for Renderer {
    fn default() -> Self {
        Renderer { glyphs: HashMap::new(), min_line_px: 0.6, anti_alias: true, font_weight_px: 0.0 }
    }
}

/// Smooth (anti-aliased) drawing; off gives the original's crisp 1-bit look.
static ANTI_ALIAS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn paint(c: Rgb) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(c.0, c.1, c.2, 255));
    p.anti_alias = ANTI_ALIAS.load(std::sync::atomic::Ordering::Relaxed);
    p
}

fn pattern_tile(p: &Pattern, c: Rgb, bg: Option<Rgb>) -> Option<Pixmap> {
    let mut tile = Pixmap::new(p.w, p.h)?;
    let data = tile.data_mut();
    for y in 0..p.h {
        for x in 0..p.w {
            let i = ((y * p.w + x) * 4) as usize;
            if p.bit(x, y) {
                data[i..i + 4].copy_from_slice(&[c.0, c.1, c.2, 255]);
            } else if let Some(b) = bg {
                data[i..i + 4].copy_from_slice(&[b.0, b.1, b.2, 255]);
            }
        }
    }
    Some(tile)
}

#[allow(dead_code)]
fn _unused(_: PixmapPaint, _: Shader) {}

/// Clip a polyline to x0 <= x <= x1, returning the visible runs.
fn clip_x(pts: &[(f32, f32)], x0: f32, x1: f32) -> Vec<Vec<(f32, f32)>> {
    let mut out: Vec<Vec<(f32, f32)>> = vec![];
    let mut cur: Vec<(f32, f32)> = vec![];
    let inside = |p: (f32, f32)| p.0 >= x0 && p.0 <= x1;
    let cross = |a: (f32, f32), b: (f32, f32), x: f32| {
        let t = (x - a.0) / (b.0 - a.0);
        (x, a.1 + t * (b.1 - a.1))
    };
    for w in 0..pts.len() {
        let p = pts[w];
        if w == 0 {
            if inside(p) {
                cur.push(p);
            }
            continue;
        }
        let a = pts[w - 1];
        match (inside(a), inside(p)) {
            (true, true) => cur.push(p),
            (true, false) => {
                cur.push(cross(a, p, if p.0 < x0 { x0 } else { x1 }));
                out.push(std::mem::take(&mut cur));
            }
            (false, true) => {
                cur.push(cross(a, p, if a.0 < x0 { x0 } else { x1 }));
                cur.push(p);
            }
            (false, false) => {
                // segment may pass through the whole band
                if (a.0 < x0 && p.0 > x1) || (a.0 > x1 && p.0 < x0) {
                    let (e0, e1) = if a.0 < x0 { (x0, x1) } else { (x1, x0) };
                    out.push(vec![cross(a, p, e0), cross(a, p, e1)]);
                }
            }
        }
    }
    if cur.len() > 1 {
        out.push(cur);
    }
    out.retain(|r| r.len() > 1);
    out
}

/// Pixel centre for an x on a whole-pixel pen: the pixel containing x (rounding to the
/// nearest pixel was tried and is slightly worse).
fn pix_x(x: f32) -> f32 {
    x.floor() + 0.5
}

impl Renderer {
    fn stroke_of(&self, s: &Stroke, zoom: f32) -> SkStroke {
        let w = s.width;
        let mut st = SkStroke { width: (w * zoom).max(self.min_line_px), line_cap: LineCap::Butt, ..Default::default() };
        if let Some(p) = &s.dash {
            let mut v: Vec<f32> = p.iter().map(|d| (d * zoom).max(0.01)).collect();
            if v.len() % 2 == 1 {
                v.push(v[v.len() - 1]);
            }
            st.dash = StrokeDash::new(v, 0.0);
        }
        st
    }

    /// Fill a path with a solid colour or a tiled 1-bit pattern (pattern pixels are page units).
    fn fill_path(&mut self, pix: &mut Pixmap, path: &tiny_skia::Path, fill: &Fill, view: &View, mask: Option<&Mask>) {
        match &fill.pattern {
            None => pix.fill_path(path, &paint(fill.color), FillRule::EvenOdd, Transform::identity(), mask),
            Some(p) => {
                let Some(tile) = pattern_tile(p, fill.color, fill.bg) else { return };
                let mut paint = Paint::default();
                paint.anti_alias = true;
                // one pattern bit = a whole number of screen pixels (the zoom rounded, at least
                // one), so dots and dashes stay even at any zoom; the tiles start at the page
                // origin, snapped to a pixel (at 1:1 this is one bit per page unit)
                let k = view.zoom.round().max(1.0);
                let (ox, oy) = ((-view.x0 * view.zoom).round(), (-view.y0 * view.zoom).round());
                let t = Transform::from_row(k, 0.0, 0.0, k, ox, oy);
                paint.shader = tiny_skia::Pattern::new(tile.as_ref(), SpreadMode::Repeat, FilterQuality::Nearest, 1.0, t);
                pix.fill_path(path, &paint, FillRule::EvenOdd, Transform::identity(), mask);
            }
        }
    }

    fn glyph(&mut self, fonts: &mut FontLibrary, font: &str, ch: u16) -> Option<tiny_skia::Path> {
        self.glyphs
            .entry((font.to_string(), ch))
            .or_insert_with(|| fonts.get(font).and_then(|f| f.glyph_path(ch)))
            .clone()
    }

    pub fn clear_cache(&mut self) {
        self.glyphs.clear();
    }

    pub fn render(&mut self, scene: &Scene, fonts: &mut FontLibrary, view: &View, pix: &mut Pixmap) {
        pix.fill(Color::WHITE);
        self.draw_items(&scene.items, fonts, view, pix);
    }

    /// Draw items over what is already in the pixmap (e.g. annotations over the log).
    pub fn draw_items(&mut self, items: &[crate::scene::Placed], fonts: &mut FontLibrary, view: &View, pix: &mut Pixmap) {
        ANTI_ALIAS.store(self.anti_alias, std::sync::atomic::Ordering::Relaxed);
        let [vx0, vy0, vx1, vy1] = view.page_rect();
        let id = Transform::identity();
        let mut masks: HashMap<[i32; 4], Option<Mask>> = HashMap::new();
        for p in items {
            let b = p.bbox;
            if b[2] < vx0 || b[0] > vx1 || b[3] < vy0 || b[1] > vy1 {
                continue;
            }
            // clip (SetHClip/SetVClip): a mask per distinct rectangle, in view pixels
            let mask: Option<&Mask> = match p.clip {
                None => None,
                Some(c) => {
                    if c[2] < vx0 || c[0] > vx1 || c[3] < vy0 || c[1] > vy1 {
                        continue; // clipped away entirely
                    }
                    let r = [view.tx(c[0].max(vx0 - 10.0)), view.ty(c[1].max(vy0 - 10.0)), view.tx(c[2].min(vx1 + 10.0)), view.ty(c[3].min(vy1 + 10.0))];
                    let key = [r[0].round() as i32, r[1].round() as i32, r[2].round() as i32, r[3].round() as i32];
                    masks
                        .entry(key)
                        .or_insert_with(|| {
                            let mut m = Mask::new(pix.width(), pix.height())?;
                            let rect = Rect::from_ltrb(r[0], r[1], r[2], r[3])?;
                            m.fill_path(&PathBuilder::from_rect(rect), FillRule::Winding, false, Transform::identity());
                            Some(m)
                        })
                        .as_ref()
                }
            };
            match &p.item {
                Item::Line { a, b, stroke } => {
                    // whole-pixel pens: an odd-width vertical line sits on a pixel centre
                    let w = stroke.width.round();
                    let snap = |x: f32| if a.0 == b.0 && w as i32 % 2 == 1 { pix_x(x) } else { x };
                    let mut pb = PathBuilder::new();
                    pb.move_to(view.tx(snap(a.0)), view.ty(a.1));
                    pb.line_to(view.tx(snap(b.0)), view.ty(b.1));
                    if let Some(path) = pb.finish() {
                        pix.stroke_path(&path, &paint(stroke.color), &self.stroke_of(stroke, view.zoom), id, mask);
                    }
                }
                Item::Polyline { pts, stroke, clip_x: (l, r) } => {
                    // only the visible stretch, clipped to its track
                    let lo = pts.partition_point(|p| p.1 < vy0).saturating_sub(1);
                    let hi = (pts.partition_point(|p| p.1 <= vy1) + 1).min(pts.len());
                    let sorted = pts.windows(2).all(|w| w[0].1 <= w[1].1);
                    let part = if sorted && lo < hi { &pts[lo..hi] } else { &pts[..] };
                    for run in clip_x(part, *l, *r) {
                        let mut pb = PathBuilder::new();
                        pb.move_to(view.tx(run[0].0), view.ty(run[0].1));
                        for q in &run[1..] {
                            pb.line_to(view.tx(q.0), view.ty(q.1));
                        }
                        if let Some(path) = pb.finish() {
                            pix.stroke_path(&path, &paint(stroke.color), &self.stroke_of(stroke, view.zoom), id, mask);
                        }
                    }
                }
                Item::Rect { x, y, w, h, fill, stroke } => {
                    if let Some(rect) = Rect::from_xywh(view.tx(*x), view.ty(*y), (w * view.zoom).max(0.01), (h * view.zoom).max(0.01)) {
                        let path = PathBuilder::from_rect(rect);
                        if let Some(f) = fill {
                            self.fill_path(pix, &path, f, view, mask);
                        }
                        if let Some(s) = stroke {
                            pix.stroke_path(&path, &paint(s.color), &self.stroke_of(s, view.zoom), id, mask);
                        }
                    }
                }
                Item::Polygon { pts, fill, stroke } => {
                    let mut pb = PathBuilder::new();
                    pb.move_to(view.tx(pts[0].0), view.ty(pts[0].1));
                    for q in &pts[1..] {
                        pb.line_to(view.tx(q.0), view.ty(q.1));
                    }
                    pb.close();
                    if let Some(path) = pb.finish() {
                        if let Some(f) = fill {
                            self.fill_path(pix, &path, f, view, mask);
                        }
                        if let Some(s) = stroke {
                            // whole-pixel pens: odd-width outlines sit on pixel centres horizontally
                            let w = s.width.round() as i32;
                            let outline = if w % 2 == 1 {
                                let mut pb = PathBuilder::new();
                                let sx = |x: f32| view.tx(pix_x(x));
                                pb.move_to(sx(pts[0].0), view.ty(pts[0].1));
                                for q in &pts[1..] {
                                    pb.line_to(sx(q.0), view.ty(q.1));
                                }
                                pb.close();
                                pb.finish()
                            } else {
                                Some(path.clone())
                            };
                            if let Some(o) = outline {
                                pix.stroke_path(&o, &paint(s.color), &self.stroke_of(s, view.zoom), id, mask);
                            }
                        }
                    }
                }
                Item::Image { x, y, w, h, pixmap } => {
                    let (cw, ch) = (pixmap.width() as f32, pixmap.height() as f32);
                    let t = Transform::from_row(w * view.zoom / cw, 0.0, 0.0, h * view.zoom / ch, view.tx(*x), view.ty(*y));
                    let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Nearest, ..Default::default() };
                    pix.draw_pixmap(0, 0, pixmap.as_ref().as_ref(), &paint, t, mask);
                }
                Item::Text { font, x, base, angle, scale, wide, glyphs, color, .. } => {
                    let pnt = paint(*color);
                    let s = scale * view.zoom;
                    // angle is counter-clockwise on the page; page y grows downward
                    let (c, sn) = (angle.cos(), angle.sin());
                    for &(ch, adv) in glyphs {
                        if let Some(path) = self.glyph(fonts, font, ch) {
                            let ox = view.tx(x + adv * c);
                            let oy = view.ty(base - adv * sn);
                            let sw = s * wide;
                            let t = Transform::from_row(sw * c, -sw * sn, s * sn, s * c, ox, oy);
                            pix.fill_path(&path, &pnt, FillRule::EvenOdd, t, mask);
                            if self.font_weight_px > 0.0 && s > 0.0 {
                                // heavier text: outline the glyph (width in glyph units)
                                let st = SkStroke { width: self.font_weight_px / s, ..Default::default() };
                                pix.stroke_path(&path, &pnt, &st, t, mask);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Convenience: render a whole page at a given zoom (used for exports and tests).
pub fn render_page(scene: &Scene, fonts: &mut FontLibrary, zoom: f32) -> Option<Pixmap> {
    let view = View { x0: 0.0, y0: 0.0, zoom, width: (scene.width * zoom).ceil() as u32, height: (scene.height * zoom).ceil() as u32 };
    let mut pix = Pixmap::new(view.width.max(1), view.height.max(1))?;
    Renderer::default().render(scene, fonts, &view, &mut pix);
    Some(pix)
}
