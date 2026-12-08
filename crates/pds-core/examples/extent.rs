fn main() {
    for a in std::env::args().skip(1) {
        let mut fonts = pds_core::FontLibrary::new(pds_core::FontSet::Original);
        let s = pds_core::load(&std::fs::read(&a).unwrap(), &mut fonts).unwrap();
        let (mut lo, mut hi, mut n) = (0f32, 0f32, 0);
        for p in &s.items {
            let c = p.clip.unwrap_or([f32::MIN, 0.0, f32::MAX, 0.0]);
            let (x0, x1) = (p.bbox[0].max(c[0]), p.bbox[2].min(c[2]));
            if x1 > s.width + 5.0 || x0 < -5.0 { n += 1; }
            lo = lo.min(x0); hi = hi.max(x1);
        }
        println!("{a} width {} x {lo}..{hi} out {n}", s.width);
    }
}
