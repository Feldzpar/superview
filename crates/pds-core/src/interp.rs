//! Interprets PDS messages into a display list; see docs/PDS_FORMAT.md.
//!
//! Coordinate pipeline: a point (x, v) in the current context is first transformed by
//! the context's current Xform (MakeXform/…/SetXform/PreSetXform/PostSetXform), then
//! by the context map (MapHorizontal/MapVertical) and the context's base placement.
//! The result is a "stream" position s that grows in plotting order. The plot
//! direction is fixed once per file (LogDirectionUp/Down); for an "up"
//! plot the finished page is flipped so the last-plotted part is at the top.

use std::collections::HashMap;
use std::sync::Arc;

use crate::font::{FontLibrary, ASCENT, ORU};
use crate::raw::{Raw, RawArea, RawArray, RawCurve};
use crate::scene::{Fill, Item, Pattern, Placed, Rgb, Scene, Stroke};
use crate::stream::{Message, Token};

/// Affine transform x' = a·x + b·y + tx, y' = c·x + d·y + ty.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Xform {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    tx: f64,
    ty: f64,
}

impl Xform {
    const ID: Xform = Xform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };
    fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.b * y + self.tx, self.c * x + self.d * y + self.ty)
    }
    /// `first` then `second`, composed (scale and shift; rotation terms are dropped).
    fn then(first: &Xform, second: &Xform) -> Xform {
        Xform {
            a: first.a * second.a,
            d: first.d * second.d,
            b: 0.0,
            c: 0.0,
            tx: first.tx * second.a + second.tx,
            ty: first.ty * second.d + second.ty,
        }
    }
}

/// Drawing state kept per context: a child inherits its parent's, switching contexts switches it.
#[derive(Clone, Debug)]
struct GState {
    color: Rgb,
    colormax: i64,
    model: Model,
    table: Option<String>,
    pen: String,
    texture: String,
    pattern: String,
    font: Option<(String, f32, String, f32, f32)>,
    priority: i64,
    layer_prio: [i64; 16],
    entity_seq: i64,
}

#[derive(Clone, Debug)]
struct Context {
    g: Option<GState>,
    name: String,
    /// Placement of this context's coordinates in stream space (from its parent).
    base: Xform,
    hmap: Option<(f64, f64, f64, f64)>,
    vmap: Option<(f64, f64, f64, f64)>,
    cur: Xform,
    /// Current position, local units.
    px: f64,
    pv: f64,
    pending: Xform,
    stack: Vec<(Xform, Option<f64>)>,
    /// How far this context has rendered, in stream space (also moved by children).
    render_s: f64,
    /// Its own render position in local units: changed only by its own Render
    /// messages; None = derive from render_s (after Xform or map changes).
    render_v: Option<f64>,
    /// Extents set by MapHorizontal/MapVertical (start, end in parent coordinates),
    /// used by SetHScale/SetVScale.
    hext: Option<(f64, f64)>,
    vext: Option<(f64, f64)>,
    /// Clip ranges in stream space (SetHClip, SetVClip).
    clip_x: Option<(f64, f64)>,
    clip_s: Option<(f64, f64)>,
    /// Context it was defined in and whether it is still alive (not DelContext'ed).
    parent: Option<String>,
    /// Fonts selected in this context (SelectFont id -> family, size, style, angle). SetFont
    /// looks here first, then in the contexts it was defined in.
    fonts: HashMap<i64, (String, f32, String, f32, f32)>,
}

impl Context {
    fn new(name: &str, base: Xform) -> Context {
        Context { name: name.into(), base, hmap: None, vmap: None, px: 0.0, pv: 0.0, cur: Xform::ID, pending: Xform::ID, stack: vec![], render_s: base.ty, render_v: None, parent: None, hext: None, vext: None, g: None, clip_x: None, clip_s: None, fonts: HashMap::new() }
    }
    fn map1(m: Option<(f64, f64, f64, f64)>, v: f64) -> f64 {
        match m {
            Some((i0, o0, i1, o1)) if i1 != i0 => o0 + (v - i0) * (o1 - o0) / (i1 - i0),
            _ => v,
        }
    }
    /// Local point -> stream space.
    fn point(&self, x: f64, v: f64) -> (f64, f64) {
        let (x, v) = self.cur.apply(x, v);
        let (x, v) = (Self::map1(self.hmap, x), Self::map1(self.vmap, v));
        self.base.apply(x, v)
    }
    /// The local x of a stream-space x (upright transforms).
    fn local_x(&self, x: f64) -> f64 {
        let (a, b) = (self.point(0.0, self.pv).0, self.point(1000.0, self.pv).0);
        if a == b { 0.0 } else { (x - a) * 1000.0 / (b - a) }
    }
    /// Placement for a child context: everything this context applies.
    fn child_base(&self) -> Xform {
        let (tx, ty) = self.point(0.0, 0.0);
        let (x1, _) = self.point(1.0, 0.0);
        let (_, y1) = self.point(0.0, 1.0);
        Xform { a: x1 - tx, b: 0.0, c: 0.0, d: y1 - ty, tx, ty }
    }
}

#[derive(Clone, Debug)]
struct CurveDef {
    wrap: bool,
    src: String,
    track: String,
    l: f32,
    r: f32,
    color: Rgb,
    texture: String,
    pen: String,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct AreaDef {
    /// Bit 0: opaque (the pattern's gaps get colour B). Bit 1: fill on both sides; otherwise
    /// only where a lies left of b.
    flags: i64,
    a: String,
    b: String,
    /// A bound given as a fixed x (local units) instead of a curve name.
    ax: Option<f64>,
    bx: Option<f64>,
    pattern: String,
    color_a: Rgb,
    color_b: Rgb,
}

/// DefHCurve: an array curve drawn across the track at each frame (e.g. T2 distributions).
#[derive(Clone, Debug)]
struct HCurveDef {
    n: usize,
    x0: f32,
    x1: f32,
    color: Rgb,
    texture: String,
    pen: String,
}

/// DefImage: an array curve whose values are colour-table indices, painted as cells
/// across [x, x + w] at each frame.
#[derive(Clone, Debug)]
struct ImageDef {
    x: f64,
    w: f64,
    /// Local x range of the image's track: cells past one edge come back in at the other.
    range: (f64, f64),
    curve: String,
    colors: HashMap<i64, Rgb>,
    /// The left edge may follow a curve instead of a fixed x (borehole-image pads).
    xcurve: Option<String>,
}

#[derive(Clone, Debug)]
struct HAreaDef {
    flags: i64,
    baseline: f32,
    curve: String,
    pattern: String,
    color_a: Rgb,
    color_b: Rgb,
    order: i64,
    /// Colour A taken from an array curve's values (indices into the current colour table).
    color_curve: Option<String>,
    colors: HashMap<i64, Rgb>,
}

#[derive(Clone, Debug)]
struct MaskUse {
    layer: i64,
    phase: f64,
    masks: Vec<String>,
    color: Rgb,
    width: f32,
    spacing: f32,
    /// x where DefRunMask runs start (argument 5)
    xoff: f32,
}

/// Colour models. The original accepts HLS but has no conversion for it: everything is black.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Model {
    Rgb,
    Cmy,
    Hls,
    Bw,
}

impl Model {
    fn rgb(self, v: &[i64], max: i64) -> Rgb {
        let max = max.max(1);
        let c = |i: usize| v.get(i).copied().unwrap_or(0);
        let out = |x: i64| ((x * 255) / max).clamp(0, 255) as u8; // 3/4 -> 191
        match self {
            Model::Rgb => Rgb(out(c(0)), out(c(1)), out(c(2))),
            Model::Cmy => Rgb(out(max - c(0)), out(max - c(1)), out(max - c(2))),
            Model::Bw => Rgb(out(max - c(0)), out(max - c(0)), out(max - c(0))),
            Model::Hls => Rgb::BLACK,
        }
    }
}

/// DefTadPole: body radius, lengths of the two tails beyond it, angle between them, body sides.
#[derive(Clone, Debug)]
struct TadPole {
    r: f64,
    tails: [f64; 2],
    turn: f64,
    sides: i64,
}

/// A number or the data curve it comes from.
#[derive(Clone, Debug)]
enum Source {
    Value(f64),
    Curve(String),
}

/// DefDipChannel: draws one tadpole per frame at x = its value.
#[derive(Clone, Debug)]
struct DipDef {
    ctx: Context,
    azimuth: [Source; 2],
    quality: Result<String, String>,
    tadpole: String,
    color: Result<Rgb, (String, HashMap<i64, Rgb>)>,
    pen: String,
    texture: String,
}

/// DefVTextChannel: at each frame, the string its curve's value names.
#[derive(Clone, Debug)]
struct TextChannel {
    curve: String,
    table: String,
    justify: i64,
    x: (f64, f64),
    font: Option<(String, f32, String, f32, f32)>,
    color: Rgb,
    ctx: Context,
}

/// DefImageUse: a bitmap (DefImageBits) placed once, or repeated down the log.
#[derive(Clone, Debug)]
struct ImageUse {
    image: String,
    color: Rgb,
    x: f64,
    v: f64,
    spacing: f64,
}

/// A bitmap: width, height, rows of bits (least significant first), and device size of a cell.
type BitImage = (usize, usize, Vec<Vec<u8>>, (f64, f64));

/// A text measured in device units, ready to place.
struct Shaped {
    font: String,
    scale: f32,
    wide: f32,
    angle: f64,
    glyphs: Vec<(u16, f32)>,
    width: f64,
    height: f64,
    text: String,
}

enum PathMode {
    Fill(Rgb),
    Draw,
    Full(Rgb),
}

struct OpenPath {
    layer: i32,
    mode: PathMode,
    pts: Vec<(f32, f32)>,
}

struct ColorTable {
    model: Model,
    max: i64,
    entries: HashMap<i64, Vec<i64>>,
}

pub struct Interpreter<'f> {
    fonts: &'f mut FontLibrary,
    scene: Scene,
    up: Option<bool>,
    page_s: f64,
    ctx: Context,
    ctx_stack: Vec<String>,
    contexts: HashMap<String, Context>,
    color: Rgb,
    colormax: i64,
    model: Model,
    tables: HashMap<String, ColorTable>,
    last_table: Option<String>,
    table: Option<String>,
    pen: String,
    texture: String,
    pattern: String,
    textures: HashMap<String, Vec<f32>>,
    patterns: HashMap<String, Pattern>,
    pattern_binds: HashMap<String, String>,
    pen_binds: HashMap<String, String>,
    tips: HashMap<String, f32>,
    /// DefSpecTip shapes: rows (dy, x0, x1) in tip cells, and the device size of one cell.
    spec_tips: HashMap<String, (Vec<(i64, i64, i64)>, f64)>,
    /// Extra horizontal clip for the items being pushed (an area fill stays in its track).
    item_clip_x: Option<(f64, f64)>,
    font: Option<(String, f32, String, f32, f32)>,
    tracks: HashMap<String, (f32, f32)>,
    vcurve_dtype: HashMap<String, u8>,
    frames_by_name: HashMap<String, Vec<String>>,
    frames: HashMap<i64, Vec<String>>,
    samples: HashMap<String, Vec<(f64, f32)>>,
    curves: HashMap<String, CurveDef>,
    areas: HashMap<String, AreaDef>,
    hcurves: HashMap<String, HCurveDef>,
    hareas: HashMap<String, HAreaDef>,
    images: HashMap<String, ImageDef>,
    hcount: HashMap<String, usize>,
    hsamples: HashMap<String, Vec<(f64, Vec<f32>)>>,
    /// The context each array curve's frames arrive in: horizontal areas draw there as
    /// frames arrive, whether or not the curve is enabled.
    hctx: HashMap<String, Context>,
    hstep: HashMap<String, f64>,
    span_masks: HashMap<String, Vec<(f32, f32)>>,
    run_masks: HashMap<String, Vec<i64>>,
    center_masks: HashMap<String, Vec<(f32, f32)>>,
    mask_uses: HashMap<String, MaskUse>,
    tadpoles: HashMap<String, TadPole>,
    dips: HashMap<String, DipDef>,
    strings: HashMap<String, Vec<u8>>,
    string_tables: HashMap<String, HashMap<i64, Vec<u8>>>,
    text_channels: HashMap<String, TextChannel>,
    bit_images: HashMap<String, BitImage>,
    image_uses: HashMap<String, ImageUse>,
    /// SetGroupId: the group new drawing belongs to (0 = none).
    group: i64,
    item_groups: Vec<i64>,
    /// How deep UseSequence files are nested.
    depth: u32,
    enabled: HashMap<String, (Context, f64)>,
    drawn: Vec<(String, Context, f64, f64)>,
    /// Entities whose disable position lies ahead of the data (files that declare every
    /// on/off interval up front): drawn once their data is in.
    deferred: Vec<(String, Context, f64, f64)>,
    /// Paint order of each entity, fixed when it is defined (see `order_key`).
    orders: HashMap<String, i64>,
    /// The order of the entity being drawn (None = direct drawing).
    order_override: Option<i64>,
    /// LayerPriorities (default: layer n has priority n).
    layer_prio: [i64; 16],
    /// Counts entity definitions; SetEntityPriority sets it.
    entity_seq: i64,
    macros: HashMap<String, Vec<Message>>,
    path: Option<OpenPath>,
    /// Where the open boundary started: Add*VertexRel offsets are measured from here.
    path_origin: (f64, f64),
    /// Context used for entities drawn when they are switched off.
    draw_ctx: Option<Context>,
    item_dirs: Vec<i8>,
    /// ContextPriority: paint order key, lower first.
    priority: i64,
    item_prios: Vec<i64>,
    pub unhandled: HashMap<&'static str, usize>,
    /// Collects the data behind the drawing, when asked to.
    raw: Option<Raw>,
    /// Which definition of each data curve is current.
    passes: HashMap<String, usize>,
}

/// The original computes device rows with integer division: vertical
/// stream positions are floored. Horizontal positions stay exact (snapping them was
/// tested and does not help). Fitted on three logs drawn by PDSView.
fn snap_y(v: f64) -> f64 {
    v.floor()
}

fn snap_x(v: f64) -> f64 {
    v
}

fn names(t: Option<&Token>) -> Vec<String> {
    t.and_then(Token::list).map(|l| l.iter().filter_map(Token::text).collect()).unwrap_or_default()
}

fn ints(t: Option<&Token>) -> Vec<i64> {
    t.and_then(Token::list).map(|l| l.iter().filter_map(Token::int).collect()).unwrap_or_default()
}

fn pairs(t: Option<&Token>) -> Vec<(f32, f32)> {
    ints(t).chunks(2).filter(|c| c.len() == 2).map(|c| (c[0] as f32, c[1] as f32)).collect()
}

fn ratio(t: Option<&Token>) -> Option<f64> {
    match t {
        None | Some(Token::Null) => None,
        Some(t) => t.float(),
    }
}

impl<'f> Interpreter<'f> {
    pub fn new(fonts: &'f mut FontLibrary) -> Self {
        Interpreter {
            fonts,
            scene: Scene { width: 1650.0, ..Default::default() },
            up: None,
            page_s: 0.0,
            ctx: Context::new("SystemContext", Xform::ID),
            ctx_stack: vec![],
            contexts: HashMap::new(),
            color: Rgb::BLACK,
            colormax: 4,
            model: Model::Cmy,
            tables: HashMap::new(),
            last_table: None,
            table: None,
            pen: "SQ1".into(),
            texture: "LT0".into(),
            pattern: "P1".into(),
            textures: HashMap::new(),
            patterns: HashMap::new(),
            pattern_binds: HashMap::new(),
            pen_binds: HashMap::new(),
            tips: HashMap::new(),
            spec_tips: HashMap::new(),
            item_clip_x: None,
            font: None,
            tracks: HashMap::new(),
            vcurve_dtype: HashMap::new(),
            frames_by_name: HashMap::new(),
            frames: HashMap::new(),
            samples: HashMap::new(),
            curves: HashMap::new(),
            areas: HashMap::new(),
            hcurves: HashMap::new(),
            hareas: HashMap::new(),
            images: HashMap::new(),
            hcount: HashMap::new(),
            hsamples: HashMap::new(),
            hctx: HashMap::new(),
            hstep: HashMap::new(),
            span_masks: HashMap::new(),
            run_masks: HashMap::new(),
            center_masks: HashMap::new(),
            mask_uses: HashMap::new(),
            tadpoles: HashMap::new(),
            dips: HashMap::new(),
            strings: HashMap::new(),
            string_tables: HashMap::new(),
            text_channels: HashMap::new(),
            bit_images: HashMap::new(),
            image_uses: HashMap::new(),
            group: 0,
            item_groups: vec![],
            depth: 0,
            enabled: HashMap::new(),
            drawn: vec![],
            deferred: vec![],
            orders: HashMap::new(),
            order_override: None,
            layer_prio: std::array::from_fn(|i| i as i64),
            entity_seq: 1,
            macros: HashMap::new(),
            path: None,
            path_origin: (0.0, 0.0),
            draw_ctx: None,
            item_dirs: vec![],
            priority: 0,
            item_prios: vec![],
            unhandled: HashMap::new(),
            raw: None,
            passes: HashMap::new(),
        }
    }

