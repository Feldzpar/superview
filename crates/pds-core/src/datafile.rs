//! Writes extracted log data as CSV, PRN, LAS 2.0, LAS 3.0 and DLIS (RP 66 V1).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use crate::data::{Channel, LogData, Section};

pub const NULL: f64 = -999.25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataFormat {
    Csv,
    Prn,
    Las2,
    Las3,
    Dlis,
}

impl DataFormat {
    pub const ALL: [DataFormat; 5] = [DataFormat::Csv, DataFormat::Prn, DataFormat::Las2, DataFormat::Las3, DataFormat::Dlis];
    pub fn label(self) -> &'static str {
        match self {
            DataFormat::Csv => "CSV",
            DataFormat::Prn => "PRN",
            DataFormat::Las2 => "LAS 2.0",
            DataFormat::Las3 => "LAS 3.0",
            DataFormat::Dlis => "DLIS",
        }
    }
    pub fn ext(self) -> &'static str {
        match self {
            DataFormat::Csv => "csv",
            DataFormat::Prn => "prn",
            DataFormat::Las2 | DataFormat::Las3 => "las",
            DataFormat::Dlis => "dlis",
        }
    }
}

/// What becomes of arrays and images in tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrays {
    /// A column for every element.
    All,
    /// One column with their average.
    Mean,
    Skip,
}

/// Headings of a CSV table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heading {
    /// "GR (GAPI)" in one row.
    Joined,
    /// Names in one row, units in the next.
    Rows,
    Names,
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub format: DataFormat,
    /// One section of the log, or all of them.
    pub section: Option<usize>,
    /// Channels left out, by name.
    pub skip: BTreeSet<String>,
    /// Index range; None = all of it.
    pub range: Option<(f64, f64)>,
    /// Step of the rows; None = the log's own. DLIS keeps every channel's own sampling.
    pub step: Option<f64>,
    /// Depths in "m" or "ft"; None = as printed on the log. `range` and `step` are in this unit.
    pub unit: Option<&'static str>,
    /// New names and units of channels, by their old names.
    pub rename: BTreeMap<String, (String, String)>,
    pub null: f64,
    /// Digits after the point; None = six significant digits.
    pub decimals: Option<usize>,
    /// The nearest sample instead of a straight line between two of them.
    pub nearest: bool,
    /// Deepest first.
    pub reverse: bool,
    pub arrays: Arrays,
    /// CSV only.
    pub sep: char,
    pub heading: Heading,
}

impl Request {
    pub fn new(format: DataFormat) -> Request {
        Request {
            format,
            section: None,
            skip: BTreeSet::new(),
            range: None,
            step: None,
            unit: None,
            rename: BTreeMap::new(),
            null: NULL,
            decimals: None,
            nearest: false,
            reverse: false,
            arrays: Arrays::All,
            sep: ',',
            heading: Heading::Joined,
        }
    }
}

/// How many `to` one `from` is, for depths.
pub fn depth_factor(from: &str, to: Option<&str>) -> f64 {
    match (from, to) {
        ("m", Some("ft")) => 1.0 / 0.3048,
        ("ft", Some("m")) => 0.3048,
        _ => 1.0,
    }
}

/// A section the way the request wants it: channels, names, units and arrays.
fn prepare(s: &Section, req: &Request) -> Section {
    let k = depth_factor(&s.unit, req.unit);
    let table = req.format != DataFormat::Dlis;
    let mut out = Section { name: s.name.clone(), unit: if k == 1.0 { s.unit.clone() } else { req.unit.unwrap_or("").into() }, y: s.y, channels: vec![] };
    for c in &s.channels {
        if req.skip.contains(&c.name) || (table && c.dim > 1 && req.arrays == Arrays::Skip) {
            continue;
        }
        let mut c = c.clone();
        if let Some((n, u)) = req.rename.get(&c.name) {
            (c.name, c.unit) = (n.clone(), u.clone());
        }
        if table && c.dim > 1 && req.arrays == Arrays::Mean {
            c.dim = 1;
            for d in &mut c.data {
                let v: Vec<f32> = d.1.iter().copied().filter(|v| v.is_finite()).collect();
                d.1 = vec![if v.is_empty() { f32::NAN } else { v.iter().sum::<f32>() / v.len() as f32 }];
            }
        }
        if k != 1.0 {
            c.data.iter_mut().for_each(|d| d.0 *= k);
        }
        out.channels.push(c);
    }
    out
}

