//! Encode a font, and extend the initial font to cover a character.
//!
//! ```shell
//! cargo run --example extend -- SourceSerifPro-Regular.otf
//! ```

use inctype::encoder::Options;
use inctype::{Definition, apply, encode, select};

macro_rules! ok(($result:expr) => ($result.unwrap()));

fn main() {
    let path = match std::env::args().nth(1) {
        Some(path) => path,
        _ => return eprintln!("Usage: extend <font>"),
    };
    let font = ok!(std::fs::read(path));

    // Keep Basic Latin in the initial font, and put the rest into two segments.
    let options = Options {
        base: Definition::from_code_points(0x20..0x7f),
        segments: vec![
            Definition::from_code_points(0xa0..0x100),
            Definition::from_code_points(0x100..0x180),
        ],
        ..Default::default()
    };
    let encoding = ok!(encode(&font, &options));
    println!("Initial font: {} bytes", encoding.font.len());

    // Select the patches that a character of the first segment needs, fetch and apply them,
    // and repeat until nothing is needed, which is what `inctype::extend` does on its own.
    let definition = Definition::from_code_points(['é' as u32]);
    let mut font = encoding.font.clone();
    loop {
        let urls = ok!(select(&font, &definition));
        if urls.is_empty() {
            break;
        }
        println!("Selected patches: {}", urls.join(", "));
        // A table-keyed patch is applied alone, and the rest is selected again afterward.
        let patches = encoding
            .patches
            .iter()
            .filter(|(url, _)| urls.contains(url))
            .cloned()
            .collect::<Vec<_>>();
        font = ok!(apply(&font, &patches));
        println!("Extended font: {} bytes", font.len());
    }
}
