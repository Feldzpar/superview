//! The standard definitions every PDS file may use without defining them: line textures, pen
//! tips, numbered fill patterns and a few macros. Logs only name these (`LT2`, `UPT3`, pattern
//! 10...), so a viewer has to supply them before reading the file.
//!
//! Everything here is Superview's own: the patterns are drawn by the small generators below in
//! the spirit of the usual lithology symbols (dots for sand, bricks for limestone, dashes for
//! shale...), at the pattern numbers logs use.

use crate::opcodes::OPCODES;
use crate::stream::{Message, Token};

fn msg(name: &str, args: Vec<Token>) -> Message {
    let code = OPCODES.iter().find(|o| o.1 == name).map(|o| o.0).unwrap_or(0);
    Message { offset: 0, code, args, body: vec![] }
}

fn s(v: &str) -> Token {
    Token::Str(v.as_bytes().to_vec())
}

fn i(v: i64) -> Token {
    Token::Int(v)
}

fn list(v: &[i64]) -> Token {
    Token::List(v.iter().map(|&x| Token::Int(x)).collect())
}

/// The definitions, as messages for the interpreter to run before a file.
pub fn messages() -> Vec<Message> {
    let mut out = vec![];
    // line textures: dash and gap lengths in page units
    for (name, dashes) in [("Points", &[][..]), ("LT0", &[99999, 0]), ("LT1", &[6, 6]), ("LT2", &[22, 10]), ("LT3", &[47, 10])] {
        out.push(msg("DefLineTexture", vec![s(name), list(dashes)]));
    }
    // square pen tips of 0 to 5 units, and the numbered ones of 0 to 20
    for n in 0..=5 {
        out.push(msg("DefRectTip", vec![s(&format!("SQ{n}")), i(n), i(n)]));
    }
    for n in 0..=20 {
        out.push(msg("DefRectTip", vec![s(&format!("UPT{n}")), i(n), i(n)]));
    }
    for n in 0..=20 {
        out.push(msg("BindPenTip", vec![s(&format!("UPT{n}")), i(n)]));
    }
    // fill patterns
    for (n, rows) in patterns().into_iter().enumerate() {
        let name = format!("P{n}");
        let rows: Vec<i64> = rows.iter().map(|&r| r as i32 as i64).collect();
        out.push(msg("DefPattern", vec![s(&name), i(rows.len() as i64), i(32), list(&rows)]));
        out.push(msg("BindPattern", vec![s(&name), i(n as i64)]));
    }
    // numbers past the last pattern draw nothing
    for n in PATTERN_NAMES.len()..128 {
        out.push(msg("BindPattern", vec![s("P0"), i(n as i64)]));
    }
    // depth-track ticks: L (left edge), R (right edge), E (end of the page) at depth $p1
    for (name, x, rel, len) in [("L", 500, true, 13), ("R", 638, true, 12), ("E", 1650, false, 1663)] {
        let mut m = msg("DefMacro", vec![s(name), Token::Null]);
        m.body = vec![
            msg("SetColorMix", vec![list(&[0, 0, 0])]),
            msg("SetPosAbs", vec![i(x), Token::Ref(1)]),
            msg(if rel { "DrawHLineRel" } else { "DrawHLineAbs" }, vec![i(9999), i(len)]),
        ];
        out.push(m);
    }
    out
}

/// What the pattern numbers stand for, as logs use them.
pub const PATTERN_NAMES: [&str; 103] = [
    "water", "coal", "oil", "limestone", "dolomite", "anhydrite", "igneous", "shale", "shale", "gas",
    "sand", "anhydrite", "glauconite", "bitumen", "pebbles", "shells", "shaly", "sandy", "shale", "fine sand",
    "coarse sand", "limestone", "dolomite", "calcareous dolomite", "limestone", "shale", "anhydrite", "chert", "salt", "sylvite",
    "gypsum", "quartz", "igneous", "unconformity", "gray 0", "gray 1", "gray 2", "gray 3", "gray 4", "gray 5",
    "gray 6", "gray 7", "gray 8", "gray 9", "gray 10", "gray 11", "gray 12", "gray 13", "gray 14", "gray 15",
    "gray 16", "gray 17", "gray 18", "gray 19", "gray 20", "gray 21", "gray 22", "gray 23", "gray 24", "gray 25",
    "gray 26", "gray 27", "gray 28", "gray 29", "gray 30", "gray 31", "gray 32", "limestone", "limestone", "limestone",
    "dolomitic limestone", "chalk", "oolitic limestone", "nodular limestone", "phosphatic limestone", "sandy limestone", "shaly limestone", "fossiliferous limestone", "bituminous limestone", "dolomite",
    "dolomite", "calcareous dolomite", "sandy dolomite", "shaly dolomite", "evaporite", "anhydrite", "gypsum", "halite", "potash salts", "coarse sandstone",
    "fine sandstone", "shaly sandstone", "siltstone", "shale", "shale", "calcareous shale", "dolomitic shale", "conglomerate", "breccia", "quartzite",
    "chert", "igneous", "igneous",
];

