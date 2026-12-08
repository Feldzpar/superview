//! Schlumberger's wireline tools: what they are, what they measure and how they are drawn.
//!
//! Names follow the tool codes printed on logs. Lengths and sensor heights come from the equipment
//! descriptions of real logs or from published specifications; those marked `about` are typical.

use crate::create::{names, Shape, Tool};

pub struct Entry {
    pub group: &'static str,
    /// The usual code first, then others that mean the same kind of tool.
    pub codes: &'static str,
    /// What kind of tool it is, in a few words.
    pub kind: &'static str,
    pub text: &'static str,
    pub shape: Shape,
    /// Metres.
    pub length: f64,
    /// The length is typical, not exact.
    pub about: bool,
    /// Parts, one per line.
    pub parts: &'static str,
    /// Name and height above the tool's bottom in metres, one per line.
    pub sensors: &'static str,
}

#[allow(clippy::too_many_arguments)]
const fn e(group: &'static str, codes: &'static str, kind: &'static str, shape: Shape, length: f64, about: bool, sensors: &'static str, parts: &'static str, text: &'static str) -> Entry {
    Entry { group, codes, kind, text, shape, length, about, parts, sensors }
}

const TOP: &str = "Heads, telemetry and joints";
const NUC: &str = "Gamma ray, neutron and density";
const RES: &str = "Resistivity";
const SON: &str = "Sonic and seismic";
const IMG: &str = "Borehole images and geometry";
const NMR: &str = "Magnetic resonance and spectroscopy";
const FLU: &str = "Pressures and samples";
const CSD: &str = "Cased hole and cement";

use Shape::*;

