//! extract in.pds out.ext [las3]: write a log's data (csv, prn, las, dlis).
use pds_core::datafile::{write, DataFormat, Request};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut fonts = pds_core::FontLibrary::new(pds_core::FontSet::Original);
    let (s, raw) = pds_core::load_raw(&std::fs::read(&a[1]).unwrap(), &mut fonts).unwrap();
    let d = pds_core::data::extract(&s, &raw);
    let (stem, ext) = a[2].rsplit_once('.').unwrap();
    let f = match ext {
        "las" if a.len() > 3 => DataFormat::Las3,
        e => DataFormat::ALL.into_iter().find(|f| f.ext() == e).unwrap(),
    };
    for (n, b) in write(&d, &Request::new(f)) {
        std::fs::write(format!("{stem}{n}.{ext}"), b).unwrap();
    }
}