/// The table a request gives, ready to show or copy.
pub struct Preview {
    table: Table,
    /// Name, unit, channel and element of every column after the index.
    cols: Vec<(String, String, usize, usize)>,
    null: f64,
    decimals: Option<usize>,
}

impl Preview {
    /// The first section asked for.
    pub fn new(log: &LogData, req: &Request) -> Option<Preview> {
        let table = Table::new(prepare(log.sections.get(req.section.unwrap_or(0))?, req), req);
        Some(Preview { cols: table.columns(), table, null: req.null, decimals: req.decimals })
    }
    pub fn rows(&self) -> usize {
        self.table.rows.len()
    }
    /// With the index.
    pub fn columns(&self) -> usize {
        self.cols.len() + 1
    }
    /// Name and unit of a column.
    pub fn head(&self, c: usize) -> (&str, &str) {
        match c.checked_sub(1).and_then(|c| self.cols.get(c)) {
            Some(c) => (&c.0, &c.1),
            None => (self.table.section.index_name(), &self.table.section.unit),
        }
    }
    pub fn cell(&self, r: usize, c: usize) -> String {
        let Some((x, v)) = self.table.rows.get(r) else { return String::new() };
        match c.checked_sub(1).and_then(|c| self.cols.get(c)) {
            Some(c) => value(&v[c.2], c.3).map(|v| num(v, self.decimals)).unwrap_or_else(|| num(self.null, None)),
            None => format!("{x:.4}"),
        }
    }
}

/// The files of a request: what to add to the file name, and the contents.
pub fn write(log: &LogData, req: &Request) -> Vec<(String, Vec<u8>)> {
    let pick: Vec<usize> = match req.section {
        Some(i) => vec![i],
        None => (0..log.sections.len()).collect(),
    };
    let pick: Vec<Section> = pick.into_iter().filter_map(|i| log.sections.get(i)).map(|s| prepare(s, req)).collect();
    if req.format == DataFormat::Dlis {
        return vec![(String::new(), dlis(log, &pick.iter().collect::<Vec<_>>(), req))];
    }
    let (mut out, many) = (vec![], pick.len() > 1);
    for s in pick {
        let t = Table::new(s, req);
        if t.rows.is_empty() {
            continue;
        }
        let text = match req.format {
            DataFormat::Csv => csv(&t, req),
            DataFormat::Prn => grid(&t, true, req),
            DataFormat::Las2 => las2(log, &t, req),
            _ => las3(log, &t, req),
        };
        let name: String = t.section.name.chars().map(|c| if c.is_alphanumeric() || "-_".contains(c) { c } else { '_' }).collect();
        out.push((if many { format!("_{name}") } else { String::new() }, text.into_bytes()));
    }
    out
}

// --- tables -----------------------------------------------------------------------------------

struct Table {
    section: Section,
    step: f64,
    rows: Vec<(f64, Vec<Option<Vec<f32>>>)>,
}