/// A 32 x 32 bitmap; bit 31 of a row is its left pixel.
#[derive(Clone, Copy)]
struct Bits([u32; 32]);

impl Bits {
    fn new() -> Bits {
        Bits([0; 32])
    }
    fn set(&mut self, x: i32, y: i32) {
        let (x, y) = (x.rem_euclid(32) as u32, y.rem_euclid(32) as usize);
        self.0[y] |= 1 << (31 - x);
    }
    fn or(mut self, o: Bits) -> Bits {
        for (a, b) in self.0.iter_mut().zip(o.0) {
            *a |= b;
        }
        self
    }
    fn hline(&mut self, x: i32, y: i32, len: i32) {
        (0..len).for_each(|k| self.set(x + k, y));
    }
    fn vline(&mut self, x: i32, y: i32, len: i32) {
        (0..len).for_each(|k| self.set(x, y + k));
    }
}

/// Dots on a grid, every other row shifted by half a step.
fn dots(step: i32, rows: i32, size: i32) -> Bits {
    let mut b = Bits::new();
    for (r, y) in (0..32).step_by(rows as usize).enumerate() {
        let shift = if r % 2 == 1 { step / 2 } else { 0 };
        for x in (0..32).step_by(step as usize) {
            for d in 0..size {
                b.hline(x + shift, y + d, size);
            }
        }
    }
    b
}

/// Short dashes in staggered rows.
fn dashes(len: i32, rows: i32) -> Bits {
    let mut b = Bits::new();
    for (r, y) in (0..32).step_by(rows as usize).enumerate() {
        let shift = if r % 2 == 1 { 8 } else { 0 };
        for x in (0..32).step_by(16) {
            b.hline(x + shift, y, len);
        }
    }
    b
}

/// Courses of bricks: a line every `h` rows, joints every 16 pixels, alternate courses shifted.
/// `lean` slants the joints (dolomite).
fn bricks(h: i32, lean: bool) -> Bits {
    let mut b = Bits::new();
    for (r, y) in (0..32).step_by(h as usize).enumerate() {
        b.hline(0, y, 32);
        let shift = if r % 2 == 1 { 8 } else { 0 };
        for x in (0..32).step_by(16) {
            for k in 1..h {
                b.set(x + shift + if lean { k / 2 } else { 0 }, y + k);
            }
        }
    }
    b
}

/// Parallel slanted lines; `dir` 1 rises to the right, -1 falls.
fn slants(period: i32, dir: i32) -> Bits {
    let mut b = Bits::new();
    for y in 0..32 {
        for x in (0..32).step_by(period as usize) {
            b.set(x + dir * y, y);
        }
    }
    b
}

/// Small rings.
fn rings(step: i32, r: i32) -> Bits {
    let mut b = Bits::new();
    for (row, cy) in (r..32).step_by(step as usize).enumerate() {
        let shift = if row % 2 == 1 { step / 2 } else { 0 };
        for cx in (r..32 + r).step_by(step as usize) {
            for a in 0..24 {
                let t = a as f32 / 24.0 * std::f32::consts::TAU;
                b.set(cx + shift + (r as f32 * t.cos()).round() as i32, cy + (r as f32 * t.sin()).round() as i32);
            }
        }
    }
    b
}

/// Upright crosses (salt).
fn crosses(step: i32, arm: i32) -> Bits {
    let mut b = Bits::new();
    for (row, y) in (arm..32).step_by(step as usize).enumerate() {
        let shift = if row % 2 == 1 { step / 2 } else { 0 };
        for x in (arm..32 + arm).step_by(step as usize) {
            b.hline(x + shift - arm, y, 2 * arm + 1);
            b.vline(x + shift, y - arm, 2 * arm + 1);
        }
    }
    b
}

/// Small "v" marks (igneous rock).
fn vees(step: i32) -> Bits {
    let mut b = Bits::new();
    for (row, y) in (0..32).step_by(step as usize).enumerate() {
        let shift = if row % 2 == 1 { step / 2 } else { 0 };
        for x in (0..32).step_by(step as usize) {
            for k in 0..4 {
                b.set(x + shift + k, y + k);
                b.set(x + shift + 7 - k, y + k);
            }
        }
    }
    b
}

/// Small triangles (chert, breccia).
fn triangles(step: i32, size: i32) -> Bits {
    let mut b = Bits::new();
    for (row, y) in (0..32).step_by(step as usize).enumerate() {
        let shift = if row % 2 == 1 { step / 2 } else { 0 };
        for x in (0..32).step_by(step as usize) {
            for k in 0..size {
                b.set(x + shift + k, y + size - 1 - k / 2);
                b.set(x + shift + k / 2, y + size - 1 - k);
                b.set(x + shift + size - 1 - k / 2, y + size - 1 - k);
            }
        }
    }
    b
}

