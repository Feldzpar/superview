//! Log data recovered from a drawing. A PDS file holds its curves as positions across a track,
//! so a value comes from the scale in the curve's header cell (limits, unit, linear or
//! logarithmic grid) and a depth from the printed depth numbers and the grid lines next to them.

use std::collections::BTreeMap;

use crate::raw::{Raw, RawArea, RawCurve};
use crate::scene::{Item, Pattern, Rgb, Scene};

#[derive(Default, Debug, Clone)]
pub struct LogData {
    /// Mnemonic (CN, WN, FN, ...) or description, and value.
    pub info: Vec<(String, String)>,
    /// One per log section: main log, repeat section, station...
    pub sections: Vec<Section>,
}

#[derive(Debug, Clone)]
pub struct Section {
    pub name: String,
    /// "m", "ft", "s", or "in" (inches down the page) when the log prints no index.
    pub unit: String,
    /// Where it is on the page.
    pub y: (f32, f32),
    pub channels: Vec<Channel>,
}

#[derive(Debug, Clone)]
pub struct Channel {
    pub name: String,
    pub unit: String,
    pub desc: String,
    /// Scale it was plotted on: left and right limits, logarithmic or not.
    pub scale: Option<(f64, f64, bool)>,
    /// Values per index (1 = a curve).
    pub dim: usize,
    /// Single readings rather than a curve (dips): never joined up.
    pub sparse: bool,
    /// (index, values), index increasing.
    pub data: Vec<(f64, Vec<f32>)>,
}

impl Section {
    pub fn index_name(&self) -> &'static str {
        match self.unit.as_str() {
            "m" | "ft" => "DEPT",
            "s" => "TIME",
            _ => "INDEX",
        }
    }
    /// The sample step most curves have.
    pub fn step(&self) -> f64 {
        let mut n: Vec<(f64, usize)> = vec![];
        for c in self.channels.iter().filter(|c| c.data.len() > 1) {
            let s = c.spacing();
            match n.iter_mut().find(|x| (x.0 - s).abs() < s * 0.01) {
                Some(x) => x.1 += 1,
                None => n.push((s, 1)),
            }
        }
        n.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.total_cmp(&a.0))).map(|x| x.0).filter(|s| *s > 0.0).unwrap_or(1.0)
    }
    pub fn range(&self) -> (f64, f64) {
        let d = self.channels.iter().filter(|c| !c.data.is_empty());
        d.fold((f64::MAX, f64::MIN), |r, c| (r.0.min(c.data[0].0), r.1.max(c.data[c.data.len() - 1].0)))
    }
}

impl Channel {
    /// Average distance between samples.
    pub fn spacing(&self) -> f64 {
        let n = self.data.len();
        if n < 2 {
            return 0.0;
        }
        let d: Vec<f64> = self.data.windows(2).map(|w| w[1].0 - w[0].0).collect();
        let mut s = d.clone();
        s.sort_by(f64::total_cmp);
        // gaps must not count
        let mid = s[s.len() / 2];
        let near = d.iter().filter(|v| **v < mid * 2.1);
        let (sum, n) = near.fold((0.0, 0), |t, v| (t.0 + v, t.1 + 1));
        let step = sum / n.max(1) as f64;
        // samples sit on whole rows of the page, which blurs the usual steps a little
        let usual = [0.1524, 0.0762, 0.0508, 0.0381, 0.0254, 0.3048, 0.1, 0.2, 0.05, 0.25, 0.5, 1.0, 0.1905, 0.127];
        usual.into_iter().find(|u| (step / u - 1.0).abs() < 0.004).unwrap_or((step * 1e5).round() / 1e5)
    }

    /// The values at an index of a grid with this step: a sample as it is, or a straight line
    /// between two neighbours.
    pub fn at(&self, i: f64, grid: f64) -> Option<Vec<f32>> {
        let step = self.spacing().max(1e-9);
        self.value(i, grid, step)
    }

    /// The sample closest to an index.
    pub fn nearest(&self, i: f64, grid: f64, step: f64) -> Option<Vec<f32>> {
        let k = self.data.partition_point(|d| d.0 < i);
        let near = [k.checked_sub(1), Some(k)].into_iter().flatten().filter_map(|k| self.data.get(k)).min_by(|a, b| (a.0 - i).abs().total_cmp(&(b.0 - i).abs()))?;
        ((near.0 - i).abs() <= if self.sparse { grid * 0.5 } else { step * 0.75 }).then(|| near.1.clone())
    }

    /// `at` with the spacing already known.
    pub fn value(&self, i: f64, grid: f64, step: f64) -> Option<Vec<f32>> {
        let k = self.data.partition_point(|d| d.0 < i);
        let near = [k.checked_sub(1), Some(k)].into_iter().flatten().filter_map(|k| self.data.get(k)).min_by(|a, b| (a.0 - i).abs().total_cmp(&(b.0 - i).abs()))?;
        let off = (near.0 - i).abs();
        if self.sparse {
            return (off <= grid * 0.5).then(|| near.1.clone());
        }
        if off < step * 0.1 || self.dim > 1 {
            return (off <= step * 0.75).then(|| near.1.clone());
        }
        let (a, b) = (self.data.get(k.checked_sub(1)?)?, self.data.get(k)?);
        if b.0 - a.0 > step * 3.0 {
            return None;
        }
        let t = ((i - a.0) / (b.0 - a.0)) as f32;
        let (u, v) = (a.1[0], b.1[0]);
        let log = self.scale.is_some_and(|s| s.2) && u > 0.0 && v > 0.0;
        Some(vec![if log { (u.ln() + t * (v.ln() - u.ln())).exp() } else { u + t * (v - u) }])
    }
}

// --- what is drawn around the curves ---------------------------------------------------------

struct Label {
    x0: f32,
    x1: f32,
    base: f32,
    em: f32,
    color: Rgb,
    text: String,
}