impl Table {
    fn new(section: Section, req: &Request) -> Table {
        let channels = &section.channels;
        let mut step = req.step.filter(|s| *s > 0.0).unwrap_or_else(|| section.step());
        let mut r = section.range();
        if let Some((a, b)) = req.range {
            r = (r.0.max(a.min(b)), r.1.min(a.max(b)));
        }
        let gaps: Vec<f64> = channels.iter().map(|c| c.spacing().max(1e-9)).collect();
        let mut rows = vec![];
        let (a, b) = ((r.0 / step - 0.01).ceil() as i64, (r.1 / step + 0.01).floor() as i64);
        for i in a..=b {
            let x = i as f64 * step;
            let get = |(c, g): (&Channel, &f64)| if req.nearest { c.nearest(x, step, *g) } else { c.value(x, step, *g) };
            let v: Vec<_> = channels.iter().zip(&gaps).map(get).collect();
            if v.iter().any(|v| v.is_some()) || !rows.is_empty() {
                rows.push((x, v));
            }
        }
        while rows.last().is_some_and(|r| r.1.iter().all(|v| v.is_none())) {
            rows.pop();
        }
        if req.reverse {
            rows.reverse();
            step = -step;
        }
        Table { section, step, rows }
    }

    /// Every column: name, unit, channel and element.
    fn columns(&self) -> Vec<(String, String, usize, usize)> {
        let mut out = vec![];
        for (i, c) in self.section.channels.iter().enumerate() {
            for e in 0..c.dim {
                let name = if c.dim > 1 { format!("{}[{}]", mnemonic(&c.name), e + 1) } else { mnemonic(&c.name) };
                out.push((name, unit(&c.unit), i, e));
            }
        }
        out
    }
}

/// A name without characters that data files use themselves.
fn mnemonic(s: &str) -> String {
    let s: String = s.trim().chars().map(|c| if c.is_ascii_alphanumeric() || "_-".contains(c) { c } else { '_' }).collect();
    if s.is_empty() { "CURVE".into() } else { s }
}

fn unit(s: &str) -> String {
    let s = s.trim();
    if s.chars().all(|c| c == '-') { String::new() } else { s.replace(' ', "") }
}

/// Six significant digits are more than a plotted curve holds.
fn num(v: f64, decimals: Option<usize>) -> String {
    if let (Some(d), true) = (decimals, v.is_finite()) {
        let s = format!("{v:.d$}");
        return if s.trim_start_matches('-').chars().all(|c| "0.".contains(c)) { s.trim_start_matches('-').into() } else { s };
    }
    if v == 0.0 || !v.is_finite() {
        return "0".into();
    }
    let digits = (5 - v.abs().log10().floor() as i32).clamp(0, 9) as usize;
    let s = format!("{v:.digits$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if s == "-0" { "0".into() } else { s }
}

fn value(v: &Option<Vec<f32>>, e: usize) -> Option<f64> {
    v.as_ref().and_then(|v| v.get(e)).map(|v| *v as f64).filter(|v| v.is_finite())
}

/// A cell of a data file.
fn cell(v: Option<f64>, req: &Request) -> String {
    v.map(|v| num(v, req.decimals)).unwrap_or_else(|| num(req.null, None))
}

fn csv(t: &Table, req: &Request) -> String {
    let cols = t.columns();
    let names = std::iter::once((t.section.index_name().to_string(), t.section.unit.clone())).chain(cols.iter().map(|c| (c.0.clone(), c.1.clone())));
    let sep = req.sep.to_string();
    // units such as "a,b" would look like two cells
    let quote = |s: String| if s.contains(req.sep) { format!("\"{s}\"") } else { s };
    let line = |v: Vec<String>| v.into_iter().map(quote).collect::<Vec<_>>().join(&sep) + "\r\n";
    let mut s = match req.heading {
        Heading::None => String::new(),
        Heading::Names => line(names.map(|n| n.0).collect()),
        Heading::Rows => {
            let (a, b): (Vec<_>, Vec<_>) = names.unzip();
            line(a) + &line(b)
        }
        Heading::Joined => line(names.map(|(n, u)| if u.is_empty() { n } else { format!("{n} ({u})") }).collect()),
    };
    for (x, v) in &t.rows {
        let _ = write!(s, "{x:.4}");
        for c in &cols {
            s.push(req.sep);
            if let Some(v) = value(&v[c.2], c.3) {
                s.push_str(&num(v, req.decimals));
            }
        }
        s.push_str("\r\n");
    }
    s
}

/// Columns of equal width, wide enough for their names.
fn grid(t: &Table, names: bool, req: &Request) -> String {
    let cols = t.columns();
    let w: Vec<usize> = cols.iter().map(|c| if names { c.0.len().max(c.1.len()).max(11) } else { 11 }).collect();
    let mut s = String::new();
    if names {
        let _ = write!(s, "{:>11}", t.section.index_name());
        cols.iter().zip(&w).for_each(|(c, w)| s.push_str(&format!(" {:>w$}", c.0)));
        let _ = write!(s, "\r\n{:>11}", if t.section.unit.is_empty() { "-" } else { &t.section.unit });
        cols.iter().zip(&w).for_each(|(c, w)| s.push_str(&format!(" {:>w$}", if c.1.is_empty() { "-" } else { &c.1 })));
        s.push_str("\r\n");
    }
    for (x, v) in &t.rows {
        let _ = write!(s, "{x:>11.4}");
        for (c, w) in cols.iter().zip(&w) {
            let _ = write!(s, " {:>w$}", cell(value(&v[c.2], c.3), req));
        }
        s.push_str("\r\n");
    }
    s
}

fn info<'a>(log: &'a LogData, key: &str) -> &'a str {
    log.info.iter().find(|i| i.0 == key).map(|i| i.1.trim()).unwrap_or("")
}