    /// Definitions every file may use without defining them ([`crate::prelude`]).
    pub fn preload(&mut self, msgs: &[Message]) {
        for m in msgs {
            self.message(m);
        }
        self.scene.items.clear();
        self.item_dirs.clear();
        self.item_prios.clear();
        self.item_groups.clear();
        self.unhandled.clear();
    }

    pub fn run(self, msgs: &[Message]) -> Scene {
        self.run_all(msgs).0
    }

    fn run_all(mut self, msgs: &[Message]) -> (Scene, Raw) {
        for m in msgs {
            self.message(m);
        }
        self.flush_hareas(None);
        self.flush_text_channels(None);
        let open: Vec<String> = self.enabled.keys().cloned().collect();
        for n in open {
            let s = self.page_s;
            self.end_entity(&n, s);
        }
        for (n, ctx, lo, hi) in std::mem::take(&mut self.deferred) {
            self.draw_entity(&n, &ctx, lo, hi);
        }
        let drawn = std::mem::take(&mut self.drawn);
        for (name, ctx, s0, s1) in drawn {
            if let Some(c) = self.curves.get(&name).cloned() {
                self.draw_curve(&c, &ctx, s0, s1);
            } else if let Some(a) = self.areas.get(&name).cloned() {
                self.draw_area(&a, &ctx, s0, s1);
            } else if let Some(mu) = self.mask_uses.get(&name).cloned() {
                self.draw_mask(&mu, &ctx, s0, s1);
            }
        }
        let height = self.page_s.max(0.0).ceil() as f32;
        let mut items = std::mem::take(&mut self.scene.items);
        // Fill patterns are laid on the device raster before an up plot is turned over: on
        // the finished page pattern row = (page height - y + 2) mod rows, and every pattern
        // sits one pixel to the right (fitted on two crossovers drawn by PDSView, 95% / 90% of
        // pixels). Re-index each pattern so the renderer can tile it from the page origin.
        let up = self.up == Some(true);
        // down plots: row = (y - 1) mod rows, column = (x + 17) mod width (fitted on the
        // two logs' lithology patterns; P2's 4-pixel dots can't tell 1 from 17 on
        // up plots, and 32-wide tool-picture patterns show no difference there either)
        let dx: u32 = if up { 1 } else { 15 };
        for it in &mut items {
            let fill = match &mut it.item {
                Item::Polygon { fill, .. } | Item::Rect { fill, .. } => fill,
                _ => continue,
            };
            if let Some(Fill { pattern: Some(p), .. }) = fill {
                *p = align_pattern(p, up, height as i64, dx);
            }
        }
        if self.up == Some(true) {
            let flip = |p: &mut (f32, f32)| p.1 = height - p.1;
            for it in &mut items {
                match &mut it.item {
                    Item::Line { a, b, .. } => { flip(a); flip(b); }
                    Item::Polyline { pts, .. } | Item::Polygon { pts, .. } => pts.iter_mut().for_each(flip),
                    Item::Rect { y, h, .. } => *y = height - *y - *h,
                    Item::Image { y, h, pixmap, .. } => {
                        *y = height - *y - *h;
                        // rows run the other way up the finished page
                        let pm = std::sync::Arc::make_mut(pixmap);
                        let row = pm.width() as usize * 4;
                        let data = pm.data_mut();
                        let n = data.len() / row.max(1);
                        for r in 0..n / 2 {
                            let (top, bot) = data.split_at_mut((n - 1 - r) * row);
                            top[r * row..(r + 1) * row].swap_with_slice(&mut bot[..row]);
                        }
                    }
                    Item::Text { base, angle, .. } => { *base = height - *base; *angle = -*angle; }
                }
                if let Some(c) = &mut it.clip {
                    *c = [c[0], height - c[3], c[2], height - c[1]];
                }
                it.bbox = it.item.bbox();
            }
        }
        // Pixel rows: on the finished page an element at row y fills pixel row y, i.e. [y, y+1),
        // so move geometry half a unit down onto row centres; columns are already centred.
        // (Found by fitting both test files against PDSView output: Example 0.835 -> 0.878.)
        {
            for (it, &dir) in items.iter_mut().zip(self.item_dirs.iter()) {
                // uniform +0.5 fits both test files best (a per-context rule was tried and is worse)
                let _ = dir;
                // on down plots a 2-unit box edge takes its extra row above, and text sits higher
                // (all four down-plotted test logs)
                let lift = !up && matches!(&it.item, Item::Rect { stroke: Some(s), .. } if (s.width.round() as i64) % 2 == 0);
                let (ox, oy) = (0.0f32, if lift { -0.5f32 } else { 0.5 });
                let mv = |p: &mut (f32, f32)| { p.0 += ox; p.1 += oy; };
                match &mut it.item {
                    Item::Line { a, b, stroke } => {
                        mv(a);
                        mv(b);
                        let _ = stroke;
                    }
                    Item::Polyline { pts, clip_x, .. } => { pts.iter_mut().for_each(mv); clip_x.0 += ox; clip_x.1 += ox; }
                    Item::Polygon { pts, .. } => pts.iter_mut().for_each(mv),
                    Item::Rect { x, y, .. } => { *x += ox; *y += oy; }
                    // image cells are whole pixel rows already
                    Item::Image { .. } => {}
                    Item::Text { base, angle, .. } => {
                        // upright text only: sideways text is already in place
                        *base += (if up { 0.5 } else { -0.25 }) * angle.cos().abs();
                    }
                }
                if let Some(c) = &mut it.clip {
                    c[1] += 0.5;
                    c[3] += 0.5;
                }
                it.bbox = it.item.bbox();
            }
        }
        // paint order (see order_key); equal keys keep the order they were drawn in
        let prios = std::mem::take(&mut self.item_prios);
        let mut keyed: Vec<(i64, Placed)> = prios.into_iter().zip(items).collect();
        keyed.sort_by_key(|k| k.0);
        let items: Vec<Placed> = keyed.into_iter().map(|(_, it)| it).collect();
        let mut raw = self.raw.take().unwrap_or_default();
        raw.place(up, height as f64);
        let mut scene = self.scene;
        scene.items = items;
        scene.height = height;
        scene.up = up;
        let mut un: Vec<_> = self.unhandled.into_iter().collect();
        un.sort();
        for (n, c) in un {
            scene.warnings.push(format!("{c} × {n} not yet supported"));
        }
        (scene, raw)
    }

    fn gsave(&self) -> GState {
        GState {
            color: self.color,
            colormax: self.colormax,
            model: self.model,
            table: self.table.clone(),
            pen: self.pen.clone(),
            texture: self.texture.clone(),
            pattern: self.pattern.clone(),
            font: self.font.clone(),
            priority: self.priority,
            layer_prio: self.layer_prio,
            entity_seq: self.entity_seq,
        }
    }

    fn gload(&mut self, g: &GState) {
        self.color = g.color;
        self.colormax = g.colormax;
        self.model = g.model;
        self.table = g.table.clone();
        self.pen = g.pen.clone();
        self.texture = g.texture.clone();
        self.pattern = g.pattern.clone();
        self.font = g.font.clone();
        self.priority = g.priority;
        self.layer_prio = g.layer_prio;
        self.entity_seq = g.entity_seq;
    }

    /// Make `c` current, keeping the drawing state of the context being left.
    fn switch_to(&mut self, c: Context) -> Context {
        self.ctx.g = Some(self.gsave());
        let old = std::mem::replace(&mut self.ctx, c);
        if let Some(g) = self.ctx.g.clone() {
            self.gload(&g);
        }
        old
    }

    /// Paint order, as in PDSView: context priority, then layer priority, then a number
    /// within the layer.
    fn order_key(&self, layer: i64, n: i64) -> i64 {
        (self.priority << 24) + (self.layer_prio[(layer & 15) as usize] << 20) + n
    }

    /// Entities get their place in the paint order when they are defined: curves on layer 4,
    /// area fills on layer 2, grids on the layer they name, in order of definition
    /// Images carry their own number.
    fn record_order(&mut self, m: &Message) {
        let layer = match m.name() {
            "DefVCurve" | "DefPrimaryVCurve" | "DefWrapVCurve" | "DefHCurve" => 4,
            "DefVArea" | "DefHArea" => 2,
            "DefVTextChannel" => 5,
            "DefMaskUse" | "DefImageUse" => m.int(3),
            "DefDipChannel" => 6,
            "DefImage" => {
                let k = self.order_key(m.int(1) & 7, (m.int(2) & 0x7ffff) * 2);
                self.orders.insert(m.text(0), k);
                return;
            }
            _ => return,
        };
        let k = self.order_key(layer, self.entity_seq);
        self.entity_seq += 1;
        self.orders.insert(m.text(0), k);
    }

    fn push(&mut self, layer: i64, mut item: Item) {
        match &mut item {
            Item::Line { stroke, .. } | Item::Polyline { stroke, .. } if stroke.width == 0.0 => return,
            Item::Polygon { stroke, fill, .. } | Item::Rect { stroke, fill, .. } if stroke.as_ref().is_some_and(|s| s.width == 0.0) => {
                *stroke = None;
                if fill.is_none() {
                    return;
                }
            }
            _ => {}
        }
        // dashed curves are cut into dashes here, in page units along the whole curve, so
        // the pattern never restarts at a clip edge or at the edge of the view
        if let Item::Polyline { pts, stroke, clip_x } = &item {
            if let Some(d) = stroke.dash.clone() {
                // lengths in pixel steps fit PDSView output slightly better than true distance
                let solid = Stroke { dash: None, ..stroke.clone() };
                for run in dash_split(pts, &d, true) {
                    self.push_one(layer, Item::Polyline { pts: run, stroke: solid.clone(), clip_x: *clip_x });
                }
                return;
            }
        }
        self.push_one(layer, item);
    }

    fn push_one(&mut self, layer: i64, item: Item) {
        // direct drawing sits on layer 6, ordered by its first argument
        let order = self.order_override.unwrap_or_else(|| self.order_key(6, (layer & 0x7ffff) * 2));
        let ctx = self.draw_ctx.clone().unwrap_or_else(|| self.ctx.clone());
        // local cell [v, v+1) in the context's own direction: +1 if local v runs down the
        // finished page (cell centre y + 0.5), -1 if it runs up (centre y - 0.5)
        let ds = ctx.point(0.0, 1.0).1 - ctx.point(0.0, 0.0).1;
        let page_down = if self.up == Some(true) { -1.0 } else { 1.0 };
        let dir = if ds >= 0.0 { 1i8 } else { -1i8 };
        let _ = page_down;
        let bbox = item.bbox();
        let clip_x = match (ctx.clip_x, self.item_clip_x) {
            (Some(a), Some(b)) => Some((a.0.max(b.0), a.1.min(b.1))),
            (a, b) => a.or(b),
        };
        let clip = if clip_x.is_some() || ctx.clip_s.is_some() {
            let (x0, x1) = clip_x.unwrap_or((-1e9, 1e9));
            let (s0, s1) = ctx.clip_s.unwrap_or((-1e9, 1e9));
            Some([x0 as f32, s0 as f32, x1 as f32, s1 as f32])
        } else {
            None
        };
        self.scene.items.push(Placed { layer: 0, item, bbox, clip });
        self.item_dirs.push(dir);
        self.item_prios.push(order);
        self.item_groups.push(self.group);
    }

    fn pt(&self, x: f64, v: f64) -> (f32, f32) {
        let (x, s) = self.ctx.point(x, v);
        (snap_x(x) as f32, snap_y(s) as f32)
    }

    fn rgb(&self, t: Option<&Token>) -> Rgb {
        // a single number is an index into the current colour table (SetColorTable)
        if let Some(Token::Int(i)) = t {
            if let Some(tab) = self.table.as_ref().and_then(|n| self.tables.get(n)) {
                if let Some(e) = tab.entries.get(i) {
                    return tab.model.rgb(e, tab.max);
                }
            }
        }
        // without a table an index steps through every mix of the colour model
        if let (Some(Token::Int(i)), None) = (t, &self.table) {
            let n = self.colormax + 1;
            let v = if self.model == Model::Bw { vec![*i] } else { vec![i / (n * n) % n, i / n % n, i % n] };
            return self.model.rgb(&v, self.colormax);
        }
        self.model.rgb(&ints(t), self.colormax)
    }

    fn pen_width(&self, name: &str) -> f32 {
        let name = self.pen_binds.get(name).map(String::as_str).unwrap_or(name);
        if let Some(w) = self.tips.get(name) {
            // a pen of size 0 draws nothing (measured on the original)
            return if *w == 0.0 { 0.0 } else { w.max(1.0) };
        }
        let d: String = name.chars().filter(|c| c.is_ascii_digit()).collect();
        d.parse::<f32>().map(|v| v.max(1.0)).unwrap_or(1.0)
    }

    fn dash(&self, name: &str) -> Option<Arc<[f32]>> {
        let t = self.textures.get(name)?;
        if t.len() < 2 || t.iter().skip(1).step_by(2).all(|&off| off == 0.0) || t[0] >= 99999.0 {
            return None;
        }
        Some(t.clone().into())
    }

    fn stroke(&self) -> Stroke {
        Stroke { color: self.color, width: self.pen_width(&self.pen), dash: self.dash(&self.texture) }
    }

    fn fill(&self, color: Rgb) -> Fill {
        let name = self.pattern_binds.get(&self.pattern).unwrap_or(&self.pattern);
        let pattern = self.patterns.get(name).filter(|p| !p.is_solid()).cloned();
        Fill { color, bg: None, pattern }
    }

    fn set_dir(&mut self, up: bool) {
        if self.up.is_none() {
            self.up = Some(up);
        }
    }