/// A wavy line (unconformity).
fn wave() -> Bits {
    let mut b = Bits::new();
    for x in 0..32 {
        let y = 16.0 + 4.0 * (x as f32 / 32.0 * std::f32::consts::TAU).sin();
        b.set(x, y.round() as i32);
    }
    b
}

fn hlines(period: i32) -> Bits {
    let mut b = Bits::new();
    (0..32).step_by(period as usize).for_each(|y| b.hline(0, y, 32));
    b
}

fn vlines(period: i32) -> Bits {
    let mut b = Bits::new();
    (0..32).step_by(period as usize).for_each(|x| b.vline(x, 0, 32));
    b
}

/// An even gray of `level` 0 (white) to 32 (black), by ordered dithering.
fn gray(level: u32) -> Vec<u32> {
    const BAYER: [[u32; 8]; 8] = [
        [0, 32, 8, 40, 2, 34, 10, 42],
        [48, 16, 56, 24, 50, 18, 58, 26],
        [12, 44, 4, 36, 14, 46, 6, 38],
        [60, 28, 52, 20, 62, 30, 54, 22],
        [3, 35, 11, 43, 1, 33, 9, 41],
        [51, 19, 59, 27, 49, 17, 57, 25],
        [15, 47, 7, 39, 13, 45, 5, 37],
        [63, 31, 55, 23, 61, 29, 53, 21],
    ];
    (0..8)
        .map(|y| (0..32).fold(0u32, |r, x| if BAYER[y][x % 8] < level * 2 { r | 1 << (31 - x) } else { r }))
        .collect()
}

/// The rows of every numbered pattern.
fn patterns() -> Vec<Vec<u32>> {
    let rows = |b: Bits| b.0.to_vec();
    PATTERN_NAMES
        .iter()
        .enumerate()
        .map(|(n, name)| {
            if let Some(level) = name.strip_prefix("gray ") {
                return gray(level.parse().unwrap_or(0));
            }
            let base = |w: &str| name.contains(w);
            let b = match *name {
                "water" => return vec![0],
                "coal" => return vec![u32::MAX],
                "oil" => dots(8, 4, 1),
                "gas" => slants(8, 1),
                "sand" | "sandy" => dots(6, 4, 1),
                "fine sand" | "fine sandstone" => dots(4, 3, 1),
                "coarse sand" | "coarse sandstone" => dots(8, 6, 2),
                "shaly sandstone" => dots(6, 6, 1).or(dashes(6, 12)),
                "siltstone" => dashes(4, 4).or(dots(8, 8, 1)),
                "shaly" => dashes(6, 8).or(dots(8, 8, 1)),
                "glauconite" => rings(10, 2).or(dots(10, 10, 1)),
                "bitumen" => hlines(4).or(dots(8, 8, 1)),
                "pebbles" | "conglomerate" => rings(12, 3),
                "shells" => rings(16, 4).or(hlines(16)),
                "chert" => triangles(10, 5),
                "breccia" => triangles(14, 8),
                "quartz" | "quartzite" => dots(4, 4, 1).or(rings(16, 3)),
                "salt" | "halite" => crosses(12, 3),
                "sylvite" | "potash salts" => crosses(12, 3).or(dots(12, 12, 2)),
                "gypsum" => vlines(8).or(hlines(16)),
                "anhydrite" => slants(8, 1).or(slants(8, -1)),
                "evaporite" => vlines(8),
                "igneous" => if n % 2 == 0 { vees(12) } else { vees(16).or(dots(16, 16, 1)) },
                "unconformity" => wave(),
                "chalk" => bricks(16, false),
                "dolomitic limestone" | "calcareous dolomite" => bricks(8, n % 2 == 1),
                "oolitic limestone" => bricks(16, false).or(rings(16, 2)),
                "nodular limestone" => bricks(16, false).or(rings(16, 4)),
                "phosphatic limestone" | "bituminous limestone" => bricks(8, false).or(dots(16, 8, 2)),
                "sandy limestone" => bricks(8, false).or(dots(8, 8, 1)),
                "shaly limestone" => bricks(16, false).or(dashes(6, 8)),
                "fossiliferous limestone" => bricks(16, false).or(rings(16, 3)),
                "sandy dolomite" => bricks(8, true).or(dots(8, 8, 1)),
                "shaly dolomite" => bricks(16, true).or(dashes(6, 8)),
                "calcareous shale" => dashes(8, 4).or(bricks(16, false)),
                "dolomitic shale" => dashes(8, 4).or(bricks(16, true)),
                _ if base("limestone") => bricks(if n % 3 == 0 { 8 } else { 16 }, false),
                _ if base("dolomite") => bricks(if n % 2 == 0 { 8 } else { 16 }, true),
                _ if base("shale") => dashes(if n % 2 == 0 { 8 } else { 12 }, if n % 3 == 0 { 4 } else { 6 }),
                _ => dots(8, 8, 1),
            };
            rows(b)
        })
        .collect()
}