/// PDS files come from Schlumberger, unless they say otherwise.
fn service(log: &LogData) -> &str {
    log.info.iter().find(|i| i.0 == "SRVC").map(|i| i.1.trim()).unwrap_or("Schlumberger")
}

/// Headings of the ~Well section: mnemonic, unit, value, description, LAS 3.0 format.
fn well(log: &LogData, t: &Table, null: f64) -> Vec<(&'static str, String, String, &'static str, &'static str)> {
    let u = t.section.unit.clone();
    let at = |x: f64| format!("{x:.4}");
    let (a, b) = (t.rows[0].0, t.rows[t.rows.len() - 1].0);
    let text = |k: &'static str, v: &str, d: &'static str| (k, String::new(), v.to_string(), d, "{S}");
    vec![
        ("STRT", u.clone(), at(a), "START INDEX", "{F}"),
        ("STOP", u.clone(), at(b), "STOP INDEX", "{F}"),
        ("STEP", u, at(t.step), "STEP", "{F}"),
        ("NULL", String::new(), null.to_string(), "NULL VALUE", "{F}"),
        text("COMP", info(log, "CN"), "COMPANY"),
        text("WELL", info(log, "WN"), "WELL"),
        text("FLD", info(log, "FN"), "FIELD"),
        text("LOC", info(log, "LOC"), "LOCATION"),
        text("PROV", info(log, "PROV"), "PROVINCE"),
        text("CTRY", info(log, "NATI"), "COUNTRY"),
        text("SRVC", service(log), "SERVICE COMPANY"),
        text("DATE", info(log, "DATE"), "LOG DATE"),
        text("UWI", info(log, "UWID"), "UNIQUE WELL ID"),
    ]
}

fn about(t: &Table) -> Vec<String> {
    let mut v = vec![
        format!("Section: {}", t.section.name),
        "Values were read back from a plotted log (PDS) by Superview.".to_string(),
        "A value is as fine as the plot: 1/200 inch across the track.".to_string(),
    ];
    if t.section.channels.iter().any(|c| c.scale.is_none() && c.dim == 1) {
        v.push("Curves described as having no scale are fractions of the track width.".to_string());
    }
    v
}