    fn message(&mut self, m: &Message) {
        let f = |i: usize| m.int(i) as f64;
        self.record_order(m);
        match m.name() {
            "DelContext" => {
                // Only a child of the current context; its descendants go too; the
                // current context then advances to the minimum of its remaining children.
                let n = m.text(0);
                let cur = self.ctx.name.clone();
                if self.contexts.get(&n).is_some_and(|c| c.parent.as_deref() == Some(cur.as_str())) {
                    let mut doomed = vec![n];
                    while let Some(d) = doomed.pop() {
                        if let Some(c) = self.contexts.remove(&d) {
                            self.page_s = self.page_s.max(c.render_s);
                            doomed.extend(self.contexts.values().filter(|k| k.parent.as_deref() == Some(d.as_str())).map(|k| k.name.clone()));
                        }
                    }
                    let min = self
                        .contexts
                        .values()
                        .filter(|c| c.parent.as_deref() == Some(cur.as_str()))
                        .map(|c| c.render_s)
                        .fold(f64::INFINITY, f64::min);
                    if min.is_finite() && self.ctx.render_s < min {
                        self.render_to(min);
                    }
                }
            }
            "PDSNop" | "PDSVersion" | "FadeToBlack" | "FadeIn" | "FadeOut" | "FlushGraphics"
            | "RenderPermissionAbs" | "ClearPicture" | "RenderPermissionRel" | "ReRenderAbs" | "ReRenderRel" => {}
            "SetGroupId" => self.group = m.int(0),
            "NullGroupId" => self.group = 0,
            "DeleteGroupId" => self.remove_group(m.int(0)),
            "DelFont" => { self.ctx.fonts.remove(&m.int(0)); }
            "UseSequence" => self.use_sequence(&m.text(0)),
            "SetEntityPriority" => self.entity_seq = m.int(0),
            "LayerPriorities" => (0..8).for_each(|i| self.layer_prio[i] = m.int(i) & 7),
            "PDSComment" => self.comment(&m.text(0)),
            "ContextPriority" => self.priority = m.int(0),
            "SetHClip" | "PreSetHClip" => {
                let (a, b) = (self.ctx.point(f(0), 0.0).0, self.ctx.point(f(1), 0.0).0);
                self.ctx.clip_x = Some((a.min(b), a.max(b)));
            }
            "SetVClip" | "PreSetVClip" => {
                let (a, b) = (self.ctx.point(0.0, f(0)).1, self.ctx.point(0.0, f(1)).1);
                self.ctx.clip_s = Some((a.min(b), a.max(b)));
            }
            "LogDirectionUp" => self.set_dir(true),
            "LogDirectionDown" => self.set_dir(false),
            // SetHScale/SetVScale [a, b]: local a..b spans the current
            // context's extent from its last Map (the root spans the page width).
            "SetHScale" | "SetVScale" => {
                let vertical = m.name() == "SetVScale";
                let is_root = self.ctx.parent.is_none();
                if !vertical && is_root && f(0) == 0.0 && f(1) > 0.0 && self.ctx.hext.is_none() {
                    self.scene.width = f(1) as f32;
                    self.ctx.hext = Some((0.0, f(1)));
                }
                let ext = if vertical { self.ctx.vext } else { self.ctx.hext };
                if let (Some((e0, e1)), Some(b)) = (ext, m.opt_int(1)) {
                    let a = f(0);
                    // test: count the local range inclusively (a..=b spans the extent)
                    let b = b as f64;
                    if b != a {
                        let map = Some((a, e0, b, e1));
                        // reset only this axis of the current Xform
                        if vertical {
                            self.ctx.vmap = map;
                            self.ctx.cur.ty = 0.0;
                            self.ctx.cur.d = 1.0;
                        } else {
                            self.ctx.hmap = map;
                            self.ctx.cur.tx = 0.0;
                            self.ctx.cur.a = 1.0;
                        }
                    }
                }
            }
            "SetRGBModel" => self.model = Model::Rgb,
            "SetCMYModel" => self.model = Model::Cmy,
            "SetHLSModel" => self.model = Model::Hls,
            "SetBWModel" => self.model = Model::Bw,
            "DefColorMax" => self.colormax = m.int(0).max(1),
            "SetColorMix" => self.color = self.rgb(m.args.first()),
            "DefColorTable" => {
                let n = m.text(0);
                self.tables.insert(n.clone(), ColorTable {
                    model: match m.text(1).as_str() {
                        "CMY" => Model::Cmy,
                        "BW" => Model::Bw,
                        "HLS" => Model::Hls,
                        _ => Model::Rgb,
                    },
                    max: m.int(2).max(1),
                    entries: HashMap::new(),
                });
                self.last_table = Some(n);
            }
            "DefColorEntry" => {
                // entries go to the current table (SetColorTable), else the last one defined
                let target = self.table.clone().filter(|n| self.tables.contains_key(n)).or_else(|| self.last_table.clone());
                if let Some(t) = target.as_ref().and_then(|n| self.tables.get_mut(n)) {
                    t.entries.insert(m.int(0), ints(m.args.get(1)));
                }
            }
            "SetColorTable" => self.table = Some(m.text(0)),
            "SetColorIndex" => {
                if let Some(t) = self.table.as_ref().and_then(|n| self.tables.get(n)) {
                    if let Some(e) = t.entries.get(&m.int(0)) {
                        self.color = t.model.rgb(e, t.max);
                    }
                } else {
                    self.color = self.rgb(m.args.first());
                }
            }
            "SetPenTip" => self.pen = m.text(0),
            "SetLineTexture" => self.texture = m.text(0),
            "SetPattern" => self.pattern = m.text(0),
            "DefRectTip" => {
                // pen sizes follow the current Xform's scale (not the context map)
                let k = self.ctx.cur.d.abs().max(1e-9);
                if std::env::var_os("PDS_TRACE_TIP").is_some() && m.text(0) == "PictTip1" {
                    eprintln!("{} PictTip1 k={} cur={:?}", m.offset, k, self.ctx.cur);
                }
                self.tips.insert(m.text(0), (f(2).max(f(1)) * k) as f32);
            }
            "BindPenTip" => { self.pen_binds.insert(m.text(0), m.text(1)); }
            // DefSpecTip [name, (dy, x0, x1)*]: a pen shape made of pixel spans; use its width
            "DefSpecTip" => {
                let v = ints(m.args.get(1));
                let (mut lo, mut hi) = (0i64, 0i64);
                for t in v.chunks(3).filter(|c| c.len() == 3) {
                    lo = lo.min(t[1]);
                    hi = hi.max(t[2]);
                }
                self.tips.insert(m.text(0), (hi - lo + 1) as f32);
                // like DefRectTip, one tip cell is scaled by the current Xform
                let k = self.ctx.cur.d.abs().max(1e-9);
                let rows = v.chunks(3).filter(|c| c.len() == 3).map(|c| (c[0], c[1], c[2])).collect();
                self.spec_tips.insert(m.text(0), (rows, k));
            }
            "DefLineTexture" => {
                let v: Vec<f32> = ints(m.args.get(1)).into_iter().map(|x| x as f32).collect();
                self.textures.insert(m.text(0), v);
            }
            "DefPattern" => {
                // DefPattern [name, rows, bits per row, rows...]
                let (h, w) = (m.int(1).max(1) as u32, m.int(2).clamp(1, 32) as u32);
                let rows: Vec<u32> = ints(m.args.get(3)).into_iter().map(|x| x as u32).collect();
                if !rows.is_empty() {
                    self.patterns.insert(m.text(0), Pattern { w, h: h.min(rows.len() as u32), rows: rows.into() });
                }
            }
            // BindPattern [name, index]: gives the pattern a number; patterns are used by name
            "BindPattern" => { self.pattern_binds.insert(m.int(1).to_string(), m.text(0)); }
            "SelectFont" => {
                // positive sizes are in the current context's vertical units; negative sizes are points
                let style = m.args.get(5).and_then(Token::text).unwrap_or_else(|| "N".into());
                let mut size = f(1);
                // widths follow the horizontal scale: glyphs and advances are stretched by
                // (horizontal / vertical scale) when a context scales its axes differently
                let mut hx = 1.0f64;
                if size > 0.0 {
                    let (x0, a) = self.ctx.point(0.0, 0.0);
                    let (_, b) = self.ctx.point(0.0, 1.0);
                    let (x1, _) = self.ctx.point(1.0, 0.0);
                    let k = (b - a).abs();
                    if k > 1e-9 {
                        size *= k;
                        hx = (x1 - x0).abs() / k;
                    }
                }
                // arg 4 = -2 selects the fixed-pitch variant of the family (HEL -> HELF,
                // Letter Gothic 12 pitch; checked against PDSView output)
                let mut fam = m.text(0);
                if m.int(4) == -2 && fam == "HEL" {
                    fam.push('F');
                }
                // font ids belong to the context they are selected in (the CMR disclaimer
                // uses its own context's font 1, not a tool picture's)
                self.ctx.fonts.insert(m.int(7), (fam, size as f32, style, f(2) as f32, hx as f32));
            }
            "SetFont" => {
                self.font = self.find_font(m.int(0));
            }

            // "HEL12SRN0": family, points, slant, weight, width, quarter turn
            "BindFontIndex" => {
                let n: Vec<char> = m.text(0).to_uppercase().chars().collect();
                if n.len() == 9 && (1..100).contains(&m.int(1)) {
                    let fam: String = n[..3].iter().collect();
                    let fam = match fam.as_str() {
                        "GRE" => "GRE",
                        "TEK" => "HELF",
                        _ => "HEL",
                    };
                    let size: String = n[3..5].iter().collect();
                    let style: String = n[5..8].iter().enumerate().map(|(i, &c)| if i == 2 && c == 'E' { 'W' } else { c }).collect();
                    let angle = if n[8] == '1' { 270.0 } else { 0.0 };
                    self.ctx.fonts.insert(m.int(1), (fam.into(), -size.parse::<f32>().unwrap_or(6.0), style, angle, 1.0));
                }
            }

            // --- transforms --------------------
            "MakeXform" => {
                let g = |i: usize, d: f64| ratio(m.args.get(i)).unwrap_or(d);
                let lrp = self.local_render_pos();
                let (a, b, tx, c, d, ty) = (g(0, 1.0), g(1, 0.0), g(2, 0.0), g(3, 0.0), g(4, 1.0), g(5, lrp));
                // the shift is applied before the scale: x' = a(x + tx), y' = d(y + ty)
                // (places the MAXIS tool pictures correctly; checked against PDSView output)
                self.ctx.pending = Xform { a, b, c, d, tx: a * tx, ty: d * ty };
            }
            "MakeShiftXform" => {
                let tx = ratio(m.args.first()).unwrap_or(0.0);
                // None = the current render position in this context
                let ty = ratio(m.args.get(1)).unwrap_or_else(|| self.local_render_pos());
                self.ctx.pending = Xform { tx, ty, ..Xform::ID };
            }
            "MakeScaleXform" => {
                self.ctx.pending = Xform { a: ratio(m.args.first()).unwrap_or(1.0), d: ratio(m.args.get(1)).unwrap_or(1.0), ..Xform::ID };
            }
            "MakeRotateXform" => {
                let t = f(0).to_radians();
                self.ctx.pending = Xform { a: t.cos(), b: -t.sin(), c: t.sin(), d: t.cos(), ..Xform::ID };
            }
            "SetXform" => {
                self.set_xform(self.ctx.pending);
            }
            "PreSetXform" | "PostSetXform" => {
                let pre = m.name() == "PreSetXform";
                let new = if pre { Xform::then(&self.ctx.pending, &self.ctx.cur) } else { Xform::then(&self.ctx.cur, &self.ctx.pending) };
                self.set_xform(new);
            }
            // The local render position is saved and restored too
            "PushXform" => {
                let e = (self.ctx.cur, self.ctx.render_v);
                self.ctx.stack.push(e);
            }
            "PopXform" => {
                if let Some((c, v)) = self.ctx.stack.pop() {
                    self.set_xform(c);
                    self.ctx.render_v = v;
                }
            }

            // --- contexts --------------------------------------------------
            "InitContext" => {
                // Reset the *current* context in place. Its children are deleted,
                // its state is copied from its parent, and its vertical origin moves to its own
                // render position. Identity, parent and position survive.
                let cur = self.ctx.name.clone();
                let mut doomed: Vec<String> =
                    self.contexts.values().filter(|c| c.parent.as_deref() == Some(cur.as_str())).map(|c| c.name.clone()).collect();
                while let Some(d) = doomed.pop() {
                    if let Some(c) = self.contexts.remove(&d) {
                        self.page_s = self.page_s.max(c.render_s);
                        doomed.extend(self.contexts.values().filter(|k| k.parent.as_deref() == Some(d.as_str())).map(|k| k.name.clone()));
                    }
                }
                let pb = self
                    .ctx
                    .parent
                    .as_ref()
                    .and_then(|p| self.contexts.get(p))
                    .map(|p| p.child_base())
                    .unwrap_or(Xform::ID);
                if std::env::var_os("PDS_TRACE").is_some() {
                    eprintln!("{:7} InitContext {} at {}", m.offset, self.ctx.name, self.ctx.render_s);
                }
                self.ctx.base = Xform { a: pb.a, b: 0.0, c: 0.0, d: pb.d, tx: pb.tx, ty: self.ctx.render_s };
                // the drawing state is copied from the parent
                if let Some(g) = self.ctx.parent.as_ref().and_then(|p| self.contexts.get(p)).and_then(|p| p.g.clone()) {
                    self.gload(&g);
                }
                if self.ctx.parent.is_none() {
                    self.scene.restarts.push((m.offset, self.ctx.render_s as f32));
                }
                self.ctx.hmap = None;
                self.ctx.vmap = None;
                self.ctx.cur = Xform::ID;
                self.ctx.pending = Xform::ID;
                self.ctx.stack.clear();
            }
            "DefContext" => {
                let mut c = Context::new(&m.text(0), self.ctx.child_base());
                c.render_s = self.ctx.render_s;
                c.parent = Some(self.ctx.name.clone());
                c.g = Some(self.gsave());
                c.clip_x = self.ctx.clip_x;
                c.clip_s = self.ctx.clip_s;
                self.contexts.insert(m.text(0), c);
            }
            "SetContext" => {
                let name = m.text(0);
                if name != self.ctx.name {
                    if let Some(c) = self.contexts.remove(&name) {
                        let old = self.switch_to(c);
                        self.ctx_stack.push(old.name.clone());
                        self.contexts.insert(old.name.clone(), old);
                    }
                }
            }
            "SetContextToParent" => {
                while let Some(pn) = self.ctx_stack.pop() {
                    if let Some(p) = self.contexts.remove(&pn) {
                        let cur = self.switch_to(p);
                        self.contexts.insert(cur.name.clone(), cur);
                        break;
                    }
                }
            }
            "MapVertical" | "MapHorizontal" => {
                // [ctx, start (parent coords), local value at start, end (parent coords), scale]
                //: an integer 4th value is the local
                // value at the end; a fraction is the scale itself. Mapping resets the context's Xform.
                let (p1, p2, p3) = (f(1), f(2), f(3));
                let scale = match m.args.get(4) {
                    Some(Token::Frac(..)) => ratio(m.args.get(4)).unwrap_or(1.0),
                    Some(t) => match t.int() {
                        Some(e) if e as f64 != p2 => (p3 - p1) / (e as f64 - p2),
                        _ => 1.0,
                    },
                    None => 1.0,
                };
                // map as (in0, out0, in1, out1) for map1(): local p2 -> p1, p2 + 1 -> p1 + scale
                let map = Some((p2, p1, p2 + 1.0, p1 + scale));
                let name = m.text(0);
                let start_s = self.pt(0.0, p1).1 as f64;
                let vertical = m.name() == "MapVertical";
                let target = if self.ctx.name == name { Some(&mut self.ctx) } else { self.contexts.get_mut(&name) };
                if let Some(c) = target {
                    let ext = if m.int(3) != -1 { Some((p1, p3)) } else { None };
                    // only this axis of the current Xform is reset
                    if vertical {
                        c.vmap = map;
                        c.render_s = start_s;
                        c.render_v = Some(p2); // the local value at the start
                        if ext.is_some() { c.vext = ext; }
                        c.cur.ty = 0.0;
                        c.cur.d = 1.0;
                    } else {
                        c.hmap = map;
                        if ext.is_some() { c.hext = ext; }
                        c.cur.tx = 0.0;
                        c.cur.a = 1.0;
                    }
                }
            }
            "RenderRel" => {
                // The context's *own* local position plus n
                let v0 = self.ctx.render_v.unwrap_or_else(|| self.local_of(self.ctx.render_s, true).0);
                let v = v0 + f(0);
                let s = self.target_dev(v);
                if self.render_to(s) {
                    self.ctx.render_v = Some(v);
                }
                self.trace(m);
            }
            "RenderAbs" => {
                let s = self.target_dev(f(0));
                if self.render_to(s) {
                    self.ctx.render_v = Some(f(0));
                }
                self.finish_deferred();
                self.trace(m);
            }

            // --- positions and primitives ------------------------------------
            "SetPosAbs" => { self.ctx.px = f(0); self.ctx.pv = f(1); }
            "SetPosRel" => { self.ctx.px += f(0); self.ctx.pv += f(1); }
            "SetHPosAbs" => self.ctx.px = f(0),
            "SetHPosRel" => self.ctx.px += f(0),
            "SetVPosAbs" => self.ctx.pv = f(0),
            "SetVPosRel" => self.ctx.pv += f(0),
            "DrawHLineAbs" => self.line(m.int(0), f(1), self.ctx.pv),
            "DrawHLineRel" => self.line(m.int(0), self.ctx.px + f(1), self.ctx.pv),
            "DrawVLineAbs" => self.line(m.int(0), self.ctx.px, f(1)),
            "DrawVLineRel" => self.line(m.int(0), self.ctx.px, self.ctx.pv + f(1)),
            "DrawLineAbs" => self.line(m.int(0), f(1), f(2)),
            "DrawLineRel" => self.line(m.int(0), self.ctx.px + f(1), self.ctx.pv + f(2)),
            "DrawDotAbs" | "DrawDotRel" | "DrawHDotAbs" | "DrawHDotRel" | "DrawVDotAbs" | "DrawVDotRel" => self.dot(m),
            "FullRect" => self.rect(m, true, true),
            "FillRect" => self.rect(m, true, false),
            "DrawRect" => self.rect(m, false, true),
            "FillBoundary" => self.begin_path(m.int(0), PathMode::Fill(self.rgb(m.args.get(1)))),
            "FullBoundary" => self.begin_path(m.int(0), PathMode::Full(self.rgb(m.args.get(1)))),
            "DrawBoundary" => self.begin_path(m.int(0), PathMode::Draw),
            "AddVertexAbs" => self.vertex(f(0), f(1)),
            // relative vertices are offsets from the boundary's starting point; an H vertex
            // keeps its y and a V vertex its x (the CW-set legend boxes come out square)
            "AddVertexRel" => self.vertex(self.path_origin.0 + f(0), self.path_origin.1 + f(1)),
            "AddHVertexAbs" => self.vertex(f(0), self.ctx.pv),
            "AddHVertexRel" => self.vertex(self.path_origin.0 + f(0), self.path_origin.1),
            "AddVVertexAbs" => self.vertex(self.ctx.px, f(0)),
            "AddVVertexRel" => self.vertex(self.path_origin.0, self.path_origin.1 + f(0)),
            "BoundaryEnd" => self.end_path(true),
            "EndPolyline" => self.end_path(false),
            "DrawCircle" | "FillCircle" | "FullCircle" => self.circle(m),
            "TextRel" => self.text(m),
            // [layer, x, y, text], text at an absolute position with the given alignment
            //; Centre takes two x and Middle two y to sit between
            "LeftAdjustText" | "CenterAdjustText" | "RightAdjustText" | "TopAdjustText" | "MiddleAdjustText" | "BottomAdjustText" => {
                let hang = if self.up == Some(false) { 100 } else { 0 };
                let (x, v, hj, vj, t) = match m.name() {
                    "LeftAdjustText" => (f(1), f(2), 0, hang, 3),
                    "CenterAdjustText" => ((f(1) + f(2)) / 2.0, f(3), 50, hang, 4),
                    "RightAdjustText" => (f(1), f(2), 100, hang, 3),
                    "TopAdjustText" => (f(1), f(2), 0, 0, 3),
                    "MiddleAdjustText" => (f(1), (f(2) + f(3)) / 2.0, 50, 0, 4),
                    _ => (f(1), f(2), 100, 0, 3),
                };
                if let Some(s) = m.args.get(t).and_then(Token::bytes).and_then(|b| self.shape_text(b)) {
                    let p = self.pt(x, v);
                    self.place_text(m.int(0), s, hj, vj, p, 0.0);
                }
            }
            // [layer, h%, v%, width, text]: words spread over a width
            "TextRelJustify" => {
                let words: Vec<Shaped> = m.args.get(4).and_then(Token::bytes).unwrap_or(&[]).split(|&b| b == b' ').filter_map(|w| self.shape_text(w)).collect();
                let Some(first) = words.first() else { return };
                let (a, b) = (self.ctx.point(0.0, 0.0), self.ctx.point(f(3), f(3)));
                let flat = first.angle.sin().abs() < 0.7;
                let target = if flat { (b.0 - a.0).abs() } else { (b.1 - a.1).abs() }.trunc();
                let total: f64 = words.iter().map(|w| w.width).sum();
                let (n, p) = (words.len(), self.pt(self.ctx.px, self.ctx.pv));
                let mut done = 0.0;
                for (k, w) in words.into_iter().enumerate() {
                    let gap = if n > 1 { ((target - total) * k as f64 / (n - 1) as f64).trunc() } else { 0.0 };
                    let along = done + gap - (target * f(1) / 100.0).trunc();
                    done += w.width;
                    self.place_text(m.int(0), w, 0, m.int(2), p, along);
                }
            }

            // --- log structure ------------------------------------------------
            "DefTrack" => { self.tracks.insert(m.text(0), (f(1) as f32, f(2) as f32)); }
            "DefVCurve" => {
                // a redefined curve starts a new pass: earlier samples belong to the old one,
                // so entities waiting for them are drawn first
                self.flush_deferred(&m.text(0));
                *self.passes.entry(m.text(0)).or_default() += 1;
                self.vcurve_dtype.insert(m.text(0), m.int(2) as u8);
                self.samples.remove(&m.text(0));
            }
            "DefFrame" => {
                // [name, sampling step in depth units, curves]
                self.frames_by_name.insert(m.text(0), names(m.args.get(2)));
                for c in names(m.args.get(2)) {
                    self.hstep.insert(c, f(1));
                }
            }
            "BindFrame" => {
                if let Some(c) = self.frames_by_name.get(&m.text(0)).cloned() {
                    self.frames.insert(m.int(1), c);
                }
            }
            "FrameData" | "FrameDataOld" => self.frame_data(m),
            "DefPrimaryVCurve" | "DefWrapVCurve" => {
                let c = CurveDef {
                    wrap: m.name() == "DefWrapVCurve",
                    src: m.text(1),
                    track: m.text(2),
                    l: f(3) as f32,
                    r: f(4) as f32,
                    color: self.rgb(m.args.get(5)),
                    texture: m.text(6),
                    pen: m.text(7),
                };
                self.curves.insert(m.text(0), c);
            }
            // [name, samples per frame, data type, ?, [x0, y0, x1, y1], colour, texture, pen, pattern, ?]
            "DefHCurve" => {
                self.flush_deferred(&m.text(0));
                self.flush_hareas(Some(&m.text(0)));
                let n = m.int(1).max(1) as usize;
                let r = ints(m.args.get(4));
                let c = HCurveDef {
                    n,
                    x0: *r.first().unwrap_or(&0) as f32,
                    x1: *r.get(2).unwrap_or(&0) as f32,
                    color: self.rgb(m.args.get(5)),
                    texture: m.text(6),
                    pen: m.text(7),
                };
                self.vcurve_dtype.insert(m.text(0), m.int(2) as u8);
                *self.passes.entry(m.text(0)).or_default() += 1;
                self.hcount.insert(m.text(0), n);
                self.hsamples.remove(&m.text(0));
                self.hctx.remove(&m.text(0));
                self.hcurves.insert(m.text(0), c);
            }
            // [name, layer, baseline, curve, pattern, colour A, colour B]
            "DefHArea" => {
                let a = HAreaDef {
                    flags: m.int(1),
                    order: self.orders.get(&m.text(0)).copied().unwrap_or(0),
                    color_curve: matches!(m.args.get(5), Some(Token::Str(_))).then(|| m.text(5)),
                    colors: self.table_colors(),
                    baseline: f(2) as f32,
                    curve: m.text(3),
                    pattern: m.text(4),
                    color_a: self.rgb(m.args.get(5)),
                    color_b: self.rgb(m.args.get(6)),
                };
                if let Some(old) = self.hareas.remove(&m.text(0)) {
                    self.draw_harea(&old);
                }
                self.hareas.insert(m.text(0), a);
            }
            // [name, layer, order, left edge (x or curve), width, track, array curve]; the
            // curve's values index the colour table that is current now
            "DefImage" => {
                let range = self.tracks.get(&m.text(5)).map(|t| (t.0 as f64, t.1 as f64)).unwrap_or((f64::MIN, f64::MAX));
                let xcurve = matches!(m.args.get(3), Some(Token::Str(_))).then(|| m.text(3));
                let img = ImageDef { x: f(3), w: f(4), range, curve: m.text(6), colors: self.table_colors(), xcurve };
                self.images.insert(m.text(0), img);
            }
            "DefVArea" => {
                // [name, flags, curve a, curve b, pattern, colour A, colour B]; either
                // bound may instead be a fixed x
                let fixed = |i: usize| match m.args.get(i) {
                    Some(Token::Str(_)) | None => None,
                    Some(t) => t.float().or_else(|| t.int().map(|v| v as f64)),
                };
                let a = AreaDef {
                    flags: m.int(1),
                    a: m.text(2),
                    b: m.text(3),
                    ax: fixed(2),
                    bx: fixed(3),
                    pattern: m.text(4),
                    color_a: self.rgb(m.args.get(5)),
                    color_b: self.rgb(m.args.get(6)),
                };
                self.areas.insert(m.text(0), a);
            }
            "DefSpanMask" => { self.span_masks.insert(m.text(0), pairs(m.args.get(1))); }
            // [name, runs]: a line made of runs along x, positive = drawn, negative = skipped,
            // starting at the mask use's x (DefMaskUse argument 5)
            "DefRunMask" => { self.run_masks.insert(m.text(0), ints(m.args.get(1))); }
            // gaps between single columns, starting one before the first
            "DefDeltaMask" => {
                let mut x = -1;
                let v = ints(m.args.get(1)).into_iter().map(|d| { x += d; (x as f32, 1.0) }).collect();
                self.span_masks.insert(m.text(0), v);
            }
            "DefBitsMask" => {
                if let Some(Token::Bits(n, b)) = m.args.get(1) {
                    let row = bit_spans(b, *n as usize);
                    self.span_masks.insert(m.text(0), row.iter().map(|&(a, b)| (a as f32, (b - a) as f32)).collect());
                }
            }
            "DefCenterMask" => { self.center_masks.insert(m.text(0), pairs(m.args.get(1))); }
            "DefMaskUse" => {
                // [name, masks, colour, layer, ?, ?, phase, line width, spacing]
                let mu = MaskUse {
                    layer: m.int(3),
                    phase: f(6),
                    masks: names(m.args.get(1)),
                    color: self.rgb(m.args.get(2)),
                    width: f(7) as f32,
                    spacing: m.args.get(8).and_then(Token::float).unwrap_or(1.0) as f32,
                    xoff: f(5) as f32,
                };
                self.mask_uses.insert(m.text(0), mu);
            }
            "EnableEntityAbs" | "EnableEntityRel" => {
                let n = m.text(0);
                if self.is_entity(&n) {
                    let s = self.pt(0.0, f(1)).1 as f64;
                    self.enabled.insert(n, (self.ctx.clone(), s));
                }
            }
            "DisableEntityAbs" => {
                let n = m.text(0);
                if let Some((c, start)) = self.enabled.get(&n) {
                    let s = c.point(0.0, f(1)).1;
                    // an interval that ends beyond what has been rendered is declared ahead
                    // of its data: draw it when the data is complete
                    let done = self.render_s_of(&c.name.clone());
                    if s.max(*start) > done + 0.5 {
                        let (c, start) = self.enabled.remove(&n).unwrap();
                        let (lo, hi) = if s >= start { (start, s) } else { (s, start) };
                        self.deferred.push((n, c, lo, hi));
                    } else {
                        self.end_entity(&n, s);
                    }
                }
            }
            "DisableImmediate" => {
                let n = m.text(0);
                if let Some((c, _)) = self.enabled.get(&n) {
                    let s = self.render_s_of(&c.name.clone());
                    self.end_entity(&n, s);
                }
            }
            "EnableImmediate" => {
                let n = m.text(0);
                if self.is_entity(&n) {
                    let s = self.ctx.render_s;
                    self.enabled.entry(n).or_insert((self.ctx.clone(), s));
                }
            }

            // --- shapes -----------
            "DrawTriangle" | "FillTriangle" | "FullTriangle" => {
                let pts = [(f(1), f(2)), (f(3), f(4)), (f(5), f(6))];
                self.shape(m, &pts, m.args.get(7));
            }
            // [layer, (colour), sides, width, height, rotation]: regular polygon around the position
            "DrawPolygon" | "FillPolygon" | "FullPolygon" => {
                let k = if m.name() == "DrawPolygon" { 1 } else { 2 };
                let (n, rx, ry, rot) = (m.int(k), (m.int(k + 1) + 1) / 2, (m.int(k + 2) + 1) / 2, f(k + 3).to_radians());
                let pts: Vec<(f64, f64)> = (0..n.clamp(0, 720))
                    .map(|i| {
                        let a = ((i * 360 / n) as f64).to_radians();
                        let (x, y) = ((rx as f64 * a.cos()).round(), (ry as f64 * a.sin()).round());
                        (self.ctx.px + (x * rot.cos() - y * rot.sin()).trunc(), self.ctx.pv + (y * rot.cos() + x * rot.sin()).trunc())
                    })
                    .collect();
                self.shape(m, &pts, m.args.get(1));
            }
            "DrawHTrap" | "FillHTrap" | "FullHTrap" => {
                let pts = [(f(1), f(5)), (f(3), f(5)), (f(4), f(6)), (f(2), f(6))];
                self.shape(m, &pts, m.args.get(7));
            }
            "DrawVTrap" | "FillVTrap" | "FullVTrap" => {
                let pts = [(f(1), f(3)), (f(2), f(5)), (f(2), f(6)), (f(1), f(4))];
                self.shape(m, &pts, m.args.get(7));
            }
            "PlotUnitFan" | "PlotNormFan" => self.fan(m),

            // --- dip tadpoles -------------------------------------------------------------
            "DefTadPole" => {
                let len = |v: f64| (self.ctx.point(0.0, v).1 - self.ctx.point(0.0, 0.0).1).abs().trunc();
                let t = TadPole { r: len(f(1)).max(1.0), tails: [len(f(2)), len(f(3))], turn: f(4).max(0.0), sides: m.int(5).clamp(3, 360) };
                self.tadpoles.insert(m.text(0), t);
            }
            "DefDipChannel" => {
                let src = |i: usize| match m.args.get(i) {
                    Some(Token::Str(_)) => Source::Curve(m.text(i)),
                    _ => Source::Value(f(i)),
                };
                let quality = match m.args.get(4) {
                    Some(Token::Str(_)) if self.vcurve_dtype.contains_key(&m.text(4)) => Err(m.text(4)),
                    Some(Token::Str(_)) => Ok(m.text(4)),
                    _ => Ok(m.int(4).to_string()),
                };
                let color = match m.args.get(6) {
                    Some(Token::Str(_)) => Err((m.text(6), self.table_colors())),
                    t => Ok(self.rgb(t)),
                };
                let d = DipDef {
                    ctx: self.ctx.clone(),
                    azimuth: [src(2), src(3)],
                    quality,
                    tadpole: m.text(5),
                    color,
                    pen: self.pen.clone(),
                    texture: self.texture.clone(),
                };
                self.vcurve_dtype.insert(m.text(0), m.int(1) as u8);
                self.samples.remove(&m.text(0));
                self.dips.insert(m.text(0), d);
            }

            // --- text by value ------------------------------------------------------------
            "MakeStringTable" => { self.string_tables.insert(m.text(0), HashMap::new()); }
            "DefString" => { self.strings.insert(m.text(0), m.args.get(1).and_then(Token::bytes).unwrap_or(&[]).to_vec()); }
            "BindString" => {
                if let (Some(s), Some(t)) = (self.strings.get(&m.text(0)).cloned(), self.string_tables.get_mut(&m.text(1))) {
                    t.insert(m.int(2), s);
                }
            }
            "DefVTextChannel" => {
                self.flush_text_channels(Some(&m.text(0)));
                let x = |i: usize| self.ctx.point(f(i), 0.0).0;
                let t = TextChannel {
                    curve: m.text(1),
                    table: m.text(2),
                    justify: m.int(3),
                    x: (x(4), x(5)),
                    font: self.find_font(m.int(6)),
                    color: self.rgb(m.args.get(7)),
                    ctx: self.ctx.clone(),
                };
                self.text_channels.insert(m.text(0), t);
            }

            // --- bitmaps ------------------------------------------------------------------
            "DefImageBits" => {
                let rows: Vec<Vec<u8>> = m.args.get(3).and_then(Token::list).unwrap_or(&[]).iter().filter_map(|t| match t { Token::Bits(_, b) => Some(b.clone()), _ => None }).collect();
                let (o, p) = (self.ctx.point(0.0, 0.0), self.ctx.point(1.0, 1.0));
                let cell = ((p.0 - o.0).abs(), (p.1 - o.1).abs());
                self.bit_images.insert(m.text(0), (m.int(1).max(0) as usize, rows.len(), rows, cell));
            }
            // [name, bitmap, colour, layer, -, x, y, -, spacing]
            "DefImageUse" => {
                let u = ImageUse { image: m.text(1), color: self.rgb(m.args.get(2)), x: f(5), v: f(6), spacing: m.args.get(8).and_then(Token::float).unwrap_or(0.0) };
                let n = m.text(0);
                let order = self.orders.get(&n).copied();
                if u.spacing > 0.0 {
                    let s = self.ctx.render_s;
                    self.image_uses.insert(n.clone(), u);
                    self.enabled.insert(n, (self.ctx.clone(), s));
                } else {
                    let was = std::mem::replace(&mut self.order_override, order);
                    self.bitmap(&u.image, u.color, u.x, u.v);
                    self.order_override = was;
                }
            }
            "DefMacro" => { self.macros.insert(m.text(0), m.body.clone()); }
            "DoMacro" => self.do_macro(m),
            other => *self.unhandled.entry(other).or_insert(0) += 1,
        }
    }