pub const TOOLS: [Entry; 55] = [
    e(TOP, "LEH-QT, LEH", "Logging equipment head", Head, 0.89, false, "", "", "Joins the cable to the tool string. Holds the weak point that lets the cable be pulled free, and measures the tension at the head."),
    e(TOP, "DWCH-A, DWCH", "Cable head (drillpipe)", Head, 2.44, false, "", "", "Wet-connect head: joins the cable to tools carried on drillpipe, after the pipe has been run."),
    e(TOP, "DTC-H, DTC, DTCH", "Telemetry cartridge", Cartridge, 0.91, false, "CTEM 0.63", "ECH-KC", "Sends the data of every tool up the cable and the commands down. Also measures the temperature at the cartridge."),
    e(TOP, "TCC-BF, TCC", "Telemetry cartridge", Cartridge, 0.92, false, "", "ECH-KC", "Sends the data of every tool up the cable and the commands down."),
    e(TOP, "ACTS-B, ACTS", "Tension and compression sub", Cartridge, 1.22, false, "", "", "Measures how hard the string is pulled or pushed, mainly when it is carried on drillpipe."),
    e(TOP, "SAH-F, SAH", "Swivel adapter head", Cartridge, 1.48, false, "", "", "Lets the string turn without twisting the cable or pipe above it."),
    e(TOP, "AH-107, AH", "Adapter joint", Sonde, 0.61, false, "", "", "Connects tools with different ends, or keeps them apart. Measures nothing."),
    e(TOP, "AMS-A, AMS", "Auxiliary measurement sonde", Sonde, 2.40, true, "", "", "Mud temperature, mud resistivity and head tension."),
    e(TOP, "BNS-CCS, BNS", "Bottom nose", Nose, 0.14, false, "", "", "Rounded end that guides the string past ledges."),
    e(NUC, "SGT-N, SGT, SGTL, SGTN", "Gamma ray tool", Windows, 1.67, false, "Gamma Ray 1.40", "SGH-K\nSGC-TB\nSGD-TAB", "Natural radioactivity of the formation. Tells shale from clean rock and matches the depths of different runs."),
    e(NUC, "HNGS, HNGS-B", "Spectral gamma ray tool", Windows, 2.59, false, "", "", "Natural gamma rays split into thorium, uranium and potassium: clay type, and shale volume where uranium misleads the plain gamma ray."),
    e(NUC, "NGT-D, NGT, NGTD", "Spectral gamma ray tool", Windows, 2.62, true, "", "", "Natural gamma rays split into thorium, uranium and potassium, for clay type and shale volume."),
    e(NUC, "CNT-H, CNT, CNL, CNTH, CNTG", "Neutron porosity tool", Bow, 2.21, true, "", "BOW-SPR", "Compensated neutron log. A source sends out neutrons and two detectors count those that return: hydrogen, and so porosity. A bow spring presses the tool against the wall."),
    e(NUC, "HGNS-H, HGNS, HGNSD", "Neutron porosity and gamma ray tool", Bow, 3.31, true, "", "HGR\nHCNT\nBOW-SPR", "Neutron porosity, gamma ray and tool acceleration in one sonde (part of the Platform Express). A bow spring presses it against the wall."),
    e(NUC, "APS-C, APS", "Epithermal neutron porosity tool", Bow, 3.96, false, "", "BOW-SPR", "Neutron porosity from an electronic neutron generator instead of a chemical source. Less affected by shale and salinity."),
    e(NUC, "HILTH-FTB, HILT, HILTH, HILTB, PEX", "Platform Express: neutron, density, gamma ray", Platform, 6.60, false, "Gamma Ray 6.37\nNeutron Far 4.59\nNeutron Near 4.44\nMCFL 0.85\nCaliper 0.71\nDensity 0.59", "HGNS\nHRCC\nHRMS\nMCFL\nBOW-SPR", "Gamma ray, neutron porosity, density, photoelectric factor, microresistivity and caliper in one tool. A bow spring holds the neutron section, and an arm the density pad, against the wall."),
    e(NUC, "LDT-D, LDT, LDL, LDS, TLD", "Density tool", Pad, 4.20, true, "", "", "Litho-density log. Gamma rays from a source on a pad scatter back to its detectors: bulk density for porosity, and the photoelectric factor for rock type. The backup arm is the caliper."),
    e(NUC, "HLDS, HLDT", "Density tool (high temperature)", Pad, 3.83, true, "", "", "Bulk density, photoelectric factor and caliper in hot wells."),
    e(RES, "HAIT-H, HAIT, AIT, AITH, AITM", "Array induction resistivity tool", Array, 4.88, false, "Induction 2.41\nSP SENSOR 0.03", "AHIS-BA\nAHRM-A", "Resistivity at five depths into the formation, 10 to 90 inches, from coils. For fresh or oil-base mud. Also SP and mud resistivity."),
    e(RES, "DIT-E, DIT, DITE, DITD", "Dual induction resistivity tool", Array, 9.60, true, "", "", "Deep and medium induction resistivity with a shallow focused log. For fresh or oil-base mud."),
    e(RES, "HRLT-B, HRLT, HRLA", "Array laterolog resistivity tool", Array, 7.34, true, "", "", "Resistivity at five depths into the formation from focused electrodes. For salty mud and high resistivity."),
    e(RES, "DLT-E, DLT, DLL, DLTE", "Dual laterolog resistivity tool", Array, 8.50, true, "", "", "Deep and shallow resistivity from focused electrodes. For salty mud and high resistivity."),
    e(RES, "ALAT-B, ALAT, ARI", "Azimuthal laterolog tool", Array, 10.13, true, "", "", "Deep resistivity in twelve directions around the hole, with deep and shallow laterologs."),
    e(RES, "SRT-D, SRT, MSFL", "Microresistivity tool", Pad, 3.75, true, "", "", "Resistivity of the flushed zone right behind the wall, from a pad (MicroSFL), with a caliper."),
    e(RES, "MCFL", "Microresistivity device", Pad, 1.00, true, "", "", "Resistivity of the flushed zone and mudcake thickness, from the density pad of the Platform Express."),
    e(SON, "DSST-B, DSST, DSI", "Dipole sonic tool", Array, 15.50, false, "", "", "Compressional, shear and Stoneley slowness, also in soft rock: porosity, rock strength, and ties to seismic."),
    e(SON, "DSLT-H, DSLT, SLT, BHC", "Sonic tool", Array, 7.04, true, "", "", "Compressional slowness for porosity. In casing it records the cement bond log (CBL) and variable density log (VDL)."),
    e(SON, "SDT-C, SDT, ASLT", "Array sonic tool", Array, 11.00, true, "", "", "Compressional, shear and Stoneley slowness from full waveforms."),
    e(SON, "MAST-B, MAST, MSIP", "Sonic Scanner", Array, 12.58, true, "", "", "Slowness in several directions and depths around the hole: stress, damage, anisotropy and cement bond."),
    e(SON, "VSIT-G, VSIT, VSI, CSAT, WST", "Borehole seismic tool", Pad, 3.00, true, "", "", "Geophones clamped to the wall record shots from the surface: checkshots and vertical seismic profiles."),
    e(IMG, "FBST-B, FBST, FMI", "Microresistivity imager (FMI)", Imager, 7.44, true, "", "", "Four arms with pads and flaps press 192 electrodes against the wall: a resistivity picture that shows beds, dips and fractures. For water-base mud."),
    e(IMG, "FMS, MEST", "Formation MicroScanner", Imager, 7.72, false, "", "", "Four pads make a resistivity picture of the wall, for beds, dips and fractures. For water-base mud."),
    e(IMG, "OBMT-B, OBMT, OBMI, OBDT", "Oil-base mud imager", Imager, 5.18, true, "", "", "Four pads make a resistivity picture of the wall through oil-base mud, for beds and dips."),
    e(IMG, "SHDT-A, SHDT, HDT", "Dipmeter", Imager, 9.00, true, "", "", "Four pads follow thin beds around the hole, for the dip and direction of the layers."),
    e(IMG, "UBI, UBI-D", "Ultrasonic borehole imager", Nose, 6.40, true, "", "", "A turning ultrasonic sensor makes a picture of the wall and its exact shape, also in oil-base mud."),
    e(IMG, "GPIT-F, GPIT", "Inclinometer", Cartridge, 1.22, false, "", "", "Deviation and direction of the hole, and which way the tool faces. Places images and dips."),
    e(IMG, "PPC-B, PPC", "Powered caliper", Imager, 2.50, true, "", "", "Four powered arms measure the hole in two directions, and can centre the string or push it aside."),
    e(IMG, "EMS, EMS-A", "Environment sonde", Imager, 4.40, true, "", "", "Hole size from several arms, with mud temperature and mud resistivity."),
    e(NMR, "CMRT-B, CMRT, CMR", "Magnetic resonance tool", Bow, 4.75, false, "CMR Sensor 0.59", "CMRC-BA\nCMRS-BA", "Porosity that does not depend on rock type, with pore sizes, bound and free fluid, and permeability. A bow spring presses it against the wall."),
    e(NMR, "MRX", "Magnetic resonance scanner", Pad, 9.97, true, "", "", "Magnetic resonance at several depths into the formation, for the fluids in place."),
    e(NMR, "ECS-A, ECS", "Elemental spectroscopy tool", Bow, 3.09, true, "", "", "Elements of the rock (silicon, calcium, iron, sulphur and others) from neutron-induced gamma rays: clay, carbonate and matrix density."),
    e(FLU, "MRPC", "MDT power cartridge", Cartridge, 1.52, false, "", "", "Powers and controls the formation tester."),
    e(FLU, "MRPS_1, MRPS", "MDT probe module", Pad, 2.44, true, "", "", "A probe seals against the wall: formation pressure, mobility, and the inlet for fluid samples."),
    e(FLU, "MRHY_1, MRHY", "MDT hydraulic module", Sonde, 2.57, false, "", "", "Hydraulic power for the probes of the formation tester."),
    e(FLU, "MRPO_UD, MRPO", "MDT pumpout module", Sonde, 3.24, false, "", "", "Pumps filtrate out of the formation until clean fluid can be sampled."),
    e(FLU, "LFA, OFA, CFA, MRFA", "MDT fluid analyser", Windows, 1.55, false, "", "MRFA-EA", "Looks through the flowing fluid to tell oil, gas and water, and how clean a sample is."),
    e(FLU, "MRSC_01, MRSC", "MDT sample chamber", Sonde, 1.86, false, "", "", "Holds a fluid sample from the formation (1 gallon)."),
    e(FLU, "MRMS_1, MRMS", "MDT multisample module", Sonde, 4.02, false, "", "BOTT_1 to BOTT_6", "Holds six sample bottles that stay at pressure for the laboratory."),
    e(FLU, "MSCT-A, MSCT", "Rotary sidewall coring tool", Pad, 9.50, true, "", "", "Drills small rock cores from the wall."),
    e(FLU, "CST-G, CST", "Sidewall core gun", Windows, 3.00, true, "", "", "Shoots hollow bullets into the wall and pulls them back with rock samples."),
    e(CSD, "CAL-Y, CAL, CCL", "Casing collar locator", Sonde, 0.80, true, "", "", "Finds the casing collars, to place tools and perforations at the right depth."),
    e(CSD, "SCMT-C, SCMT", "Cement bond tool (slim)", Array, 7.14, true, "", "", "Cement bond, variable density log and a map of the cement around the casing."),
    e(CSD, "USIT-E, USIT, USI, IBC", "Ultrasonic cement and casing imager", Nose, 6.02, false, "", "", "A turning ultrasonic sensor maps the cement behind the casing, and the casing's thickness and wear."),
    e(CSD, "RST-C, RST, RSTC", "Pulsed neutron tool", Windows, 7.00, true, "", "", "Oil and water saturation behind casing, from carbon/oxygen and sigma."),
    e(CSD, "PSPT, PSP, PLT", "Production logging tool", Sonde, 4.00, true, "", "", "Pressure, temperature, fluid density and flow in a producing well."),
];

