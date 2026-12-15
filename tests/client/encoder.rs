use std::collections::{BTreeSet, HashMap};
use std::io::Cursor;

use incremental_font_transfer::patch_group::{PatchGroup, UrlStatus};
use incremental_font_transfer::patchmap::{
    PatchMap as OtherPatchMap, PatchUrl, SubsetDefinition as OtherDefinition,
};
use inctype::definition::Definition;
use inctype::encoder::{Mode, Options, glyph_keyed, mixed, table_keyed};
use inctype::patch::Map;
use inctype::tape::Read;
use inctype::template::Operation;
use inctype::{Template, apply, encode, subset};
use opentype::Font;
use opentype::postscript::compact1::FontSet;
use opentype::tables::GlyphVariations;
use read_fonts::FontRef;
use truetype::Tag;
use truetype::tables::glyph_data;
use truetype::tables::{CharacterMapping, FontHeader, GlyphMapping, MaximumProfile};

use crate::client::applier::{compare, run, write};
use crate::support::{Fixture, select, select_code_points, select_subset, tables};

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
        let template = Template::from_iter([Operation::Literal("foo/".into()), Operation::ID32]);
        let options = Options {
            template,
            ..segment(&data, 20)
        };
        let encoding = ok!(encode(&data, &options));

        // The client applies all the patches in one pass.
        let font = ok!(FontRef::new(&encoding.font));
        let mut statuses = HashMap::new();
        let group = ok!(PatchGroup::select_next_patches(
            font,
            &statuses,
            &OtherDefinition::all(),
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
            &OtherDefinition::all(),
        ));
        assert!(!group.has_urls());
        let map: Map = ok!(Cursor::new(table(&expanded, b"IFT ")).take());
        assert!(ok!(map.intersect(&Definition::default())).is_empty());
    }
}

