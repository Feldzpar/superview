fn main() {
    for a in std::env::args().skip(1) {
        let mut fonts = pds_core::FontLibrary::new(pds_core::FontSet::Original);
        let s = pds_core::load(&std::fs::read(&a).unwrap(), &mut fonts).unwrap();
        println!("## {a} {}", s.height);
        for h in pds_core::outline::outline(&s) { println!("{:8.0} {}{}", h.y, if h.sub {"    "} else {""}, h.name); }
    }
}
