//! What a new PDS log is made of: its sections, in the general layout of wellsite logs, and the
//! templates they start from. [`crate::compose`] turns a plan and data into a PDS file.
//!
//! Any text may hold well information in braces: `{WN}` is replaced by the well's name.

use serde::{Deserialize, Serialize};

use crate::data::{Channel, LogData, Section};

pub type Color = [u8; 3];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub name: String,
    /// Templates are listed by group.
    pub group: String,
    pub well: Vec<Field>,
    /// Shown in place of the service company's name.
    pub logo: Option<Picture>,
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Field {
    pub key: String,
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub name: String,
    #[serde(default = "yes")]
    pub on: bool,
    #[serde(flatten)]
    pub kind: Kind,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Kind {
    Header(Header),
    Remarks(Remarks),
    Tools(Tools),
    Sketch(Sketch),
    Banner(Banner),
    Log(Log),
    Table(Table),
    Graph(Graph),
    Picture(Picture),
    Comment(Comment),
    Copied(Copied),
    Footer(Footer),
}

impl Kind {
    /// Every kind of section: what it is called, what it is for, and a new one.
    pub fn all() -> Vec<(&'static str, &'static str, Kind)> {
        vec![
            ("Header", "Well, location and mud data, across the start of the log", Kind::Header(Header::default())),
            ("Remarks", "Disclaimer, other services, remarks and logged intervals", Kind::Remarks(Remarks::default())),
            ("Tool String", "The tools with their lengths and sensors", Kind::Tools(Tools::default())),
            ("Well Sketch", "Casing, tubing and open hole", Kind::Sketch(Sketch::default())),
            ("Title", "Black band that names what follows", Kind::Banner(Banner::default())),
            ("Log", "Curves, shading, images, arrays and dips against depth", Kind::Log(Log::default())),
            ("Table", "Parameters, calibrations, tops or any other table", Kind::Table(Table::default())),
            ("Graph", "Crossplot, histogram, rose or line graph of the data", Kind::Graph(Graph::default())),
            ("Picture", "A PNG picture", Kind::Picture(Picture::default())),
            ("Comment", "A heading and text", Kind::Comment(Comment::default())),
            ("From a PDS", "Part of another log, such as its tool sketch", Kind::Copied(Copied::default())),
            ("Footer", "Company and well once more, at the end of the log", Kind::Footer(Footer::default())),
        ]
    }
    pub fn label(&self) -> &'static str {
        let same = |k: &Kind| std::mem::discriminant(k) == std::mem::discriminant(self);
        Kind::all().into_iter().find(|a| same(&a.2)).map(|a| a.0).unwrap_or("")
    }
}

impl Part {
    pub fn new(kind: Kind) -> Part {
        Part { name: kind.label().into(), on: true, kind }
    }
}

/// The header page. Every run holds its values by the names in [`RUN`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Header {
    pub runs: Vec<Vec<Field>>,
    /// A second page for runs 3 and 4.
    pub more: bool,
}

impl Default for Header {
    fn default() -> Header {
        Header { runs: vec![run()], more: false }
    }
}

/// An empty run.
pub fn run() -> Vec<Field> {
    RUN.iter().map(|r| Field { key: r.0.into(), ..Field::default() }).collect()
}

