//! What the data of any file looks like: datadump <file> [channel to list]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut fonts = pds_core::FontLibrary::new(pds_core::FontSet::Original);
    let d = pds_core::import::read(&std::fs::read(&a[1]).unwrap(), &mut fonts).expect("data");
    println!("{:?}", d.info);
    for s in &d.sections {
        let r = s.range();
        println!("## {} {} {:.3}..{:.3} page y {:?}", s.name, s.unit, r.0, r.1, s.y);
        for c in &s.channels {
            let v = c.data.iter().flat_map(|d| d.1.iter().copied());
            let (lo, hi) = v.fold((f32::MAX, f32::MIN), |m, v| (m.0.min(v), m.1.max(v)));
            if a.get(2) == Some(&c.name) {
                for d in &c.data {
                    println!("{:.4} {:?}", d.0, d.1);
                }
            }
            println!("  {:16} {:8} dim {:3} n {:6} step {:.4} {:?} {lo}..{hi}  {}", c.name, c.unit, c.dim, c.data.len(), c.spacing(), c.scale, c.desc);
        }
    }
}
