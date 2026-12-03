#[macro_use]
mod support;

use std::collections::BTreeSet;
use std::io::Cursor;

use inctype::encoder::Options;
use inctype::patch::Map;
use inctype::subset::Subset;
use inctype::tape::Read;
use inctype::template::Operation;
use inctype::{Template, apply, encode};
use opentype::Font;
use opentype::postscript::compact1::FontSet;
use opentype::tables::GlyphVariations;
use truetype::Tag;
use truetype::tables::glyph_data;
use truetype::tables::{CharacterMapping, FontHeader, GlyphMapping, MaximumProfile};

use crate::support::Fixture;

#[test]
fn round_trip() {
    for fixture in [
        Fixture::Gingham,
        Fixture::KalniaGlaze,
        Fixture::SourceSerifPro,
    ] {
        let data = fixture.data();
        let (base, segments) = segment(&data, 20);
        let template = Template::from_iter([Operation::Literal("foo/".into()), Operation::ID32]);
        let encoding = ok!(encode(
            &data,
            &base,
            &segments,
            &Options {
                template,
                ..Default::default()
            }
        ));

        let initial = Glyphs::read(&encoding.font);
        let original = Glyphs::read(&data);
        assert_eq!(initial.glyf.len(), original.glyf.len());
        assert!(
            initial.glyf.iter().filter(|data| data.is_empty()).count()
                > original.glyf.iter().filter(|data| data.is_empty()).count()
                || original.glyf.is_empty(),
        );

        let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
        assert_eq!(map.entries.len(), encoding.patches.len());
        assert_eq!(
            ok!(map.urls()).into_iter().flatten().collect::<Vec<_>>(),
            encoding
                .patches
                .iter()
                .map(|(url, _)| url.clone())
                .collect::<Vec<_>>(),
        );
        assert_eq!(map.cff_offset.is_some(), original.cff.is_some());

        let expanded = ok!(apply(&encoding.font, &encoding.patches));
        assert_eq!(Glyphs::read(&expanded), original);
        let map: Map = ok!(Cursor::new(table(&expanded, b"IFT ")).take());
        assert!(map.entries.iter().all(|entry| entry.flags.is_ignored()));
        assert!(ok!(map.intersect(&Subset::default())).is_empty());

        // Applying the patches one by one gives the same.
        let mut font = encoding.font.clone();
        for patch in encoding.patches.iter() {
            font = ok!(apply(&font, std::slice::from_ref(patch)));
        }
        assert_eq!(Glyphs::read(&font), original);
    }
}

#[test]
fn segments() {
    let data = Fixture::Gingham.data();
    let (base, segments) = segment(&data, 7);
    let template = Template::from_iter([Operation::Literal("foo/".into()), Operation::ID32]);
    let encoding = ok!(encode(
        &data,
        &base,
        &segments,
        &Options {
            template,
            ..Default::default()
        }
    ));
    let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
    let original = Glyphs::read(&data);

    // Each code point selects exactly the patches that are needed for it, and applying those
    // patches gives the glyphs of the code point.
    let cmap: CharacterMapping = ok!(Cursor::new(table(&data, b"cmap")).take());
    let mapping = ok!(ok!(cmap.select()).mapping::<u32>());
    for (code_point, glyph_id) in mapping.iter() {
        if base.code_points.contains(code_point) {
            continue;
        }
        let definition = Subset::from_code_points([*code_point]);
        let indices = ok!(map.intersect(&definition));
        assert!(!indices.is_empty());
        let patches = indices
            .iter()
            .map(|index| encoding.patches[*index].clone())
            .collect::<Vec<_>>();
        let font = ok!(apply(&encoding.font, &patches));
        let glyphs = Glyphs::read(&font);
        assert_eq!(
            glyphs.glyf[*glyph_id as usize],
            original.glyf[*glyph_id as usize],
        );
    }
}

/// The glyphs of a font as stored in the tables that glyph-keyed patches apply to.
#[derive(Debug, Default, Eq, PartialEq)]
struct Glyphs {
    glyf: Vec<Vec<u8>>,
    gvar: Vec<Vec<u8>>,
    cff: Option<Vec<Vec<u8>>>,
}

impl Glyphs {
    fn read(data: &[u8]) -> Self {
        let mut glyphs = Self::default();
        let head: FontHeader = ok!(Cursor::new(table(data, b"head")).take());
        let maxp: MaximumProfile = ok!(Cursor::new(table(data, b"maxp")).take());
        if let Some(loca) = get(data, b"loca") {
            let loca: GlyphMapping = ok!(Cursor::new(loca).take_given((&head, &maxp)));
            glyphs.glyf = ok!(glyph_data::split(table(data, b"glyf"), &loca))
                .into_iter()
                .map(<[u8]>::to_vec)
                .collect();
        }
        if let Some(gvar) = get(data, b"gvar") {
            let gvar: GlyphVariations = ok!(Cursor::new(gvar).take());
            glyphs.gvar = gvar.data;
        }
        if let Some(cff) = get(data, b"CFF ") {
            let set: FontSet = ok!(Cursor::new(cff).take());
            glyphs.cff = Some(set.character_strings[0].data.clone());
        }
        glyphs
    }
}

/// Split the code points of a font into a base and segments of a given size.
fn segment(data: &[u8], size: usize) -> (Subset, Vec<Subset>) {
    let cmap: CharacterMapping = ok!(Cursor::new(table(data, b"cmap")).take());
    let code_points = ok!(ok!(cmap.select()).mapping::<u32>())
        .into_keys()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let (base, rest) = code_points.split_at(size.min(code_points.len()));
    (
        Subset::from_code_points(base.iter().copied()),
        rest.chunks(size)
            .map(|chunk| Subset::from_code_points(chunk.iter().copied()))
            .collect(),
    )
}

fn get<'l>(data: &'l [u8], tag: &[u8; 4]) -> Option<&'l [u8]> {
    let font = ok!(Font::read(&mut Cursor::new(data)));
    font.offsets
        .records
        .iter()
        .find(|record| record.tag == Tag(*tag))
        .map(|record| &data[record.offset as usize..(record.offset + record.size) as usize])
}

fn table<'l>(data: &'l [u8], tag: &[u8; 4]) -> &'l [u8] {
    ok!(get(data, tag))
}
