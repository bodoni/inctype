//! Encode a font, and extend the initial font to cover a character.
//!
//! ```shell
//! cargo run --example encode -- SourceSerifPro-Regular.otf
//! ```

use inctype::encoder::Options;
use inctype::template::Operation;
use inctype::{Definition, Template, encode, extend};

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
        template: Template::from_iter([Operation::ID32, Operation::Literal(".patch".into())]),
        ..Default::default()
    };
    let encoding = ok!(encode(&font, &options));
    println!("Original font: {} bytes", font.len());
    println!("Initial font: {} bytes", encoding.font.len());
    // The patches with the outlines of the two segments are followed by those of the rest of
    // the font and of the features that are not used by default, such as old-style figures,
    // and then by the patch with the other tables.
    for (url, data) in encoding.patches.iter() {
        println!("Patch {url}: {} bytes", data.len());
    }

    // Extend the initial font to cover a character of the first segment, fetching the patches
    // that it takes.
    let definition = Definition::from_code_points([0xe9]);
    let font = ok!(extend(&encoding.font, &definition, |url| {
        let (_, data) = ok!(encoding.patches.iter().find(|(other, _)| other == url));
        println!("Fetched {url}");
        Ok(data.clone())
    }));
    println!("Extended font: {} bytes", font.len());
}
