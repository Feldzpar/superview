//! Lists the data behind a log's drawing: rawdump file.pds
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut fonts = pds_core::FontLibrary::new(pds_core::FontSet::Original);
    let (s, raw) = pds_core::load_raw(&std::fs::read(&a[1]).unwrap(), &mut fonts).unwrap();
    println!("page {} x {} up {}", s.width, s.height, s.up);
    for c in &raw.curves {
        let (lo, hi) = c.pts.iter().fold((f32::MAX, f32::MIN), |m, p| (m.0.min(p.1), m.1.max(p.1)));
        println!("curve {:18} p{} {:24} {:?} w{} {} {} {} v {}..{} x {}..{} n {} y {:.1}..{:.1} val {}..{}", c.src, c.pass, c.entity, (c.color.0, c.color.1, c.color.2), c.width, if c.dashed { "dash" } else { "" }, if c.wrap { "wrap" } else { "" }, if c.bound { "bound" } else { "" }, c.l, c.r, c.xl, c.xr, c.pts.len(), c.pts[0].0, c.pts.last().unwrap().0, lo, hi);
    }
    for c in &raw.arrays {
        println!("array {:18} p{} image {} edge {:?} x {}..{} n {} y {:.1}..{:.1} first {:?}", c.src, c.pass, c.image, c.edge, c.xl, c.xr, c.pts.len(), c.pts[0].0, c.pts.last().unwrap().0, &c.pts[c.pts.len() / 2].1);
    }
    for c in &raw.areas {
        println!("area {:?} {:?} both {} {:?} pat {} x {}..{} y {:?}", c.a, c.b, c.both, (c.color.0, c.color.1, c.color.2), c.pattern.is_some(), c.xl, c.xr, c.y);
    }
}