impl Label {
    fn mid(&self) -> f32 {
        (self.x0 + self.x1) / 2.0
    }
    fn number(&self) -> Option<f64> {
        let t = self.text.trim();
        (t.starts_with(|c: char| c.is_ascii_digit() || "+-.".contains(c))).then(|| t.parse().ok()).flatten()
    }
}

impl Label {
    /// "00:01:24" in seconds.
    fn clock(&self) -> Option<f64> {
        let f: Vec<f64> = self.text.trim().split(':').map(|f| f.parse().ok()).collect::<Option<_>>()?;
        (f.len() == 3).then(|| f[0] * 3600.0 + f[1] * 60.0 + f[2])
    }
}

/// A straight line: position, extent, width.
struct Rule {
    at: f32,
    from: f32,
    to: f32,
    width: f32,
    color: Rgb,
    dashed: bool,
}

/// A coloured box, as in a lithology legend.
#[derive(Clone)]
struct Patch {
    x: (f32, f32),
    y: (f32, f32),
    color: Rgb,
    pattern: Option<Pattern>,
}

#[derive(Debug, Clone)]
struct Cell {
    name: String,
    unit: String,
    left: f64,
    right: f64,
    x: (f32, f32),
    y: f32,
    line: Option<(Rgb, f32, bool)>,
}

impl Cell {
    /// "AIT-H 10 Inch Investigation (AHF10)" -> AHF10; "RT10 RT10@A" -> RT10.
    fn mnemonic(&self) -> String {
        let n = self.name.trim();
        if let (Some(i), Some(j)) = (n.rfind('('), n.rfind(')')) {
            if i < j {
                return n[i + 1..j].trim().to_string();
            }
        }
        n.split_whitespace().next().unwrap_or("").split('@').next().unwrap_or("").to_string()
    }
}

struct Page {
    labels: Vec<Label>,
    across: Vec<Rule>,
    down: Vec<Rule>,
    patches: Vec<Patch>,
    /// Boxes with an edge: x, y, width, height.
    boxes: Vec<[f32; 4]>,
    up: bool,
    /// Short strokes that may be tadpole tails.
    tails: Vec<((f32, f32), (f32, f32))>,
}

impl Page {
    fn new(scene: &Scene) -> Page {
        let mut p = Page { labels: vec![], across: vec![], down: vec![], patches: vec![], boxes: vec![], up: scene.up, tails: vec![] };
        for it in &scene.items {
            if let Item::Rect { x, y, w, h, stroke: Some(_), .. } = &it.item {
                if *w > 60.0 && *w < 1400.0 && *h > 40.0 && *h < 1000.0 {
                    p.boxes.push([*x, *y, *w, *h]);
                }
            }
            match &it.item {
                Item::Text { x, base, angle, scale, glyphs, text, color, .. } if angle.abs() < 0.1 && !text.trim().is_empty() => {
                    let em = scale * crate::font::ORU;
                    let w = glyphs.last().map(|g| g.1).unwrap_or(0.0) + em * 0.5;
                    p.labels.push(Label { x0: *x, x1: x + w, base: *base, em, color: *color, text: text.clone() });
                }
                Item::Line { a, b, stroke } => {
                    let long = (a.0 - b.0).hypot(a.1 - b.1);
                    if long > 28.0 && long < 32.0 {
                        p.tails.push((*a, *b));
                    }
                    let r = |at: f32, u: f32, v: f32| Rule { at, from: u.min(v), to: u.max(v), width: stroke.width, color: stroke.color, dashed: stroke.dash.is_some() };
                    if (a.1 - b.1).abs() < 0.6 && (a.0 - b.0).abs() > 30.0 {
                        p.across.push(r(a.1, a.0, b.0));
                    } else if (a.0 - b.0).abs() < 0.6 && (a.1 - b.1).abs() > 100.0 {
                        p.down.push(r(a.0, a.1, b.1));
                    }
                }
                Item::Polyline { pts, stroke, .. } if pts.len() == 2 && (pts[0].1 - pts[1].1).abs() < 0.6 && (pts[0].0 - pts[1].0).abs() > 30.0 => {
                    let (u, v) = (pts[0].0, pts[1].0);
                    p.across.push(Rule { at: pts[0].1, from: u.min(v), to: u.max(v), width: stroke.width, color: stroke.color, dashed: stroke.dash.is_some() });
                }
                Item::Rect { x, y, w, h, fill: Some(f), .. } => {
                    if *w <= 6.0 && *h > 100.0 {
                        p.down.push(Rule { at: x + (w / 2.0).floor(), from: *y, to: y + h, width: *w, color: f.color, dashed: false });
                    } else if *h <= 6.0 && *w > 30.0 {
                        p.across.push(Rule { at: y + (h / 2.0).floor(), from: *x, to: x + w, width: *h, color: f.color, dashed: false });
                    } else if *w > 30.0 && *h > 20.0 {
                        p.patches.push(Patch { x: (*x, x + w), y: (*y, y + h), color: f.color, pattern: f.pattern.clone() });
                    }
                }
                Item::Polygon { pts, fill: Some(f), .. } if (4..=5).contains(&pts.len()) => {
                    let b = it.item.bbox();
                    if b[2] - b[0] > 30.0 && b[3] - b[1] > 20.0 {
                        p.patches.push(Patch { x: (b[0], b[2]), y: (b[1], b[3]), color: f.color, pattern: f.pattern.clone() });
                    }
                }
                _ => {}
            }
        }
        p
    }

