//! Reads log data from LAS 1.2, 2 and 3, DLIS (RP 66 V1), CSV, other text tables, and PDS files.

use std::collections::HashMap;

use crate::data::{Channel, LogData, Section};
use crate::font::FontLibrary;

/// Data of any kind of file; what it is shows in its first bytes.
pub fn read(bytes: &[u8], fonts: &mut FontLibrary) -> Result<LogData, String> {
    let untaped;
    let bytes = match untape(bytes) {
        Some(b) => {
            untaped = b;
            &untaped[..]
        }
        None => bytes,
    };
    let mut log = if bytes.get(4..9) == Some(b"V1.00") {
        dlis(bytes)?
    } else if bytes.iter().take(400).filter(|b| **b < 9).count() > 4 {
        let (scene, raw) = crate::load_raw(bytes, fonts).map_err(|e| format!("not a data file this program knows ({e})"))?;
        crate::data::extract(&scene, &raw)
    } else {
        let text = match std::str::from_utf8(bytes) {
            Ok(s) => s.trim_start_matches('\u{feff}').to_string(),
            Err(_) => bytes.iter().map(|b| *b as char).collect(),
        };
        let first = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or_default();
        if first.starts_with('~') { las(&text)? } else { table(&text)? }
    };
    log.sections.iter_mut().for_each(pads);
    match log.sections.iter().any(|s| s.channels.iter().any(|c| !c.data.is_empty())) {
        true => Ok(log),
        false => Err("the file has no data".into()),
    }
}

/// Unit of an index, and how many of it make one of the file's.
fn index_unit(u: &str) -> (&'static str, f64) {
    let u = u.trim().trim_matches(['(', ')', '[', ']']).to_lowercase();
    let (k, name) = match u.split_once(' ') {
        Some((k, n)) if k.parse::<f64>().is_ok() => (k.parse().unwrap_or(1.0), n.trim().to_string()),
        _ => (1.0, u.clone()),
    };
    match name.as_str() {
        "f" | "ft" | "feet" | "foot" | "ftus" | "usft" => ("ft", k),
        "in" | "inch" | "inches" => ("ft", k / 12.0),
        "cm" => ("m", k / 100.0),
        "mm" => ("m", k / 1000.0),
        "s" | "sec" | "seconds" => ("s", k),
        "ms" | "msec" => ("s", k / 1000.0),
        "min" | "minutes" => ("s", k * 60.0),
        "h" | "hr" | "hours" => ("s", k * 3600.0),
        _ => ("m", k),
    }
}

struct Column {
    name: String,
    unit: String,
    desc: String,
    dim: usize,
}

impl Column {
    fn new(name: &str, unit: &str, desc: &str) -> Column {
        Column { name: name.trim().into(), unit: unit.trim().trim_matches('-').into(), desc: desc.trim().into(), dim: 1 }
    }
}

fn missing(v: f64, null: f64) -> bool {
    !v.is_finite() || v == null || (v - null).abs() < 1e-6 * null.abs() || v == -999.25 || v == -9999.0 || v == -999.0
}

/// A section from columns of values, the first of which is the index.
fn section(name: String, mut cols: Vec<Column>, rows: Vec<Vec<f32>>, index: Vec<f64>, null: f64) -> Section {
    let (unit, k) = cols.first().map(|c| index_unit(&c.unit)).unwrap_or(("m", 1.0));
    if !cols.is_empty() {
        cols.remove(0);
    }
    let mut order: Vec<usize> = (0..rows.len().min(index.len())).filter(|i| !missing(index[*i], null)).collect();
    order.sort_by(|a, b| index[*a].total_cmp(&index[*b]));
    order.dedup_by(|a, b| index[*a] == index[*b]);
    let mut channels: Vec<Channel> = vec![];
    let mut at = 0;
    for c in cols {
        let data: Vec<(f64, Vec<f32>)> = order
            .iter()
            .filter_map(|i| {
                let v: Vec<f32> = rows[*i].get(at..at + c.dim)?.iter().map(|v| if missing(*v as f64, null) { f32::NAN } else { *v }).collect();
                v.iter().any(|v| v.is_finite()).then_some((index[*i] * k, v))
            })
            .collect();
        at += c.dim;
        if data.is_empty() || c.name.is_empty() {
            continue;
        }
        let (mut name, mut n) = (c.name.clone(), 2);
        while channels.iter().any(|o| o.name == name) {
            name = format!("{}_{n}", c.name);
            n += 1;
        }
        // readings here and there are dips or stations, not a curve
        let sparse = data.len() * 5 < order.len();
        channels.push(Channel { name, unit: c.unit, desc: c.desc, scale: None, dim: c.dim, sparse, data });
    }
    Section { name, unit: unit.into(), y: (0.0, 0.0), channels }
}