impl Entry {
    pub fn code(&self) -> &'static str {
        names(self.codes).next().unwrap_or("")
    }

    /// The tool, with lengths in the unit of the string.
    pub fn tool(&self, feet: bool, run: usize) -> Tool {
        let k = if feet { 3.28084 } else { 1.0 };
        let round = |v: f64| (v * k * 100.0).round() / 100.0;
        let sensors: Vec<String> = self.sensors.lines().filter_map(|l| l.rsplit_once(' ')).map(|(n, v)| format!("{n} {}", round(v.parse().unwrap_or(0.0)))).collect();
        Tool { name: self.code().into(), run, shape: self.shape, length: round(self.length), parts: self.parts.into(), sensors: sensors.join("\n"), ..Tool::default() }
    }
}

/// The catalogue's tool of a name like "CNT-H" or "DSST-B 8041".
pub fn lookup(name: &str) -> Option<&'static Entry> {
    let n = name.trim().to_uppercase();
    let is = |c: &str| n.strip_prefix(c).is_some_and(|r| !r.starts_with(|c: char| c.is_alphabetic()));
    let best = |e: &&Entry| names(e.codes).filter(|c| is(c)).map(str::len).max();
    TOOLS.iter().filter(|e| best(e).is_some()).max_by_key(|e| best(e))
}