    /// Header cells drawn as boxes (wellsite logs): name lines, then the unit between the limits.
    fn boxed(&self) -> Vec<Cell> {
        let mut inside: BTreeMap<usize, Vec<&Label>> = BTreeMap::new();
        for l in &self.labels {
            let y = l.base - l.em * 0.3;
            let home = self.boxes.iter().enumerate().filter(|(_, b)| l.mid() > b[0] && l.mid() < b[0] + b[2] && y > b[1] && y < b[1] + b[3]);
            if let Some((i, _)) = home.min_by(|a, b| (a.1[2] * a.1[3]).total_cmp(&(b.1[2] * b.1[3])).then(b.0.cmp(&a.0))) {
                inside.entry(i).or_default().push(l);
            }
        }
        let mut out = vec![];
        for (i, mut list) in inside {
            let b = self.boxes[i];
            list.sort_by(|p, q| p.base.total_cmp(&q.base).then(p.x0.total_cmp(&q.x0)));
            let mut nums: Vec<(&Label, f64)> = list.iter().filter_map(|l| Some((*l, l.number()?))).collect();
            let mut text: Vec<&Label> = list.iter().copied().filter(|l| l.number().is_none()).collect();
            let paren = |l: &Label| l.text.trim().starts_with('(') && l.text.trim().ends_with(')');
            // one left and one right limit, and some name
            if nums.len() != 2 || text.is_empty() || text.len() > 8 || nums[0].1 == nums[1].1 {
                continue;
            }
            nums.sort_by(|p, q| p.0.x0.total_cmp(&q.0.x0));
            if nums[0].0.mid() > b[0] + b[2] * 0.5 || nums[1].0.mid() < b[0] + b[2] * 0.5 {
                continue;
            }
            let named = text.iter().filter(|l| l.text.contains('(')).count() > 1;
            let level = |l: &Label| nums.iter().any(|n| (n.0.base - l.base).abs() < l.em * 0.6);
            let unit = match text.last() {
                Some(l) if paren(l) && (named || level(l)) => text.pop().unwrap().text.trim().trim_start_matches('(').trim_end_matches(')').trim().to_string(),
                _ => String::new(),
            };
            let mut name = String::new();
            for l in &text {
                if !name.is_empty() && !name.ends_with('_') {
                    name.push(' ');
                }
                name.push_str(l.text.trim());
            }
            let line = self.across.iter().find(|r| r.at > b[1] + 4.0 && r.at < b[1] + b[3] - 4.0 && r.from > b[0] - 4.0 && r.to < b[0] + b[2] + 4.0 && r.to - r.from > b[2] * 0.5);
            let line = line.map(|r| (r.color, r.width, r.dashed)).or(Some((text[0].color, 0.0, false)));
            out.push(Cell { name, unit, left: nums[0].1, right: nums[1].1, x: (b[0], b[0] + b[2]), y: b[1] + b[3] / 2.0, line });
        }
        out
    }

    /// Header cells: a name over a left limit, a unit and a right limit.
    fn cells(&self) -> Vec<Cell> {
        let mut out: Vec<Cell> = self.boxed();
        let boxed = out.len();
        let nums: Vec<(&Label, f64)> = self.labels.iter().filter_map(|l| Some((l, l.number()?))).collect();
        for &(a, left) in &nums {
            let same = |l: &Label| (l.base - a.base).abs() < 4.0 && l.x0 > a.x0 + 40.0 && l.x0 < a.x0 + 1100.0;
            let Some(&(b, right)) = nums.iter().filter(|(l, _)| same(l)).min_by(|p, q| p.0.x0.total_cmp(&q.0.x0)) else { continue };
            if left == right {
                continue;
            }
            let (mid, span) = ((a.x0 + b.x1) / 2.0, b.x1 - a.x0);
            let inside = |l: &&Label| (l.mid() - mid).abs() < span * 0.2 + 8.0 && l.x1 - l.x0 < span * 1.4 && l.number().is_none();
            let unit_like = |t: &str| t.starts_with('(') && t.ends_with(')');
            let em = a.em;
            let name = self.labels.iter().filter(inside).filter(|l| l.base < a.base - em * 0.35 && l.base > a.base - em * 3.6 && !unit_like(l.text.trim())).max_by(|p, q| p.base.total_cmp(&q.base));
            let Some(name) = name else { continue };
            let unit = self.labels.iter().filter(inside).find(|l| (l.base - a.base).abs() < em * 0.9 && unit_like(l.text.trim()));
            let Some(unit) = unit else { continue };
            let line = self
                .across
                .iter()
                .filter(|r| r.at > name.base - 1.0 && r.at < a.base && r.to.min(b.x1) - r.from.max(a.x0) > span * 0.5 && r.to - r.from < span * 1.3)
                .min_by(|p, q| (p.at - name.base).total_cmp(&(q.at - name.base)))
                .map(|r| (r.color, r.width, r.dashed));
            let unit = unit.text.trim().trim_start_matches('(').trim_end_matches(')').trim().to_string();
            let c = Cell { name: name.text.trim().into(), unit, left, right, x: (a.x0, b.x1), y: a.base, line };
            if !out[..boxed].iter().any(|o| c.x.0 > o.x.0 - 6.0 && c.x.1 < o.x.1 + 6.0 && (c.y - o.y).abs() < 60.0) {
                out.push(c);
            }
        }
        out
    }

    /// The name written in the legend box filled like this area, within the same track.
    fn legend(&self, a: &RawArea) -> Option<String> {
        for b in self.boxes.iter().filter(|b| b[0] > a.xl - 8.0 && b[0] + b[2] < a.xr + 8.0) {
            let close = |p: &&Patch| (p.x.0 - b[0]).abs() < 4.0 && (p.x.1 - b[0] - b[2]).abs() < 4.0 && (p.y.0 - b[1]).abs() < 4.0 && (p.y.1 - b[1] - b[3]).abs() < 4.0;
            // a plain colour, and perhaps a pattern over it
            let plain = |p: &Patch| p.pattern.as_ref().is_none_or(|p| p.is_solid());
            let back = self.patches.iter().filter(close).filter(|p| plain(p)).last();
            let over = self.patches.iter().filter(close).filter(|p| !plain(p)).last();
            let same = match (over, &a.pattern) {
                (Some(o), Some(_)) => o.color == a.color && same_pattern(&o.pattern, &a.pattern) && back.is_none_or(|b| a.bg.is_none_or(|g| g == b.color)),
                (None, None) => back.is_some_and(|p| p.color == a.color),
                _ => false,
            };
            if !same {
                continue;
            }
            let inside = |l: &&Label| l.base > b[1] && l.base < b[1] + b[3] + 2.0 && l.mid() > b[0] && l.mid() < b[0] + b[2] && l.number().is_none();
            let name: Vec<&str> = self.labels.iter().filter(inside).map(|l| l.text.trim()).collect();
            if !name.is_empty() {
                return Some(name.join(" "));
            }
        }
        None
    }