/// Images of pads that move around the hole (NAME_1, NAME_2... with their azimuths in NAME_1_AZ...),
/// together in one image of the whole hole: NAME.
pub fn pads(s: &mut Section) {
    const CELLS: usize = 180;
    let mut made: Vec<Channel> = vec![];
    for c in s.channels.iter().filter(|c| c.dim > 1 && !c.data.is_empty()) {
        let Some((base, _)) = c.name.rsplit_once('_').filter(|n| n.1.parse::<u32>().is_ok()) else { continue };
        let Some(az) = s.channels.iter().find(|a| a.dim == 1 && !a.data.is_empty() && a.name.strip_suffix("_AZ") == Some(&c.name)) else { continue };
        if s.channels.iter().any(|o| o.name == base) {
            continue;
        }
        let wide = az.desc.split(" deg wide").next().and_then(|t| t.rsplit(' ').next()).and_then(|t| t.parse().ok()).unwrap_or(20.0f64);
        let i = made.iter().position(|m| m.name == base).unwrap_or_else(|| {
            let data = c.data.iter().map(|d| (d.0, vec![f32::NAN; CELLS])).collect();
            made.push(Channel { name: base.into(), unit: c.unit.clone(), desc: c.desc.replace("image", "image of the whole hole:"), scale: None, dim: CELLS, sparse: false, data });
            made.len() - 1
        });
        let (rows, near) = (&mut made[i].data, c.spacing().max(1e-6) * 0.6);
        let (mut r, mut a) = (0, 0);
        for (x, v) in &c.data {
            while r + 1 < rows.len() && (rows[r + 1].0 - x).abs() <= (rows[r].0 - x).abs() {
                r += 1;
            }
            while a + 1 < az.data.len() && (az.data[a + 1].0 - x).abs() <= (az.data[a].0 - x).abs() {
                a += 1;
            }
            let at = az.data[a].1[0] as f64;
            if (rows[r].0 - x).abs() > near || !at.is_finite() {
                continue;
            }
            let k = CELLS as f64 / 360.0;
            let (first, n) = ((at * k).round() as i64, (wide * k).round().max(1.0) as usize);
            for j in 0..n {
                if let Some(v) = v.get(j * c.dim / n).filter(|v| v.is_finite()) {
                    rows[r].1[(first + j as i64).rem_euclid(CELLS as i64) as usize] = *v;
                }
            }
        }
    }
    s.channels.splice(0..0, made);
}

/// Columns NAME[1], NAME[2]... (or NAME_1, NAME_2...) are one array.
fn arrays(cols: Vec<Column>) -> Vec<Column> {
    let part = |n: &str| -> Option<(String, usize, bool)> {
        if let Some((a, b)) = n.strip_suffix(']').and_then(|n| n.rsplit_once('[')) {
            return Some((a.trim().into(), b.trim().parse().ok()?, true));
        }
        let (a, b) = n.rsplit_once('_')?;
        Some((a.into(), b.parse().ok()?, false))
    };
    let mut out: Vec<Column> = vec![];
    let mut i = 0;
    while i < cols.len() {
        let mut n = 1;
        if let Some((name, first, sure)) = part(&cols[i].name).filter(|p| i > 0 && p.1 <= 1) {
            while cols.get(i + n).and_then(|c| part(&c.name)).is_some_and(|p| p.0 == name && p.1 == first + n && cols[i + n].unit == cols[i].unit) {
                n += 1;
            }
            if n >= if sure || cols[i].desc.starts_with("image colour") { 2 } else { 4 } {
                out.push(Column { dim: n, ..Column::new(&name, &cols[i].unit, &cols[i].desc) });
                i += n;
                continue;
            }
            n = 1;
        }
        out.push(Column::new(&cols[i].name, &cols[i].unit, &cols[i].desc));
        i += n;
    }
    out
}

