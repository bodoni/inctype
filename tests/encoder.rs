#[macro_use]
mod support;

use std::collections::BTreeSet;
use std::io::Cursor;

use inctype::encoder::Options;
use inctype::patch::{GlyphKeyed, Map};
use inctype::subset::Subset;
use inctype::tape::Read;
use inctype::template::Operation;
use inctype::{Encoding, Template, apply, encode};
use opentype::Font;
use opentype::postscript::compact1::FontSet;
use opentype::tables::GlyphVariations;
use truetype::Tag;
use truetype::tables::glyph_data;
use truetype::tables::{CharacterMapping, FontHeader, GlyphMapping, MaximumProfile};

use crate::support::Fixture;

// The glyphs of a font as stored in the tables that glyph-keyed patches apply to.
#[derive(Debug, Default, Eq, PartialEq)]
struct Glyphs {
    glyf: Vec<Vec<u8>>,
    gvar: Vec<Vec<u8>>,
    cff: Option<Vec<Vec<u8>>>,
}

#[test]
fn conjuncts() {
    let data = Fixture::HindMysuru.data();
    let (base, segments) = segment(&data, 20);
    let options = Options {
        pair_threshold: 0,
        ..Default::default()
    };
    let encoding = ok!(encode(&data, &base, &segments, &options));
    let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());

    // The conjuncts formed by the consonants and the virama, which belong to different segments,
    // are placed into separate patches.
    let pairs = map
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.is_conjunctive())
        .collect::<Vec<_>>();
    assert!(!pairs.is_empty());
    for (index, entry) in pairs {
        let children = entry
            .child_indices
            .iter()
            .map(|child| u32::from(*child) as usize)
            .collect::<Vec<_>>();
        let mut definition = Subset::default();
        for child in children.iter() {
            let child = &map.entries[*child];
            let code_points = ok!(ok!(child.code_points.as_ref().ok_or(())).values(child.bias));
            definition.extend(&Subset::from_code_points(code_points));
        }
        let mut expected = children.clone();
        expected.push(index);
        assert_eq!(ok!(map.intersect(&definition)), expected);

        // The separate patch contributes glyphs that the segments do not.
        let patches = children
            .iter()
            .map(|child| encoding.patches[*child].clone())
            .collect::<Vec<_>>();
        let without = Glyphs::read(&ok!(apply(&encoding.font, &patches)));
        let mut patches = patches;
        patches.push(encoding.patches[index].clone());
        let with = Glyphs::read(&ok!(apply(&encoding.font, &patches)));
        assert_ne!(without, with);
    }
}

#[test]
fn discretionary_ligatures() {
    let data = Fixture::CrimsonText.data();
    let (base, segments) = segment(&data, 20);
    let original = Glyphs::read(&data);
    let dlig = Tag(*b"dlig");

    // The discretionary ligature, whose components belong to different segments, is placed into
    // the patch of the feature, which is loaded whenever the feature is.
    let encoding = ok!(encode(&data, &base, &segments, &Options::default()));
    let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
    let index = ok!(map.entries.iter().position(|entry| {
        entry.feature_tags == [dlig]
            && entry.code_points.is_none()
            && entry.child_indices.is_empty()
    }));
    let patch: GlyphKeyed = ok!(Cursor::new(&encoding.patches[index].1).take());
    let glyph_ids = ok!(patch.patches()).glyph_ids;
    assert!(!glyph_ids.is_empty());
    let initial = Glyphs::read(&encoding.font);
    let font = ok!(apply(&encoding.font, &encoding.patches[index..(index + 1)]));
    let glyphs = Glyphs::read(&font);
    for glyph_id in glyph_ids {
        let glyph_id = glyph_id as usize;
        assert!(initial.glyf[glyph_id].is_empty());
        assert_eq!(glyphs.glyf[glyph_id], original.glyf[glyph_id]);
    }
    let definition = Subset {
        feature_tags: [dlig].into(),
        ..Default::default()
    };
    assert_eq!(ok!(map.intersect(&definition)), [index]);
}