fn las2(log: &LogData, t: &Table, req: &Request) -> String {
    let mut s = String::from("~Version Information\r\n VERS.                 2.0 : CWLS LOG ASCII STANDARD - VERSION 2.0\r\n WRAP.                  NO : ONE LINE PER DEPTH STEP\r\n~Well Information\r\n");
    for (k, u, v, d, _) in well(log, t, req.null) {
        let _ = write!(s, " {k:<4}.{u:<4} {v:>20} : {d}\r\n");
    }
    s.push_str("~Curve Information\r\n");
    let _ = write!(s, " {:<16}.{:<8}  : {}\r\n", t.section.index_name(), t.section.unit, "INDEX");
    for (n, u, i, _) in t.columns() {
        let n = n.replace('[', "_").replace(']', "");
        let _ = write!(s, " {n:<16}.{u:<8}  : {}\r\n", plain(&t.section.channels[i].desc));
    }
    s.push_str("~Other Information\r\n");
    about(t).iter().for_each(|l| s.push_str(&format!(" {l}\r\n")));
    s.push_str("~ASCII Log Data\r\n");
    s + &grid(t, false, req)
}

/// Descriptions may not hold the signs that separate the parts of a line.
fn plain(s: &str) -> String {
    s.chars().map(|c| if "{}|:~\r\n".contains(c) { ' ' } else { c }).collect()
}

fn las3(log: &LogData, t: &Table, req: &Request) -> String {
    let mut s = String::from("~Version\r\n VERS.          3.0 : CWLS LOG ASCII STANDARD -VERSION 3.0\r\n WRAP.           NO : ONE LINE PER DEPTH STEP\r\n DLM .        COMMA : DELIMITING CHARACTER BETWEEN DATA COLUMNS\r\n~Well\r\n");
    for (k, u, v, d, f) in well(log, t, req.null) {
        let _ = write!(s, " {k:<4}.{u:<4} {v:>20} : {d} {f}\r\n");
    }
    s.push_str("~Log_Parameter\r\n");
    for (i, l) in about(t).iter().enumerate() {
        let _ = write!(s, " NOTE{}.  {} : REMARK {{S}}\r\n", i + 1, plain(l));
    }
    s.push_str("~Log_Definition\r\n");
    let _ = write!(s, " {:<16}.{:<8}  : {} {{F}}\r\n", t.section.index_name(), t.section.unit, "INDEX");
    for (n, u, i, _) in t.columns() {
        let f = if t.section.channels[i].dim > 1 { "{AF}" } else { "{F}" };
        let _ = write!(s, " {n:<16}.{u:<8}  : {} {f}\r\n", plain(&t.section.channels[i].desc));
    }
    s.push_str("~Log_Data | Log_Definition\r\n");
    let cols = t.columns();
    for (x, v) in &t.rows {
        let _ = write!(s, "{x:.4}");
        for c in &cols {
            s.push(',');
            s.push_str(&cell(value(&v[c.2], c.3), req));
        }
        s.push_str("\r\n");
    }
    s
}

// --- DLIS -------------------------------------------------------------------------------------

/// Largest visible record.
const VISIBLE: usize = 8192;

struct Tape {
    out: Vec<u8>,
    /// The visible record being filled, with its 4-byte heading.
    vr: Vec<u8>,
}

impl Tape {
    fn flush(&mut self) {
        if self.vr.len() > 4 {
            let n = (self.vr.len() as u16).to_be_bytes();
            self.vr[..2].copy_from_slice(&n);
            self.out.append(&mut self.vr);
            self.vr = vec![0, 0, 0xff, 1];
        }
    }

    /// One logical record, cut into segments that fit the visible records.
    fn record(&mut self, kind: u8, explicit: bool, body: &[u8]) {
        let (mut rest, mut first) = (body, true);
        loop {
            let room = VISIBLE - self.vr.len();
            if room < 32 {
                self.flush();
                continue;
            }
            let last = rest.len() <= room - 4;
            let take = if last { rest.len() } else { room - 4 };
            // segments have an even length of at least 16
            let total = (take + 4).max(16).next_multiple_of(2);
            let pad = total - take - 4;
            let flags = (explicit as u8) << 7 | (!first as u8) << 6 | (!last as u8) << 5 | (pad > 0) as u8;
            self.vr.extend((total as u16).to_be_bytes());
            self.vr.extend([flags, kind]);
            self.vr.extend(&rest[..take]);
            self.vr.extend((1..=pad).map(|i| i as u8));
            rest = &rest[take..];
            first = false;
            if last {
                return;
            }
        }
    }
}