/// Names of well information, in LAS files and in logs.
const INFO: [(&str, &str); 24] = [
    ("COMP", "CN"), ("COMPANY", "CN"), ("WELL", "WN"), ("WELL-NAME", "WN"), ("FLD", "FN"), ("FIELD", "FN"), ("FIELD-NAME", "FN"), ("STAT", "PROV"), ("STATE", "PROV"), ("CTRY", "NATI"), ("COUNTRY", "NATI"),
    ("API", "APIN"), ("UWI", "UWID"), ("KB", "EKB"), ("EKB", "EKB"), ("GL", "EGL"), ("DF", "EDF"), ("LAT", "LATI"), ("LON", "LONG"), ("PD", "PDAT"), ("LMF", "LMF"), ("DMF", "DMF"), ("MD", "DEVI"), ("SERVICE-COMPANY", "SRVC"),
];

fn note(info: &mut Vec<(String, String)>, key: &str, value: &str) {
    let key = INFO.iter().find(|i| i.0 == key.to_uppercase()).map(|i| i.1.to_string()).unwrap_or(key.to_uppercase());
    let value = value.trim();
    if !value.is_empty() && !missing(value.parse().unwrap_or(0.0), -999.25) && !info.iter().any(|i| i.0 == key) {
        info.push((key, value.into()));
    }
}

// --- LAS --------------------------------------------------------------------------------------

fn las(text: &str) -> Result<LogData, String> {
    #[derive(PartialEq, Clone, Copy)]
    enum At {
        Version,
        Well,
        Info,
        Columns,
        Data,
        Other,
    }
    let mut log = LogData::default();
    let (mut at, mut wrap, mut null, mut delim) = (At::Other, false, -999.25, None);
    let mut cols: Vec<Column> = vec![];
    let mut name = String::new();
    let mut index_u = String::new();
    let (mut rows, mut index): (Vec<Vec<f32>>, Vec<f64>) = (vec![], vec![]);
    // values of a row spread over several lines
    let mut open: Vec<f64> = vec![];
    let finish = |log: &mut LogData, name: &str, cols: &mut Vec<Column>, rows: &mut Vec<Vec<f32>>, index: &mut Vec<f64>, u: &str, null: f64| {
        if !rows.is_empty() {
            let mut c = arrays(std::mem::take(cols));
            if c.first().is_some_and(|c| c.unit.is_empty()) {
                c[0].unit = u.into();
            }
            log.sections.push(section(name.into(), c, std::mem::take(rows), std::mem::take(index), null));
        }
    };
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some(h) = t.strip_prefix('~') {
            let up = h.split('|').next().unwrap_or("").trim().to_uppercase();
            if !up.contains("DATA") || !rows.is_empty() {
                finish(&mut log, &name, &mut cols, &mut rows, &mut index, &index_u, null);
            }
            open.clear();
            let word = up.split_whitespace().next().unwrap_or("");
            at = match up.chars().next() {
                _ if word.contains("_DEFINITION") => At::Columns,
                _ if word.contains("_DATA") => At::Data,
                _ if word.contains("_PARAMETER") => At::Info,
                Some('V') => At::Version,
                Some('W') => At::Well,
                Some('C') => At::Columns,
                Some('P') => At::Info,
                Some('A') => At::Data,
                _ => At::Other,
            };
            if at == At::Columns {
                cols.clear();
            }
            if at == At::Data {
                name = match word.split("_DATA").next() {
                    Some(n) if word.contains("_DATA") && !n.is_empty() => n[..1].to_string() + &n[1..].to_lowercase(),
                    _ => "Log".into(),
                };
                if cols.is_empty() {
                    cols = h.split_whitespace().skip(1).map(|c| Column::new(c, "", "")).collect();
                }
            }
            continue;
        }
        if at == At::Data {
            let comma = delim.or(t.contains(',').then_some(','));
            let mut v: Vec<f64> = match comma {
                Some(d) => split(t, d).iter().map(|v| number(v, '.')).collect(),
                None => t.split_whitespace().map(|v| number(v, '.')).collect(),
            };
            if wrap {
                open.append(&mut v);
                if open.len() < cols.len() {
                    continue;
                }
                v = std::mem::take(&mut open);
            }
            if let Some((x, v)) = v.split_first() {
                index.push(*x);
                rows.push(v.iter().map(|v| *v as f32).collect());
            }
            continue;
        }
        let Some((mnem, rest)) = t.split_once('.') else { continue };
        let mnem = mnem.trim();
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (unit, rest) = match rest.find(':') {
            Some(c) if c < end => rest.split_at(c),
            _ => rest.split_at(end),
        };
        let (value, desc) = rest.rsplit_once(':').unwrap_or((rest, ""));
        let desc = desc.rsplit_once('{').map(|d| d.0).unwrap_or(desc).trim();
        match at {
            At::Version => match mnem {
                "WRAP" => wrap = value.trim().eq_ignore_ascii_case("yes"),
                "DLM" => delim = match value.trim() { "COMMA" => Some(','), "TAB" => Some('\t'), _ => None },
                _ => {}
            },
            At::Well => match mnem {
                "NULL" => null = value.trim().parse().unwrap_or(null),
                "STRT" => index_u = unit.into(),
                "STOP" | "STEP" => {}
                _ => {
                    // before version 2 the value came after the colon
                    let v = if value.trim().is_empty() || value.trim().eq_ignore_ascii_case(desc) { desc } else { value };
                    let old = value.trim().eq_ignore_ascii_case(mnem) || ["COMPANY", "WELL", "FIELD", "LOCATION", "PROVINCE", "SERVICE COMPANY", "LOG DATE", "UNIQUE WELL ID"].contains(&value.trim());
                    let label = value.trim().is_empty() && desc.chars().all(|c| !c.is_lowercase()) && desc.contains(|c: char| c.is_alphabetic());
                    if old || !label {
                        note(&mut log.info, mnem, if old { desc } else { v });
                    }
                }
            },
            At::Info => note(&mut log.info, mnem, &format!("{} {}", value.trim(), if value.trim().parse::<f64>().is_ok() { unit } else { "" })),
            At::Columns => cols.push(Column::new(mnem, unit, desc)),
            _ => {}
        }
    }
    finish(&mut log, &name, &mut cols, &mut rows, &mut index, &index_u, null);
    Ok(log)
}