    /// The heading next to a section: its text and the paper scale in it.
    fn heading(&self, y0: f32, y1: f32) -> Option<(&str, Vec<(f64, &'static str)>)> {
        // a heading comes before its log: below it when the log was plotted upwards
        let far = |y: f32| if y < y0 { (y0 - y) * if self.up { -1.0 } else { 1.0 } } else { (y - y1) * if self.up { 1.0 } else { -1.0 } };
        let found: Vec<(f32, &str, Vec<(f64, &'static str)>)> = self
            .labels
            .iter()
            .filter(|l| (l.base < y0 || l.base > y1) && far(l.base).abs() < 9000.0)
            .filter_map(|l| {
                let t = l.text.trim();
                let t = match t.find("Vertical Scale:") {
                    Some(i) => t[i + 15..].trim(),
                    None if t.starts_with("1 : ") => t,
                    None => return None,
                };
                if let Some(s) = t.strip_prefix("1\" per ").and_then(|s| s.strip_suffix('S')) {
                    return Some((far(l.base), l.text.as_str(), vec![(s.parse::<f64>().ok()? / 200.0, "s")]));
                }
                // 5" = 5 inches per 100 feet
                if let Ok(n) = t.trim_end_matches('"').trim().parse::<f64>() {
                    return Some((far(l.base), l.text.as_str(), vec![(0.5 / n, "ft")]));
                }
                let s: f64 = t.strip_prefix('1')?.trim_start().strip_prefix(':')?.trim().parse().ok()?;
                Some((far(l.base), l.text.as_str(), vec![(s * 0.0254 / 200.0, "m"), (s / 2400.0, "ft")]))
            })
            .collect();
        let side = |ahead: bool| found.iter().filter(|f| (f.0 > 0.0) == ahead).min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
        side(true).or(side(false)).map(|f| (f.1, f.2.clone()))
    }

    /// Name of the plot format in the heading of a section.
    fn format(&self, y0: f32, y1: f32) -> Option<String> {
        let t = self.heading(y0, y1)?.0;
        let f = t[t.find("Format:")? + 7..].split("Vertical").next()?.trim();
        (!f.is_empty()).then(|| f.to_string())
    }

    /// Depth from the numbers printed along a section: index = d0 + k * y, and its unit.
    fn index(&self, y0: f32, y1: f32) -> Option<(f64, f64, String)> {
        let scale = self.heading(y0, y1).map(|h| h.1).unwrap_or_default();
        let nums: Vec<(f64, f64, f32, f64)> = self
            .labels
            .iter()
            .filter(|l| l.base > y0 - 400.0 && l.base < y1 + 400.0)
            .filter_map(|l| Some(((l.base - l.em * 0.36) as f64, l.number().or(l.clock())?, l.mid(), l.em as f64 * 0.36)))
            .collect();
        // the longest run of numbers in one column that grow evenly down the page
        let mut best: Vec<(f64, f64, f64)> = vec![];
        for (i, a) in nums.iter().enumerate() {
            for b in nums.iter().skip(i + 1).filter(|b| (b.2 - a.2).abs() < 30.0 && (b.0 - a.0).abs() > 60.0 && b.1 != a.1).take(6) {
                let k = (b.1 - a.1) / (b.0 - a.0);
                let fit: Vec<(f64, f64, f64)> = nums.iter().filter(|n| (n.2 - a.2).abs() < 30.0 && ((n.1 - a.1) / k - (n.0 - a.0)).abs() < 5.0).map(|n| (n.0, n.1, n.3)).collect();
                if !scale.is_empty() && !scale.iter().any(|s| (k.abs() / s.0 - 1.0).abs() < 0.04) {
                    continue;
                }
                if fit.len() > best.len() {
                    best = fit;
                }
            }
        }
        if best.len() < 2 {
            return None;
        }
        // the number stands next to the grid line it names
        let heavy = |y: f64| {
            let near = self.across.iter().filter(|r| (r.at as f64 - y).abs() < 9.0 && r.to - r.from > 60.0);
            near.max_by(|p, q| (p.width + (p.width % 2.0) * 0.5).total_cmp(&(q.width + (q.width % 2.0) * 0.5))).map(|r| r.at as f64 - y)
        };
        // or on it, as station logs always print it
        let on = |b: &&(f64, f64, f64)| self.across.iter().any(|r| (r.at as f64 - b.0 - b.2).abs() < 1.1);
        let seated = scale.iter().any(|s| s.1 == "s") || best.iter().filter(on).count() * 10 >= best.len() * 8;
        let mut off: Vec<f64> = best.iter().filter_map(|b| heavy(b.0)).collect();
        off.sort_by(f64::total_cmp);
        let off = if seated { best[0].2 } else { off.get(off.len() / 2).copied().unwrap_or(best[0].2) };
        let n = best.len() as f64;
        let (my, md) = (best.iter().map(|b| b.0).sum::<f64>() / n, best.iter().map(|b| b.1).sum::<f64>() / n);
        let mut k = best.iter().map(|b| (b.0 - my) * (b.1 - md)).sum::<f64>() / best.iter().map(|b| (b.0 - my).powi(2)).sum::<f64>();
        // standard paper scales tell metres from feet, and give the exact slope
        let mut unit = String::new();
        let per = 1.0 / k.abs();
        let mut close = 0.006;
        for &(s, u) in &scale {
            if (k.abs() / s - 1.0).abs() < 0.04 && close > 0.005 {
                close = (k.abs() / s - 1.0).abs().min(0.005);
                (unit, k) = (u.to_string(), k.signum() * s);
            }
        }
        for s in [10.0, 20.0, 25.0, 40.0, 48.0, 50.0, 60.0, 100.0, 120.0, 200.0, 240.0, 300.0, 400.0, 500.0, 600.0, 1000.0, 1200.0, 2000.0, 2400.0, 5000.0] {
            for (u, one) in [("m", 200.0 / 0.0254), ("ft", 2400.0)] {
                let e = (per * s / one - 1.0f64).abs();
                if e < close && unit.is_empty() {
                    close = e;
                    unit = u.into();
                    k = k.signum() * s / one;
                }
            }
        }
        Some((md - k * (my + off), k, unit))
    }
}

/// Equal fill patterns, wherever they start and whichever way up they are.
fn same_pattern(a: &Option<Pattern>, b: &Option<Pattern>) -> bool {
    let solid = |p: &Option<Pattern>| p.as_ref().is_none_or(|p| p.is_solid());
    let (Some(p), Some(q)) = (a, b) else { return solid(a) && solid(b) };
    if solid(a) || solid(b) {
        return solid(a) && solid(b);
    }
    if (p.w, p.h) != (q.w, q.h) {
        return false;
    }
    let ink = |p: &Pattern| (0..p.h).map(|y| (0..p.w).filter(|x| p.bit(*x, y)).count()).sum::<usize>();
    if ink(p) != ink(q) {
        return false;
    }
    (0..p.h * p.w * 2).any(|k| {
        let (dx, dy, up) = (k % p.w, k / p.w % p.h, k >= p.w * p.h);
        (0..p.h).all(|y| (0..p.w).all(|x| p.bit(x, y) == q.bit((x + dx) % p.w, if up { 2 * p.h - 1 - y - dy } else { y + dy } % p.h)))
    })
}

// --- channels ---------------------------------------------------------------------------------

fn clean(src: &str) -> String {
    src.trim_end_matches("-out").trim_end_matches("-part").to_string()
}

/// Names like VC_12 say nothing about the curve.
fn anonymous(src: &str) -> bool {
    src.split_once('_').is_some_and(|(a, b)| a.len() <= 2 && !b.is_empty() && b.chars().all(|c| c.is_ascii_digit()))
}

/// The curve's value at the two ends of its track, where the header's limits belong.
fn edges(c: &RawCurve, page: &Page, borders: &[(f32, f32)], y: f32) -> (f64, f64) {
    let to_value = |x: f32| (c.l + (x - c.xl) * (c.r - c.l) / (c.xr - c.xl)).round();
    let best = |all: &mut dyn Iterator<Item = f32>, v: f32| all.filter(|e| (e - v).abs() < 3.6).min_by(|p, q| (p - v).abs().total_cmp(&(q - v).abs()));
    let snap = |v: f32| {
        // the track's own border, or else its outer grid lines
        let mut lines = page.down.iter().filter(|r| r.from < y + 60.0 && r.to > y - 60.0).map(|r| to_value(r.at));
        best(&mut borders.iter().map(|b| b.0), v).or_else(|| best(&mut lines, v)).unwrap_or(v) as f64
    };
    // wellsite logs draw a curve one unit to the right of its value
    let shift = if anonymous(&c.src) { 0.0 } else { 1.0 };
    (snap(c.l) + shift, snap(c.r) + shift)
}

/// Whether a track's grid is logarithmic between these limits.
fn is_log(page: &Page, x: (f32, f32), y: f32, l: f64, r: f64) -> bool {
    if l <= 0.0 || r <= 0.0 {
        return false;
    }
    let ratio = (r / l).max(l / r);
    if ratio < 5.0 || ratio >= 100.0 {
        return ratio >= 100.0;
    }
    let mut at: Vec<f32> = page.down.iter().filter(|d| d.from < y + 60.0 && d.to > y - 60.0 && d.at > x.0 + 4.0 && d.at < x.1 - 4.0).map(|d| d.at).collect();
    at.sort_by(f32::total_cmp);
    at.dedup_by(|a, b| (*a - *b).abs() < 1.6);
    if at.len() < 4 {
        return false;
    }
    let mut gaps: Vec<f32> = at.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(f32::total_cmp);
    gaps[gaps.len() - 1] > gaps[0] * 2.5
}

pub fn extract(scene: &Scene, raw: &Raw) -> LogData {
    let page = Page::new(scene);
    let cells = page.cells();
    // sections: stretches of page covered by data
    let mut spans: Vec<(f64, f64)> = vec![];
    let ends = |p: &[f64]| (p[0].min(p[p.len() - 1]), p[0].max(p[p.len() - 1]));
    for c in raw.curves.iter().filter(|c| c.pts.len() > 3) {
        spans.push(ends(&[c.pts[0].0, c.pts[c.pts.len() - 1].0]));
    }
    for c in raw.arrays.iter().filter(|c| c.pts.len() > 3) {
        spans.push(ends(&[c.pts[0].0, c.pts[c.pts.len() - 1].0]));
    }
    spans.retain(|s| s.1 - s.0 > 60.0);
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut joined: Vec<(f64, f64)> = vec![];
    for s in spans {
        match joined.last_mut() {
            Some(j) if s.0 < j.1 => j.1 = j.1.max(s.1),
            _ => joined.push(s),
        }
    }
    let mut out = LogData { info: scene.info.clone(), sections: vec![] };
    for (i, &(y0, y1)) in joined.iter().enumerate() {
        let before = if i == 0 { 0.0 } else { joined[i - 1].1 } as f32;
        let after = joined.get(i + 1).map(|j| j.0 as f32).unwrap_or(scene.height);
        let own: Vec<&Cell> = cells.iter().filter(|c| (c.y > before && c.y < y0 as f32 + 40.0) || (c.y > y1 as f32 - 40.0 && c.y < after)).collect();
        if let Some(s) = section(&page, raw, &own, &cells, (y0, y1)) {
            out.sections.push(s);
        }
    }
    let n = out.sections.len();
    for (i, s) in out.sections.iter_mut().enumerate() {
        let what = page.format(s.y.0, s.y.1).unwrap_or("Log".into());
        s.name = if n == 1 { what } else { format!("{} {what}", i + 1) };
    }
    out
}

fn section(page: &Page, raw: &Raw, own: &[&Cell], all: &[Cell], (y0, y1): (f64, f64)) -> Option<Section> {
    let (d0, k, unit) = page.index(y0 as f32, y1 as f32).unwrap_or((0.0, 1.0 / 200.0, "in".into()));
    let index = |y: f64| d0 + k * y;
    let within = |y: f64| y >= y0 - 0.5 && y <= y1 + 0.5;
    let top = y0 as f32 + 30.0;
    let borders: Vec<(f32, f32)> = raw.curves.iter().filter(|c| c.pts.len() <= 3).map(|c| (c.pts[0].1, 0.0)).collect();

    // one entry per data channel and pass, with every way it is drawn
    let mut by: BTreeMap<(String, usize), Vec<&RawCurve>> = BTreeMap::new();
    for c in raw.curves.iter().filter(|c| c.pts.len() > 3 && within(c.pts[0].0) && within(c.pts[c.pts.len() - 1].0)) {
        by.entry((c.src.clone(), c.pass)).or_default().push(c);
    }
    let in_track = |c: &RawCurve, cell: &Cell| {
        let (a, b) = (c.xl.min(c.xr), c.xl.max(c.xr));
        cell.x.0 > a - 14.0 && cell.x.1 < b + 14.0 && cell.x.1 - cell.x.0 > (b - a) * 0.55
    };
    let samples = |list: &[&RawCurve]| {
        let mut v: Vec<(f64, f32)> = list.iter().flat_map(|c| c.pts.iter().copied()).filter(|p| p.1 != -32768.0 && p.1 != 32767.0).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.dedup_by(|a, b| a.0 == b.0);
        v
    };

    // tracks of stacked volumes: one header cell, several named areas
    let mut channels: Vec<Channel> = vec![];
    let mut stacked: Vec<(String, usize)> = vec![];
    let areas: Vec<&RawArea> = raw.areas.iter().filter(|a| a.y.1 > y0 && a.y.0 < y1 && a.xl != a.xr).collect();
    let mut tracks: Vec<(f32, f32)> = areas.iter().map(|a| (a.xl, a.xr)).collect();
    tracks.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    tracks.dedup();
    for t in tracks {
        let named: Vec<(&&RawArea, String)> = areas.iter().filter(|a| (a.xl, a.xr) == t).filter_map(|a| Some((a, page.legend(a)?))).collect();
        let mut here: Vec<&&Cell> = own.iter().filter(|c| c.x.0 > t.0 - 14.0 && c.x.1 < t.1 + 14.0).collect();
        here.sort_by(|a, b| a.name.cmp(&b.name));
        here.dedup_by(|a, b| a.name == b.name);
        if here.len() != 1 || named.len() < 3 {
            continue;
        }
        let cell = here[0];
        let plain = |b: &Result<(String, usize), f32>| b.as_ref().is_ok_and(|b| !anonymous(&b.0));
        if named.iter().any(|(a, _)| plain(&a.a) || plain(&a.b)) {
            continue;
        }
        for (a, name) in named {
            if a.a == a.b {
                continue;
            }
            let edge = |b: &Result<(String, usize), f32>| b.as_ref().ok().and_then(|id| by.get(id)).map(|l| (samples(l), edges(l[0], page, &borders, top), l[0]));
            let (p, q) = (edge(&a.a), edge(&a.b));
            let Some((_, e, c)) = p.as_ref().or(q.as_ref()) else { continue };
            // a bound at a fixed place on the page, in the other one's values
            let fixed = |b: &Result<(String, usize), f32>| match b {
                Err(x) => {
                    let v = c.l + (x - c.xl) * (c.r - c.l) / (c.xr - c.xl);
                    Some(if (v as f64 - e.0).abs() < 4.0 { e.0 as f32 } else if (v as f64 - e.1).abs() < 4.0 { e.1 as f32 } else { v })
                }
                Ok(_) => None,
            };
            let (e, whole) = (*e, samples(&[*c]));
            let side = |s: &Option<(Vec<(f64, f32)>, (f64, f64), &RawCurve)>, b: &Result<(String, usize), f32>| match s {
                Some(s) => Some(s.0.clone()),
                None => fixed(b).map(|v| whole.iter().map(|w| (w.0, v)).collect::<Vec<_>>()),
            };
            let (Some(p), Some(q)) = (side(&p, &a.a), side(&q, &a.b)) else { continue };
            for b in [&a.a, &a.b].into_iter().flatten() {
                stacked.push(b.clone());
            }
            let size = (cell.right - cell.left).abs() / (e.1 - e.0).abs();
            let mut j = 0;
            let mut data = vec![];
            for &(y, v) in &p {
                while j < q.len() && q[j].0 < y {
                    j += 1;
                }
                if j < q.len() && q[j].0 == y {
                    let d = (q[j].1 - v) as f64 * size;
                    data.push((index(y), vec![if a.both { d.abs() } else { d.max(0.0) } as f32]));
                }
            }
            let id: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
            channels.push(Channel { name: id, unit: cell.unit.clone(), desc: format!("{name} ({})", cell.name), scale: Some((cell.left, cell.right, false)), dim: 1, sparse: false, data });
        }
    }

    // match the other curves to header cells, best matches first
    let ids: Vec<&(String, usize)> = by.keys().filter(|id| !stacked.contains(id) && by[*id].iter().any(|c| !c.bound)).collect();
    let mut pairs: Vec<(i32, usize, usize, usize)> = vec![];
    let pool: Vec<&Cell> = own.iter().copied().collect();
    let score = |c: &RawCurve, cell: &Cell, src: &str| {
        if !in_track(c, cell) {
            return 0;
        }
        let mut s = 0;
        if !anonymous(src) {
            let (n, m) = (clean(src).to_uppercase(), cell.mnemonic().to_uppercase());
            if n == m {
                s += 100;
            } else if !m.is_empty() && n.ends_with(&format!("_{m}")) {
                s += 80;
            } else if cell.name.to_uppercase().split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == n) {
                s += 40;
            } else {
                return 0;
            }
        }
        if let Some((col, w, d)) = cell.line {
            if col == c.color {
                s += 10;
            } else if anonymous(src) {
                return 0;
            }
            s += if w == c.width { 4 } else { 0 } + if d == c.dashed { 4 } else { 0 };
        }
        // the plain scale, not the backup ones beside it
        s + if (c.l - c.xl).abs() + (c.r - c.xr).abs() < 12.0 { 3 } else { 0 } + if c.wrap { 0 } else { 1 } + if c.width > 0.0 { 2 } else { 0 }
    };
    for (i, id) in ids.iter().enumerate() {
        for (d, c) in by[*id].iter().enumerate().filter(|(_, c)| !c.bound) {
            for (j, cell) in pool.iter().enumerate() {
                let s = score(c, cell, &id.0);
                if s > 12 {
                    pairs.push((s, i, d, j));
                }
            }
        }
    }
    pairs.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.3.cmp(&b.3)));
    let mut got: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    let mut taken: Vec<(String, u32)> = vec![];
    for (_, i, d, j) in pairs {
        let key = (pool[j].name.clone(), pool[j].x.0 as u32 / 20);
        if got.contains_key(&i) || (anonymous(&ids[i].0) && taken.contains(&key)) {
            continue;
        }
        taken.push(key);
        got.insert(i, (d, j));
    }
    // a header may call a curve differently from its data channel: take the one cell of its colour
    // and track that is left over
    for (i, id) in ids.iter().enumerate().filter(|(_, id)| !anonymous(&id.0)) {
        if got.contains_key(&i) {
            continue;
        }
        for (d, c) in by[*id].iter().enumerate().filter(|(_, c)| !c.bound && c.width > 0.0) {
            let free = pool.iter().enumerate().filter(|(j, cell)| {
                let same = |k: usize| pool[k].name == cell.name && (pool[k].x.0 - cell.x.0).abs() < 20.0;
                in_track(c, cell) && cell.line.is_some_and(|l| l.0 == c.color) && !got.values().any(|g| g.1 == *j || same(g.1))
            });
            let free: Vec<usize> = free.map(|f| f.0).collect();
            if !free.is_empty() && free.iter().all(|&j| pool[j].name == pool[free[0]].name) {
                got.insert(i, (d, free[0]));
                break;
            }
        }
    }
    // CFF3 is drawn like CFF2 when the header names only one of them
    let stem = |s: &str| clean(s).trim_end_matches(|c: char| c.is_ascii_digit() || c == '_').to_uppercase();
    let kin = |i: usize| {
        let c = by[ids[i]][0];
        let alike = |k: &&usize| stem(&ids[**k].0) == stem(&ids[i].0) && by[ids[**k]][0].xl == c.xl && by[ids[**k]][0].xr == c.xr;
        got.keys().find(alike).map(|k| (clean(&ids[*k].0), pool[got[k].1].clone()))
    };
    let value = |cell: &Cell, log: bool, t: f64| (if log { cell.left * (cell.right / cell.left).powf(t) } else { cell.left + t * (cell.right - cell.left) }) as f32;
    for (i, id) in ids.iter().enumerate() {
        let list = &by[*id];
        let pts = samples(list);
        let found = got.get(&i).map(|&(d, j)| (list[d], pool[j].clone())).or_else(|| {
            // the header may be elsewhere in the file
            let c = list.iter().filter(|c| !c.bound);
            let best = c.flat_map(|c| all.iter().map(move |cell| (c, cell))).map(|(c, cell)| (score(c, cell, &id.0), *c, cell)).max_by_key(|b| b.0)?;
            (best.0 > 60).then(|| (best.1, best.2.clone()))
        });
        let ch = match found {
            Some((c, cell)) => {
                let (a, b) = edges(c, page, &borders, top);
                let log = is_log(page, (c.xl, c.xr), (y0 + y1) as f32 / 2.0, cell.left, cell.right);
                let value = |v: f32| value(&cell, log, (v as f64 - a) / (b - a));
                let name = if anonymous(&id.0) { cell.mnemonic() } else { clean(&id.0) };
                let data = pts.iter().map(|&(y, v)| (index(y), vec![value(v)])).collect();
                Channel { name, unit: cell.unit, desc: cell.name, scale: Some((cell.left, cell.right, log)), dim: 1, sparse: false, data }
            }
            None if !anonymous(&id.0) && kin(i).is_some() => {
                let (o, cell) = kin(i).unwrap();
                let c = list[0];
                let (a, b) = edges(c, page, &borders, top);
                let log = is_log(page, (c.xl, c.xr), (y0 + y1) as f32 / 2.0, cell.left, cell.right);
                let data = pts.iter().map(|&(y, v)| (index(y), vec![value(&cell, log, (v as f64 - a) / (b - a))])).collect();
                Channel { name: clean(&id.0), unit: cell.unit.clone(), desc: format!("scale of {o}"), scale: Some((cell.left, cell.right, log)), dim: 1, sparse: false, data }
            }
            None => {
                let c = list[0];
                let data = pts.iter().map(|&(y, v)| (index(y), vec![(v - c.l - if anonymous(&c.src) { 0.0 } else { 1.0 }) / (c.r - c.l)])).collect();
                Channel { name: clean(&id.0), unit: "frac".into(), desc: "no scale in the header: 0 = left edge of the track, 1 = right edge".into(), scale: None, dim: 1, sparse: false, data }
            }
        };
        channels.push(ch);
    }
    for a in raw.arrays.iter().filter(|a| a.pts.len() > 3 && a.pts.iter().any(|p| p.0 > y0 + 1.0 && p.0 < y1 - 1.0)) {
        let mut pts: Vec<&(f64, Vec<f32>)> = a.pts.iter().collect();
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        pts.dedup_by(|a, b| a.0 == b.0);
        let dim = pts.iter().map(|p| p.1.len()).max().unwrap_or(0);
        let what = if a.image && a.light { "image colour numbers, light to dark" } else if a.image { "image colour numbers, dark to light" } else { "heights in 1/200 inch" };
        let name = clean(&a.src);
        if channels.iter().any(|c| c.name == name && c.dim > 1) {
            continue;
        }
        let data = pts.iter().map(|p| (index(p.0), p.1.clone())).collect();
        channels.push(Channel { name, unit: "".into(), desc: what.into(), scale: None, dim, sparse: false, data });
        if let Some((e, c)) = a.edge.as_ref().and_then(|e| Some((e, raw.curves.iter().find(|c| c.src == *e)?))) {
            let data = samples(&[c]).iter().map(|&(y, v)| (index(y), vec![(v - c.l).rem_euclid(c.r - c.l) / (c.r - c.l) * 360.0])).collect();
            channels.push(Channel { name: format!("{}_AZ", clean(&a.src)), unit: "deg".into(), desc: format!("left edge of image {} ({e}), {:.1} deg wide, track = 0-360", clean(&a.src), (a.xr - a.xl) / (c.xr - c.xl) * 360.0), scale: None, dim: 1, sparse: false, data });
        }
    }
    // image channels are named in the heading of their track, "OBDT .EID [C1380460]"
    for (id, x) in raw.arrays.iter().filter(|a| a.image && anonymous(&a.src)).map(|a| (clean(&a.src), (a.xl.min(a.xr), a.xl.max(a.xr)))) {
        let titles = page.labels.iter().filter(|l| l.base > y0 as f32 - 700.0 && l.base < y0 as f32 && l.text.contains(" .") && l.text.contains('['));
        let title = titles.min_by(|a, b| (a.mid() - x.0).abs().total_cmp(&(b.mid() - x.0).abs()));
        if let (Some(l), Some(n)) = (title, id.split('_').next_back()) {
            let name = format!("{}_{n}", l.text.split_whitespace().next().unwrap_or("IMAGE"));
            for c in channels.iter_mut().filter(|c| c.name == id || c.name == format!("{id}_AZ")) {
                c.name = c.name.replace(&id, &name);
                c.desc = c.desc.replace(&id, &name);
            }
        }
    }
    // tadpoles: the head stands at the dip, the tail points down the dip
    let mut seen: Vec<String> = vec![];
    for cell in own.iter().filter(|c| c.name.contains("Tadpoles")) {
        let what = cell.name.replace("Tadpoles", "").replace("Deg", "").trim().to_string();
        if seen.contains(&what) {
            continue;
        }
        seen.push(what.clone());
        // dip grids may be uneven: every heavy line is an equal part of the scale
        let mid = (y0 + y1) as f32 / 2.0;
        let mut heavy: Vec<f32> = page.down.iter().filter(|r| r.width >= 2.0 && r.from < mid && r.to > mid && r.at > cell.x.0 - 8.0 && r.at < cell.x.1 + 8.0).map(|r| r.at).collect();
        heavy.sort_by(f32::total_cmp);
        heavy.dedup_by(|a, b| (*a - *b).abs() < 3.0);
        if heavy.len() < 3 {
            heavy = vec![cell.x.0, cell.x.1];
        }
        let part = (cell.right - cell.left) / (heavy.len() - 1) as f64;
        let dip = |x: f32| {
            let k = heavy.partition_point(|h| *h <= x).clamp(1, heavy.len() - 1) - 1;
            cell.left + part * (k as f64 + ((x - heavy[k]) / (heavy[k + 1] - heavy[k])) as f64)
        };
        let (mut d, mut z) = (vec![], vec![]);
        for (a, b) in page.tails.iter().filter(|t| within(t.0 .1 as f64) && t.0 .0 > cell.x.0 - 3.0 && t.0 .0 < cell.x.1 + 3.0) {
            d.push((index(a.1 as f64), vec![dip(a.0).max(0.0) as f32]));
            z.push((index(a.1 as f64), vec![(b.0 - a.0).atan2(a.1 - b.1).to_degrees().rem_euclid(360.0).round()]));
        }
        let id: String = what.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
        channels.push(Channel { name: id.clone(), unit: "deg".into(), desc: format!("{what} (tadpoles)"), scale: Some((cell.left, cell.right, false)), dim: 1, sparse: true, data: d });
        channels.push(Channel { name: format!("{id}_AZ"), unit: "deg".into(), desc: format!("{what} azimuth (tadpole tails)"), scale: Some((0.0, 360.0, false)), dim: 1, sparse: true, data: z });
    }
    for c in &mut channels {
        c.data.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    channels.retain(|c| !c.data.is_empty() && c.dim > 0);
    // names must differ
    for i in 0..channels.len() {
        let base = channels[i].name.clone();
        let mut n = 2;
        while channels[..i].iter().any(|c| c.name == channels[i].name) {
            channels[i].name = format!("{base}_{n}");
            n += 1;
        }
    }
    // pictures in the log's heading are no data
    let drawn = |c: &Channel| !c.name.starts_with("Img");
    (channels.iter().any(drawn)).then(|| Section { name: String::new(), unit, y: (y0 as f32, y1 as f32), channels })
}