fn uvari(v: u32) -> Vec<u8> {
    match v {
        0..=0x7f => vec![v as u8],
        0x80..=0x3fff => (v as u16 | 0x8000).to_be_bytes().to_vec(),
        _ => (v | 0xc000_0000).to_be_bytes().to_vec(),
    }
}

fn ident(s: &str) -> Vec<u8> {
    let b: Vec<u8> = s.bytes().filter(|b| (32..127).contains(b)).take(255).collect();
    [vec![b.len() as u8], b].concat()
}

/// A name within the file: origin 1, copy number, identifier.
fn obname(copy: u8, s: &str) -> Vec<u8> {
    [vec![1, copy], ident(s)].concat()
}

/// A value as an attribute of an object.
enum V {
    None,
    /// Units, representation code, values.
    Some(&'static str, u8, Vec<Vec<u8>>),
}

const DOUBLE: u8 = 7;

fn text(s: &str) -> V {
    let b: Vec<u8> = s.chars().map(|c| if c.is_ascii() { c as u8 } else { b'?' }).collect();
    if b.is_empty() { V::None } else { V::Some("", 20, vec![[uvari(b.len() as u32), b].concat()]) }
}
fn id(s: &str) -> V {
    V::Some("", 19, vec![ident(s)])
}
fn count(v: u32) -> V {
    V::Some("", 18, vec![uvari(v)])
}
fn double(v: f64, unit: &'static str) -> V {
    V::Some(unit, DOUBLE, vec![v.to_be_bytes().to_vec()])
}

/// A set of objects of one type, all with the same attributes.
fn set(kind: &str, labels: &[&str], objects: &[(Vec<u8>, Vec<V>)]) -> Vec<u8> {
    let mut b = vec![0xf0];
    b.extend(ident(kind));
    for l in labels {
        b.push(0x30);
        b.extend(ident(l));
    }
    for (name, values) in objects {
        b.push(0x70);
        b.extend(name);
        for v in values {
            match v {
                V::None => b.push(0x00),
                V::Some(unit, code, list) => {
                    b.push(0x20 | 0x08 | 0x04 | if unit.is_empty() { 0 } else { 0x02 } | 0x01);
                    b.extend(uvari(list.len() as u32));
                    b.push(*code);
                    if !unit.is_empty() {
                        b.extend(ident(unit));
                    }
                    b.extend(list.concat());
                }
            }
        }
    }
    b
}

/// Channels sampled at the same places.
struct Frame<'a> {
    name: String,
    section: &'a Section,
    channels: Vec<&'a Channel>,
    /// The samples' places, in 1/10000 of the index unit.
    at: BTreeSet<i64>,
    /// Their even spacing, if they have one.
    step: Option<(f64, f64)>,
}

fn key(x: f64) -> i64 {
    (x * 1e4).round() as i64
}

fn frames<'a>(pick: &[&'a Section], req: &Request) -> Vec<Frame<'a>> {
    let mut out: Vec<Frame> = vec![];
    for (n, s) in pick.iter().enumerate() {
        let start = out.len();
        let inside = |x: f64| req.range.is_none_or(|(a, b)| x >= a.min(b) && x <= a.max(b));
        for c in &s.channels {
            let at: BTreeSet<i64> = c.data.iter().filter(|d| inside(d.0)).map(|d| key(d.0)).collect();
            if at.is_empty() {
                continue;
            }
            let step = c.spacing();
            let same = |f: &&mut Frame| {
                let (few, many) = if f.at.len() < at.len() { (&f.at, &at) } else { (&at, &f.at) };
                let shared = few.iter().filter(|k| many.contains(k)).count();
                f.channels[0].sparse == c.sparse && (f.channels[0].spacing() - step).abs() < step * 0.02 && shared * 20 >= few.len() * 19
            };
            match out[start..].iter_mut().find(same) {
                Some(f) => {
                    f.channels.push(c);
                    f.at.extend(at);
                }
                None => out.push(Frame { name: String::new(), section: s, channels: vec![c], at, step: None }),
            }
        }
        for (i, f) in out[start..].iter_mut().enumerate() {
            f.name = format!("{}{}", n + 1, (b'A' + (i % 26) as u8) as char);
            if i >= 26 {
                f.name += &(i / 26).to_string();
            }
            f.step = even(f);
        }
    }
    out
}