    fn trace(&self, m: &Message) {
        if std::env::var_os("PDS_TRACE").is_some() {
            eprintln!("{:7} {:10} {:?} ctx={} ctx_s={} v={:?} -> page_s {}", m.offset, m.name(), m.args.first(), self.ctx.name, self.ctx.render_s, self.ctx.render_v, self.page_s);
        }
    }

    /// When the Xform changes, the context's local render position
    /// is recomputed from its device position at that moment.
    /// After a change of transform the position keeps its place across the page and
    /// moves to the render position along it.
    fn set_xform(&mut self, new: Xform) {
        let x = self.ctx.point(self.ctx.px, self.ctx.pv).0;
        self.ctx.cur = new;
        self.resync_v();
        self.ctx.pv = self.ctx.render_v.unwrap_or(0.0);
        self.ctx.px = self.ctx.local_x(x);
    }

    fn resync_v(&mut self) {
        let v = self.local_of(self.ctx.render_s, true).0;
        self.ctx.render_v = Some(v);
    }

    /// The device row of local render target v is the forward
    /// transform truncated, plus one only when that row's rounded-up inverse is not v
    /// (1250 at 1650/1649 -> 1250, 1600 at 800/1599 -> 801).
    fn target_dev(&self, v: f64) -> f64 {
        let exact = self.ctx.point(0.0, v).1;
        let d = (exact + 1e-6).floor();
        let back = self.local_of(d, true).0;
        if (back - 1e-6).ceil() != v.round() { d + 1.0 } else { d }
    }

