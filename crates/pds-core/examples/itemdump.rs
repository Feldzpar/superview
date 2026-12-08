use pds_core::scene::Item;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (y0, y1): (f32, f32) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let mut fonts = pds_core::FontLibrary::new(pds_core::FontSet::Original);
    let s = pds_core::load(&std::fs::read(&a[1]).unwrap(), &mut fonts).unwrap();
    println!("{:?}", s.info);
    for p in &s.items {
        match &p.item {
            Item::Text { font, x, base, text, glyphs, scale, color, angle, wide, .. } if *base > y0 && *base < y1 => println!("T {base:.1} {x:.1} w{:.0} {font} em{:.1} k{wide:.1} a{angle:.1} {:?} {text:?}", glyphs.last().map(|g| g.1).unwrap_or(0.0), scale * pds_core::font::ORU, (color.0, color.1, color.2)),
            Item::Line { a, b, stroke } if a.1 > y0 && a.1 < y1 => println!("L {:.1} {:.1} -> {:.1} {:.1} w{} {:?} d{}", a.1, a.0, b.1, b.0, stroke.width, stroke.color, stroke.dash.is_some()),
            Item::Polyline { pts, stroke, .. } if pts.len() < 4 && pts[0].1 > y0 && pts[0].1 < y1 => println!("P {pts:?} w{} {:?} d{}", stroke.width, stroke.color, stroke.dash.is_some()),
            Item::Rect { x, y, w, h, fill, stroke } if *y > y0 && *y < y1 => println!("R {y:.1} {x:.1} {w:.1}x{h:.1} {:?} s{}", fill.as_ref().map(|f| (f.color, f.pattern.is_some())), stroke.is_some()),
            _ => {}
        }
    }
}
