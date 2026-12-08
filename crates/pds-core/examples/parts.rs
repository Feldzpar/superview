//! One of every kind of section, with made-up data, to compare renderers: parts <out.pds>
use pds_core::{compose, create::*, data::*, FontLibrary, FontSet};

fn main() {
    let out = std::env::args().nth(1).expect("out.pds");
    let depth = |i: usize| 1000.0 + i as f64 * 0.1;
    let chan = |name: &str, unit: &str, f: &dyn Fn(usize) -> Vec<f32>| {
        let data: Vec<(f64, Vec<f32>)> = (0..400).map(|i| (depth(i), f(i))).collect();
        Channel { name: name.into(), unit: unit.into(), desc: String::new(), dim: data[0].1.len(), scale: None, data, sparse: false }
    };
    let s = |i: usize, k: f32| (i as f32 * k).sin();
    let mut dip = chan("DPTR", "deg", &|i| vec![30.0 + 20.0 * s(i, 0.05)]);
    let mut az = chan("DPAZ", "deg", &|i| vec![(i * 7 % 360) as f32]);
    for c in [&mut dip, &mut az] {
        c.data = c.data.iter().step_by(12).cloned().collect();
    }
    let sec = Section {
        name: "Test".into(),
        unit: "m".into(),
        y: (0.0, 0.0),
        channels: vec![
            chan("GR", "gAPI", &|i| vec![if (100..120).contains(&i) { f32::NAN } else { 75.0 + 60.0 * s(i, 0.1) }]),
            chan("CALI", "in", &|i| vec![9.0 + s(i, 0.03)]),
            chan("BS", "in", &|_| vec![8.5]),
            chan("PHIE", "v/v", &|i| vec![0.15 + 0.1 * s(i, 0.07)]),
            chan("FMI", "", &|i| (0..180).map(|k| (i as f32 * 0.2 + (k as f32 * 0.035).sin() * 8.0).sin() + (k * i % 7) as f32 * 0.05).collect()),
            chan("VDL", "", &|i| (0..256).map(|k| ((k as f32 - 60.0 + 10.0 * s(i, 0.05)) * 0.3).sin() * (-(k as f32 - 90.0).powi(2) / 4000.0).exp()).collect()),
            dip,
            az,
        ],
    };
    let curve = |c: &str| trace(sec.channels.iter().find(|x| x.name == c).unwrap());
    let shade = |c: &str, o: &str, p: &str, col: Color| Trace { draw: Draw::Fill, channel: c.into(), other: o.into(), pattern: p.into(), name: p.into(), color: col, ..Trace::default() };
    let t = |l: f32, r: f32, grid: Grid, traces: Vec<Trace>| Track { left: l, right: r, grid, traces };
    let log = Log {
        format: "EVERYTHING".into(),
        scale: 200.0,
        tracks: vec![
            t(0.0, 350.0, Grid::Linear, vec![shade("GR", "left", "Shale", [0, 127, 0]), shade("GR", "right", "Sand", [200, 120, 0]), shade("CALI", "BS", "Solid", [255, 191, 63]), curve("GR"), curve("CALI"), curve("BS")]),
            t(350.0, 450.0, Grid::Depth, vec![]),
            t(450.0, 800.0, Grid::None, vec![Trace { draw: Draw::Image, channel: "FMI".into(), palette: "Bronze".into(), ..Trace::default() }]),
            t(800.0, 1100.0, Grid::Linear, vec![Trace { draw: Draw::Dips, channel: "DPTR".into(), other: "DPAZ".into(), left: 0.0, right: 90.0, ..Trace::default() }]),
            t(1100.0, 1350.0, Grid::None, vec![Trace { draw: Draw::Image, channel: "VDL".into(), palette: "Gray".into(), ..Trace::default() }]),
            t(1350.0, 1650.0, Grid::None, vec![Trace { draw: Draw::Wave, channel: "VDL".into(), ..Trace::default() }]),
        ],
        notes: vec![Note { depth: 1010.0, x: 100.0, text: "A note".into() }],
        ..Log::default()
    };
    let mut pm = tiny_skia::Pixmap::new(300, 200).unwrap();
    for (i, p) in pm.pixels_mut().iter_mut().enumerate() {
        let (x, y) = (i % 300, i / 300);
        *p = tiny_skia::PremultipliedColorU8::from_rgba((x * 255 / 300) as u8, (y * 255 / 200) as u8, ((x / 30 + y / 30) % 2 * 200) as u8, 255).unwrap();
    }
    let png = pm.encode_png().unwrap();
    let mut plan = Plan { well: vec![], ..templates().remove(0) };
    plan.logo = Some(Picture { png: png.clone(), ..Picture::default() });
    for (k, v) in [("CN", "Test Company"), ("WN", "Test 1"), ("SRVC", "Acme Logging")] {
        plan.set(k, v);
    }
    plan.parts = Kind::all().into_iter().map(|(_, _, k)| Part::new(k)).collect();
    for p in &mut plan.parts {
        match &mut p.kind {
            Kind::Log(l) => *l = log.clone(),
            Kind::Picture(g) => *g = Picture { png: png.clone(), title: "Core photo".into(), width: 600.0, ..Picture::default() },
            Kind::Graph(g) => {
                g.x.channel = "GR".into();
                g.y.channel = "PHIE".into();
                g.x.from = 0.0;
                g.x.to = 0.0;
                g.y = Axis { channel: "PHIE".into(), ..Axis::default() };
            }
            _ => {}
        }
    }
    for plot in [Plot::Rose, Plot::Histogram, Plot::Lines] {
        let x = if plot == Plot::Rose { "DPAZ" } else { "GR" };
        let g = Graph { title: "Graph".into(), plot, x: Axis { channel: x.into(), ..Axis::default() }, y: Axis { channel: "CALI".into(), ..Axis::default() }, height: 600.0, ..Graph::default() };
        plan.parts.push(Part::new(Kind::Graph(g)));
    }
    let b = compose::build(&plan, &[sec], &mut FontLibrary::new(FontSet::Original), None);
    b.notes.iter().for_each(|n| println!("note: {n}"));
    for (i, a, e) in &b.parts {
        println!("{a:6} {e:6} {}", plan.parts[*i].name);
    }
    std::fs::write(&out, b.pds).unwrap();
    std::fs::write(out.replace(".pds", ".json"), plan.to_json()).unwrap();
}