    /// Render the current context up to stream position s; never backwards. The
    /// progress carries up to the contexts it was entered from.
    fn render_to(&mut self, s: f64) -> bool {
        // Render targets are whole device units, rounded up when inexact
        let r = s.round();
        let s = if (s - r).abs() < 1e-6 { r } else { s.ceil() };
        if s < self.ctx.render_s {
            return false; // "Render message less than previous"
        }
        self.ctx.render_s = s;
        self.page_s = self.page_s.max(s);
        // A parent advances to the minimum of its live children
        // (ignoring "Annotation Context"), then the same applies further up.
        let mut parent = self.ctx.parent.clone();
        while let Some(pn) = parent {
            let kids = self.contexts.values().chain(std::iter::once(&self.ctx));
            let target = kids
                .filter(|c| c.parent.as_deref() == Some(pn.as_str()) && c.name != "Annotation Context")
                .map(|c| c.render_s)
                .fold(f64::INFINITY, f64::min);
            let p = if self.ctx.name == pn { Some(&mut self.ctx) } else { self.contexts.get_mut(&pn) };
            match p {
                Some(p) if target.is_finite() && p.render_s < target => {
                    p.render_s = target;
                    self.page_s = self.page_s.max(target);
                    parent = p.parent.clone();
                }
                _ => break,
            }
        }
        true
    }

    /// Local coordinate (with or without the current Xform) of stream position s.
    fn local_of(&self, s: f64, with_cur: bool) -> (f64, ()) {
        let mut m = self.ctx.clone();
        if !with_cur {
            m.cur = Xform::ID;
        }
        let (_, s0) = m.point(0.0, 0.0);
        let (_, s1) = m.point(0.0, 1.0);
        if (s1 - s0).abs() < 1e-12 { (s - s0, ()) } else { ((s - s0) / (s1 - s0), ()) }
    }

    /// Current render position expressed in the current context's (pre-Xform) coordinates.
    fn local_render_pos(&self) -> f64 {
        // this context's render position in map coordinates, i.e. before the current Xform
        self.local_of(self.ctx.render_s, false).0
    }

    /// Latest render position of a context by name.
    fn render_s_of(&self, name: &str) -> f64 {
        if self.ctx.name == name {
            return self.ctx.render_s;
        }
        self.contexts.get(name).map(|c| c.render_s).unwrap_or(self.page_s)
    }

    fn comment(&mut self, t: &str) {
        // LAS-style "MNEM.UNIT value:description", with "\:" escaping colons in the value
        if let Some(rest) = t.strip_prefix("#origin-data#") {
            if let Some((mnem, after)) = rest.split_once('.') {
                let b = after.as_bytes();
                let cut = (0..b.len()).rev().find(|&i| b[i] == b':' && (i == 0 || b[i - 1] != b'\\'));
                let (val, desc) = match cut { Some(i) => (&after[..i], &after[i + 1..]), None => (after, "") };
                let val = val.trim().replace("\\:", ":");
                if !val.is_empty() {
                    let key = if desc.trim().is_empty() { mnem.trim().to_string() } else { desc.trim().to_string() };
                    if !self.scene.info.iter().any(|(k, v)| *k == key && *v == val) {
                        self.scene.info.push((key, val));
                    }
                }
            }
        }
    }

    fn do_macro(&mut self, m: &Message) {
        let Some(body) = self.macros.get(&m.text(0)).cloned() else { return };
        let params: Vec<Token> = m.args.get(1).and_then(Token::list).map(|l| l.to_vec()).unwrap_or_default();
        fn subst(t: &Token, p: &[Token]) -> Token {
            match t {
                Token::Ref(i) => p.get(*i as usize).cloned().unwrap_or(Token::Null),
                Token::List(l) => Token::List(l.iter().map(|x| subst(x, p)).collect()),
                other => other.clone(),
            }
        }
        for b in body {
            let mm = Message { offset: b.offset, code: b.code, args: b.args.iter().map(|t| subst(t, &params)).collect(), body: vec![] };
            self.message(&mm);
        }
    }

    fn line(&mut self, layer: i64, x2: f64, v2: f64) {
        let a = self.pt(self.ctx.px, self.ctx.pv);
        let b = self.pt(x2, v2);
        let s = self.stroke();
        // a 2-unit horizontal line takes its extra row above on down plots
        let lift = self.up != Some(true) && a.1 == b.1 && (s.width.round() as i64) % 2 == 0;
        let (a, b) = if lift { ((a.0, a.1 - 1.0), (b.0, b.1 - 1.0)) } else { (a, b) };
        // both end pixels are drawn
        let (mut p, mut q) = if (a.0, a.1) <= (b.0, b.1) { (a, b) } else { (b, a) };
        if p.1 == q.1 {
            q.0 += 1.0;
        } else if p.0 == q.0 {
            p.1 -= 0.5;
            q.1 += 0.5;
        }
        let (a, b) = if (a.0, a.1) <= (b.0, b.1) { (p, q) } else { (q, p) };
        self.push(layer, Item::Line { a, b, stroke: s });
        self.ctx.px = x2;
        self.ctx.pv = v2;
    }

    fn dot(&mut self, m: &Message) {
        let n = m.name();
        let (x, v) = match n {
            "DrawDotAbs" => (m.int(1) as f64, m.int(2) as f64),
            "DrawDotRel" => (self.ctx.px + m.int(1) as f64, self.ctx.pv + m.int(2) as f64),
            "DrawHDotAbs" => (m.int(1) as f64, self.ctx.pv),
            "DrawHDotRel" => (self.ctx.px + m.int(1) as f64, self.ctx.pv),
            "DrawVDotAbs" => (self.ctx.px, m.int(1) as f64),
            _ => (self.ctx.px, self.ctx.pv + m.int(1) as f64),
        };
        let (px, ps) = self.pt(x, v);
        let pen = self.pen_binds.get(&self.pen).unwrap_or(&self.pen).clone();
        if let Some((rows, k)) = self.spec_tips.get(&pen).cloned() {
            // DefSpecTip dot (measured against PDSView output): each tip cell becomes a (k+1)-pixel
            // block centred k pixels from its neighbours, so a row (dy, x0, x1) spans
            // k*(x1-x0)+k+1 pixels; dy runs up the page
            let up = {
                let (_, a) = self.pt(x, v);
                let (_, b) = self.pt(x, v + 1.0);
                if b >= a { 1.0 } else { -1.0 }
            };
            let (cx, cs) = (px.floor() as f64, ps.floor() as f64);
            let half = (k / 2.0).floor();
            // cancel the page-wide half-row shift: these blocks are whole pixels
            let off = if self.up == Some(true) { 0.5 } else { -0.5 };
            // rows are k pixels tall; the row at the top of the finished page gets one more
            let page_top_s = if self.up == Some(true) { 1.0 } else { -1.0 };
            let top_dy = rows.iter().map(|r| r.0).max_by_key(|&d| (up * page_top_s * d as f64) as i64).unwrap_or(0);
            for (dy, x0, x1) in rows {
                let xa = cx + k * x0 as f64 - half;
                let xb = cx + k * x1 as f64 + half + 1.0;
                let sc = cs + up * k * dy as f64;
                // s range [lo, lo + k) around the cell centre
                let mut lo = sc - half - 1.0;
                let mut h = k;
                if dy == top_dy {
                    h += 1.0;
                    if page_top_s < 0.0 {
                        lo -= 1.0;
                    }
                }
                let fill = Some(Fill { color: self.color, bg: None, pattern: None });
                let item = Item::Rect { x: xa as f32, y: (lo + off) as f32, w: (xb - xa) as f32, h: h as f32, fill, stroke: None };
                self.push(m.int(0), item);
            }
            self.ctx.px = x;
            self.ctx.pv = v;
            return;
        }
        let w = self.pen_width(&self.pen);
        let item = Item::Rect { x: px - w / 2.0, y: ps - w / 2.0, w, h: w, fill: Some(Fill { color: self.color, bg: None, pattern: None }), stroke: None };
        self.push(m.int(0), item);
        self.ctx.px = x;
        self.ctx.pv = v;
    }

    fn rect(&mut self, m: &Message, fill: bool, edge: bool) {
        let (w, h) = (m.int(1) as f64, m.int(2) as f64);
        let (x1, y1) = self.pt(self.ctx.px, self.ctx.pv);
        let (x2, y2) = self.pt(self.ctx.px + w, self.ctx.pv + h);
        let fillc = if fill { Some(self.fill(self.rgb(m.args.get(3)))) } else { None };
        let stroke = if edge { Some(self.stroke()) } else { None };
        let item = if fill && !edge {
            filled_box(x1.min(x2), y1.min(y2), (x2 - x1).abs(), (y2 - y1).abs(), fillc)
        } else {
            Item::Rect { x: x1.min(x2), y: y1.min(y2), w: (x2 - x1).abs(), h: (y2 - y1).abs(), fill: fillc, stroke }
        };
        self.push(m.int(0), item);
    }

    fn begin_path(&mut self, layer: i64, mode: PathMode) {
        let start = self.pt(self.ctx.px, self.ctx.pv);
        self.path_origin = (self.ctx.px, self.ctx.pv);
        self.path = Some(OpenPath { layer: layer as i32, mode, pts: vec![start] });
    }

    fn vertex(&mut self, x: f64, v: f64) {
        self.ctx.px = x;
        self.ctx.pv = v;
        let p = self.pt(x, v);
        match &mut self.path {
            Some(path) => path.pts.push(p),
            None => {} // stray vertex
        }
    }

    fn end_path(&mut self, closed: bool) {
        let Some(path) = self.path.take() else { return };
        if std::env::var_os("PDS_TRACE_PATH").is_some() {
            eprintln!("path ctx={} n={} first={:?} last={:?} cur={:?} vmap={:?} hmap={:?} base={:?}", self.ctx.name, path.pts.len(), path.pts.first(), path.pts.last(), self.ctx.cur, self.ctx.vmap, self.ctx.hmap, self.ctx.base);
        }
        if path.pts.len() < 2 {
            return;
        }
        let stroke = self.stroke();
        let item = match path.mode {
            PathMode::Fill(c) if box_of(&path.pts).is_some() => {
                let (x, y, w, h) = box_of(&path.pts).unwrap_or_default();
                filled_box(x, y, w, h, Some(self.fill(c)))
            }
            PathMode::Fill(c) => Item::Polygon { pts: path.pts, fill: Some(self.fill(c)), stroke: None },
            PathMode::Full(c) => Item::Polygon { pts: path.pts, fill: Some(self.fill(c)), stroke: Some(stroke) },
            PathMode::Draw if closed => Item::Polygon { pts: path.pts, fill: None, stroke: Some(stroke) },
            PathMode::Draw => Item::Polyline { pts: path.pts, stroke, clip_x: (f32::MIN, f32::MAX) },
        };
        self.push(path.layer as i64, item);
    }

    /// [layer, dx, dy, radius, start°, end°, (fill)] around the current position.
    fn circle(&mut self, m: &Message) {
        // [layer, x, y, radius, start angle, end angle(, colour)]: the centre is absolute (not
        // relative to the current position) and the radius scales with each axis, so tool
        // pictures with squashed vertical units get flat ellipses (checked against PDSView output)
        let (cx, cv) = (m.int(1) as f64, m.int(2) as f64);
        let r = m.int(3) as f64;
        let (a0, a1) = (m.int(4) as f64, m.int(5) as f64);
        let (px, ps) = self.ctx.point(cx, cv);
        let ux = self.ctx.point(cx + 1.0, cv).0 - px;
        let uy = self.ctx.point(cx, cv + 1.0).1 - ps;
        let (rx, ry) = (r * ux, r * uy);
        let n = 48;
        let pts: Vec<(f32, f32)> = (0..=n)
            .map(|i| {
                let a = (a0 + (a1 - a0) * i as f64 / n as f64).to_radians();
                (snap_x(px + rx * a.cos()) as f32, snap_y(ps + ry * a.sin()) as f32)
            })
            .collect();
        let item = match m.name() {
            "DrawCircle" => Item::Polygon { pts, fill: None, stroke: Some(self.stroke()) },
            "FillCircle" => Item::Polygon { pts, fill: Some(self.fill(self.rgb(m.args.get(6)))), stroke: None },
            _ => Item::Polygon { pts, fill: Some(self.fill(self.rgb(m.args.get(6)))), stroke: Some(self.stroke()) },
        };
        self.push(m.int(0), item);
    }

    /// TextRel [layer, hjust%, vjust%, string].
    fn text(&mut self, m: &Message) {
        let Some(s) = m.args.get(3).and_then(Token::bytes).and_then(|b| self.shape_text(b)) else { return };
        let p = self.pt(self.ctx.px, self.ctx.pv);
        self.place_text(m.int(0), s, m.int(1), m.int(2), p, 0.0);
    }

    /// The font SetFont or DefVTextChannel means by `id`: the current context's, or one it was
    /// defined in.
    fn find_font(&self, id: i64) -> Option<(String, f32, String, f32, f32)> {
        let mut found = self.ctx.fonts.get(&id).cloned();
        let mut up = self.ctx.parent.clone();
        while found.is_none() {
            let c = up.as_ref().and_then(|n| self.contexts.get(n))?;
            found = c.fonts.get(&id).cloned();
            up = c.parent.clone();
        }
        found
    }

    /// Measure a text in the current font.
    fn shape_text(&mut self, bytes: &[u8]) -> Option<Shaped> {
        if bytes.is_empty() {
            return None;
        }
        let (fam, size, style, angle_deg, hx) = self.font.clone()?;
        // the style letters pick the font file
        let mut w = if style.contains('E') { "E" } else if style.contains('B') { "B" } else { "" }.to_string();
        if style.contains('I') {
            w.push('I');
        }
        if w.is_empty() {
            w.push('N');
        }
        let mut fname = format!("{fam}{w}");
        while self.fonts.get(&fname).is_none() && w.len() > 1 {
            w.pop();
            fname = format!("{fam}{w}");
        }
        if self.fonts.get(&fname).is_none() {
            fname = format!("{fam}N");
        }
        // positive sizes are page units, negative sizes are points (measured: -9 -> em 32 px)
        let size = if size < 0.0 { -size * 200.0 / 72.0 } else { size };
        // glyph outlines use the whole-pixel em; advances use the exact size (both fitted to PDSView output)
        let em = (size * 1.3).floor();
        let scale = em / ORU;
        // width class 'W' (wide) stretches glyphs and advances by 1.2 (0.6 em pitch for HELF)
        let wide: f32 = if style.contains('W') { 1.2 } else if style.contains('C') { 0.8 } else { 1.0 };
        let wide = wide * hx;
        let adv_scale = size * 1.3 / ORU * wide;
        let mut glyphs = Vec::new();
        let mut adv = 0.0f32;
        match self.fonts.get(&fname) {
            Some(font) => {
                for &b in bytes {
                    let code = if font.has(b as u16) { b as u16 } else { 32 };
                    if code != 32 {
                        glyphs.push((code, adv));
                    }
                    adv += font.advance(code).unwrap_or(0) as f32 * adv_scale;
                }
            }
            None => {
                for &b in bytes {
                    if b != b' ' {
                        glyphs.push((b as u16, adv));
                    }
                    adv += 0.55 * em;
                }
            }
        }
        let width = adv.trunc() as f64;
        let height = (ASCENT * scale).round() as f64;
        Some(Shaped { font: fname, scale, wide, angle: (angle_deg as f64).to_radians(), glyphs, width, height, text: bytes.iter().map(|&b| b as char).collect() })
    }

    /// Draw a measured text at device position `p`, moved `along` its own baseline.
    fn place_text(&mut self, layer: i64, t: Shaped, hj: i64, vj: i64, p: (f32, f32), along: f64) {
        let (hj, vj, width, height) = (hj as f64, vj as f64, t.width, t.height);
        // Text stays upright on the finished page. Work in page orientation (y down):
        // baseline direction d and glyph "up" u for an angle th counter-clockwise on the page.
        let th = t.angle;
        let (d, u) = ((th.cos(), -th.sin()), (-th.sin(), -th.cos()));
        let off_w = ((hj * width + 50.0) / 100.0).floor();
        let off_h = ((vj * height + 50.0) / 100.0).floor();
        let page_off = (d.0 * (along - off_w) - u.0 * off_h, d.1 * (along - off_w) - u.1 * off_h);
        // page vectors -> stream vectors: page y = stream s for down plots, H - s for up plots
        let flip = if self.up == Some(true) { -1.0 } else { 1.0 };
        let (px, ps) = p;
        let base_x = px as f64 + page_off.0;
        let base_s = ps as f64 + page_off.1 * flip;
        // the final flip of up plots negates the angle, so store it pre-negated
        let angle = (th * flip) as f32;
        let color = self.color;
        self.push(layer, Item::Text { font: t.font, x: base_x as f32, base: base_s as f32, angle, scale: t.scale, wide: t.wide, glyphs: t.glyphs, color, text: t.text });
    }

