//! The samples behind a log's drawing, as the interpreter meets them: every curve, array and
//! shaded area with its place on the finished page. [`crate::data`] turns them into channels.

use crate::scene::{Pattern, Rgb};

#[derive(Default, Debug)]
pub struct Raw {
    pub curves: Vec<RawCurve>,
    pub arrays: Vec<RawArray>,
    pub areas: Vec<RawArea>,
}

/// One drawn stretch of a curve. Value `l` sits at page x `xl`, value `r` at `xr`.
#[derive(Clone, Debug)]
pub struct RawCurve {
    /// The data channel it draws, and which definition of it (a redefinition is a new pass).
    pub src: String,
    pub pass: usize,
    pub entity: String,
    pub color: Rgb,
    pub width: f32,
    pub dashed: bool,
    pub wrap: bool,
    /// A bound of a shaded area rather than a drawn line.
    pub bound: bool,
    pub l: f32,
    pub r: f32,
    pub xl: f32,
    pub xr: f32,
    /// (page y, value)
    pub pts: Vec<(f64, f32)>,
}

#[derive(Clone, Debug)]
pub struct RawArray {
    pub src: String,
    pub pass: usize,
    /// Values are colour numbers of an image (otherwise heights of a curve).
    pub image: bool,
    /// An image's first colour is lighter than its last.
    pub light: bool,
    /// Channel that places the image's left edge (borehole-image pads).
    pub edge: Option<String>,
    pub xl: f32,
    pub xr: f32,
    pub pts: Vec<(f64, Vec<f32>)>,
}

/// Shading between two curves: each bound is an entity of `curves`, or a fixed page x.
#[derive(Clone, Debug)]
pub struct RawArea {
    pub a: Result<(String, usize), f32>,
    pub b: Result<(String, usize), f32>,
    pub both: bool,
    pub color: Rgb,
    /// Colour behind the pattern.
    pub bg: Option<Rgb>,
    pub pattern: Option<Pattern>,
    pub xl: f32,
    pub xr: f32,
    pub y: (f64, f64),
}

impl Raw {
    /// From plotting order to the finished page, like the scene's items.
    pub fn place(&mut self, up: bool, height: f64) {
        let f = |y: &mut f64| *y = if up { height - *y } else { *y } + 0.5;
        self.curves.iter_mut().flat_map(|c| &mut c.pts).for_each(|p| f(&mut p.0));
        self.arrays.iter_mut().flat_map(|c| &mut c.pts).for_each(|p| f(&mut p.0));
        for a in &mut self.areas {
            f(&mut a.y.0);
            f(&mut a.y.1);
            a.y = (a.y.0.min(a.y.1), a.y.0.max(a.y.1));
        }
    }
}
