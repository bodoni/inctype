#![feature(test)]

extern crate test;

use std::collections::BTreeSet;
use std::io::Cursor;
use std::path::PathBuf;

use inctype::definition::Definition;
use inctype::encoder::{Mode, Options};
use inctype::{Encoding, encode, extend};
use opentype::Parser;
use test::{Bencher, black_box};
use truetype::Tag;
use truetype::tables::CharacterMapping;
use truetype::tape::Read;

macro_rules! ok(($result:expr) => ($result.unwrap()));

// Define the benchmarks of a function for each way of encoding and each font.
macro_rules! implement(
    ($function:ident { $($mode:ident => $variant:ident,)+ }) => (
        $(
            mod $mode {
                use super::*;

                implement! {
                    @fonts $function, Mode::$variant(Default::default()), {
                        gingham => "Gingham.ttf",
                        kalnia_glaze => "KalniaGlaze[wdth,wght].ttf",
                        source_serif_pro => "SourceSerifPro-Regular.otf",
                    }
                }
            }
        )+
    );
    (@fonts $function:ident, $mode:expr, { $($name:ident => $file_name:literal,)+ }) => (
        $(
            #[bench]
            fn $name(bencher: &mut Bencher) {
                $function(bencher, $file_name, $mode);
            }
        )+
    );
);

mod encode {
    use super::*;

    implement! {
        run {
            glyph_keyed => GlyphKeyed,
            mixed => Mixed,
            table_keyed => TableKeyed,
        }
    }

    fn run(bencher: &mut Bencher, file_name: &str, mode: Mode) {
        let data = load(file_name);
        let (_, options) = setup(&data, mode);
        bencher.iter(|| black_box(ok!(encode(&data, &options))));
    }
}

mod extend {
    use super::*;

    implement! {
        run {
            glyph_keyed => GlyphKeyed,
            mixed => Mixed,
            table_keyed => TableKeyed,
        }
    }

    // Extend the initial font to cover all the code points.
    fn run(bencher: &mut Bencher, file_name: &str, mode: Mode) {
        let data = load(file_name);
        let (definition, options) = setup(&data, mode);
        let Encoding { font, patches } = ok!(encode(&data, &options));
        bencher.iter(|| {
            black_box(ok!(extend(&font, &definition, |url| {
                Ok(ok!(patches.iter().find(|(other, _)| other == url))
                    .1
                    .clone())
            })))
        });
    }
}

fn load(file_name: &str) -> Vec<u8> {
    let path = PathBuf::from("tests").join("fixtures").join(file_name);
    ok!(std::fs::read(path))
}

// Return all the code points of a font and the options splitting them into a base and segments
// of equal size.
fn setup(data: &[u8], mode: Mode) -> (Definition, Options) {
    const SEGMENT_COUNT: usize = 4;

    let font = ok!(Parser::read(&mut Cursor::new(data)));
    let record = ok!(font
        .offsets
        .records
        .iter()
        .find(|record| record.tag == Tag(*b"cmap")));
    let range = record.offset as usize..(record.offset + record.size) as usize;
    let cmap: CharacterMapping = ok!(Cursor::new(&data[range]).take());
    let code_points = ok!(ok!(cmap.select()).mapping::<u32>())
        .into_keys()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let size = code_points.len().div_ceil(SEGMENT_COUNT + 1).max(1);
    let mut chunks = code_points.chunks(size);
    let base = Definition::from_code_points(chunks.next().unwrap_or_default().iter().copied());
    let segments = chunks
        .map(|chunk| Definition::from_code_points(chunk.iter().copied()))
        .collect::<Vec<_>>();
    // Compress as fast as possible so that the encoder itself is measured.
    let options = Options {
        mode,
        base,
        segments,
        quality: 0,
        ..Default::default()
    };
    (Definition::from_code_points(code_points), options)
}