    fn frame_data(&mut self, m: &Message) {
        // frames are named by their BindFrame number, or directly by name
        let curves = match m.args.first() {
            Some(Token::Str(_)) => self.frames_by_name.get(&m.text(0)).cloned(),
            _ => self.frames.get(&m.int(0)).cloned(),
        };
        let Some(curves) = curves else { return };
        let idx = m.int(1) as f64;
        let Some(b) = m.args.get(2).and_then(Token::bytes) else { return };
        let mut at = 0usize;
        let dips: Vec<String> = curves.iter().filter(|c| self.dips.contains_key(*c)).cloned().collect();
        for c in curves {
            let tag = *self.vcurve_dtype.get(&c).unwrap_or(&0x91);
            if let Some(&n) = self.hcount.get(&c) {
                // array curve: n values per frame
                let w = match tag {
                    0x8c | 0x90 => 1,
                    0x8e | 0x92 => 3,
                    0x8f | 0x93 => 4,
                    _ => 2,
                };
                let signed = tag >= 0x90;
                let mut vals = Vec::with_capacity(n);
                for _ in 0..n {
                    let Some(raw) = b.get(at..at + w) else { break };
                    at += w;
                    let mut v: i64 = 0;
                    for &x in raw {
                        v = (v << 8) | x as i64;
                    }
                    if signed {
                        let sh = 64 - 8 * w as u32;
                        v = (v << sh) >> sh;
                    }
                    vals.push(v as f32);
                }
                if !self.hctx.contains_key(&c) {
                    self.hctx.insert(c.clone(), self.ctx.clone());
                }
                self.hsamples.entry(c).or_default().push((idx, vals));
                continue;
            }
            let (n, signed) = match tag {
                0x8c => (1, false),
                0x8d => (2, false),
                0x8e => (3, false),
                0x8f => (4, false),
                0x90 => (1, true),
                0x92 => (3, true),
                0x93 => (4, true),
                _ => (2, true),
            };
            let Some(raw) = b.get(at..at + n) else { break };
            at += n;
            let mut v: i64 = 0;
            for &x in raw {
                v = (v << 8) | x as i64;
            }
            if signed {
                let s = 64 - 8 * n as u32;
                v = (v << s) >> s;
            }
            self.samples.entry(c).or_default().push((idx, v as f32));
        }
        for d in dips {
            self.tadpole(&d, idx);
        }
    }

    fn is_entity(&self, n: &str) -> bool {
        self.curves.contains_key(n)
            || self.mask_uses.contains_key(n)
            || self.areas.contains_key(n)
            || self.hcurves.contains_key(n)
            || self.hareas.contains_key(n)
            || self.images.contains_key(n)
            || self.image_uses.contains_key(n)
    }

    /// DeleteGroupId takes back what the group has drawn past the render position; what is
    /// already rendered stays on the page.
    fn remove_group(&mut self, id: i64) {
        let done = self.ctx.render_s as f32;
        let keep: Vec<bool> = self.item_groups.iter().zip(&self.scene.items).map(|(g, i)| *g != id || i.bbox[1] < done).collect();
        fn sift<T>(v: &mut Vec<T>, keep: &[bool]) {
            let mut k = keep.iter();
            v.retain(|_| *k.next().unwrap_or(&true));
        }
        sift(&mut self.scene.items, &keep);
        sift(&mut self.item_dirs, &keep);
        sift(&mut self.item_prios, &keep);
        sift(&mut self.item_groups, &keep);
    }

    /// Run another PDS file in place: a library picture called by name.
    fn use_sequence(&mut self, name: &str) {
        let msgs = crate::library::get(name).and_then(|b| crate::stream::decode(b).ok());
        match msgs {
            Some(msgs) if self.depth < 8 => {
                self.depth += 1;
                for m in &msgs {
                    self.message(m);
                }
                self.depth -= 1;
            }
            _ => self.scene.warnings.push(format!("This log uses the picture \"{name}\", which Superview does not include")),
        }
    }

    /// A closed shape drawn, filled or both, as the message's name says.
    fn shape(&mut self, m: &Message, pts: &[(f64, f64)], color: Option<&Token>) {
        let pts: Vec<(f32, f32)> = pts.iter().map(|&(x, v)| self.pt(x, v)).collect();
        let fill = (!m.name().starts_with("Draw")).then(|| self.fill(self.rgb(color)));
        let stroke = (!m.name().starts_with("Fill")).then(|| self.stroke());
        self.push(m.int(0), Item::Polygon { pts, fill, stroke });
    }

    /// Azimuth fans: [radius, x, y, clip box, 36 counts], one sector per 10 degrees
    /// clockwise from the top of the page, and a line to the middle of the largest run.
    fn fan(&mut self, m: &Message) {
        let a = ints(m.args.get(4));
        if a.len() != 36 {
            return;
        }
        let (size, cx, cy) = (m.int(0), m.int(1) as f64, m.int(2) as f64);
        let top = (0..36).fold(0, |b, i| if a[b] < a[i] { i } else { b });
        let radius = |i: usize| if m.name() == "PlotUnitFan" { size * a[i] / 10 } else { size * a[i] / a[top].max(1) } as f64;
        let up = if self.up == Some(false) { -1.0 } else { 1.0 };
        let at = |r: f64, deg: f64| {
            let t = deg.to_radians();
            (cx + (r * t.cos()).round(), cy + up * (r * t.sin()).round())
        };
        let mut ring: Vec<(f64, f64)> = vec![];
        for i in 0..36 {
            for e in [450.0, 440.0] {
                let p = at(radius(i), e - 10.0 * i as f64);
                if ring.last() != Some(&p) {
                    ring.push(p);
                }
            }
        }
        // the direction line points to the middle of the longest run of largest sectors
        let mut runs: Vec<(usize, usize)> = vec![];
        for i in (0..36).filter(|&i| a[i] == a[top]) {
            match runs.last_mut() {
                Some(r) if r.0 + r.1 == i => r.1 += 1,
                _ => runs.push((i, 1)),
            }
        }
        if runs.len() > 1 && runs[0].0 == 0 && runs[runs.len() - 1].0 + runs[runs.len() - 1].1 == 36 {
            let first = runs.remove(0);
            runs.last_mut().unwrap().1 += first.1;
        }
        let best = runs.iter().fold((0, 0), |b, r| if r.1 > b.1 { *r } else { b });
        let dir = at(radius(top), 450.0 - (best.0 * 10 + best.1 * 10 / 2) as f64);

        let b = ints(m.args.get(3));
        let mut ctx = self.ctx.clone();
        if b.len() == 4 {
            let (p, q) = (ctx.point(b[0] as f64, b[1] as f64), ctx.point(b[2] as f64, b[3] as f64));
            let cut = |old: Option<(f64, f64)>, a: f64, b: f64| {
                let (lo, hi) = (a.min(b), a.max(b));
                Some(old.map_or((lo, hi), |o| (o.0.max(lo), o.1.min(hi))))
            };
            ctx.clip_x = cut(ctx.clip_x, p.0, q.0);
            ctx.clip_s = cut(ctx.clip_s, p.1, q.1);
        }
        let key = self.order_key(6, self.entity_seq);
        self.entity_seq += 1;
        let (was, old) = (self.order_override.replace(key), self.draw_ctx.replace(ctx));
        let stroke = self.stroke();
        let pts = ring.iter().map(|p| self.pt(p.0, p.1)).collect();
        self.push(0, Item::Polygon { pts, fill: None, stroke: Some(stroke.clone()) });
        let (a, b) = (self.pt(cx, cy), self.pt(dir.0, dir.1));
        self.push(0, Item::Line { a, b, stroke });
        (self.order_override, self.draw_ctx) = (was, old);
    }

    /// The last value of a data curve.
    fn latest(&self, curve: &str) -> Option<f64> {
        self.samples.get(curve).and_then(|v| v.last()).map(|s| s.1 as f64)
    }

    /// One tadpole of a dip channel, for the frame that just arrived.
    fn tadpole(&mut self, name: &str, idx: f64) {
        let (Some(d), Some(x)) = (self.dips.get(name).cloned(), self.latest(name)) else { return };
        let Some(t) = self.tadpoles.get(&d.tadpole).cloned() else { return };
        let az = |s: &Source| match s {
            Source::Value(v) => *v,
            Source::Curve(c) => self.latest(c).unwrap_or(0.0),
        };
        let az = [az(&d.azimuth[0]), az(&d.azimuth[1])];
        let quality = match &d.quality {
            Ok(p) => p.clone(),
            Err(c) => (self.latest(c).unwrap_or(0.0) as i64).to_string(),
        };
        let color = match &d.color {
            Ok(c) => *c,
            Err((c, table)) => table.get(&(self.latest(c).unwrap_or(0.0).max(0.0) as i64)).copied().unwrap_or(Rgb::BLACK),
        };
        let c = (d.ctx.point(x, 0.0).0.floor(), self.ctx.point(0.0, idx).1.floor());
        let page = if self.up == Some(true) { 1.0 } else { -1.0 };
        // degrees clockwise from the top of the page
        let at = |r: f64, deg: f64| {
            let a = deg.to_radians();
            ((c.0 + (r * a.sin()).round()) as f32, (c.1 + page * (r * a.cos()).round()) as f32)
        };
        let stroke = Stroke { color, width: self.pen_width(&d.pen), dash: self.dash(&d.texture) };
        let pat = self.pattern_binds.get(&quality).unwrap_or(&quality).clone();
        let pattern = self.patterns.get(&pat).filter(|p| !p.is_solid()).cloned();
        let ring: Vec<(f32, f32)> = (0..t.sides).map(|i| at(t.r, t.turn + az[0] + (i * 360 / t.sides) as f64)).collect();
        let centre = (c.0 as f32, c.1 as f32);
        let tails = [at(t.r + t.tails[0], az[0]), at(t.r + t.tails[1], t.turn + az[1])];
        let was = self.order_override;
        self.order_override = self.orders.get(name).copied();
        let old = self.draw_ctx.replace(d.ctx.clone());
        for b in tails {
            self.push(0, Item::Line { a: centre, b, stroke: stroke.clone() });
        }
        // the body hides the tails' inner ends, then takes the quality's pattern
        let fill = Some(Fill { color, bg: Some(Rgb::WHITE), pattern });
        self.push(0, Item::Polygon { pts: ring, fill, stroke: Some(stroke) });
        (self.order_override, self.draw_ctx) = (was, old);
    }

    /// Draw a text channel (all of them for None) from the samples its curve has collected
    ///. A string that would touch the one before it is left out.
    fn flush_text_channels(&mut self, only: Option<&str>) {
        let mut names: Vec<String> = self.text_channels.iter().filter(|(n, c)| only.is_none_or(|o| o == *n || o == c.curve)).map(|(n, _)| n.clone()).collect();
        names.sort();
        for n in names {
            let Some(t) = self.text_channels.remove(&n) else { continue };
            let (Some(samples), Some(table)) = (self.samples.get(&t.curve).cloned(), self.string_tables.get(&t.table).cloned()) else { continue };
            let saved = (self.font.take(), self.color, self.order_override, self.draw_ctx.take());
            self.font = t.font.clone();
            self.color = t.color;
            self.order_override = self.orders.get(&n).copied();
            self.draw_ctx = Some(t.ctx.clone());
            let mut free = f64::MIN;
            for (idx, v) in samples {
                let s = t.ctx.point(0.0, idx).1.floor();
                let Some(shaped) = table.get(&(v as i64)).filter(|_| s >= free).and_then(|b| self.shape_text(b)) else { continue };
                free = s + shaped.height * 1.35;
                let x = match t.justify {
                    0 => t.x.0,
                    1 => ((t.x.0 + 1.0 + t.x.1 - shaped.width) / 2.0).trunc(),
                    _ => t.x.1 - shaped.width,
                };
                self.place_text(0, shaped, 0, 0, (x as f32, s as f32), 0.0);
            }
            (self.font, self.color, self.order_override, self.draw_ctx) = saved;
        }
    }

    /// Paint a DefImageBits bitmap with its first bit at (x, v), rows running up the page. Every
    /// run of bits is drawn half a cell outwards.
    fn bitmap(&mut self, name: &str, color: Rgb, x: f64, v: f64) {
        let Some((w, h, rows, (cx, cy))) = self.bit_images.get(name).cloned() else { return };
        let (hx, hy) = ((cx / 2.0).ceil(), (cy / 2.0 - 0.5).max(0.0).ceil());
        let (pw, ph) = ((w as f64 * cx + 1.0).ceil() as usize, (h as f64 * cy).ceil() as usize);
        if pw * ph == 0 || pw * ph > 100_000_000 {
            return;
        }
        let Some(mut pm) = tiny_skia::Pixmap::new(pw as u32, ph as u32) else { return };
        for y in 0..ph {
            let r = ((y as f64 / cy) as usize).min(h - 1);
            // up plots are turned over when the page is finished
            let row = &rows[if self.up == Some(true) { r } else { h - 1 - r }];
            for (a, b) in bit_spans(row, w) {
                let (a, b) = ((a as f64 * cx - cx / 2.0).floor() + hx, ((b - 1) as f64 * cx + cx / 2.0).floor() + hx);
                let (a, b) = (a as usize, (b as usize + 1).min(pw));
                for px in pm.data_mut()[(y * pw + a) * 4..(y * pw + b) * 4].chunks_exact_mut(4) {
                    px.copy_from_slice(&[color.0, color.1, color.2, 255]);
                }
            }
        }
        let (px, py) = self.pt(x, v);
        self.push(0, Item::Image { x: px.floor() - hx as f32, y: py.floor() - hy as f32, w: pw as f32, h: ph as f32, pixmap: Arc::new(pm) });
    }

    /// Sources (data curves) an entity draws from.
    fn entity_sources(&self, name: &str) -> Vec<String> {
        if let Some(c) = self.curves.get(name) {
            return vec![c.src.clone()];
        }
        if let Some(a) = self.areas.get(name) {
            return [&a.a, &a.b].iter().filter_map(|n| self.curves.get(*n).map(|c| c.src.clone())).collect();
        }
        if self.hcurves.contains_key(name) {
            return vec![name.to_string()];
        }
        if let Some(a) = self.hareas.get(name) {
            return vec![a.curve.clone()];
        }
        if let Some(i) = self.images.get(name) {
            let mut v = vec![i.curve.clone()];
            v.extend(i.xcurve.clone());
            return v;
        }
        vec![]
    }

    /// Draw the deferred entities that use data curve `src` (before its samples are reset).
    fn flush_deferred(&mut self, src: &str) {
        if self.deferred.is_empty() {
            return;
        }
        let all = std::mem::take(&mut self.deferred);
        let (now, keep): (Vec<_>, Vec<_>) = all.into_iter().partition(|(n, ..)| self.entity_sources(n).iter().any(|s| s == src));
        self.deferred = keep;
        for (n, ctx, lo, hi) in now {
            self.draw_entity(&n, &ctx, lo, hi);
        }
    }

    /// Draw the deferred entities that have been rendered to their end.
    fn finish_deferred(&mut self) {
        let all = std::mem::take(&mut self.deferred);
        for (n, c, lo, hi) in all {
            if self.render_s_of(&c.name.clone()) + 0.5 >= hi {
                self.draw_entity(&n, &c, lo, hi);
            } else {
                self.deferred.push((n, c, lo, hi));
            }
        }
    }

    /// Draw an entity when it is switched off, with the samples of its own pass.
    fn end_entity(&mut self, name: &str, end_s: f64) {
        if let Some((ctx, start)) = self.enabled.remove(name) {
            let (lo, hi) = if end_s >= start { (start, end_s) } else { (end_s, start) };
            self.draw_entity(name, &ctx, lo, hi);
        }
    }

    fn draw_entity(&mut self, name: &str, ctx: &Context, lo: f64, hi: f64) {
        self.order_override = self.orders.get(name).copied();
        self.draw_entity_inner(name, ctx, lo, hi);
        self.order_override = None;
    }

    fn draw_entity_inner(&mut self, name: &str, ctx: &Context, lo: f64, hi: f64) {
        {
            let ctx = ctx.clone();
            if hi > lo {
                self.draw_ctx = Some(ctx.clone());
                self.record(name, &ctx, lo, hi);
                if let Some(c) = self.curves.get(name).cloned() {
                    self.draw_curve(&c, &ctx, lo, hi);
                } else if let Some(a) = self.areas.get(name).cloned() {
                    self.draw_area(&a, &ctx, lo, hi);
                } else if let Some(mu) = self.mask_uses.get(name).cloned() {
                    self.draw_mask(&mu, &ctx, lo, hi);
                } else if let Some(h) = self.hcurves.get(name).cloned() {
                    self.draw_hcurve(name, &h, &ctx, lo, hi, None);
                } else if let Some(img) = self.images.get(name).cloned() {
                    self.draw_image(&img, &ctx, lo, hi);
                } else if let Some(u) = self.image_uses.get(name).cloned() {
                    let (a, b) = (ctx.point(0.0, u.v).1, ctx.point(0.0, u.v + u.spacing).1);
                    let per = (b - a).abs();
                    if per >= 1.0 {
                        let mut k = ((lo - a) / per).floor();
                        while a + k * per <= hi {
                            self.bitmap(&u.image, u.color, u.x, u.v + k * u.spacing * (b - a).signum());
                            k += 1.0;
                        }
                    }
                }
                self.draw_ctx = None;
            }
        }
    }