/// Values of a run: name, row of the table, and place within the run's column.
pub const RUN: [(&str, usize, f32); 39] = [
    ("Logging date", 0, 16.0),
    ("Run number", 1, 16.0),
    ("Depth driller", 2, 16.0),
    ("Depth logger", 3, 16.0),
    ("Bottom log interval", 4, 16.0),
    ("Top log interval", 5, 16.0),
    ("Casing size", 6, 16.0),
    ("Casing depth driller", 6, 290.0),
    ("Casing depth logger", 7, 16.0),
    ("Bit size", 8, 16.0),
    ("Type fluid in hole", 9, 16.0),
    ("Mud density", 10, 16.0),
    ("Mud viscosity", 10, 214.0),
    ("Fluid loss", 11, 16.0),
    ("PH", 11, 214.0),
    ("Source of sample", 12, 16.0),
    ("RM", 13, 16.0),
    ("RM temperature", 13, 240.0),
    ("RMF", 14, 16.0),
    ("RMF temperature", 14, 240.0),
    ("RMC", 15, 16.0),
    ("RMC temperature", 15, 240.0),
    ("Source RMF", 16, 16.0),
    ("Source RMC", 16, 214.0),
    ("RM at MRT", 17, 16.0),
    ("MRT for RM", 17, 148.0),
    ("RMF at MRT", 17, 214.0),
    ("MRT for RMF", 17, 345.0),
    ("Max. recorded temperature", 18, 16.0),
    ("Second thermometer", 18, 205.0),
    ("Third thermometer", 18, 304.0),
    ("Circulation stopped", 19, 16.0),
    ("Circulation stopped, time", 19, 315.0),
    ("Logger on bottom", 20, 16.0),
    ("Logger on bottom, time", 20, 315.0),
    ("Unit number", 21, 16.0),
    ("Location", 21, 121.0),
    ("Recorded by", 22, 16.0),
    ("Witnessed by", 23, 16.0),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Remarks {
    pub disclaimer: String,
    /// Lists for the two columns, one per line.
    pub services: [String; 2],
    pub title: String,
    pub text: String,
    /// Empty lines after the remarks.
    pub spare: usize,
    /// For two runs: service order, program version, fluid level.
    pub orders: [[String; 3]; 2],
    /// Logged interval, start, stop; separated by "|", one per line.
    pub intervals: [String; 2],
}

impl Default for Remarks {
    fn default() -> Remarks {
        Remarks {
            disclaimer: "The use of this recorded data is subject to the terms agreed between {SRVC} and {CN}. \
                Interpretations are opinions drawn from measurements, and their accuracy is not guaranteed."
                .into(),
            services: Default::default(),
            title: "REMARKS:  RUN NUMBER 1".into(),
            text: String::new(),
            spare: 6,
            orders: Default::default(),
            intervals: Default::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tools {
    /// Surface equipment, one per line.
    pub surface: String,
    /// From the top of the string to its bottom.
    pub tools: Vec<Tool>,
    pub unit: String,
    pub diameter: String,
    /// What kind of tool each is, below its name.
    pub kinds: bool,
    /// A list below the string of what every tool does.
    pub table: bool,
}

impl Default for Tools {
    fn default() -> Tools {
        Tools::of("LEH-QT, DTC-H, SGT-N")
    }
}

impl Tools {
    /// A string of the catalogue's tools, from the top down.
    pub fn of(codes: &str) -> Tools {
        let tools = names(codes).filter_map(crate::catalog::lookup).map(|e| e.tool(false, 1)).collect();
        Tools { surface: String::new(), tools, unit: "M".into(), diameter: String::new(), kinds: true, table: true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tool {
    pub name: String,
    /// What kind of tool it is, and what it does; empty = as the catalogue says.
    pub kind: String,
    pub text: String,
    /// Run 1 or 2: the left or right half.
    pub run: usize,
    pub shape: Shape,
    pub length: f64,
    /// Parts and serial numbers, one per line.
    pub parts: String,
    /// Name and height above the tool's bottom, one per line.
    pub sensors: String,
    pub standoff: String,
}

impl Default for Tool {
    fn default() -> Tool {
        Tool { name: "Tool".into(), kind: String::new(), text: String::new(), run: 1, shape: Shape::Sonde, length: 1.0, parts: String::new(), sensors: String::new(), standoff: String::new() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Head,
    Cartridge,
    Sonde,
    /// With a pad and a backup arm.
    Pad,
    /// With a bow spring.
    Bow,
    /// With windows, like nuclear tools.
    Windows,
    /// With electrodes or coils.
    Array,
    /// With a rounded end.
    Nose,
    /// With a bow spring above and a pad below.
    Platform,
    /// With pads all around.
    Imager,
}

impl Shape {
    pub const ALL: [(Shape, &'static str); 10] = [
        (Shape::Head, "Cable head"),
        (Shape::Cartridge, "Cartridge: electronics"),
        (Shape::Sonde, "Plain housing: joint, other"),
        (Shape::Pad, "Pad and arm: density, microresistivity"),
        (Shape::Bow, "Bow spring: neutron"),
        (Shape::Windows, "Windows: gamma ray"),
        (Shape::Array, "Rings: resistivity, sonic"),
        (Shape::Platform, "Bow spring and pad: neutron and density"),
        (Shape::Imager, "Pads all around: image, dips, caliper"),
        (Shape::Nose, "Bottom nose, turning sensor"),
    ];

    /// What a tool that looks like this usually is, and what it does.
    pub fn about(self) -> (&'static str, &'static str) {
        let code = match self {
            Shape::Head => "LEH",
            Shape::Cartridge => return ("Electronics cartridge", "Powers and controls the tools next to it."),
            Shape::Sonde => return ("", ""),
            Shape::Pad => "LDT",
            Shape::Bow => "CNT",
            Shape::Windows => "SGT",
            Shape::Array => return ("Resistivity or sonic tool", "Coils, electrodes or receivers at several distances measure at several depths into the formation."),
            Shape::Nose => "BNS",
            Shape::Platform => "HILT",
            Shape::Imager => return ("Pad tool", "Pads pressed against the wall all around the hole, for images, dips or hole size."),
        };
        crate::catalog::lookup(code).map(|e| (e.kind, e.text)).unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sketch {
    pub title: String,
    pub pipes: Vec<Pipe>,
    pub unit: String,
    pub note: String,
    /// Length on paper, in page units.
    pub height: f32,
}

impl Default for Sketch {
    fn default() -> Sketch {
        let p = |what, od, top, bottom| Pipe { what, od, top, bottom, ..Pipe::default() };
        Sketch {
            title: "{WN}".into(),
            pipes: vec![p(What::Casing, 13.375, 0.0, 1000.0), p(What::Casing, 9.625, 0.0, 2200.0), p(What::Hole, 8.5, 2200.0, 2500.0)],
            unit: "m".into(),
            note: "ALL DEPTHS ARE DRILLER'S DEPTHS".into(),
            height: 1800.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pipe {
    pub what: What,
    pub od: f64,
    pub id: f64,
    pub top: f64,
    pub bottom: f64,
    pub name: String,
}

impl Default for Pipe {
    fn default() -> Pipe {
        Pipe { what: What::Casing, od: 7.0, id: 0.0, top: 0.0, bottom: 1000.0, name: String::new() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum What {
    Casing,
    Tubing,
    Hole,
    Perforation,
    Packer,
    Plug,
}

impl What {
    pub const ALL: [(What, &'static str); 6] =
        [(What::Casing, "Casing"), (What::Tubing, "Tubing"), (What::Hole, "Open hole"), (What::Perforation, "Perforations"), (What::Packer, "Packer"), (What::Plug, "Plug")];
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Banner {
    pub title: String,
    pub sub: String,
}

impl Default for Banner {
    fn default() -> Banner {
        Banner { title: "Main Pass\n1:200".into(), sub: "Field Log".into() }
    }
}

// --- logs -------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Log {
    /// Name of the presentation, as in "Format: ...".
    pub format: String,
    /// Which loaded data it shows; empty = the first that has its curves.
    pub data: String,
    pub top: Option<f64>,
    pub bottom: Option<f64>,
    /// 200 for 1:200.
    pub scale: f64,
    pub tracks: Vec<Track>,
    pub notes: Vec<Note>,
    /// Curve names again below the log.
    pub repeat: bool,
}

impl Default for Log {
    fn default() -> Log {
        Log { format: "LOG".into(), data: String::new(), top: None, bottom: None, scale: 200.0, tracks: three(), notes: vec![], repeat: true }
    }
}

/// The usual three tracks and the depth track.
fn three() -> Vec<Track> {
    let t = |left, right, grid| Track { left, right, grid, traces: vec![] };
    vec![t(0.0, 500.0, Grid::Linear), t(500.0, 650.0, Grid::Depth), t(650.0, 1150.0, Grid::Linear), t(1150.0, 1650.0, Grid::Linear)]
}

/// Text in a box on the log, such as "TD @ 2533 m".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub depth: f64,
    /// Place across the page, in page units.
    pub x: f32,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    /// Borders in page units (the page is 1650 wide).
    pub left: f32,
    pub right: f32,
    pub grid: Grid,
    pub traces: Vec<Trace>,
}

impl Default for Track {
    fn default() -> Track {
        Track { left: 0.0, right: 500.0, grid: Grid::Linear, traces: vec![] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Grid {
    Linear,
    Log,
    /// Depth numbers.
    Depth,
    None,
}

impl Grid {
    pub const ALL: [(Grid, &'static str); 4] = [(Grid::Linear, "Linear"), (Grid::Log, "Logarithmic"), (Grid::Depth, "Depth"), (Grid::None, "No grid")];
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Draw {
    Curve,
    /// Shading from this channel to another, where it lies to the left of it.
    Fill,
    /// An array as colours.
    Image,
    /// An array as a wave at every depth.
    Wave,
    /// Tadpoles.
    Dips,
}

impl Draw {
    pub const ALL: [(Draw, &'static str); 5] = [(Draw::Curve, "Curve"), (Draw::Fill, "Shading"), (Draw::Image, "Image"), (Draw::Wave, "Waves"), (Draw::Dips, "Dips")];
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Dash {
    Solid,
    Dots,
    Dashes,
    Long,
}

impl Dash {
    pub const ALL: [(Dash, &'static str); 4] = [(Dash::Solid, "Solid"), (Dash::Dots, "Dotted"), (Dash::Dashes, "Dashed"), (Dash::Long, "Long dashes")];
}

/// Something drawn in a track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trace {
    pub draw: Draw,
    /// Channel names separated by commas; the first one the data has is drawn.
    pub channel: String,
    /// Shading: the other bound, or "left" or "right" for the track's border. Dips: the azimuth.
    pub other: String,
    /// Heading; empty = as in the data.
    pub name: String,
    /// Scale. Equal limits = chosen from the data.
    pub left: f64,
    pub right: f64,
    pub color: Color,
    pub width: f32,
    pub dash: Dash,
    /// Off-scale parts come back in from the other side.
    pub wrap: bool,
    pub pattern: String,
    pub palette: String,
}

impl Default for Trace {
    fn default() -> Trace {
        Trace {
            draw: Draw::Curve,
            channel: String::new(),
            other: String::new(),
            name: String::new(),
            left: 0.0,
            right: 0.0,
            color: [0, 0, 0],
            width: 3.0,
            dash: Dash::Solid,
            wrap: false,
            pattern: "Solid".into(),
            palette: "Bronze".into(),
        }
    }
}

// --- the rest ---------------------------------------------------------------------------------

/// Rows of text, cells separated by "|". A row with one cell is a heading.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Table {
    pub title: String,
    pub head: String,
    pub rows: String,
    /// Lines between all cells.
    pub lines: bool,
}

impl Default for Table {
    fn default() -> Table {
        Table { title: "Parameters".into(), head: "Name | Description | Value | Unit".into(), rows: "System and Miscellaneous\nBS | Bit Size | 8.500 | IN\nTD | Total Depth | 2533 | M".into(), lines: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Plot {
    Cross,
    Histogram,
    Rose,
    Lines,
}

impl Plot {
    pub const ALL: [(Plot, &'static str); 4] = [(Plot::Cross, "Crossplot"), (Plot::Histogram, "Histogram"), (Plot::Rose, "Rose"), (Plot::Lines, "Line graph")];
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Axis {
    pub channel: String,
    /// Equal limits = chosen from the data.
    pub from: f64,
    pub to: f64,
    pub log: bool,
}

impl Default for Axis {
    fn default() -> Axis {
        Axis { channel: String::new(), from: 0.0, to: 0.0, log: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Graph {
    pub title: String,
    pub plot: Plot,
    pub data: String,
    pub x: Axis,
    pub y: Axis,
    pub top: Option<f64>,
    pub bottom: Option<f64>,
    /// Values typed in instead of channels: "x | y" per line.
    pub values: String,
    pub color: Color,
    /// Size on paper, in page units.
    pub width: f32,
    pub height: f32,
}

impl Default for Graph {
    fn default() -> Graph {
        Graph {
            title: "Crossplot".into(),
            plot: Plot::Cross,
            data: String::new(),
            x: Axis { channel: "NPHI, TNPH".into(), from: -0.05, to: 0.45, log: false },
            y: Axis { channel: "RHOB, RHOZ".into(), from: 3.0, to: 1.9, log: false },
            top: None,
            bottom: None,
            values: String::new(),
            color: [0, 0, 255],
            width: 1100.0,
            height: 900.0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Picture {
    pub title: String,
    /// A PNG file.
    #[serde(with = "bytes")]
    pub png: Vec<u8>,
    /// Width on paper in page units; 0 = its own size, at most the page.
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Comment {
    pub title: String,
    pub text: String,
    pub boxed: bool,
}

impl Default for Comment {
    fn default() -> Comment {
        Comment { title: "Comments".into(), text: String::new(), boxed: true }
    }
}

/// A cut-out of another log, kept as a PDS file of its own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Copied {
    pub source: String,
    #[serde(with = "bytes")]
    pub pds: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Footer {
    pub text: String,
}

impl Default for Footer {
    fn default() -> Footer {
        Footer { text: "{TITLE}\n{DATE}\n{SYSTEM}".into() }
    }
}

/// Files inside templates are written as base64.
mod bytes {
    use base64::prelude::*;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&BASE64_STANDARD.encode(v))
    }
    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<Vec<u8>, D::Error> {
        BASE64_STANDARD.decode(String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// Well information: key, name, what it is at first.
pub const WELL: [(&str, &str, &str); 27] = [
    ("SRVC", "Service company", ""),
    ("CN", "Company", ""),
    ("WN", "Well", ""),
    ("FN", "Field", ""),
    ("RIG", "Rig", ""),
    ("NATI", "Country", ""),
    ("PROV", "Province", ""),
    ("TITLE", "Log title", ""),
    ("DATE", "Date", ""),
    ("SYSTEM", "Logging system", ""),
    ("LOC", "Location", ""),
    ("LOC2", "Location, line 2", ""),
    ("LOC3", "Location, line 3", ""),
    ("EKB", "Elevation K.B.", ""),
    ("EGL", "Elevation G.L.", ""),
    ("EDF", "Elevation D.F.", ""),
    ("PDAT", "Permanent datum", "MSL"),
    ("EPD", "Elevation of permanent datum", ""),
    ("LMF", "Log measured from", "DF"),
    ("APD", "Above permanent datum", ""),
    ("DMF", "Drilling measured from", "DF"),
    ("DEVI", "Max. well deviation", ""),
    ("LONG", "Longitude", ""),
    ("LATI", "Latitude", ""),
    ("APIN", "API number", ""),
    ("UWID", "Unique well ID", ""),
    ("SON", "Service order", ""),
];

impl Default for Plan {
    fn default() -> Plan {
        let field = |w: &(&str, &str, &str)| Field { key: w.0.into(), name: w.1.into(), value: w.2.into() };
        Plan { name: "New log".into(), group: String::new(), well: WELL.iter().map(field).collect(), logo: None, parts: vec![] }
    }
}

impl Plan {
    pub fn get(&self, key: &str) -> &str {
        self.well.iter().find(|f| f.key == key).map(|f| f.value.trim()).unwrap_or("")
    }
    pub fn set(&mut self, key: &str, value: &str) {
        match self.well.iter_mut().find(|f| f.key == key) {
            Some(f) => f.value = value.into(),
            None => self.well.push(Field { key: key.into(), name: key.into(), value: value.into() }),
        }
    }
    /// Text with its {KEY}s filled in.
    pub fn fill(&self, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some((a, b)) = rest.split_once('{') {
            out.push_str(a);
            match b.split_once('}') {
                Some((k, after)) if WELL.iter().any(|w| w.0 == k) || self.well.iter().any(|f| f.key == k) => {
                    out.push_str(self.get(k));
                    rest = after;
                }
                _ => {
                    out.push('{');
                    rest = b;
                }
            }
        }
        out + rest
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
    /// Several templates in one file.
    pub fn list(s: &str) -> Vec<Plan> {
        serde_json::from_str(s).unwrap_or_default()
    }
    pub fn from_json(s: &str) -> Result<Plan, String> {
        let mut p: Plan = serde_json::from_str(s).map_err(|e| e.to_string())?;
        // fields the template does not know
        for w in WELL {
            if !p.well.iter().any(|f| f.key == w.0) {
                p.well.push(Field { key: w.0.into(), name: w.1.into(), value: w.2.into() });
            }
        }
        Ok(p)
    }
    /// Take over well information found in loaded data.
    pub fn learn(&mut self, log: &LogData) {
        for (k, v) in &log.info {
            if WELL.iter().any(|w| w.0 == k) && !v.trim().is_empty() && self.get(k).is_empty() {
                self.set(k, v.trim());
            }
        }
    }
}

// --- curves everybody knows -------------------------------------------------------------------

/// How a kind of curve is usually shown: names, track (1-3), left and right limit, colour, line.
pub struct Usual {
    pub names: &'static str,
    pub track: usize,
    pub left: f64,
    pub right: f64,
    pub color: Color,
    pub dash: Dash,
}

const fn usual(names: &'static str, track: usize, left: f64, right: f64, color: Color, dash: Dash) -> Usual {
    Usual { names, track, left, right, color, dash }
}

const GREEN: Color = [0, 191, 0];
const RED: Color = [255, 0, 0];
const BLUE: Color = [0, 0, 255];
const PURPLE: Color = [127, 0, 127];
const BLACK: Color = [0, 0, 0];

pub const USUAL: [Usual; 34] = [
    usual("GR, HGR, SGR, ECGR, HSGR, GRGC, EHGR", 1, 0.0, 150.0, GREEN, Dash::Solid),
    usual("CGR, HCGR", 1, 0.0, 150.0, [0, 127, 0], Dash::Dots),
    usual("SP, SPAR", 1, -80.0, 20.0, BLUE, Dash::Dashes),
    usual("CALI, HCAL, CAL, CALS, C1, HD1", 1, 6.0, 16.0, RED, Dash::Dashes),
    usual("C2, HD2", 1, 6.0, 16.0, [127, 0, 0], Dash::Dots),
    usual("BS, BIT", 1, 6.0, 16.0, BLACK, Dash::Long),
    usual("TENS, HTEN", 4, 10000.0, 0.0, BLACK, Dash::Dots),
    usual("AHT90, AHF90, AHO90, AT90, AF90, LLD, HLLD, RLA5, RT, RT_HRLT, ILD, RESD", 2, 0.2, 2000.0, RED, Dash::Solid),
    usual("AHT60, AHF60, AHO60, AT60, AF60, RLA4", 2, 0.2, 2000.0, BLUE, Dash::Long),
    usual("AHT30, AHF30, AHO30, AT30, AF30, LLS, HLLS, RLA3, ILM, RESM", 2, 0.2, 2000.0, PURPLE, Dash::Dashes),
    usual("AHT20, AHF20, AHO20, AT20, AF20, RLA2", 2, 0.2, 2000.0, [0, 127, 0], Dash::Dots),
    usual("AHT10, AHF10, AHO10, AT10, AF10, RLA1, SFLU, MSFL, RESS", 2, 0.2, 2000.0, BLACK, Dash::Solid),
    usual("RXOZ, RXO8, RXO, RSOZ", 2, 0.2, 2000.0, [0, 127, 255], Dash::Dots),
    usual("RHOZ, RHOB, RHO8, DEN, ZDEN", 3, 1.95, 2.95, RED, Dash::Solid),
    usual("NPHI, TNPH, NPOR, HNPO, CNCF, TNPH_LIM, APLC", 3, 0.45, -0.15, BLUE, Dash::Dashes),
    usual("PEFZ, PEF, PEF8, PE", 3, 0.0, 10.0, BLACK, Dash::Long),
    usual("HDRA, DRHO, DRH", 3, -0.25, 0.25, [127, 127, 127], Dash::Dots),
    usual("DTCO, DT, DTC, DT4P, AC, DTLN", 3, 140.0, 40.0, [0, 127, 255], Dash::Solid),
    usual("DTSM, DTS, DT4S, DTSH", 3, 340.0, 40.0, PURPLE, Dash::Dashes),
    usual("DPHZ, DPHI, DPOR", 3, 0.45, -0.15, RED, Dash::Solid),
    usual("PHIE, PIGN, PHIE_HILT, PIGE", 3, 0.5, 0.0, BLUE, Dash::Solid),
    usual("PHIT, TCMR, PHIT_HILT", 3, 0.5, 0.0, BLACK, Dash::Solid),
    usual("CMFF, CFF", 3, 0.5, 0.0, RED, Dash::Dashes),
    usual("SW, SWE, SUWI", 2, 1.0, 0.0, BLUE, Dash::Solid),
    usual("VCL, VSH, VCL_HILT", 1, 0.0, 1.0, [127, 96, 0], Dash::Solid),
    usual("KINT, KTIM, KSDR, PERM, K", 2, 0.1, 10000.0, RED, Dash::Solid),
    usual("POTA, HFK", 2, 0.0, 10.0, RED, Dash::Solid),
    usual("THOR, HTHO", 2, 0.0, 40.0, BLUE, Dash::Dashes),
    usual("URAN, HURA", 2, -10.0, 30.0, GREEN, Dash::Dots),
    usual("CBL, CBLF", 2, 0.0, 100.0, BLACK, Dash::Solid),
    usual("TT, TTSL", 1, 400.0, 200.0, RED, Dash::Solid),
    usual("CCL, CCLD", 1, -19.0, 1.0, BLUE, Dash::Solid),
    usual("DEVI, HDEV", 1, 0.0, 90.0, PURPLE, Dash::Dots),
    usual("HAZI, AZIM", 1, 0.0, 360.0, [0, 127, 127], Dash::Dots),
];

/// The names in a list like "GR, SGR".
pub fn names(list: &str) -> impl Iterator<Item = &str> {
    list.split(',').map(str::trim).filter(|s| !s.is_empty())
}

pub fn known(name: &str) -> Option<&'static Usual> {
    let n = name.trim().to_uppercase();
    USUAL.iter().find(|u| names(u.names).any(|m| m == n))
}

/// The first channel of a list that a section has.
pub fn find<'a>(s: &'a Section, list: &str) -> Option<&'a Channel> {
    names(list).find_map(|n| s.channels.iter().find(|c| c.name.eq_ignore_ascii_case(n)))
}

/// A trace for a channel: the scale it came with, or the usual one.
pub fn trace(c: &Channel) -> Trace {
    let u = known(&c.name);
    let (left, right) = match (c.scale, u) {
        (Some(s), _) => (s.0, s.1),
        (None, Some(u)) => (u.left, u.right),
        _ => (0.0, 0.0),
    };
    Trace {
        draw: if c.dim > 1 { Draw::Image } else { Draw::Curve },
        channel: c.name.clone(),
        left: if c.dim > 1 { 0.0 } else { left },
        right: if c.dim > 1 { 0.0 } else { right },
        color: u.map(|u| u.color).unwrap_or([0, 0, 0]),
        dash: u.map(|u| u.dash).unwrap_or(Dash::Solid),
        ..Trace::default()
    }
}

/// Is this curve plotted on a logarithmic scale?
pub fn logarithmic(left: f64, right: f64) -> bool {
    left > 0.0 && right > 0.0 && (right / left).max(left / right) >= 100.0
}

/// Tracks for whatever a section holds.
pub fn arrange(s: &Section) -> Vec<Track> {
    let mut tracks = three();
    let mut extra: Vec<Trace> = vec![];
    for c in &s.channels {
        let t = trace(c);
        if c.dim > 1 {
            extra.push(t);
            continue;
        }
        match known(&c.name).map(|u| u.track) {
            Some(1) => tracks[0].traces.push(t),
            Some(4) => tracks[1].traces.push(t),
            Some(2) => tracks[2].traces.push(t),
            Some(_) => tracks[3].traces.push(t),
            None if logarithmic(t.left, t.right) => tracks[2].traces.push(t),
            None => extra.push(t),
        }
    }
    let rank = |t: &Trace| USUAL.iter().position(|u| names(u.names).any(|n| n == t.channel.to_uppercase()));
    tracks.iter_mut().for_each(|t| t.traces.sort_by_key(rank));
    // the rest goes where there is room
    for t in extra {
        let k = [0, 2, 3].into_iter().min_by_key(|k| (tracks[*k].traces.len() + (*k != 3 && t.draw == Draw::Image) as usize, 3 - *k)).unwrap_or(3);
        if tracks[k].traces.len() < 8 {
            tracks[k].traces.push(t);
        }
    }
    for t in &mut tracks {
        let logs = t.traces.iter().filter(|t| logarithmic(t.left, t.right)).count();
        if logs * 2 > t.traces.len() && t.grid == Grid::Linear {
            t.grid = Grid::Log;
        }
    }
    tracks
}

// --- built-in templates -----------------------------------------------------------------------

fn curve(list: &str) -> Trace {
    let u = names(list).find_map(known);
    let t = Trace { channel: u.map(|u| u.names.to_string()).unwrap_or(list.into()), ..Trace::default() };
    match u {
        Some(u) => Trace { left: u.left, right: u.right, color: u.color, dash: u.dash, ..t },
        None => t,
    }
}

fn shade(a: &str, b: &str, name: &str, color: Color, pattern: &str) -> Trace {
    let all = |n: &str| known(n).map(|u| u.names.to_string()).unwrap_or(n.into());
    Trace { draw: Draw::Fill, channel: all(a), other: all(b), name: name.into(), color, pattern: pattern.into(), ..Trace::default() }
}

fn track(left: f32, right: f32, grid: Grid, traces: Vec<Trace>) -> Track {
    Track { left, right, grid, traces }
}

fn log(format: &str, scale: f64, tracks: Vec<Track>) -> Kind {
    Kind::Log(Log { format: format.into(), scale, tracks, ..Log::default() })
}

fn depth_track() -> Track {
    track(500.0, 650.0, Grid::Depth, vec![curve("TENS")])
}

fn first_track() -> Track {
    track(0.0, 500.0, Grid::Linear, vec![shade("CALI", "BS", "MUD CAKE", [255, 191, 63], "Solid"), curve("GR"), curve("CALI"), curve("BS"), curve("SP")])
}

fn resistivity(l: f32, r: f32) -> Track {
    track(l, r, Grid::Log, ["AHT10", "AHT20", "AHT30", "AHT60", "AHT90"].map(curve).to_vec())
}

fn triple() -> Vec<Track> {
    let nuclear = vec![shade("RHOB", "NPHI", "CROSSOVER", [255, 255, 160], "Solid"), curve("RHOB"), curve("NPHI"), curve("PEF"), curve("DRHO")];
    vec![first_track(), depth_track(), resistivity(650.0, 1150.0), track(1150.0, 1650.0, Grid::Linear, nuclear)]
}

fn whole(name: &str, format: &str, tools: &str, tracks: Vec<Track>) -> Plan {
    let banner = |t: &str| Part { name: format!("Title: {}", t.replace('\n', " ")), on: true, kind: Kind::Banner(Banner { title: t.into(), ..Banner::default() }) };
    let named = |n: &str, k: Kind| Part { name: n.into(), on: true, kind: k };
    let parts = vec![
        Part::new(Kind::Header(Header::default())),
        Part::new(Kind::Remarks(Remarks::default())),
        Part::new(Kind::Tools(Tools::of(tools))),
        Part::new(Kind::Sketch(Sketch::default())),
        banner("Main Pass\n1:1000"),
        named("Log 1:1000", log(&format!("{format}_1000"), 1000.0, tracks.clone())),
        banner("Main Pass\n1:200"),
        named("Log 1:200", log(&format!("{format}_200"), 200.0, tracks)),
        named("Parameters", Kind::Table(Table::default())),
        Part::new(Kind::Footer(Footer::default())),
    ];
    Plan { name: name.into(), group: "Whole logs".into(), parts, ..Plan::default() }
}

fn piece(group: &str, name: &str, parts: Vec<Kind>) -> Plan {
    Plan { name: name.into(), group: group.into(), parts: parts.into_iter().map(Part::new).collect(), ..Plan::default() }
}

/// The templates that come with the program. "Whole logs" replace the log, others add to it.
pub fn templates() -> Vec<Plan> {
    let image = |c: &str, p: &str| Trace { draw: Draw::Image, channel: c.into(), palette: p.into(), ..Trace::default() };
    let dips = Trace { draw: Draw::Dips, channel: "DPTR, DIP, DPAP, TDIP, TRUE_DIP".into(), other: "DPAZ, DIPA, AZI, TAZI, TRUE_DIP_AZ".into(), name: "True Dip".into(), left: 0.0, right: 90.0, width: 2.0, ..Trace::default() };
    let sonic = vec![first_track(), depth_track(), track(650.0, 1650.0, Grid::Linear, vec![curve("DTCO"), curve("DTSM")])];
    let cement = vec![
        track(0.0, 500.0, Grid::Linear, vec![curve("GR"), curve("TT"), curve("CCL")]),
        depth_track(),
        track(650.0, 1150.0, Grid::Linear, vec![curve("CBL")]),
        track(1150.0, 1650.0, Grid::None, vec![image("VDL, WF, SPA", "Gray")]),
    ];
    let pictures = vec![
        track(0.0, 350.0, Grid::Linear, vec![curve("GR"), curve("CALI")]),
        track(350.0, 500.0, Grid::Depth, vec![]),
        track(500.0, 1100.0, Grid::None, vec![image("FMI, STAT, DYNA, IMAGE, TB_IMAGE_STA, OBDT, OBMI", "Bronze")]),
        track(1100.0, 1650.0, Grid::Linear, vec![dips]),
    ];
    let volumes = vec![
        track(0.0, 350.0, Grid::Linear, vec![curve("GR"), curve("VCL")]),
        track(350.0, 500.0, Grid::Depth, vec![]),
        track(500.0, 900.0, Grid::Log, vec![curve("KTIM")]),
        track(900.0, 1250.0, Grid::Linear, vec![shade("SW", "left", "HYDROCARBON", [0, 191, 0], "Solid"), curve("SW")]),
        track(1250.0, 1650.0, Grid::Linear, vec![shade("PHIE", "right", "POROSITY", [160, 210, 255], "Solid"), curve("PHIE"), curve("PHIT")]),
    ];
    let cal = Table {
        title: "Calibration and Check Summary".into(),
        head: "Measurement | Nominal | Master | Before | After | Change | Limit | Units".into(),
        rows: "Gamma Ray Wellsite Calibration - Detector\nGamma Ray Background | 30.00 | N/A | 18.20 | 27.09 | 8.894 | N/A | GAPI".into(),
        lines: false,
    };
    let depth = Table {
        title: "DEPTH SUMMARY LISTING".into(),
        head: String::new(),
        rows: "Depth Measuring Device | | Tension Device | \nType: | | Type: | \nSerial Number: | | Serial Number: | \nCalibration Date: | | Calibration Date: | ".into(),
        lines: true,
    };
    let tops = Table { title: "Formation Tops".into(), head: "Formation | Top MD | Top TVD | Remarks".into(), rows: "Formation A | 0.0 | 0.0 | ".into(), lines: true };
    let rose = Graph { title: "Dip Azimuth".into(), plot: Plot::Rose, x: Axis { channel: "DPAZ, DIPA, AZI".into(), ..Axis::default() }, width: 800.0, height: 800.0, ..Graph::default() };
    let bars = Graph { title: "Gamma Ray".into(), plot: Plot::Histogram, x: Axis { channel: "GR, HGR, SGR".into(), from: 0.0, to: 150.0, log: false }, color: GREEN, ..Graph::default() };
    let each = |g: &str, n: &str, f: &str, t: Vec<Track>| Plan { parts: vec![Part { name: n.into(), on: true, kind: log(f, 200.0, t) }], ..piece(g, n, vec![]) };
    vec![
        whole("Triple Combo", "TRIPLE_COMBO", "LEH-QT, DTC-H, HILTH-FTB, AH-107, HAIT-H", triple()),
        whole("Sonic", "SONIC", "LEH-QT, DTC-H, SGT-N, DSST-B, BNS-CCS", sonic.clone()),
        whole("Cement Bond", "CBL_VDL", "LEH-QT, DTC-H, SGT-N, CAL-Y, DSLT-H, BNS-CCS", cement.clone()),
        whole("Borehole Image and Dips", "IMAGE_DIPS", "LEH-QT, DTC-H, SGT-N, GPIT-F, FBST-B", pictures.clone()),
        whole("Interpretation", "ELAN", "LEH-QT, DTC-H, HILTH-FTB, AH-107, HAIT-H", volumes.clone()),
        each("Log presentations", "Triple Combo", "TRIPLE_COMBO", triple()),
        each("Log presentations", "Resistivity", "RESISTIVITY", vec![first_track(), depth_track(), resistivity(650.0, 1650.0)]),
        each("Log presentations", "Sonic", "SONIC", sonic),
        each("Log presentations", "Cement Bond", "CBL_VDL", cement),
        each("Log presentations", "Borehole Image and Dips", "IMAGE_DIPS", pictures),
        each("Log presentations", "Interpretation", "ELAN", volumes),
        piece("Headers and footers", "Header with two pages", vec![Kind::Header(Header { runs: vec![run(), run()], more: true })]),
        piece("Headers and footers", "Header and remarks", vec![Kind::Header(Header::default()), Kind::Remarks(Remarks::default())]),
        piece("Headers and footers", "Footer", vec![Kind::Footer(Footer::default())]),
        piece("Tables", "Parameters", vec![Kind::Table(Table::default())]),
        piece("Tables", "Calibration summary", vec![Kind::Table(cal)]),
        piece("Tables", "Depth summary", vec![Kind::Table(depth)]),
        piece("Tables", "Formation tops", vec![Kind::Table(tops)]),
        piece("Graphs", "Density-neutron crossplot", vec![Kind::Graph(Graph::default())]),
        piece("Graphs", "Gamma ray histogram", vec![Kind::Graph(bars)]),
        piece("Graphs", "Dip azimuth rose", vec![Kind::Graph(rose)]),
    ]
}