#[test]
fn features() {
    let data = Fixture::Gingham.data();
    let options = Options {
        mode: Mode::GlyphKeyed(glyph_keyed::Options {
            pair_threshold: 0,
            ..Default::default()
        }),
        ..segment(&data, 20)
    };
    let encoding = ok!(encode(&data, &options));

    // The client and the patch map select the same patches for each code point with and without
    // the stylistic set.
    let other = ok!(OtherPatchMap::new(&ok!(FontRef::new(&encoding.font))));
    let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
    let urls = ok!(map.urls());
    let cmap: CharacterMapping = ok!(Cursor::new(table(&data, b"cmap")).take());
    let mut count = 0;
    for code_point in ok!(ok!(cmap.select()).mapping::<u32>()).into_keys() {
        for feature_tags in [vec![], vec![Tag(*b"ss01")]] {
            let definition = Definition {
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
fn mixed() {
    for fixture in [
        Fixture::CrimsonText,
        Fixture::Gingham,
        Fixture::HindMysuru,
        Fixture::KalniaGlaze,
        Fixture::SourceSerifPro,
    ] {
        let data = fixture.data();
        // The tables come in a single step by default and segment by segment otherwise.
        for segments_per_patch in [usize::MAX, 1] {
            let mut options = Options {
                mode: Mode::Mixed(mixed::Options {
                    table_keyed: table_keyed::Options { segments_per_patch },
                    ..Default::default()
                }),
                template: Template::from_iter([Operation::Literal("foo/".into()), Operation::ID32]),
                required: Default::default(),
                quality: 5,
                ..segment(&data, 20)
            };
            options.segments.truncate(3);
            let encoding = ok!(encode(&data, &options));
            let patches = encoding.patches.iter().cloned().collect::<HashMap<_, _>>();
            assert_eq!(patches.len(), encoding.patches.len());
            // The table-keyed patches follow the glyph-keyed ones.
            let (glyphs, others): (Vec<_>, Vec<_>) = encoding
                .patches
                .iter()
                .partition(|(_, data)| data.starts_with(b"ifgk"));
            assert!(others.iter().all(|(_, data)| data.starts_with(b"iftk")));
            assert!(!glyphs.is_empty() && !others.is_empty());
            let others = others
                .into_iter()
                .map(|(url, _)| url.clone())
                .collect::<Vec<_>>();
            assert_eq!(
                encoding.patches[glyphs.len()..]
                    .iter()
                    .map(|(url, _)| url.clone())
                    .collect::<Vec<_>>(),
                others,
            );
            let fixed = |tag: &Tag| {
                [
                    b"CFF ", b"IFT ", b"IFTX", b"glyf", b"gvar", b"head", b"loca",
                ]
                .iter()
                .any(|other| tag == *other)
            };
            let rest = |data: &[u8]| {
                let mut tables = tables(data);
                tables.retain(|(tag, _)| !fixed(tag));
                tables.sort();
                tables
            };

            // The client and the applier need nothing for the base.
            let (steps, font) = run(&encoding.font, &options.base, &patches);
            assert!(steps.is_empty());
            compare(&font, &encoding.font);

            // A code point of a segment takes the table-keyed patches up to the one of the segment,
            // one at a time, and then the glyph-keyed patches for the code point at once, which
            // gives the tables of the subset for the base and the segments so far, with the glyphs
            // keeping their identifiers, and the outlines of the code point.
            let mut definition = options.base.clone();
            for (index, segment) in options.segments.iter().enumerate() {
                definition.extend(segment);
                let code_point = ok!(segment.code_points.first().copied());
                let (steps, font) = run(
                    &encoding.font,
                    &Definition::from_code_points([code_point]),
                    &patches,
                );
                let count = (index + 1).min(others.len());
                assert_eq!(steps[..count].concat(), others[..count]);
                assert!(steps[..count].iter().all(|step| step.len() == 1));
                assert!(steps.len() <= count + 1);
                for url in steps[count..].iter().flatten() {
                    assert!(patches[url].starts_with(b"ifgk"));
                }
                let expected = if count == others.len() {
                    data.clone()
                } else {
                    ok!(subset(
                        &data,
                        &definition,
                        &inctype::subsetter::Options { renumber: false },
                    ))
                };
                assert!(rest(&font) == rest(&expected));
                let glyph_id = glyph_id(&data, code_point);
                let (one, other) = (Glyphs::read(&font), Glyphs::read(&data));
                if !other.glyf.is_empty() {
                    assert_eq!(one.glyf[glyph_id], other.glyf[glyph_id]);
                }
                if let (Some(one), Some(other)) = (one.cff, other.cff) {
                    assert_eq!(one[glyph_id], other[glyph_id]);
                }
            }

            // Everything takes all the patches, which gives the tables and the outlines of the
            // original font.
            let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
            let cmap: CharacterMapping = ok!(Cursor::new(table(&data, b"cmap")).take());
            let definition = Definition {
                code_points: ok!(ok!(cmap.select()).mapping::<u32>())
                    .into_keys()
                    .collect(),
                feature_tags: map
                    .entries
                    .iter()
                    .flat_map(|entry| entry.feature_tags.iter().copied())
                    .collect(),
                ..Default::default()
            };
            let (steps, font) = run(&encoding.font, &definition, &patches);
            assert_eq!(steps[..others.len()].concat(), others);
            assert_eq!(
                steps.concat().into_iter().collect::<BTreeSet<_>>(),
                patches.keys().cloned().collect::<BTreeSet<_>>(),
            );
            assert!(rest(&font) == rest(&data));
            assert_eq!(Glyphs::read(&font), Glyphs::read(&data));
            assert!(ok!(inctype::select(&font, &definition)).is_empty());
            assert_eq!(
                others.len() == 1,
                segments_per_patch > 1 || options.segments.len() < 2
            );
        }
    }
}

#[test]
fn pairs() {
    let data = Fixture::SourceSerifPro.data();
    let options = Options {
        base: Definition::from_code_points([0x20]),
        segments: vec![
            Definition::from_code_points([u32::from('f')]),
            Definition::from_code_points([u32::from('i')]),
        ],
        mode: Mode::GlyphKeyed(glyph_keyed::Options {
            pair_threshold: 0,
            ..Default::default()
        }),
        ..Default::default()
    };
    let encoding = ok!(encode(&data, &options));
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
        let template = Template::from_iter([Operation::Literal("foo/".into()), Operation::ID32]);
        let options = Options {
            template,
            ..segment(&data, 7)
        };
        let encoding = ok!(encode(&data, &options));

        // The client and the applier select the same patches for each code point.
        let font = ok!(FontRef::new(&encoding.font));
        let other = ok!(OtherPatchMap::new(&font));
        let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
        let urls = ok!(map.urls());
        let cmap: CharacterMapping = ok!(Cursor::new(table(&data, b"cmap")).take());
        for code_point in ok!(ok!(cmap.select()).mapping::<u32>()).into_keys() {
            let expected = ok!(map.intersect(&Definition::from_code_points([code_point])))
                .into_iter()
                .map(|index| urls[index][0].clone())
                .collect::<Vec<_>>();
            assert_eq!(select(&other, code_point), expected);
        }
    }
}

#[test]
fn table_keyed() {
    for fixture in [
        Fixture::CrimsonText,
        Fixture::Gingham,
        Fixture::HindMysuru,
        Fixture::KalniaGlaze,
        Fixture::SourceSerifPro,
    ] {
        let data = fixture.data();
        let mut options = Options {
            mode: Mode::TableKeyed(Default::default()),
            template: Template::from_iter([Operation::ID32, Operation::Literal(".iftk".into())]),
            required: Default::default(),
            quality: 5,
            ..segment(&data, 20)
        };
        options.segments.truncate(3);
        let encoding = ok!(encode(&data, &options));
        assert!(encoding.font.len() < data.len());
        let urls = encoding
            .patches
            .iter()
            .map(|(url, _)| url.clone())
            .collect::<Vec<_>>();
        // The last patch gives the original font, and it follows those of the segments unless
        // they cover the font.
        let count = options.segments.len();
        assert!(urls.len() == count || urls.len() == count + 1);
        assert_eq!(
            urls,
            ["04.iftk", "08.iftk", "0C.iftk", "0G.iftk"][..urls.len()]
        );
        let patches = encoding.patches.iter().cloned().collect::<HashMap<_, _>>();

        // The client and the applier need nothing for the base.
        let (steps, font) = run(&encoding.font, &options.base, &patches);
        assert!(steps.is_empty());
        compare(&font, &encoding.font);

        // A code point of a segment takes the patches up to the one of the segment, one at a
        // time, which gives the subset for the base and the segments so far.
        let mut definition = options.base.clone();
        for (index, segment) in options.segments.iter().enumerate() {
            definition.extend(segment);
            let code_point = ok!(segment.code_points.first().copied());
            let (steps, font) = run(
                &encoding.font,
                &Definition::from_code_points([code_point]),
                &patches,
            );
            assert_eq!(steps.concat(), urls[..index + 1]);
            assert!(steps.iter().all(|step| step.len() == 1));
            if index + 1 == urls.len() {
                compare(&font, &data);
                continue;
            }
            let expected = ok!(subset(
                &data,
                &definition,
                &inctype::subsetter::Options { renumber: true },
            ));
            let mut font = tables(&font);
            font.retain(|(tag, _)| tag != b"IFT ");
            compare(&write(&font), &expected);
        }

        // Everything takes all the patches, which gives the tables of the original font
        // without any patch map, and so does an optional feature changing glyphs, whereas one
        // that does not, such as kerning, takes nothing.
        let other = ok!(OtherPatchMap::new(&ok!(FontRef::new(&encoding.font))));
        let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
        let feature_tags = map
            .entries
            .iter()
            .flat_map(|entry| entry.feature_tags.iter().copied())
            .collect::<Vec<_>>();
        let cmap: CharacterMapping = ok!(Cursor::new(table(&data, b"cmap")).take());
        let definition = Definition {
            code_points: ok!(ok!(cmap.select()).mapping::<u32>())
                .into_keys()
                .collect(),
            feature_tags: feature_tags.iter().copied().collect(),
            ..Default::default()
        };
        let (steps, font) = run(&encoding.font, &definition, &patches);
        assert_eq!(steps.concat(), urls);
        compare(&font, &data);
        if let Some(feature_tag) = feature_tags.first() {
            let definition = Definition {
                code_points: options.base.code_points.clone(),
                feature_tags: [*feature_tag].into(),
                ..Default::default()
            };
            assert_eq!(select_subset(&other, &definition), ["04.iftk"]);
            let (steps, font) = run(&encoding.font, &definition, &patches);
            assert_eq!(steps.concat(), urls);
            compare(&font, &data);
        }
        let definition = Definition {
            code_points: options.base.code_points.clone(),
            feature_tags: [Tag(*b"kern")].into(),
            ..Default::default()
        };
        assert!(select_subset(&other, &definition).is_empty());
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

// Return the glyph of a code point.
fn glyph_id(data: &[u8], code_point: u32) -> usize {
    let cmap: CharacterMapping = ok!(Cursor::new(table(data, b"cmap")).take());
    ok!(ok!(cmap.select()).mapping::<u32>())[&code_point] as usize
}

fn get<'l>(data: &'l [u8], tag: &[u8; 4]) -> Option<&'l [u8]> {
    let font = ok!(Font::read(&mut Cursor::new(data)));
    font.offsets
        .records
        .iter()
        .find(|record| record.tag == Tag(*tag))
        .map(|record| &data[record.offset as usize..(record.offset + record.size) as usize])
}

// Return options with the code points of a font split into a base and segments of a given size.
fn segment(data: &[u8], size: usize) -> Options {
    let cmap: CharacterMapping = ok!(Cursor::new(table(data, b"cmap")).take());
    let code_points = ok!(ok!(cmap.select()).mapping::<u32>())
        .into_keys()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let (base, rest) = code_points.split_at(size.min(code_points.len()));
    Options {
        mode: Mode::GlyphKeyed(Default::default()),
        base: Definition::from_code_points(base.iter().copied()),
        // The states are compared with subsets for exactly what is asked for.
        required: Default::default(),
        segments: rest
            .chunks(size)
            .map(|chunk| Definition::from_code_points(chunk.iter().copied()))
            .collect(),
        ..Default::default()
    }
}

fn table<'l>(data: &'l [u8], tag: &[u8; 4]) -> &'l [u8] {
    ok!(get(data, tag))
}