fn number(s: &str, point: char) -> f64 {
    let s = s.trim().trim_matches('"');
    if point == ',' { s.replace(',', ".").parse().unwrap_or(f64::NAN) } else { s.parse().unwrap_or(f64::NAN) }
}

fn split(line: &str, delim: char) -> Vec<String> {
    let (mut out, mut quoted) = (vec![String::new()], false);
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c == delim && !quoted => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

// --- tables -----------------------------------------------------------------------------------

fn table(text: &str) -> Result<LogData, String> {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#')).collect();
    let sample = &lines[..lines.len().min(60)];
    let delim = ['\t', ';', ','].into_iter().find(|d| sample.iter().filter(|l| l.contains(*d)).count() * 2 > sample.len());
    let cells = |l: &str| -> Vec<String> {
        match delim {
            Some(d) => split(l, d).iter().map(|c| c.trim().to_string()).collect(),
            None => l.split_whitespace().map(str::to_string).collect(),
        }
    };
    let point = if matches!(delim, Some(';' | '\t')) && !sample.iter().skip(2).any(|l| l.contains('.')) { ',' } else { '.' };
    let numeric = |c: &[String]| {
        let full = c.iter().filter(|c| !c.is_empty()).count();
        full > 0 && c.iter().filter(|c| number(c, point).is_finite()).count() * 2 > full
    };
    let start = lines.iter().position(|l| numeric(&cells(l))).ok_or("the file has no table of numbers")?;
    let n = cells(lines[start]).len();
    let heads: Vec<Vec<String>> = lines[..start].iter().map(|l| cells(l)).filter(|c| c.len() == n).collect();
    let mut cols: Vec<Column> = (0..n)
        .map(|i| {
            let h = heads.first().map(|h| h[i].as_str()).unwrap_or("");
            // "Depth (m)"
            let (name, unit) = match h.strip_suffix(')').and_then(|h| h.rsplit_once('(')) {
                Some((a, b)) => (a.trim(), b),
                None => (h, heads.get(1).map(|u| u[i].trim_matches(['(', ')', '[', ']'])).unwrap_or("")),
            };
            let name = if name.is_empty() { format!("C{}", i + 1) } else { name.to_string() };
            Column::new(&name, unit, "")
        })
        .collect();
    let like = ["DEPT", "DEPTH", "MD", "TDEP", "INDEX", "TIME", "TVD"];
    let key = cols.iter().position(|c| like.contains(&c.name.to_uppercase().as_str())).unwrap_or(0);
    let c = cols.remove(key);
    cols.insert(0, c);
    let (mut rows, mut index) = (vec![], vec![]);
    for l in &lines[start..] {
        let mut v: Vec<f64> = cells(l).iter().map(|c| number(c, point)).collect();
        if v.len() <= key {
            continue;
        }
        index.push(v.remove(key));
        v.resize(n - 1, f64::NAN);
        rows.push(v.iter().map(|v| *v as f32).collect());
    }
    let cols = arrays(cols);
    Ok(LogData { info: vec![], sections: vec![section("Table".into(), cols, rows, index, -999.25)] })
}

// --- DLIS -------------------------------------------------------------------------------------

/// Files copied from tape have a 12-byte mark before every block.
fn untape(b: &[u8]) -> Option<Vec<u8>> {
    if b.get(16..21) != Some(b"V1.00") || b.get(..4) != Some(&[0; 4]) {
        return None;
    }
    let mut out = vec![];
    let mut p = 0;
    while let Some(m) = b.get(p..p + 12) {
        let next = u32::from_le_bytes([m[8], m[9], m[10], m[11]]) as usize;
        if m[0] != 0 || next <= p + 12 {
            break;
        }
        out.extend(&b[p + 12..next.min(b.len())]);
        p = next;
    }
    Some(out)
}

type Name = (u32, u8, String);

#[derive(Clone, Debug)]
enum Value {
    Num(f64),
    Text(String),
    Name(Name),
}

impl Value {
    fn num(&self) -> f64 {
        if let Value::Num(n) = self { *n } else { f64::NAN }
    }
    fn text(&self) -> String {
        match self {
            Value::Num(n) => n.to_string(),
            Value::Text(t) => t.trim().into(),
            Value::Name(n) => n.2.trim().into(),
        }
    }
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let v = self.b.get(self.p..self.p + N)?.try_into().ok()?;
        self.p += N;
        Some(v)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take::<1>()?[0])
    }
    fn uvari(&mut self) -> Option<u32> {
        let a = self.u8()? as u32;
        Some(match a >> 6 {
            0 | 1 => a,
            2 => (a & 0x3f) << 8 | self.u8()? as u32,
            _ => {
                let r = self.take::<3>()?;
                (a & 0x3f) << 24 | (r[0] as u32) << 16 | (r[1] as u32) << 8 | r[2] as u32
            }
        })
    }
    fn chars(&mut self, n: usize) -> Option<String> {
        let s = self.b.get(self.p..self.p + n)?.iter().map(|b| *b as char).collect();
        self.p += n;
        Some(s)
    }
    fn ident(&mut self) -> Option<String> {
        let n = self.u8()? as usize;
        self.chars(n)
    }
    fn name(&mut self) -> Option<Name> {
        Some((self.uvari()?, self.u8()?, self.ident()?))
    }
    /// A value of a representation code; of validated or complex numbers only the first part.
    fn value(&mut self, code: u8) -> Option<Value> {
        let skip = |r: &mut Self, v: f64, n: usize| {
            r.p += n;
            Some(Value::Num(v))
        };
        let n = match code {
            1 => {
                let v = i16::from_be_bytes(self.take()?);
                (v >> 4) as f64 / 2048.0 * f64::powi(2.0, (v & 15) as i32)
            }
            2 => f32::from_be_bytes(self.take()?) as f64,
            3 | 10 => {
                let v = f32::from_be_bytes(self.take()?) as f64;
                return skip(self, v, 4);
            }
            4 => {
                let v = f32::from_be_bytes(self.take()?) as f64;
                return skip(self, v, 8);
            }
            5 => {
                let v = u32::from_be_bytes(self.take()?);
                let m = (v & 0xff_ffff) as f64 / 16777216.0 * f64::powi(16.0, (v >> 24 & 127) as i32 - 64);
                if v >> 31 == 1 { -m } else { m }
            }
            6 => {
                let b = self.take::<4>()?;
                let v = u32::from_be_bytes([b[1], b[0], b[3], b[2]]);
                let e = (v >> 23 & 255) as i32;
                let m = (0.5 + (v & 0x7f_ffff) as f64 / 16777216.0) * f64::powi(2.0, e - 128);
                if e == 0 { 0.0 } else if v >> 31 == 1 { -m } else { m }
            }
            7 => f64::from_be_bytes(self.take()?),
            8 | 11 => {
                let v = f64::from_be_bytes(self.take()?);
                return skip(self, v, 8);
            }
            9 => {
                let v = f64::from_be_bytes(self.take()?);
                return skip(self, v, 16);
            }
            12 => self.u8()? as i8 as f64,
            13 => i16::from_be_bytes(self.take()?) as f64,
            14 => i32::from_be_bytes(self.take()?) as f64,
            15 | 26 => self.u8()? as f64,
            16 => u16::from_be_bytes(self.take()?) as f64,
            17 => u32::from_be_bytes(self.take()?) as f64,
            18 | 22 => self.uvari()? as f64,
            19 | 27 => return self.ident().map(Value::Text),
            20 => {
                let n = self.uvari()? as usize;
                return self.chars(n).map(Value::Text);
            }
            21 => {
                let t = self.take::<8>()?;
                const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
                let month = M.get((t[1] & 15).wrapping_sub(1) as usize).unwrap_or(&"?");
                return Some(Value::Text(format!("{}-{month}-{}", t[2], 1900 + t[0] as u32)));
            }
            23 => return self.name().map(Value::Name),
            24 => {
                self.ident()?;
                return self.name().map(Value::Name);
            }
            25 => {
                self.ident()?;
                let n = self.name()?;
                self.ident()?;
                return Some(Value::Name(n));
            }
            _ => return None,
        };
        Some(Value::Num(n))
    }
}

