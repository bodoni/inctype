//! Encode a font, and extend the initial font with the first patch.
//!
//! ```shell
//! cargo run --example encode -- SourceSerifPro-Regular.otf
//! ```

use inctype::encoder::Options;
use inctype::template::Operation;
use inctype::{Definition, Template, apply, encode};

macro_rules! ok(($result:expr) => ($result.unwrap()));

fn main() {
    let path = match std::env::args().nth(1) {
        Some(path) => path,
        _ => return eprintln!("Usage: encode <font>"),
    };
    let font = ok!(std::fs::read(path));

    // Keep Basic Latin in the initial font, and put the rest into two segments.
    let options = Options {
        base: Definition::from_code_points(0x20..0x7f),
        segments: vec![
            Definition::from_code_points(0xa0..0x100),
            Definition::from_code_points(0x100..0x180),
        ],
        // Address each patch by its identifier followed by an extension.
        template: Template::from_iter([Operation::ID32, Operation::Literal(".ifgk".into())]),
        ..Default::default()
    };
    let encoding = ok!(encode(&font, &options));
    println!("Original font: {} bytes", font.len());
    println!("Initial font: {} bytes", encoding.font.len());
    // The patches of the two segments are followed by those of the features that are not used
    // by default, such as old-style figures.
    for (url, data) in encoding.patches.iter() {
        println!("Patch {url}: {} bytes", data.len());
    }

    // Extend the initial font with the first patch.
    if !encoding.patches.is_empty() {
        let font = ok!(apply(&encoding.font, &encoding.patches[..1]));
        println!("Extended font: {} bytes", font.len());
    }
}