    fn pass(&self, src: &str) -> usize {
        self.passes.get(src).copied().unwrap_or(0)
    }

    /// Keep the data an entity draws.
    fn record(&mut self, name: &str, ctx: &Context, lo: f64, hi: f64) {
        let Some(mut raw) = self.raw.take() else { return };
        if self.curves.contains_key(name) {
            raw.curves.extend(self.raw_curve(name, ctx, lo, hi, false));
        } else if let Some(a) = self.areas.get(name) {
            let mut bound = |n: &str, x: Option<f64>| match x {
                Some(x) => Some(Err(ctx.point(x, 0.0).0 as f32)),
                None => {
                    let c = self.raw_curve(n, ctx, lo, hi, true)?;
                    let id = (c.src.clone(), c.pass);
                    let at = (c.xl, c.xr);
                    raw.curves.push(c);
                    Some(Ok((id, at)))
                }
            };
            if let (Some(p), Some(q)) = (bound(&a.a, a.ax), bound(&a.b, a.bx)) {
                let at = [&p, &q].iter().find_map(|b| b.as_ref().ok().map(|c| c.1)).unwrap_or_default();
                let pname = self.pattern_binds.get(&a.pattern).unwrap_or(&a.pattern);
                raw.areas.push(RawArea {
                    a: p.map(|c| c.0),
                    b: q.map(|c| c.0),
                    both: a.flags & 2 != 0,
                    color: a.color_a,
                    bg: (a.flags & 1 != 0).then_some(a.color_b),
                    pattern: self.patterns.get(pname).filter(|p| !p.is_solid()).cloned(),
                    xl: at.0,
                    xr: at.1,
                    y: (lo, hi),
                });
            }
        } else if let Some(img) = self.images.get(name) {
            let (xl, xr) = (ctx.point(img.x, 0.0).0, ctx.point(img.x + img.w, 0.0).0);
            let mut a = self.raw_array(&img.curve, ctx, lo, hi, true, img.xcurve.clone(), (xl, xr));
            if let Some(a) = &mut a {
                // of the colours in use: tables often end with unrelated ones
                let used = a.pts.iter().flat_map(|p| &p.1).filter(|v| v.is_finite()).fold((i64::MAX, i64::MIN), |r, v| (r.0.min(*v as i64), r.1.max(*v as i64)));
                let level = |k: i64| img.colors.get(&k).map(|c| c.0 as i32 + c.1 as i32 + c.2 as i32);
                a.light = level(used.0).zip(level(used.1)).is_some_and(|(p, q)| p > q);
            }
            raw.arrays.extend(a);
            if let Some(x) = &img.xcurve {
                // the edge has no track of its own: its values are positions
                let pts = self.raw_points(x, ctx, lo, hi);
                let (l, r) = img.range;
                let blank = RawCurve { src: x.clone(), pass: self.pass(x), entity: name.into(), color: Rgb::BLACK, width: 0.0, dashed: false, wrap: true, bound: true, l: l as f32, r: r as f32, xl: ctx.point(l, 0.0).0 as f32, xr: ctx.point(r, 0.0).0 as f32, pts };
                raw.curves.push(blank);
            }
        } else if let Some(h) = self.hcurves.get(name) {
            let at = (ctx.point(h.x0 as f64, 0.0).0, ctx.point(h.x1 as f64, 0.0).0);
            raw.arrays.extend(self.raw_array(name, ctx, lo, hi, false, None, at));
        }
        self.raw = Some(raw);
    }

    fn raw_points(&self, src: &str, ctx: &Context, lo: f64, hi: f64) -> Vec<(f64, f32)> {
        let Some(v) = self.samples.get(src) else { return vec![] };
        v.iter().map(|&(i, v)| (ctx.point(0.0, i).1, v)).filter(|p| p.0 >= lo && p.0 <= hi).collect()
    }

