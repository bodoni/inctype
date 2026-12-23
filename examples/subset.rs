//! Subset a font.
//!
//! ```shell
//! cargo run --example subset -- SourceSerifPro-Regular.otf
//! ```

use inctype::subsetter::Options;
use inctype::{Definition, subset};

macro_rules! ok(($result:expr) => ($result.unwrap()));

fn main() {
    let path = match std::env::args().nth(1) {
        Some(path) => path,
        _ => return eprintln!("Usage: subset <font>"),
    };
    let font = ok!(std::fs::read(path));

    // Keep Basic Latin, and give the glyphs kept consecutive identifiers.
    let definition = Definition::from_code_points(0x20..0x7f);
    let subset = ok!(subset(
        &font,
        &definition,
        &Options {
            complement: false,
            limit: None,
            renumber: true
        }
    ));
    println!("Original font: {} bytes", font.len());
    println!("Subset font: {} bytes", subset.len());
}
