//! Encode a font in one of the three ways.
//!
//! ```shell
//! cargo run --example encode -- SourceSerifPro-Regular.otf
//! cargo run --example encode -- SourceSerifPro-Regular.otf glyph-keyed
//! cargo run --example encode -- SourceSerifPro-Regular.otf table-keyed
//! ```

use inctype::encoder::{Mode, Options};
use inctype::{Definition, encode};

macro_rules! ok(($result:expr) => ($result.unwrap()));

fn main() {
    let mut arguments = std::env::args().skip(1);
    let (path, mode) = match (arguments.next(), arguments.next().as_deref()) {
        // The outlines come by glyph-keyed patches and the other tables by table-keyed ones.
        (Some(path), None | Some("mixed")) => (path, Mode::Mixed(Default::default())),
        // Only the outlines come by patches, which are independent of each other.
        (Some(path), Some("glyph-keyed")) => (path, Mode::GlyphKeyed(Default::default())),
        // All the tables come by patches, which are applied one after another.
        (Some(path), Some("table-keyed")) => (path, Mode::TableKeyed(Default::default())),
        _ => return eprintln!("Usage: encode <font> [mixed|glyph-keyed|table-keyed]"),
    };
    let font = ok!(std::fs::read(path));

    // Keep Basic Latin in the initial font, and put the rest into two segments.
    let options = Options {
        mode,
        base: Definition::from_code_points(0x20..0x7f),
        segments: vec![
            Definition::from_code_points(0xa0..0x100),
            Definition::from_code_points(0x100..0x180),
        ],
        ..Default::default()
    };
    let encoding = ok!(encode(&font, &options));
    println!("Original font: {} bytes", font.len());
    println!("Initial font: {} bytes", encoding.font.len());
    for (url, data) in encoding.patches.iter() {
        println!("Patch {url}: {} bytes", data.len());
    }
}
