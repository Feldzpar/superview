//! Build a template with data from another log: create <template name|plan.json> <data.pds|-> <out.pds>
use pds_core::{compose, create, data, FontLibrary, FontSet};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut fonts = FontLibrary::new(FontSet::Original);
    let mut plan = match std::fs::read_to_string(&a[1]) {
        Ok(s) => create::Plan::from_json(&s).expect("plan"),
        _ => create::templates().into_iter().find(|t| t.name == a[1]).expect("no such template"),
    };
    let mut log = data::LogData::default();
    if a[2] != "-" {
        let bytes = std::fs::read(&a[2]).expect("data");
        let (scene, raw) = pds_core::load_raw(&bytes, &mut fonts).expect("decode");
        log = data::extract(&scene, &raw);
        plan.learn(&log);
    }
    let b = compose::build(&plan, &log.sections, &mut fonts, None);
    b.notes.iter().for_each(|n| println!("note: {n}"));
    println!("{:?}  {} bytes", b.parts, b.pds.len());
    std::fs::write(&a[3], b.pds).expect("write");
}