/// Samples were moved to whole rows of the page; find the even grid they came from.
fn even(f: &Frame) -> Option<(f64, f64)> {
    let step = f.channels[0].spacing();
    if f.channels[0].sparse || f.at.len() < 3 || step <= 0.0 {
        return None;
    }
    let x: Vec<f64> = f.at.iter().map(|k| *k as f64 / 1e4).collect();
    let k = |v: f64, base: f64| ((v - base) / step).round();
    // the grid starts at a multiple of the step, unless that is too far off
    let mut off: Vec<f64> = x.iter().map(|v| v - (v / step).round() * step).collect();
    off.sort_by(f64::total_cmp);
    let mid = off[off.len() / 2];
    for base in [0.0, mid] {
        let far = x.iter().filter(|v| (*v - base - k(**v, base) * step).abs() > step * 0.45).count();
        let twice = x.windows(2).any(|w| k(w[0], base) == k(w[1], base));
        let drift = (mid - base).abs() > step * 0.08;
        if far == 0 && !twice && !drift {
            return Some((base, step));
        }
    }
    None
}

/// The unit's usual spelling in DLIS files.
fn dlis_unit(u: &str) -> &'static str {
    const KNOWN: [(&str, &str); 24] = [
        ("GAPI", "gAPI"), ("OHMM", "ohm.m"), ("OHM.M", "ohm.m"), ("G/C3", "g/cm3"), ("G/CM3", "g/cm3"), ("V/V", "m3/m3"), ("M3/M3", "m3/m3"),
        ("IN", "in"), ("LBF", "lbf"), ("MD", "mD"), ("MS", "ms"), ("US", "us"), ("DEGF", "degF"), ("DEGC", "degC"), ("DEG", "deg"),
        ("PSIA", "psia"), ("PSIG", "psig"), ("RPM", "rpm"), ("V", "V"), ("MV", "mV"), ("MA", "mA"), ("KHZ", "kHz"), ("US/F", "us/ft"), ("B/E", "b/elec"),
    ];
    KNOWN.iter().find(|k| k.0.eq_ignore_ascii_case(u.trim())).map(|k| k.1).unwrap_or("")
}

