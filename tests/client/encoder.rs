use std::collections::{BTreeSet, HashMap};
use std::io::Cursor;

use incremental_font_transfer::patch_group::{PatchGroup, UrlStatus};
use incremental_font_transfer::patchmap::{
    PatchMap as OtherPatchMap, PatchUrl, SubsetDefinition as OtherSubset,
};
use inctype::encoder::Options;
use inctype::patch::Map;
use inctype::subset::Subset;
use inctype::tape::Read;
use inctype::template::Operation;
use inctype::{Template, apply, encode};
use opentype::Font;
use opentype::postscript::compact1::FontSet;
use opentype::tables::GlyphVariations;
use read_fonts::FontRef;
use truetype::Tag;
use truetype::tables::glyph_data;
use truetype::tables::{CharacterMapping, FontHeader, GlyphMapping, MaximumProfile};

use crate::support::{Fixture, select, select_code_points, select_subset};

#[derive(Debug, Default, Eq, PartialEq)]
struct Glyphs {
    glyf: Vec<Vec<u8>>,
    gvar: Vec<Vec<u8>>,
    cff: Option<Vec<Vec<u8>>>,
}

#[test]
fn apply_all() {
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

        // The client applies all the patches in one pass.
        let font = ok!(FontRef::new(&encoding.font));
        let mut statuses = HashMap::new();
        let group = ok!(PatchGroup::select_next_patches(
            font,
            &statuses,
            &OtherSubset::all(),
        ));
        let urls = group
            .urls()
            .map(|url| url.as_ref().to_string())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            urls,
            encoding
                .patches
                .iter()
                .map(|(url, _)| url.clone())
                .collect::<BTreeSet<_>>(),
        );
        for (url, data) in encoding.patches.iter() {
            statuses.insert(PatchUrl::new(url), UrlStatus::Pending(data.clone()));
        }
        let other = ok!(group.apply_next_patches(&mut statuses));
        assert!(
            statuses
                .values()
                .all(|status| *status == UrlStatus::Applied),
        );

        let expanded = ok!(apply(&encoding.font, &encoding.patches));
        assert_eq!(Glyphs::read(&other), Glyphs::read(&expanded));
        assert_eq!(Glyphs::read(&other), Glyphs::read(&data));

        // Nothing is left to apply according to either.
        let font = ok!(FontRef::new(&other));
        let group = ok!(PatchGroup::select_next_patches(
            font,
            &statuses,
            &OtherSubset::all(),
        ));
        assert!(!group.has_urls());
        let map: Map = ok!(Cursor::new(table(&expanded, b"IFT ")).take());
        assert!(ok!(map.intersect(&Subset::default())).is_empty());
    }
}

#[test]
fn features() {
    let data = Fixture::Gingham.data();
    let (base, segments) = segment(&data, 20);
    let options = Options {
        pair_threshold: 0,
        ..Default::default()
    };
    let encoding = ok!(encode(&data, &base, &segments, &options));

    // The client and the patch map select the same patches for each code point with and without
    // the stylistic set.
    let other = ok!(OtherPatchMap::new(&ok!(FontRef::new(&encoding.font))));
    let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
    let urls = ok!(map.urls());
    let cmap: CharacterMapping = ok!(Cursor::new(table(&data, b"cmap")).take());
    let mut count = 0;
    for code_point in ok!(ok!(cmap.select()).mapping::<u32>()).into_keys() {
        for feature_tags in [vec![], vec![Tag(*b"ss01")]] {
            let definition = Subset {
                code_points: [code_point].into(),
                feature_tags: feature_tags.into_iter().collect(),
                ..Default::default()
            };
            let expected = ok!(map.intersect(&definition))
                .into_iter()
                .map(|index| urls[index][0].clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            count += expected.len();
            assert_eq!(select_subset(&other, &definition), expected);
        }
    }
    assert!(count > 0);
}

#[test]
fn pairs() {
    let data = Fixture::SourceSerifPro.data();
    let base = Subset::from_code_points([0x20]);
    let segments = [
        Subset::from_code_points([u32::from('f')]),
        Subset::from_code_points([u32::from('i')]),
    ];
    let options = Options {
        pair_threshold: 0,
        ..Default::default()
    };
    let encoding = ok!(encode(&data, &base, &segments, &options));
    let urls = encoding
        .patches
        .iter()
        .map(|(url, _)| url.clone())
        .collect::<Vec<_>>();
    // The patches of the features of the font, which are added automatically, follow.
    let mut sorted = urls[..3].to_vec();
    sorted.sort();

    // The client selects the separate patch only when both segments are needed.
    let other = ok!(OtherPatchMap::new(&ok!(FontRef::new(&encoding.font))));
    let (f, i) = (u32::from('f'), u32::from('i'));
    assert_eq!(select(&other, f), [urls[0].clone()]);
    assert_eq!(select(&other, i), [urls[1].clone()]);
    assert_eq!(select_code_points(&other, &[f, i]), sorted);

    // The client still selects it after one of the segments has been loaded.
    let font = ok!(apply(&encoding.font, &encoding.patches[..1]));
    let other = ok!(OtherPatchMap::new(&ok!(FontRef::new(&font))));
    let mut expected = vec![urls[1].clone(), urls[2].clone()];
    expected.sort();
    assert_eq!(select_code_points(&other, &[f, i]), expected);
}

#[test]
fn select_each() {
    for fixture in [
        Fixture::CrimsonText,
        Fixture::Gingham,
        Fixture::HindMysuru,
        Fixture::KalniaGlaze,
        Fixture::SourceSerifPro,
    ] {
        let data = fixture.data();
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

        // The client and the applier select the same patches for each code point.
        let font = ok!(FontRef::new(&encoding.font));
        let other = ok!(OtherPatchMap::new(&font));
        let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
        let urls = ok!(map.urls());
        let cmap: CharacterMapping = ok!(Cursor::new(table(&data, b"cmap")).take());
        for code_point in ok!(ok!(cmap.select()).mapping::<u32>()).into_keys() {
            let expected = ok!(map.intersect(&Subset::from_code_points([code_point])))
                .into_iter()
                .map(|index| urls[index][0].clone())
                .collect::<Vec<_>>();
            assert_eq!(select(&other, code_point), expected);
        }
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