/// Tools named in words: "Gamma ray", "Neutron".
const WORDS: [(&str, &str); 22] = [
    ("spectral", "HNGS"), ("gamma", "SGT"), ("neutron", "CNT"), ("density", "LDT"), ("induction", "HAIT"), ("laterolog", "DLT"), ("micro", "SRT"), ("dipole", "DSST"),
    ("sonic", "DSLT"), ("image", "FBST"), ("imager", "FBST"), ("dipmeter", "SHDT"), ("resonance", "CMRT"), ("inclin", "GPIT"), ("caliper", "PPC"), ("telemetry", "DTC"),
    ("head", "LEH"), ("collar", "CAL"), ("seismic", "VSIT"), ("cement", "SCMT"), ("joint", "AH"), ("nose", "BNS"),
];

/// What a tool is and what it does: as written, or else known from its name or its shape.
pub fn describe(t: &Tool) -> (String, String) {
    let n = t.name.to_lowercase();
    let known = lookup(&t.name).or_else(|| WORDS.iter().find(|w| n.contains(w.0)).and_then(|w| lookup(w.1)));
    let (kind, text) = known.map(|e| (e.kind, e.text)).unwrap_or_else(|| t.shape.about());
    let or = |v: &str, other: &str| if v.trim().is_empty() { other.to_string() } else { v.trim().to_string() };
    (or(&t.kind, kind), or(&t.text, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_tools() {
        let kind = |n: &str, shape| describe(&Tool { name: n.into(), shape, ..Tool::default() }).0;
        assert_eq!(kind("CNT-H 123", Sonde), "Neutron porosity tool");
        assert_eq!(kind("My tool", Bow), "Neutron porosity tool");
        assert_eq!(kind("Gamma ray", Sonde), "Gamma ray tool");
        assert_eq!(kind("HILTB-FTB", Sonde), "Platform Express: neutron, density, gamma ray");
        // every code leads to its own entry
        for e in &TOOLS {
            for c in names(e.codes) {
                assert_eq!(lookup(c).map(|f| f.codes), Some(e.codes), "{c}");
            }
        }
    }
}