fn dlis(log: &LogData, pick: &[&Section], req: &Request) -> Vec<u8> {
    let well = info(log, "WN");
    let label = format!("{:<60}", format!("Superview {well}").chars().filter(|c| c.is_ascii()).take(60).collect::<String>());
    let mut t = Tape { out: format!("{:>4}V1.00RECORD{VISIBLE:>5}{label}", 1).into_bytes(), vr: vec![0, 0, 0xff, 1] };

    // the file header has its own fixed layout
    let mut h = vec![0xf0];
    h.extend(ident("FILE-HEADER"));
    for l in ["SEQUENCE-NUMBER", "ID"] {
        h.push(0x34);
        h.extend(ident(l));
        h.push(20);
    }
    h.push(0x70);
    h.extend(obname(0, "0"));
    h.push(0x21);
    h.extend([vec![10], format!("{:>10}", 1).into_bytes()].concat());
    h.push(0x21);
    h.extend([vec![65], format!("{:<65}", label.trim()).into_bytes()].concat());
    t.record(0, true, &h);

    let origin = [
        ("FILE-ID", text(label.trim())),
        ("FILE-SET-NUMBER", count(1)),
        ("FILE-NUMBER", count(1)),
        ("FILE-TYPE", id("PLAYBACK")),
        ("PRODUCT", text("Superview")),
        ("PROGRAMS", text("Superview: read back from a plotted log (PDS)")),
        ("WELL-NAME", text(well)),
        ("FIELD-NAME", text(info(log, "FN"))),
        ("PRODUCER-CODE", V::Some("", 16, vec![vec![1, 0xb8]])),
        ("PRODUCER-NAME", text(service(log))),
        ("COMPANY", text(info(log, "CN"))),
    ];
    let (names, values): (Vec<&str>, Vec<V>) = origin.into_iter().unzip();
    t.record(1, true, &set("ORIGIN", &names, &[(obname(0, "DEFINING_ORIGIN"), values)]));

    let frames = frames(pick, req);
    let mut channels = vec![];
    let mut sets = vec![];
    let mut used: Vec<String> = vec![];
    for f in &frames {
        let u: &'static str = match f.section.unit.as_str() {
            "m" => "m",
            "ft" => "ft",
            "s" => "s",
            _ => "in",
        };
        // equal names are told apart by their copy number
        let mut name = |n: &str| {
            used.push(n.to_string());
            obname((used.iter().filter(|u| *u == n).count() - 1).min(255) as u8, n)
        };
        let index = name(f.section.index_name());
        let one = || count(1);
        channels.push((index.clone(), vec![text("Index"), V::Some("", 15, vec![vec![DOUBLE]]), V::Some("", 27, vec![ident(u)]), one(), one()]));
        let mut list = vec![index];
        for c in &f.channels {
            let n = name(&mnemonic(&c.name));
            let unit = match dlis_unit(&c.unit) {
                "" => V::None,
                u => V::Some("", 27, vec![ident(u)]),
            };
            channels.push((n.clone(), vec![text(&c.desc), V::Some("", 15, vec![vec![2]]), unit, count(c.dim as u32), count(c.dim as u32)]));
            list.push(n);
        }
        let rows: Vec<f64> = rows(f).into_iter().map(|r| r.0).collect();
        let kind = match u {
            "m" | "ft" => "BOREHOLE-DEPTH",
            _ => "NON-STANDARD",
        };
        let step = f.step.map(|s| double(s.1, u)).unwrap_or(V::None);
        sets.push((obname(0, &f.name), vec![text(&f.section.name), V::Some("", 23, list), id(kind), id("INCREASING"), step, double(rows[0], u), double(rows[rows.len() - 1], u)]));
    }
    t.record(3, true, &set("CHANNEL", &["LONG-NAME", "REPRESENTATION-CODE", "UNITS", "DIMENSION", "ELEMENT-LIMIT"], &channels));
    t.record(4, true, &set("FRAME", &["DESCRIPTION", "CHANNELS", "INDEX-TYPE", "DIRECTION", "SPACING", "INDEX-MIN", "INDEX-MAX"], &sets));

    for f in &frames {
        let name = obname(0, &f.name);
        // where each channel has got to
        let mut pos = vec![0; f.channels.len()];
        for (n, (x, k)) in rows(f).into_iter().enumerate() {
            let mut b = name.clone();
            b.extend(uvari(n as u32 + 1));
            b.extend(x.to_be_bytes());
            for (c, p) in f.channels.iter().zip(&mut pos) {
                while *p < c.data.len() && key(c.data[*p].0) < k {
                    *p += 1;
                }
                let v = c.data.get(*p).filter(|d| key(d.0) == k).map(|d| &d.1);
                for e in 0..c.dim {
                    let v = v.and_then(|v| v.get(e)).copied().filter(|v| v.is_finite()).unwrap_or(req.null as f32);
                    b.extend(v.to_be_bytes());
                }
            }
            t.record(0, false, &b);
        }
    }
    t.flush();
    t.out
}

/// Index value and key of each sample of a frame.
fn rows(f: &Frame) -> Vec<(f64, i64)> {
    let place = |k: i64| {
        let x = k as f64 / 1e4;
        f.step.map(|(b, s)| b + ((x - b) / s).round() * s).unwrap_or(x)
    };
    f.at.iter().map(|k| (place(*k), *k)).collect()
}
