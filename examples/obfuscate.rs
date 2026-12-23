//! Subset a font, and obfuscate its names as part of that.
//!
//! ```shell
//! cargo run --example obfuscate -- SourceSerifPro-Regular.otf
//! ```

use std::io::Cursor;

use inctype::Definition;
use inctype::opentype::Builder;
use inctype::opentype::truetype::tables::Names;
use inctype::subsetter::{Options, prune};

macro_rules! ok(($result:expr) => ($result.unwrap()));

fn main() {
    let path = match std::env::args().nth(1) {
        Some(path) => path,
        _ => return eprintln!("Usage: obfuscate <font>"),
    };
    let data = ok!(std::fs::read(path));

    // The tables are read once, and they are subset and edited in place.
    let mut font = ok!(Builder::read(&mut Cursor::new(&data)));

    // Keep Basic Latin, and give the glyphs kept consecutive identifiers.
    let definition = Definition::from_code_points(0x20..0x7f);
    ok!(prune(
        &mut font,
        &definition,
        &Options {
            complement: false,
            limit: None,
            renumber: true
        }
    ));

    if let Some(table) = ok!(font.take::<Names>()) {
        let records = table
            .iter()
            .map(|(id, value)| (id, value.unwrap_or_default()))
            .filter_map(|(id, value)| match u16::from(id.3) {
                // Set the family name to an empty string.
                1 => Some((id, Default::default())),
                // Set the subfamily name to Regular.
                2 => Some((id, "Regular".to_string())),
                // Retain but obfuscate the unique identifier, full name, and PostScript name.
                3 | 4 | 6 => Some((id, "?".to_string())),
                // Retain all nonstandard names.
                number if number > 255 => Some((id, value)),
                // Discard all other standard names.
                _ => None,
            });
        let language_tags = table.language_tags().map(Option::unwrap_or_default);
        let table = ok!(Names::from_records(
            records,
            language_tags,
            &mut Default::default(),
        ));
        ok!(font.set(&table));
    }

    let mut tape = Cursor::new(vec![]);
    ok!(font.write(&mut tape));
    let font = tape.into_inner();
    println!("Original font: {} bytes", data.len());
    println!("Obfuscated subset font: {} bytes", font.len());
}
