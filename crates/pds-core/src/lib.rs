//! pds-core: reading and rendering Schlumberger PDS log graphics.
//!
//! - [`stream`]: byte-level decoding into messages and tokens
//! - [`interp`]: interpretation into a display list ([`scene`])
//! - [`font`]: Bitstream Fontware outline fonts from a PDSView installation
//! - [`render`]: rasterization of the visible part of a scene

pub mod outline;
pub mod catalog;
pub mod compose;
pub mod create;
pub mod import;
pub mod data;
pub mod datafile;
pub mod font;
pub mod interp;
pub mod library;
pub mod prelude;
pub mod opcodes;
pub mod raw;
pub mod render;
pub mod scene;
pub mod stream;
pub mod write;

pub use font::{FontLibrary, FontSet};
pub use interp::{load, load_raw};
pub use render::{Renderer, View};
pub use scene::Scene;

/// A text item in the built-in fonts, for drawing on top of a log (annotations): `font` is a
/// PDS font name such as "HELN", `size` the em in page units, (x, base) the start of the
/// baseline on the page. Text with Cyrillic letters is drawn in the Cyrillic font.
pub fn text_item(fonts: &mut FontLibrary, font: &str, size: f32, x: f32, base: f32, text: &str, color: scene::Rgb) -> scene::Item {
    let scale = size / font::ORU;
    let cyrillic = text.chars().any(|c| ('\u{401}'..='\u{45f}').contains(&c));
    let (font, text) = if cyrillic {
        // the Cyrillic fonts follow ISO 8859-5
        let code = |c: char| match c as u32 {
            0x2116 => '\u{f0}',
            u @ 0x401..=0x45f => char::from_u32(u - 0x401 + 0xa1).unwrap_or(' '),
            _ => c,
        };
        (format!("CYR{}", &font[3..]), text.chars().map(code).collect::<String>())
    } else {
        (font.to_string(), text.to_string())
    };
    let mut glyphs = vec![];
    let mut adv = 0.0f32;
    if let Some(f) = fonts.get(&font) {
        for c in text.chars() {
            let code = u16::try_from(c as u32).ok().filter(|c| f.has(*c)).unwrap_or(32);
            if code != 32 {
                glyphs.push((code, adv));
            }
            adv += f.advance(code).unwrap_or(0) as f32 * scale;
        }
    }
    scene::Item::Text { font, x, base, angle: 0.0, scale, wide: 1.0, glyphs, color, text }
}

/// Width of a text in page units (see `text_item`).
pub fn text_width(fonts: &mut FontLibrary, font: &str, size: f32, text: &str) -> f32 {
    match text_item(fonts, font, size, 0.0, 0.0, text, scene::Rgb::BLACK) {
        scene::Item::Text { glyphs, scale, font, text, .. } => {
            let last = text.chars().last().unwrap_or(' ');
            let extra = fonts.get(&font).and_then(|f| f.advance(last as u16)).unwrap_or(0) as f32 * scale;
            glyphs.last().map(|g| g.1).unwrap_or(0.0) + extra
        }
        _ => 0.0,
    }
}
