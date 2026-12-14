#![feature(test)]

extern crate test;

use std::collections::BTreeSet;
use std::io::Cursor;
use std::path::PathBuf;

use inctype::definition::Definition;
use inctype::encoder::Options;
use inctype::template::Operation;
use inctype::{Encoding, Template, apply, encode};
use opentype::Font;
use test::{Bencher, black_box};
use truetype::Tag;
use truetype::tables::CharacterMapping;
use truetype::tape::Read;

macro_rules! ok(($result:expr) => ($result.unwrap()));

mod apply {
    use super::*;

    #[bench]
    fn gingham(bencher: &mut Bencher) {
        run(bencher, "Gingham.ttf");
    }

    #[bench]
    fn kalnia_glaze(bencher: &mut Bencher) {
        run(bencher, "KalniaGlaze[wdth,wght].ttf");
    }

    #[bench]
    fn source_serif_pro(bencher: &mut Bencher) {
        run(bencher, "SourceSerifPro-Regular.otf");
    }

    fn run(bencher: &mut Bencher, file_name: &str) {
        let data = load(file_name);
        let encoding = setup(&data);
        bencher.iter(|| black_box(ok!(apply(&encoding.font, &encoding.patches))));
    }
}

mod encode {
    use super::*;

    #[bench]
    fn gingham(bencher: &mut Bencher) {
        run(bencher, "Gingham.ttf");
    }

    #[bench]
    fn kalnia_glaze(bencher: &mut Bencher) {
        run(bencher, "KalniaGlaze[wdth,wght].ttf");
    }

    #[bench]
    fn source_serif_pro(bencher: &mut Bencher) {
        run(bencher, "SourceSerifPro-Regular.otf");
    }

    fn run(bencher: &mut Bencher, file_name: &str) {
        let data = load(file_name);
        bencher.iter(|| black_box(setup(&data)));
    }
}

fn load(file_name: &str) -> Vec<u8> {
    let path = PathBuf::from("tests").join("fixtures").join(file_name);
    ok!(std::fs::read(path))
}

// Encode a font, splitting its code points into a base and segments of 20 code points each.
fn setup(data: &[u8]) -> Encoding {
    let font = ok!(Font::read(&mut Cursor::new(data)));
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
    let mut chunks = code_points.chunks(20);
    let base = Definition::from_code_points(chunks.next().unwrap_or_default().iter().copied());
    let segments = chunks
        .map(|chunk| Definition::from_code_points(chunk.iter().copied()))
        .collect::<Vec<_>>();
    // Compress as fast as possible so that the encoder itself is measured.
    let options = Options {
        base,
        segments,
        template: Template::from_iter([Operation::ID32]),
        quality: 0,
        ..Default::default()
    };
    ok!(encode(data, &options))
}