#[derive(Clone, Default)]
struct Attr {
    label: String,
    count: u32,
    code: u8,
    value: Vec<Value>,
}

type Object = HashMap<String, Vec<Value>>;

/// A table of objects: its kind, and the attributes of every object.
fn objects(b: &[u8]) -> Option<(String, Vec<(Name, Object)>)> {
    let mut r = Reader { b, p: 0 };
    let c = r.u8()?;
    if c >> 5 < 5 {
        return None;
    }
    let kind = r.ident()?;
    if c & 8 != 0 {
        r.ident()?;
    }
    let mut template: Vec<Attr> = vec![];
    let mut out: Vec<(Name, Object)> = vec![];
    let mut k = 0;
    while r.p < b.len() {
        let c = r.u8()?;
        if c >> 5 == 3 {
            let defaults = template.iter().map(|t| (t.label.clone(), t.value.clone())).collect();
            out.push((r.name()?, defaults));
            k = 0;
            continue;
        }
        let mut a = if out.is_empty() { Attr { count: 1, code: 19, ..Attr::default() } } else { template.get(k)?.clone() };
        k += 1;
        if c >> 5 == 0 {
            if let Some(o) = out.last_mut() {
                o.1.remove(&a.label);
            }
            continue;
        }
        if c & 0x10 != 0 {
            a.label = r.ident()?;
        }
        if c & 8 != 0 {
            a.count = r.uvari()?;
        }
        if c & 4 != 0 {
            a.code = r.u8()?;
        }
        if c & 2 != 0 {
            r.ident()?;
        }
        if c & 1 != 0 {
            a.value = (0..a.count).map(|_| r.value(a.code)).collect::<Option<_>>()?;
        }
        match out.last_mut() {
            Some(o) => {
                o.1.insert(a.label, a.value);
            }
            None => template.push(a),
        }
    }
    Some((kind, out))
}

