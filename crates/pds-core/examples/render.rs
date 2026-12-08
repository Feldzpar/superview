//! Render a PDS file to PNG: cargo run --release -p pds-core --example render -- <in.pds> <out.png> [zoom] [free]
use pds_core::{render::render_page, FontLibrary, FontSet};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("usage: render <in.pds> <out.png> [zoom] [free]");
        std::process::exit(2);
    }
    let zoom: f32 = a.get(3).and_then(|z| z.parse().ok()).unwrap_or(1.0);
    // fourth argument "free" uses the free look-alike fonts; anything else the originals
    let set = if a.get(4).is_some_and(|v| v == "free") { FontSet::Free } else { FontSet::Original };
    let mut fonts = FontLibrary::new(set);
    let t = std::time::Instant::now();
    let data = std::fs::read(&a[1]).expect("read input");
    let scene = pds_core::load(&data, &mut fonts).expect("decode");
    let t_load = t.elapsed();
    // PDS_CRISP=1 renders without anti-aliasing, like the original's raster output
    let pix = if std::env::var_os("PDS_CRISP").is_some() {
        let view = pds_core::render::View {
            x0: 0.0,
            y0: 0.0,
            zoom,
            width: (scene.width * zoom).ceil() as u32,
            height: (scene.height * zoom).ceil() as u32,
        };
        let mut pix = tiny_skia::Pixmap::new(view.width.max(1), view.height.max(1)).expect("pixmap");
        let mut r = pds_core::render::Renderer::default();
        r.anti_alias = false;
        r.render(&scene, &mut fonts, &view, &mut pix);
        pix
    } else {
        render_page(&scene, &mut fonts, zoom).expect("pixmap")
    };
    let t_all = t.elapsed();
    pix.save_png(&a[2]).expect("save png");
    println!("{} items, page {}x{}, fonts {:?}", scene.items.len(), scene.width, scene.height, fonts.loaded());
    println!("decode+interpret {:?}, render {:?}", t_load, t_all - t_load);
    for w in &scene.warnings { println!("warning: {w}"); }
    for (k, v) in &scene.info { println!("info: {k} = {v}"); }
}