    fn raw_curve(&self, name: &str, ctx: &Context, lo: f64, hi: f64, bound: bool) -> Option<RawCurve> {
        let c = self.curves.get(name)?;
        let &(tl, tr) = self.tracks.get(&c.track)?;
        let pts = self.raw_points(&c.src, ctx, lo, hi);
        let x = |t: f32| ctx.point(t as f64, 0.0).0 as f32;
        (!pts.is_empty() && c.l != c.r).then(|| RawCurve {
            src: c.src.clone(),
            pass: self.pass(&c.src),
            entity: name.into(),
            color: c.color,
            width: self.pen_width(&c.pen),
            dashed: self.dash(&c.texture).is_some(),
            wrap: c.wrap,
            bound,
            l: c.l,
            r: c.r,
            xl: x(tl),
            xr: x(tr),
            pts,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn raw_array(&self, src: &str, ctx: &Context, lo: f64, hi: f64, image: bool, edge: Option<String>, x: (f64, f64)) -> Option<RawArray> {
        let pts: Vec<_> = self.hsamples.get(src)?.iter().map(|(i, v)| (ctx.point(0.0, *i).1, v.clone())).filter(|p| p.0 >= lo && p.0 <= hi).collect();
        (!pts.is_empty()).then(|| RawArray { src: src.into(), pass: self.pass(src), image, light: false, edge, xl: x.0 as f32, xr: x.1 as f32, pts })
    }

    /// Draw the horizontal areas fed by array curve `src` (all of them for None) and forget them.
    fn flush_hareas(&mut self, src: Option<&str>) {
        let uses = |a: &HAreaDef| src.is_none_or(|s| a.curve == s || a.color_curve.as_deref() == Some(s));
        let mut names: Vec<String> = self.hareas.iter().filter(|(_, a)| uses(a)).map(|(n, _)| n.clone()).collect();
        names.sort();
        for n in names {
            if let Some(a) = self.hareas.remove(&n) {
                self.draw_harea(&a);
            }
        }
    }

    /// A horizontal area is drawn for every frame of its curve.
    fn draw_harea(&mut self, a: &HAreaDef) {
        let src = a.color_curve.as_ref().unwrap_or(&a.curve).clone();
        let Some(h) = self.hcurves.get(&src).cloned() else { return };
        let Some(ctx) = self.hctx.get(&src).cloned() else { return };
        let (lo, hi) = (f64::MIN, f64::MAX);
        self.draw_ctx = Some(ctx.clone());
        if let Some(mut raw) = self.raw.take() {
            let at = (ctx.point(h.x0 as f64, 0.0).0, ctx.point(h.x1 as f64, 0.0).0);
            raw.arrays.extend(self.raw_array(&src, &ctx, lo, hi, a.color_curve.is_some(), None, at));
            self.raw = Some(raw);
        }
        let was = self.order_override.replace(a.order);
        if a.color_curve.is_some() {
            // cells coloured by value, e.g. MDT's gas indicator
            let Some(last) = self.hsamples.get(&src).and_then(|f| f.iter().map(|f| ctx.point(0.0, f.0 + 1.0).1.max(ctx.point(0.0, f.0).1)).reduce(f64::max)) else {
                self.order_override = was;
                self.draw_ctx = None;
                return;
            };
            let (x, w) = (h.x0 as f64, (h.x1 - h.x0) as f64);
            let img = ImageDef { x, w, range: (x, h.x1 as f64), curve: src, colors: a.colors.clone(), xcurve: None };
            self.draw_image(&img, &ctx, -1e15, last);
        } else {
            self.draw_hcurve(&src, &h, &ctx, lo, hi, Some(a));
        }
        self.order_override = was;
        self.draw_ctx = None;
    }

    fn curve_points(&self, c: &CurveDef, ctx: &Context, s0: f64, s1: f64) -> Vec<Vec<(f32, f32)>> {
        let Some(&(tl, tr)) = self.tracks.get(&c.track) else { return vec![] };
        let Some(samples) = self.samples.get(&c.src) else { return vec![] };
        let span = c.r - c.l;
        if span == 0.0 {
            return vec![];
        }
        let mut segs: Vec<Vec<(f32, f32)>> = vec![vec![]];
        let at = |v: f32, idx: f64| -> (f32, f32) {
            let x = tl + (v - c.l) * (tr - tl) / span;
            let (px, s) = ctx.point(x as f64, idx);
            (snap_x(px) as f32, snap_y(s) as f32)
        };
        let mut prev: Option<(f64, f32, f32)> = None; // (idx, raw value, cycle)
        // the samples in range; a stretch that runs past an end of the range is cut there
        let mut part: Vec<(f64, f32)> = vec![];
        let mut last: Option<(f64, f64, f32)> = None; // (s, idx, value)
        for &(idx, v) in samples {
            let (_, s) = ctx.point(0.0, idx);
            if let Some((ps, pi, pv)) = last {
                let mut ends = [s0, s1];
                if s < ps {
                    ends.reverse();
                }
                for e in ends {
                    if (ps < e && e < s) || (s < e && e < ps) {
                        let t = (e - ps) / (s - ps);
                        part.push((pi + t * (idx - pi), pv + t as f32 * (v - pv)));
                    }
                }
            }
            if s >= s0 && s <= s1 {
                part.push((idx, v));
            }
            last = Some((s, idx, v));
        }
        for &(idx, v) in &part {
            let mut w = v;
            if c.wrap {
                // a wrapped curve runs out to the track edge where it crosses a cycle
                // boundary and comes back in from the opposite edge
                let k = ((v - c.l) / span).floor();
                w = v - k * span;
                if let Some((pi, pv, pk)) = prev {
                    if pk != k && v != pv && !segs.last().unwrap().is_empty() {
                        let step = if k > pk { 1.0 } else { -1.0 };
                        let mut m = pk;
                        while m != k {
                            let edge = if step > 0.0 { m + 1.0 } else { m };
                            let b = c.l + edge * span;
                            let t = ((b - pv) / (v - pv)) as f64;
                            let ii = pi + t * (idx - pi);
                            let (out_v, in_v) = if step > 0.0 { (c.r, c.l) } else { (c.l, c.r) };
                            segs.last_mut().unwrap().push(at(out_v, ii));
                            segs.push(vec![at(in_v, ii)]);
                            m += step;
                        }
                    }
                }
                prev = Some((idx, v, k));
            }
            segs.last_mut().unwrap().push(at(w, idx));
        }
        segs.retain(|s| s.len() > 1);
        segs
    }

    fn draw_curve(&mut self, c: &CurveDef, ctx: &Context, s0: f64, s1: f64) {
        let Some(&(tl, tr)) = self.tracks.get(&c.track) else { return };
        let (xl, _) = ctx.point(tl as f64, 0.0);
        let (xr, _) = ctx.point(tr as f64, 0.0);
        let stroke = Stroke { color: c.color, width: self.pen_width(&c.pen), dash: self.dash(&c.texture) };
        for pts in self.curve_points(c, ctx, s0, s1) {
            self.push(5, Item::Polyline { pts, stroke: stroke.clone(), clip_x: (xl.min(xr) as f32, xl.max(xr) as f32) });
        }
    }

    /// Shading between two curves (DefVArea): color_a where curve a lies left of b.
    fn draw_area(&mut self, a: &AreaDef, ctx: &Context, s0: f64, s1: f64) {
        let side = |me: &mut Self, name: &str, fixed: Option<f64>| -> Option<Option<Vec<(f32, f32)>>> {
            if fixed.is_some() {
                return Some(None);
            }
            let c = me.curves.get(name).cloned()?;
            Some(Some(me.curve_points(&c, ctx, s0, s1).concat()))
        };
        let (Some(pa), Some(pb)) = (side(self, &a.a, a.ax), side(self, &a.b, a.bx)) else {
            if std::env::var_os("PDS_TRACE_AREA").is_some() { eprintln!("area {}/{}: curve definition missing", a.a, a.b); }
            return;
        };
        // a fixed bound is a vertical line over the other side's span (or the enabled span)
        let span = match (&pa, &pb) {
            (Some(p), _) | (None, Some(p)) if p.len() > 1 => (p[0].1, p[p.len() - 1].1),
            _ => (s0 as f32, s1 as f32),
        };
        let fixed_line = |x: Option<f64>| {
            let px = ctx.point(x.unwrap_or(0.0), 0.0).0 as f32;
            vec![(px, span.0), (px, span.1)]
        };
        let pa = pa.unwrap_or_else(|| fixed_line(a.ax));
        let pb = pb.unwrap_or_else(|| fixed_line(a.bx));
        if std::env::var_os("PDS_TRACE_AREA").is_some() {
            eprintln!("area {}/{} s {:.0}..{:.0} pts {} {}", a.a, a.b, s0, s1, pa.len(), pb.len());
        }
        if pa.len() < 2 || pb.len() < 2 {
            return;
        }
        let interp = |pts: &[(f32, f32)], s: f32| -> Option<f32> {
            let asc = pts.first()?.1 <= pts.last()?.1;
            let i = if asc { pts.partition_point(|p| p.1 < s) } else { pts.partition_point(|p| p.1 > s) };
            // a y exactly on a point counts (a fixed bound is just its two end points)
            if i < pts.len() && pts[i].1 == s {
                return Some(pts[i].0);
            }
            if i == 0 || i >= pts.len() {
                return None;
            }
            let (p0, p1) = (pts[i - 1], pts[i]);
            let t = if p1.1 != p0.1 { (s - p0.1) / (p1.1 - p0.1) } else { 0.0 };
            Some(p0.0 + t * (p1.0 - p0.0))
        };
        let mut ys: Vec<f32> = pa.iter().chain(pb.iter()).map(|p| p.1).collect();
        ys.sort_by(|x, y| x.partial_cmp(y).unwrap());
        ys.dedup();
        let name = self.pattern_binds.get(&a.pattern).unwrap_or(&a.pattern).clone();
        let pattern = self.patterns.get(&name).filter(|p| !p.is_solid()).cloned();
        // the fill stays inside the track(s) of its curves, like the curves themselves
        let mut track_x: Option<(f64, f64)> = None;
        for n in [&a.a, &a.b] {
            if let Some(&(tl, tr)) = self.curves.get(n).and_then(|c| self.tracks.get(&c.track)) {
                let (xa, xb) = (ctx.point(tl as f64, 0.0).0, ctx.point(tr as f64, 0.0).0);
                let (lo, hi) = (xa.min(xb), xa.max(xb));
                track_x = Some(match track_x { Some((l, h)) => (l.min(lo), h.max(hi)), None => (lo, hi) });
            }
        }
        self.item_clip_x = track_x;
        let mut run: Vec<(f32, f32, f32)> = vec![];
        let mut run_sign = 0i8;
        let flush = |run: &mut Vec<(f32, f32, f32)>, sign: i8, me: &mut Self| {
            if run.len() > 1 && sign != 0 {
                // fills include the pixel at their right-hand edge
                let (ea, eb) = if sign > 0 { (1.0, 0.0) } else { (0.0, 1.0) };
                let mut poly: Vec<(f32, f32)> = run.iter().map(|r| (r.1 + ea, r.0)).collect();
                poly.extend(run.iter().rev().map(|r| (r.2 + eb, r.0)));
                if sign < 0 || a.flags & 2 != 0 {
                    let bg = (a.flags & 1 != 0).then_some(a.color_b);
                    let fill = Fill { color: a.color_a, bg, pattern: pattern.clone() };
                    me.push(0, Item::Polygon { pts: poly, fill: Some(fill), stroke: None });
                }
            }
            run.clear();
        };
        for &y in &ys {
            let (Some(xa), Some(xb)) = (interp(&pa, y), interp(&pb, y)) else {
                flush(&mut run, run_sign, self);
                continue;
            };
            let sign = if xa > xb { 1 } else if xa < xb { -1 } else { 0 };
            if sign != run_sign && !run.is_empty() {
                run.push((y, xa, xb));
                flush(&mut run, run_sign, self);
            }
            run_sign = sign;
            run.push((y, xa, xb));
        }
        flush(&mut run, run_sign, self);
        self.item_clip_x = None;
    }

    /// The current colour table as finished colours.
    fn table_colors(&self) -> HashMap<i64, Rgb> {
        let Some(t) = self.table.as_ref().and_then(|n| self.tables.get(n)) else { return HashMap::new() };
        t.entries
            .iter()
            .map(|(&i, e)| (i, t.model.rgb(e, t.max)))
            .collect()
    }

    /// DefImage. A frame's cells run across the
    /// image width, and the frame holds from its own row to the next frame's. The left edge
    /// may follow a curve. Cells wrap around inside the track.
    fn draw_image(&mut self, img: &ImageDef, ctx: &Context, s0: f64, s1: f64) {
        let Some(frames) = self.hsamples.get(&img.curve) else { return };
        let row_of = |idx: f64| ctx.point(0.0, idx).1.floor() as i64;
        let mut frames: Vec<(i64, &Vec<f32>)> = frames.iter().map(|(i, v)| (row_of(*i), v)).collect();
        frames.sort_by_key(|f| f.0);
        let edge: Vec<(i64, i64)> = match &img.xcurve {
            None => vec![],
            Some(c) => {
                let mut v: Vec<(i64, i64)> = self.samples.get(c).map(|v| v.iter().map(|&(i, x)| (row_of(i), x as i64)).collect()).unwrap_or_default();
                v.sort_by_key(|e| e.0);
                if v.is_empty() {
                    return;
                }
                v
            }
        };
        let (l, r) = (img.range.0.max(-1e9) as i64, img.range.1.min(1e9) as i64);
        let period = r - l + 1;
        let dev = |v: i64| ctx.point(v as f64, 0.0).0.floor() as i64;
        let (dl, dr) = (dev(l), dev(r));
        let (lo, hi) = (s0.floor() as i64, s1.floor() as i64);

        // one entry per run of identical rows: first row, height, spans (from, to, colour)
        let mut rows: Vec<(i64, i64, Vec<(i64, i64, Rgb)>)> = vec![];
        for (k, &(fs, vals)) in frames.iter().enumerate() {
            let end = frames.get(k + 1).map(|f| f.0).unwrap_or(hi).min(hi);
            let mut y = fs.max(lo);
            let n = vals.len() as i64;
            while y < end && n > 0 {
                // up to the next point of the edge curve
                let i = edge.partition_point(|e| e.0 <= y);
                let stop = edge.get(i).map(|e| e.0).unwrap_or(end).min(end).max(y + 1);
                let left = if edge.is_empty() {
                    img.x as i64
                } else {
                    let (y0, mut v0) = edge[i.max(1) - 1];
                    let j = edge.partition_point(|e| e.0 < stop - 1).min(edge.len() - 1);
                    let (y1, mut v1) = edge[j];
                    let base = v0;
                    if (v1 - v0).abs() > period * 3 / 4 {
                        // the short way round
                        if v1 < v0 { v1 += period } else { v0 += period }
                    }
                    let (num, den) = ((y - y0) * (v1 - v0), y1 - y0);
                    base + if den <= 0 { 0 } else if num < 0 { (num - den / 2) / den } else { (num + den / 2) / den }
                };
                let wrap = |v: i64| l + (v - l).rem_euclid(period);
                // colours are painted one after another, in order of first appearance; spans
                // include both end pixels, so neighbours overlap by one
                let mut order: Vec<i64> = vec![];
                for &v in vals {
                    if !order.contains(&(v as i64)) {
                        order.push(v as i64);
                    }
                }
                let w = img.w as i64;
                let mut spans = vec![];
                for &v in &order {
                    let Some(&color) = img.colors.get(&v) else { continue };
                    let mut c = 0i64;
                    while c < n {
                        if vals[c as usize] as i64 != v {
                            c += 1;
                            continue;
                        }
                        let a = c;
                        while c < n && vals[c as usize] as i64 == v {
                            c += 1;
                        }
                        let (xa, xb) = (left + a * w / n, left + c * w / n);
                        if xb - xa + 1 < period {
                            let (xa, xb) = (dev(wrap(xa)), dev(wrap(xb)));
                            if xb < xa {
                                spans.push((xa, dr, color));
                                spans.push((dl, xb, color));
                            } else {
                                spans.push((xa, xb, color));
                            }
                        } else {
                            spans.push((dl, dr, color));
                        }
                    }
                }
                rows.push((y, stop - y, spans));
                y = stop;
            }
        }
        // turned-over plots put device row s on page row (height - s)
        let off = if self.up == Some(true) { -1 } else { 0 };
        // pack neighbouring rows of equal height into small rasters
        let mut i = 0;
        while i < rows.len() {
            let (y, h, _) = rows[i];
            let mut j = i + 1;
            while j < rows.len() && j - i < 256 && rows[j].1 == h && rows[j].0 == y + h * (j - i) as i64 {
                j += 1;
            }
            let x0 = rows[i..j].iter().flat_map(|r| r.2.iter().map(|s| s.0)).min();
            let x1 = rows[i..j].iter().flat_map(|r| r.2.iter().map(|s| s.1)).max();
            if let (Some(x0), Some(x1)) = (x0, x1) {
                let w = (x1 - x0 + 1).clamp(1, 20000) as usize;
                if let Some(mut pm) = tiny_skia::Pixmap::new(w as u32, (j - i) as u32) {
                    let data = pm.data_mut();
                    for (k, row) in rows[i..j].iter().enumerate() {
                        for &(a, b, c) in &row.2 {
                            let (a, b) = ((a - x0) as usize, ((b - x0) as usize).min(w - 1));
                            for px in data[(k * w + a) * 4..(k * w + b + 1) * 4].chunks_exact_mut(4) {
                                px.copy_from_slice(&[c.0, c.1, c.2, 255]);
                            }
                        }
                    }
                    let item = Item::Image { x: x0 as f32, y: (y + off) as f32, w: w as f32, h: (h * (j - i) as i64) as f32, pixmap: std::sync::Arc::new(pm) };
                    self.push(0, item);
                }
            }
            i = j;
        }
    }

    /// DefHCurve / DefHArea: at each frame the samples run evenly from x0 to x1 and rise up
    /// the page by their value; the area fills from the baseline, capped at one frame step.
    fn draw_hcurve(&mut self, name: &str, h: &HCurveDef, ctx: &Context, s0: f64, s1: f64, area: Option<&HAreaDef>) {
        let Some(frames) = self.hsamples.get(name).cloned() else { return };
        let ds = ctx.point(0.0, 1.0).1 - ctx.point(0.0, 0.0).1;
        let page_up_s = if self.up == Some(true) { 1.0 } else { -1.0 };
        let up = if ds * page_up_s >= 0.0 { 1.0 } else { -1.0 };
        let step = self.hstep.get(name).copied().unwrap_or(f64::INFINITY);
        let n = h.n.max(2);
        let (xl, _) = ctx.point(h.x0 as f64, 0.0);
        let (xr, _) = ctx.point(h.x1 as f64, 0.0);
        let stroke = Stroke { color: h.color, width: self.pen_width(&h.pen), dash: self.dash(&h.texture) };
        for (idx, vals) in frames {
            let s = ctx.point(0.0, idx).1;
            if s < s0 || s > s1 {
                continue;
            }
            let xs: Vec<f64> = (0..vals.len()).map(|i| h.x0 as f64 + (h.x1 - h.x0) as f64 * i as f64 / (n - 1) as f64).collect();
            if xs.is_empty() {
                continue;
            }
            match area {
                None => {
                    let pts: Vec<(f32, f32)> = xs
                        .iter()
                        .zip(&vals)
                        .map(|(&x, &v)| {
                            let (px, py) = ctx.point(x, idx + up * v as f64);
                            (px as f32, snap_y(py) as f32)
                        })
                        .collect();
                    if pts.len() > 1 {
                        let clip_x = (xl.min(xr) as f32, xl.max(xr) as f32);
                        self.push(5, Item::Polyline { pts, stroke: stroke.clone(), clip_x });
                    }
                }
                Some(a) => {
                    let b = a.baseline as f64;
                    let mut poly: Vec<(f32, f32)> = Vec::with_capacity(vals.len() + 2);
                    for (&x, &v) in xs.iter().zip(&vals) {
                        let v = (v as f64).clamp(b, b + step);
                        let (px, py) = ctx.point(x, idx + up * v);
                        poly.push((px as f32, snap_y(py) as f32));
                    }
                    let (px1, py1) = ctx.point(*xs.last().unwrap(), idx + up * b);
                    let (px0, py0) = ctx.point(xs[0], idx + up * b);
                    poly.push((px1 as f32, snap_y(py1) as f32));
                    poly.push((px0 as f32, snap_y(py0) as f32));
                    let pname = self.pattern_binds.get(&a.pattern).unwrap_or(&a.pattern).clone();
                    let pattern = self.patterns.get(&pname).filter(|p| !p.is_solid()).cloned();
                    let fill = Fill { color: a.color_a, bg: (a.flags & 1 != 0).then_some(a.color_b), pattern };
                    let was = self.order_override.replace(a.order);
                    self.push(0, Item::Polygon { pts: poly, fill: Some(fill), stroke: None });
                    self.order_override = was;
                }
            }
        }
    }

    fn draw_mask(&mut self, mu: &MaskUse, ctx: &Context, s0: f64, s1: f64) {
        for m in &mu.masks {
            if let Some(lines) = self.center_masks.get(m).cloned() {
                for (x, w) in lines {
                    let x = x + mu.xoff;
                    let (px, _) = ctx.point(x as f64, 0.0);
                    let stroke = Stroke { color: mu.color, width: w, dash: None };
                    self.push(mu.layer, Item::Line { a: (px as f32, s0 as f32), b: (px as f32, s1 as f32), stroke });
                }
            } else if let Some(spans) = self.span_masks.get(m).cloned().or_else(|| {
                self.run_masks.get(m).map(|runs| {
                    let mut x = 0.0;
                    let mut v = vec![];
                    for &r in runs {
                        if r > 0 {
                            v.push((x, r as f32));
                        }
                        x += r.unsigned_abs() as f32;
                    }
                    v
                })
            }) {
                let spans: Vec<(f32, f32)> = spans.iter().map(|&(x, w)| (x + mu.xoff, w)).collect();
                // lines as dense as their width form solid bands (the vertical grid lines of
                // run-mask grids repeat every unit)
                let (_, o0) = ctx.point(0.0, 0.0);
                let (_, o1) = ctx.point(0.0, mu.spacing as f64);
                if (o1 - o0).abs() <= mu.width.max(1.0) as f64 {
                    for &(x, w) in &spans {
                        let (xa, _) = ctx.point(x as f64, 0.0);
                        let (xb, _) = ctx.point((x + w) as f64, 0.0);
                        let fill = Some(Fill { color: mu.color, bg: None, pattern: None });
                        let (lo, hi) = (s0.min(s1), s0.max(s1));
                        let item = Item::Rect { x: xa.min(xb) as f32, y: lo.floor() as f32, w: (xb - xa).abs().max(1.0) as f32, h: (hi - lo).ceil() as f32, fill, stroke: None };
                        self.push(mu.layer, item);
                    }
                    continue;
                }
                let sp = mu.spacing as f64;
                if sp <= 0.0 {
                    continue;
                }
                // lines at multiples of the spacing in the context's own (depth) coordinates
                let (_, o) = ctx.point(0.0, 0.0);
                let (_, o1) = ctx.point(0.0, 1.0);
                let per = o1 - o;
                if per.abs() < 1e-9 {
                    continue;
                }
                let (va, vb) = ((s0 - o) / per, (s1 - o) / per);
                let (vlo, vhi) = (va.min(vb), va.max(vb));
                let mut k = ((vlo - mu.phase) / sp).ceil().max(0.0);
                while mu.phase + k * sp <= vhi + 1e-9 {
                    let mut s = snap_y(ctx.point(0.0, mu.phase + k * sp).1);
                    k += 1.0;
                    // even-width grid lines take their extra row above the centre row on the
                    // finished page (2-px lines on all test logs, checked against PDSView output)
                    if (mu.width.round() as i64) % 2 == 0 && mu.width >= 2.0 {
                        // (only up plots: the final flip moves the pixel pairing; down plots match as is)
                        s += if self.up == Some(true) { 1.0 } else { 0.0 };
                    }
                    for &(x, w) in &spans {
                        let (xa, _) = ctx.point(x as f64, 0.0);
                        let (xb, _) = ctx.point((x + w) as f64, 0.0);
                        let stroke = Stroke { color: mu.color, width: mu.width, dash: None };
                        self.push(mu.layer, Item::Line { a: (xa as f32, s as f32), b: (xb as f32, s as f32), stroke });
                    }
                }
            }
        }
    }
}

/// Runs of set bits (least significant first) as [from, to).
fn bit_spans(b: &[u8], n: usize) -> Vec<(usize, usize)> {
    let on = |i: usize| i < n && b.get(i / 8).is_some_and(|v| v >> (i % 8) & 1 == 1);
    let mut out = vec![];
    let mut i = 0;
    while i < n {
        if on(i) {
            let a = i;
            while on(i) {
                i += 1;
            }
            out.push((a, i));
        } else {
            i += 1;
        }
    }
    out
}

/// Re-index a pattern for tiling from the finished page's origin: shift it `dx` pixels to
/// the right and, on up plots, count rows up from the bottom of the page (see `finish`).
fn align_pattern(p: &Pattern, up: bool, height: i64, dx: u32) -> Pattern {
    let (w, n) = (p.w.clamp(1, 32), p.h.max(1) as i64);
    let mask: u32 = if w >= 32 { u32::MAX } else { ((1u32 << w) - 1) << (32 - w) };
    let rot = |r: u32| -> u32 {
        // bits are MSB-left within the top w bits; move them dx to the right, wrapping
        let v = (r & mask) >> (32 - w);
        let k = dx % w;
        let v = if k == 0 { v } else { ((v >> k) | (v << (w - k))) & (mask >> (32 - w)) };
        v << (32 - w)
    };
    let rows: Vec<u32> = (0..n)
        .map(|j| {
            let dy: i64 = -1;
            let src = if up { (height + 2 - j).rem_euclid(n) } else { (j + dy).rem_euclid(n) };
            rot(p.rows[src as usize])
        })
        .collect();
    Pattern { w: p.w, h: p.h, rows: rows.into() }
}

/// A box without an edge covers its last column and row too (measured on the original).
fn filled_box(x: f32, y: f32, w: f32, h: f32, fill: Option<Fill>) -> Item {
    Item::Rect { x, y: y - 0.5, w: w + 1.0, h: h + 1.0, fill, stroke: None }
}

/// x, y, width and height of a path that is an upright rectangle.
fn box_of(p: &[(f32, f32)]) -> Option<(f32, f32, f32, f32)> {
    let p = if p.len() == 5 && p[0] == p[4] { &p[..4] } else { p };
    let upright = p.len() == 4 && (0..4).all(|i| if (p[0].0 == p[1].0) == (i % 2 == 0) { p[i].0 == p[(i + 1) % 4].0 } else { p[i].1 == p[(i + 1) % 4].1 });
    upright.then(|| (p[0].0.min(p[2].0), p[0].1.min(p[2].1), (p[0].0 - p[2].0).abs(), (p[0].1 - p[2].1).abs()))
}

/// Cut a polyline into its "on" pieces for a dash pattern (on, off, on, off ...), starting
/// with "on" at the first point. `cheb` measures length in pixel steps (max of |dx|, |dy|)
/// instead of straight-line distance.
fn dash_split(pts: &[(f32, f32)], pattern: &[f32], cheb: bool) -> Vec<Vec<(f32, f32)>> {
    let mut pat: Vec<f32> = pattern.iter().map(|v| v.max(0.0)).collect();
    if pat.len() % 2 == 1 {
        pat.push(*pat.last().unwrap_or(&0.0));
    }
    let total: f32 = pat.iter().sum();
    if pat.is_empty() || total <= 0.0 {
        return vec![pts.to_vec()];
    }
    let mut out: Vec<Vec<(f32, f32)>> = vec![];
    let mut k = 0usize; // index into pat
    let mut left = pat[0]; // length left in the current dash or gap
    let mut cur: Vec<(f32, f32)> = vec![];
    if let Some(&p0) = pts.first() {
        cur.push(p0);
    }
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = if cheb { dx.abs().max(dy.abs()) } else { (dx * dx + dy * dy).sqrt() };
        let mut t = 0.0f32; // distance done along this segment
        while len - t > left {
            t += left;
            let f = t / len;
            let q = (a.0 + dx * f, a.1 + dy * f);
            if k % 2 == 0 {
                cur.push(q);
                out.push(std::mem::take(&mut cur));
            } else {
                cur = vec![q];
            }
            k = (k + 1) % pat.len();
            left = pat[k];
        }
        left -= len - t;
        if k % 2 == 0 {
            cur.push(b);
        }
    }
    if k % 2 == 0 && cur.len() > 1 {
        out.push(cur);
    }
    out.retain(|r| r.len() > 1);
    out
}

/// Like [`load`], with the data behind the drawing.
pub fn load_raw(data: &[u8], fonts: &mut FontLibrary) -> Result<(Scene, Raw), crate::stream::DecodeError> {
    load_with(data, fonts, true)
}

/// Decode and interpret a PDS file, after the standard definitions (see [`crate::prelude`]).
pub fn load(data: &[u8], fonts: &mut FontLibrary) -> Result<Scene, crate::stream::DecodeError> {
    load_with(data, fonts, false).map(|r| r.0)
}

fn load_with(data: &[u8], fonts: &mut FontLibrary, raw: bool) -> Result<(Scene, Raw), crate::stream::DecodeError> {
    let (msgs, cut) = crate::stream::decode_part(data)?;
    let mut it = Interpreter::new(fonts);
    it.preload(&crate::prelude::messages());
    it.raw = raw.then(Raw::default);
    let (mut scene, raw) = it.run_all(&msgs);
    if cut {
        scene.warnings.push("the file ends in the middle of a command (still being written?)".into());
    }
    Ok((scene, raw))
}