struct Frame {
    name: String,
    cols: Vec<Column>,
    /// Representation code and number of values.
    read: Vec<(u8, usize)>,
    indexed: bool,
    index: Vec<f64>,
    rows: Vec<Vec<f32>>,
}

fn dlis(b: &[u8]) -> Result<LogData, String> {
    let mut log = LogData::default();
    let mut chans: HashMap<Name, Object> = HashMap::new();
    let mut frames: Vec<Frame> = vec![];
    let mut open: HashMap<Name, usize> = HashMap::new();
    let mut rec: Vec<u8> = vec![];
    let mut file = 0;
    let mut p = 80;
    let half = |p: usize| b.get(p..p + 2).map(|v| u16::from_be_bytes([v[0], v[1]]) as usize);
    while let Some(n) = half(p) {
        if n < 8 {
            break;
        }
        // a file that was cut short still gives what it has
        let end = (p + n).min(b.len());
        let mut q = p + 4;
        while q + 4 <= end {
            let m = half(q).unwrap_or(0);
            if m < 4 || q + m > end {
                break;
            }
            let (flags, kind) = (b[q + 2], b[q + 3]);
            let mut e = q + m;
            e -= if flags & 2 != 0 { 2 } else { 0 };
            e -= if flags & 4 != 0 { 2 } else { 0 };
            if flags & 1 != 0 {
                e -= b[e - 1] as usize;
            }
            if flags & 0x40 == 0 {
                rec.clear();
            }
            rec.extend(b.get(q + 4..e).unwrap_or_default());
            q += m;
            if flags & 0x20 != 0 || flags & 0x10 != 0 {
                continue;
            }
            if flags & 0x80 == 0 {
                if kind == 0 {
                    row(&rec, &mut frames, &open);
                }
                continue;
            }
            let Some((set, list)) = objects(&rec) else { continue };
            match set.as_str() {
                "FILE-HEADER" => {
                    file += 1;
                    chans.clear();
                    open.clear();
                }
                "ORIGIN" => {
                    if let Some((_, o)) = list.first() {
                        for k in ["COMPANY", "WELL-NAME", "FIELD-NAME"] {
                            if let Some(v) = o.get(k).and_then(|v| v.first()) {
                                note(&mut log.info, k, &v.text());
                            }
                        }
                        if let Some(v) = o.get("CREATION-TIME").and_then(|v| v.first()) {
                            note(&mut log.info, "DATE", &v.text());
                        }
                    }
                }
                "PARAMETER" => {
                    for (n, o) in &list {
                        if let Some(v) = o.get("VALUES").and_then(|v| v.first()) {
                            if crate::create::WELL.iter().any(|w| w.0 == n.2) {
                                note(&mut log.info, &n.2, &v.text());
                            }
                        }
                    }
                }
                "CHANNEL" => chans.extend(list),
                "FRAME" => {
                    for (n, o) in list {
                        let get = |k: &str| o.get(k).and_then(|v| v.first());
                        let indexed = get("INDEX-TYPE").is_some_and(|t| !t.text().is_empty());
                        let mut f = Frame { name: get("DESCRIPTION").map(Value::text).filter(|d| !d.is_empty()).unwrap_or(n.2.clone()), cols: vec![], read: vec![], indexed, index: vec![], rows: vec![] };
                        if file > 1 {
                            f.name = format!("{} ({file})", f.name);
                        }
                        if !indexed {
                            f.cols.push(Column::new("FRAME", "", ""));
                        }
                        for c in o.get("CHANNELS").into_iter().flatten() {
                            let Value::Name(c) = c else { continue };
                            let d = chans.get(c);
                            let get = |k: &str| d.and_then(|d| d.get(k)).and_then(|v| v.first());
                            let dim = d.and_then(|d| d.get("DIMENSION")).map(|v| v.iter().map(|v| v.num().max(1.0) as usize).product()).unwrap_or(1).max(1);
                            let text = |k| get(k).map(Value::text).unwrap_or_default();
                            f.read.push((get("REPRESENTATION-CODE").map(|v| v.num() as u8).unwrap_or(2), dim));
                            f.cols.push(Column { dim, ..Column::new(&c.2, &text("UNITS"), &text("LONG-NAME")) });
                        }
                        open.insert(n, frames.len());
                        frames.push(f);
                    }
                }
                _ => {}
            }
        }
        p += n;
    }
    for mut f in frames {
        if f.rows.is_empty() {
            continue;
        }
        if f.indexed && f.cols.first().is_some_and(|c| c.dim != 1) {
            f.cols[0].dim = 1;
        }
        log.sections.push(section(f.name, f.cols, f.rows, f.index, -999.25));
    }
    Ok(log)
}

/// One frame of data.
fn row(b: &[u8], frames: &mut [Frame], open: &HashMap<Name, usize>) -> Option<()> {
    let mut r = Reader { b, p: 0 };
    let f = &mut frames[*open.get(&r.name()?)?];
    let number = r.uvari()? as f64;
    let mut v = Vec::with_capacity(f.read.iter().map(|r| r.1).sum());
    let mut index = number;
    for (i, (code, n)) in f.read.iter().enumerate() {
        for k in 0..*n {
            let x = r.value(*code)?.num();
            if i == 0 && f.indexed {
                if k == 0 {
                    index = x;
                }
            } else {
                v.push(x as f32);
            }
        }
    }
    f.index.push(index);
    f.rows.push(v);
    Some(())
}