#[test]
fn features() {
    let data = Fixture::Gingham.data();
    let (base, segments) = segment(&data, 20);
    let original = Glyphs::read(&data);
    let ss01 = Tag(*b"ss01");

    // A segment is added for the stylistic set, which turns glyph 28 into glyph 54, and the
    // alternate is placed into a separate patch.
    let options = Options {
        pair_threshold: 0,
        ..Default::default()
    };
    let encoding = ok!(encode(&data, &base, &segments, &options));
    let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
    assert!(map.entries.iter().any(|entry| entry.feature_tags == [ss01]));
    assert!(Glyphs::read(&encoding.font).glyf[54].is_empty());

    // The alternate is loaded only when the feature is requested along with the character.
    let cmap: CharacterMapping = ok!(Cursor::new(table(&data, b"cmap")).take());
    let mapping = ok!(ok!(cmap.select()).mapping::<u32>());
    let code_point = ok!(mapping.iter().find(|(_, glyph_id)| **glyph_id == 28)).0;
    let without = Subset::from_code_points([*code_point]);
    let mut with = without.clone();
    with.feature_tags.insert(ss01);
    let select = |definition: &Subset| {
        ok!(map.intersect(definition))
            .into_iter()
            .map(|index| encoding.patches[index].clone())
            .collect::<Vec<_>>()
    };
    let font = ok!(apply(&encoding.font, &select(&without)));
    assert!(Glyphs::read(&font).glyf[54].is_empty());
    let font = ok!(apply(&encoding.font, &select(&with)));
    let glyphs = Glyphs::read(&font);
    assert_eq!(glyphs.glyf[28], original.glyf[28]);
    assert_eq!(glyphs.glyf[54], original.glyf[54]);

    // The alternate is small and is placed into the patch of the segment of the character by
    // default.
    let encoding = ok!(encode(&data, &base, &segments, &Options::default()));
    let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
    assert!(
        map.entries
            .iter()
            .all(|entry| entry.feature_tags.is_empty())
    );
    let patches = ok!(map.intersect(&without))
        .into_iter()
        .map(|index| encoding.patches[index].clone())
        .collect::<Vec<_>>();
    let font = ok!(apply(&encoding.font, &patches));
    assert_eq!(Glyphs::read(&font).glyf[54], original.glyf[54]);

    // No segment is added for a feature that a given segment covers, which gives the same.
    let mut other = segments.clone();
    other.push(Subset {
        feature_tags: [ss01].into(),
        ..Default::default()
    });
    let count = |encoding: &Encoding| {
        let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
        map.entries
            .iter()
            .filter(|entry| entry.feature_tags == [ss01])
            .count()
    };
    let one = ok!(encode(&data, &base, &segments, &options));
    let other = ok!(encode(&data, &base, &other, &options));
    assert_eq!(count(&one), 1);
    assert_eq!(count(&other), 1);
    assert_eq!(one.patches.len(), other.patches.len());

    // A segment with both code points and feature tags is not supported.
    let mut other = segments.clone();
    other[0].feature_tags.insert(ss01);
    assert!(encode(&data, &base, &other, &Options::default()).is_err());
}

#[test]
fn pairs() {
    let data = Fixture::SourceSerifPro.data();
    let base = Subset::from_code_points([0x20]);
    let segments = [
        Subset::from_code_points([u32::from('f')]),
        Subset::from_code_points([u32::from('i')]),
    ];
    let both = Subset::from_code_points([u32::from('f'), u32::from('i')]);
    let original = Glyphs::read(&data);
    // The entries of the features of the font, which are added automatically, are left out.
    let count = |data: &[u8]| {
        let map: Map = ok!(Cursor::new(table(data, b"IFT ")).take());
        map.entries
            .iter()
            .filter(|entry| entry.feature_tags.is_empty())
            .count()
    };

    // The ligature is placed into a separate patch whose entry requires both segments.
    let options = Options {
        pair_threshold: 0,
        ..Default::default()
    };
    let encoding = ok!(encode(&data, &base, &segments, &options));
    assert_eq!(count(&encoding.font), 3);
    let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
    assert!(map.entries[2].is_conjunctive());
    assert_eq!(ok!(map.intersect(&segments[0])), [0]);
    assert_eq!(ok!(map.intersect(&segments[1])), [1]);
    assert_eq!(ok!(map.intersect(&both)), [0, 1, 2]);
    let font = ok!(apply(&encoding.font, &encoding.patches[..2]));
    assert_ne!(Glyphs::read(&font), original);
    let font = ok!(apply(&encoding.font, &encoding.patches));
    assert_eq!(Glyphs::read(&font), original);

    // The separate patch is still selected after one of the segments has been loaded.
    let font = ok!(apply(&encoding.font, &encoding.patches[..1]));
    let map: Map = ok!(Cursor::new(table(&font, b"IFT ")).take());
    assert_eq!(ok!(map.intersect(&both)), [1, 2]);

    // The ligature is placed into the patch of one of the segments.
    let encoding = ok!(encode(&data, &base, &segments, &Options::default()));
    assert_eq!(count(&encoding.font), 2);
    let font = ok!(apply(&encoding.font, &encoding.patches));
    assert_eq!(Glyphs::read(&font), original);
}

#[test]
fn round_trip() {
    for fixture in [
        Fixture::CrimsonText,
        Fixture::Gingham,
        Fixture::HindMysuru,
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

fn get<'l>(data: &'l [u8], tag: &[u8; 4]) -> Option<&'l [u8]> {
    let font = ok!(Font::read(&mut Cursor::new(data)));
    font.offsets
        .records
        .iter()
        .find(|record| record.tag == Tag(*tag))
        .map(|record| &data[record.offset as usize..(record.offset + record.size) as usize])
}

// Split the code points of a font into a base and segments of a given size.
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

fn table<'l>(data: &'l [u8], tag: &[u8; 4]) -> &'l [u8] {
    ok!(get(data, tag))
}
