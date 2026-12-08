//! The parts of a log, for its object tree. A PDS file does not name them, so they are found by
//! their headings.

use crate::font::ORU;
use crate::scene::{Item, Scene};

#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub name: String,
    /// Where the part starts on the page.
    pub y: f32,
    /// Within the part before it.
    pub sub: bool,
}

/// Headings that mean the same in every log: text, name, part of another one.
const KNOWN: [(&str, &str, bool); 13] = [
    ("COMPANY:", "Header", false),
    ("DEPTH SUMMARY LISTING", "Depth summary", false),
    ("DISCLAIMER", "Disclaimer", false),
    ("REMARKS: RUN NUMBER 1", "Remarks", false),
    ("OTHER SERVICES1", "Remarks", false),
    ("EQUIPMENT DESCRIPTION", "Tool string", false),
    ("TOOL DESCRIPTIONS", "Tool descriptions", true),
    ("Well Schematic", "Well sketch", false),
    ("Schlumberger Job Event Summary", "Job events", false),
    ("Calibrations", "Calibrations", false),
    ("Calibration and Check Summary", "Calibrations", false),
    ("Parameters", "Parameters", true),
    ("PARAMETER SUMMARY", "Parameters", true),
];

/// The parts from the top down.
pub fn outline(scene: &Scene) -> Vec<Heading> {
    let mut texts: Vec<(f32, f32, String)> = vec![];
    for p in &scene.items {
        if let Item::Text { base, scale, text, angle, .. } = &p.item {
            let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if *angle == 0.0 && t.chars().filter(|c| c.is_alphabetic()).count() > 2 {
                texts.push((*base, scale * ORU, t));
            }
        }
    }
    texts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<Heading> = vec![];
    for (i, (y, em, t)) in texts.iter().enumerate() {
        let (name, sub) = if let Some(k) = KNOWN.iter().find(|k| k.0.eq_ignore_ascii_case(t)) {
            if k.1 == "Header" && (out.iter().any(|h| h.name == "Header") || *y > 2500.0) {
                // the header's fields again, at the end of the log
                if scene.height - y > 1500.0 || out.last().is_some_and(|h| h.name == "Footer") {
                    continue;
                }
                ("Footer".to_string(), false)
            } else {
                (k.1.to_string(), k.2)
            }
        } else if let Some((_, f)) = t.split_once("Format:") {
            // " Format: NAME  Vertical Scale: 1:200  Graphics File Created: ..."
            let f = f.split("Graphics File").next().unwrap_or(f).replace("Vertical Scale: ", " ");
            (format!("Log {}", f.split_whitespace().take(5).collect::<Vec<_>>().join(" ")), true)
        } else {
            // a title with a line of its own
            let near = |j: usize| texts.get(j).is_some_and(|o| (o.0 - y).abs() < 6.0);
            let alone = !near(i + 1) && (i == 0 || !near(i - 1));
            let value = scene.info.iter().any(|v| v.1.eq_ignore_ascii_case(t));
            let tool = *em > 31.0 && *em < 33.0 && out.iter().rev().find(|h| !h.sub).is_some_and(|h| h.name == "Tool string") && !t.contains(' ');
            if !tool && *em < 36.0 || !alone || value || t.contains("DLIS Files") || t.starts_with("OP System") || t.len() > 60 || t.ends_with(':') || t.ends_with('.') {
                continue;
            }
            if out.last().is_some_and(|h| h.name == "Footer") {
                break;
            }
            (t.clone(), *em < 41.0)
        };
        // a heading of several lines
        if out.last().is_some_and(|l| l.name == name && y - l.y < 2400.0 || !sub && !l.sub && (y - l.y < 130.0 || l.name == "Well sketch" && y - l.y < 2200.0)) {
            continue;
        }
        out.push(Heading { name, y: (y - 60.0).max(0.0), sub });
    }
    // parts before the first title stand on their own
    out.iter_mut().take_while(|h| h.sub).for_each(|h| h.sub = false);
    if out.first().is_some_and(|h| h.y > 1000.0 && h.name != "Header") {
        out.insert(0, Heading { name: "Top".into(), y: 0.0, sub: false });
    }
    out
}
