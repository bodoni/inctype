#[macro_use]
mod support;

use std::io::Cursor;

use inctype::definition::Definition;
use inctype::encoder::{Mode, Options, glyph_keyed, mixed, table_keyed};
use inctype::patch::{GlyphKeyed, Map};
use inctype::tape::Read;
use inctype::template::Operation;
use inctype::{Encoding, Template, apply, encode, extend, select, subset};
use truetype::Tag;
use truetype::tables::CharacterMapping;

use crate::support::{Fixture, Glyphs, feature_tags, get, segment, table, tables};

#[test]
fn automatic_segments() {
    let data = Fixture::SourceSerifPro.data();
    let mut general = segment(&data, 20);
    general.segments.truncate(3);
    let everything = |font: &[u8]| {
        let cmap: CharacterMapping = ok!(Cursor::new(table(&data, b"cmap")).take());
        let mut definition =
            Definition::from_code_points(ok!(ok!(cmap.select()).mapping::<u32>()).into_keys());
        for tag in [b"IFT ", b"IFTX"] {
            if let Some(map) = get(font, tag) {
                let map: Map = ok!(Cursor::new(map).take());
                definition.feature_tags.extend(
                    map.entries
                        .iter()
                        .flat_map(|entry| entry.feature_tags.iter().copied()),
                );
            }
        }
        definition
    };
    let check = |encoding: &Encoding| {
        let font = ok!(extend(&encoding.font, &everything(&encoding.font), |url| {
            Ok(ok!(encoding.patches.iter().find(|(other, _)| other == url))
                .1
                .clone())
        }));
        assert_eq!(Glyphs::read(&font), Glyphs::read(&data));
    };

    // Without the segments of the optional features, there is a patch for each segment only,
    // and the glyphs that only such features need stay in the initial font.
    let mut specific = glyph_keyed::Options {
        flatten_subroutines: false,
        ..Default::default()
    };
    let mut options = Options {
        mode: Mode::GlyphKeyed(specific.clone()),
        ..general.clone()
    };
    let with = ok!(encode(&data, &options));
    specific.feature_segments = false;
    options.mode = Mode::GlyphKeyed(specific);
    let without = ok!(encode(&data, &options));
    assert!(with.patches.len() > 3);
    assert_eq!(without.patches.len(), 3);
    assert!(without.font.len() > with.font.len());
    check(&with);
    check(&without);

    // Without the segment of the rest of the code points, there is one patch fewer, and the
    // outlines of the rest stay in the initial font.
    let mut specific = mixed::Options::default();
    specific.glyph_keyed.flatten_subroutines = false;
    options.mode = Mode::Mixed(specific.clone());
    let with = ok!(encode(&data, &options));
    specific.remainder_segment = false;
    options.mode = Mode::Mixed(specific);
    let without = ok!(encode(&data, &options));
    assert_eq!(without.patches.len() + 1, with.patches.len());
    assert!(without.font.len() > with.font.len());
    check(&with);
    check(&without);

    // The patches are addressed by their identifiers followed by a common extension.
    assert_eq!(with.patches[0].0, "04.ift");
}

#[test]
fn conjuncts() {
    let data = Fixture::HindMysuru.data();
    let options = Options {
        mode: Mode::GlyphKeyed(glyph_keyed::Options {
            pair_threshold: 0,
            ..Default::default()
        }),
        ..segment(&data, 20)
    };
    let encoding = ok!(encode(&data, &options));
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
        let mut definition = Definition::default();
        for child in children.iter() {
            let child = &map.entries[*child];
            let code_points = ok!(ok!(child.code_points.as_ref().ok_or(())).values(child.bias));
            definition.extend(&Definition::from_code_points(code_points));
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
    let original = Glyphs::read(&data);
    let dlig = Tag(*b"dlig");

    // The discretionary ligature, whose components belong to different segments, is placed into
    // the patch of the feature, which is loaded whenever the feature is.
    let encoding = ok!(encode(&data, &segment(&data, 20)));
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
    let definition = Definition {
        feature_tags: [dlig].into(),
        ..Default::default()
    };
    assert_eq!(ok!(map.intersect(&definition)), [index]);
}

#[test]
fn feature_tags_adding_nothing() {
    let data = Fixture::SourceSerifPro.data();
    for mode in [
        Mode::TableKeyed(Default::default()),
        Mode::Mixed(Default::default()),
    ] {
        let options = Options {
            mode,
            base: Definition::from_code_points(0x20..0x7f),
            segments: vec![Definition::from_code_points(0xa0..0x100)],
            ..Default::default()
        };
        let encoding = ok!(encode(&data, &options));
        let needs = |tag: &[u8; 4]| {
            let mut definition = options.base.clone();
            definition.feature_tags.insert(Tag(*tag));
            !ok!(select(&encoding.font, &definition)).is_empty()
        };
        // Old-style figures need other glyphs, and lining ones are those at hand.
        assert!(needs(b"onum"));
        assert!(!needs(b"lnum"));
    }
}

#[test]
fn features() {
    let data = Fixture::Gingham.data();
    let original = Glyphs::read(&data);
    let ss01 = Tag(*b"ss01");

    // A segment is added for the stylistic set, which turns glyph 28 into glyph 54, and the
    // alternate is placed into a separate patch.
    let options = Options {
        mode: Mode::GlyphKeyed(glyph_keyed::Options {
            pair_threshold: 0,
            ..Default::default()
        }),
        ..segment(&data, 20)
    };
    let encoding = ok!(encode(&data, &options));
    let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
    assert!(map.entries.iter().any(|entry| entry.feature_tags == [ss01]));
    assert!(Glyphs::read(&encoding.font).glyf[54].is_empty());

    // The alternate is loaded only when the feature is requested along with the character.
    let cmap: CharacterMapping = ok!(Cursor::new(table(&data, b"cmap")).take());
    let mapping = ok!(ok!(cmap.select()).mapping::<u32>());
    let code_point = ok!(mapping.iter().find(|(_, glyph_id)| **glyph_id == 28)).0;
    let without = Definition::from_code_points([*code_point]);
    let mut with = without.clone();
    with.feature_tags.insert(ss01);
    let select = |definition: &Definition| {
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
    let encoding = ok!(encode(&data, &segment(&data, 20)));
    let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
    assert!(
        map.entries
            .iter()
            .all(|entry| entry.feature_tags.is_empty()),
    );
    let patches = ok!(map.intersect(&without))
        .into_iter()
        .map(|index| encoding.patches[index].clone())
        .collect::<Vec<_>>();
    let font = ok!(apply(&encoding.font, &patches));
    assert_eq!(Glyphs::read(&font).glyf[54], original.glyf[54]);

    // No segment is added for a feature that a given segment covers, which gives the same.
    let mut other = options.clone();
    other.segments.push(Definition {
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
    let one = ok!(encode(&data, &options));
    let other = ok!(encode(&data, &other));
    assert_eq!(count(&one), 1);
    assert_eq!(count(&other), 1);
    assert_eq!(one.patches.len(), other.patches.len());

    // A segment with both code points and feature tags is not supported.
    let mut other = segment(&data, 20);
    other.segments[0].feature_tags.insert(ss01);
    assert!(encode(&data, &other).is_err());
}

#[test]
fn pairs() {
    let data = Fixture::SourceSerifPro.data();
    let segments = vec![
        Definition::from_code_points([u32::from('f')]),
        Definition::from_code_points([u32::from('i')]),
    ];
    let both = Definition::from_code_points([u32::from('f'), u32::from('i')]);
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
        base: Definition::from_code_points([0x20]),
        segments: segments.clone(),
        mode: Mode::GlyphKeyed(glyph_keyed::Options {
            pair_threshold: 0,
            flatten_subroutines: false,
            ..Default::default()
        }),
        ..Default::default()
    };
    let encoding = ok!(encode(&data, &options));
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
    let options = Options {
        mode: Mode::GlyphKeyed(glyph_keyed::Options {
            flatten_subroutines: false,
            ..Default::default()
        }),
        ..options
    };
    let encoding = ok!(encode(&data, &options));
    assert_eq!(count(&encoding.font), 2);
    let font = ok!(apply(&encoding.font, &encoding.patches));
    assert_eq!(Glyphs::read(&font), original);
}

#[test]
fn overlap() {
    let data = Fixture::SourceSerifPro.data();
    let features = |tags: &[&[u8; 4]]| Definition {
        feature_tags: tags.iter().map(|tag| Tag(**tag)).collect(),
        ..Default::default()
    };
    for mode in [
        Mode::GlyphKeyed(Default::default()),
        Mode::TableKeyed(Default::default()),
        Mode::Mixed(Default::default()),
    ] {
        // What the base has is not asked for again, even though the segments have it too.
        let mut base = Definition::from_code_points(0x20..0x7f);
        base.extend(&features(&[b"onum"]));
        let options = Options {
            mode,
            base: base.clone(),
            segments: vec![
                Definition::from_code_points(0x70..0x100),
                features(&[b"onum", b"sups"]),
            ],
            ..Default::default()
        };
        let encoding = ok!(encode(&data, &options));
        assert!(ok!(select(&encoding.font, &base)).is_empty());
        let mut definition = Definition::from_code_points(0x30..0x3a);
        definition.extend(&features(&[b"sups"]));
        assert!(!ok!(select(&encoding.font, &definition)).is_empty());
    }
}

#[test]
fn required() {
    const DOTTED_CIRCLE: u32 = 0x25cc;
    const EN_DASH: u32 = 0x2013;

    let data = Fixture::HindMysuru.data();
    for mode in [
        Mode::GlyphKeyed(Default::default()),
        Mode::TableKeyed(Default::default()),
        Mode::Mixed(Default::default()),
    ] {
        // Both are in a segment, and yet nothing is needed for what is required, which is the
        // dotted circle by default.
        let mut options = Options {
            mode,
            base: Definition::from_code_points(0x20..0x7f),
            segments: vec![Definition::from_code_points(0x2000..0x2600)],
            ..Default::default()
        };
        let needs = |font: &[u8], code_point| {
            !ok!(select(font, &Definition::from_code_points([code_point]))).is_empty()
        };
        let encoding = ok!(encode(&data, &options));
        assert!(!needs(&encoding.font, DOTTED_CIRCLE));
        assert!(needs(&encoding.font, EN_DASH));

        options.required = Definition::from_code_points([EN_DASH]);
        let other = ok!(encode(&data, &options));
        assert!(needs(&other.font, DOTTED_CIRCLE));
        assert!(!needs(&other.font, EN_DASH));

        options.required = Default::default();
        let other = ok!(encode(&data, &options));
        assert!(needs(&other.font, DOTTED_CIRCLE));
        assert!(needs(&other.font, EN_DASH));
        assert!(other.font.len() < encoding.font.len());
    }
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
        let template = Template::from_iter([Operation::Literal("foo/".into()), Operation::ID32]);
        let options = Options {
            template,
            ..segment(&data, 20)
        };
        let encoding = ok!(encode(&data, &options));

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
        assert!(ok!(map.intersect(&Definition::default())).is_empty());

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
    let template = Template::from_iter([Operation::Literal("foo/".into()), Operation::ID32]);
    let options = Options {
        template,
        ..segment(&data, 7)
    };
    let encoding = ok!(encode(&data, &options));
    let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
    let original = Glyphs::read(&data);

    // Each code point selects exactly the patches that are needed for it, and applying those
    // patches gives the glyphs of the code point.
    let cmap: CharacterMapping = ok!(Cursor::new(table(&data, b"cmap")).take());
    let mapping = ok!(ok!(cmap.select()).mapping::<u32>());
    for (code_point, glyph_id) in mapping.iter() {
        if options.base.code_points.contains(code_point) {
            continue;
        }
        let definition = Definition::from_code_points([*code_point]);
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
            quality: 5,
            ..segment(&data, 20)
        };
        options.segments.truncate(2);
        let encoding = ok!(encode(&data, &options));
        assert!(encoding.font.len() < data.len());
        let count = encoding.patches.len();
        assert!(count == 2 || count == 3);

        // Each state is the subset for the base and the segments so far with a patch map, and
        // the last one has the tables of the original font and no patch map.
        let fetch = |url: &str| {
            let patch = ok!(encoding.patches.iter().find(|(other, _)| other == url));
            Ok(patch.1.clone())
        };
        // Everything is the code points and the features.
        let cmap: CharacterMapping = ok!(Cursor::new(table(&data, b"cmap")).take());
        let everything = Definition {
            code_points: ok!(ok!(cmap.select()).mapping::<u32>())
                .into_keys()
                .collect(),
            feature_tags: feature_tags(&data),
            ..Default::default()
        };
        let mut definition = options.base.clone();
        for index in 0..count + 1 {
            if index > 0 && index <= options.segments.len() {
                definition.extend(&options.segments[index - 1]);
            }
            let request = if index < count {
                &definition
            } else {
                &everything
            };
            let font = ok!(extend(&encoding.font, request, fetch));
            let expected = if index < count {
                assert_eq!(
                    ok!(select(&font, &everything)),
                    [encoding.patches[index].0.clone()],
                );
                ok!(subset(
                    &data,
                    &definition,
                    &inctype::subsetter::Options { renumber: true },
                ))
            } else {
                data.clone()
            };
            let mut font = tables(&font);
            font.retain(|(tag, _)| tag != b"IFT ");
            assert!(normalize(font) == normalize(tables(&expected)));
        }

        // The outcome is the same from one run to another.
        let other = ok!(encode(&data, &options));
        assert!(other.font == encoding.font && other.patches == encoding.patches);

        // With all the segments in one patch, a single patch gives the original font.
        options.mode = Mode::TableKeyed(table_keyed::Options {
            segments_per_patch: usize::MAX,
        });
        let other = ok!(encode(&data, &options));
        assert_eq!(other.font.len(), encoding.font.len());
        assert_eq!(other.patches.len(), 1);
        options.mode = Mode::TableKeyed(table_keyed::Options {
            segments_per_patch: 0,
        });
        assert!(encode(&data, &options).is_err());
        options.mode = Mode::TableKeyed(Default::default());

        // Without segments, a single patch gives the original font.
        options.segments.clear();
        let other = ok!(encode(&data, &options));
        assert_eq!(other.font.len(), encoding.font.len());
        assert_eq!(other.patches.len(), 1);
    }

    // The optional features alone select the patch when the base has all the code points, and
    // there is nothing to load when it has the features too.
    let data = Fixture::SourceSerifPro.data();
    let cmap: CharacterMapping = ok!(Cursor::new(table(&data, b"cmap")).take());
    let mut options = Options {
        mode: Mode::TableKeyed(Default::default()),
        base: Definition::from_code_points(ok!(ok!(cmap.select()).mapping::<u32>()).into_keys()),
        quality: 5,
        ..Default::default()
    };
    let encoding = ok!(encode(&data, &options));
    assert_eq!(encoding.patches.len(), 1);
    let map: Map = ok!(Cursor::new(table(&encoding.font, b"IFT ")).take());
    assert_eq!(map.entries.len(), 1);
    assert!(map.entries[0].code_points.is_none());
    assert!(map.entries[0].feature_tags.contains(&Tag(*b"onum")));
    options.base.feature_tags = map.entries[0].feature_tags.iter().copied().collect();
    let encoding = ok!(encode(&data, &options));
    assert!(encoding.patches.is_empty());
    assert!(encoding.font == data);
}

// Sort tables and reset the checksum of the whole font, which depends on how the font is
// written.
fn normalize(mut tables: Vec<(Tag, Vec<u8>)>) -> Vec<(Tag, Vec<u8>)> {
    tables.sort();
    for (tag, data) in tables.iter_mut() {
        if tag == b"head" {
            data[8..12].fill(0);
        }
    }
    tables
}

#[test]
fn unsupported() {
    let data = Fixture::KalniaGlaze.data();
    let weight = Definition {
        design_space_segments: vec![Default::default()],
        ..Default::default()
    };
    for mode in [
        Mode::GlyphKeyed(Default::default()),
        Mode::TableKeyed(Default::default()),
        Mode::Mixed(Default::default()),
    ] {
        let options = Options {
            mode,
            base: Definition::from_code_points(0x20..0x7f),
            ..Default::default()
        };
        assert!(encode(&data, &options).is_ok());
        // Design-space segments are rejected wherever they are given.
        for other in [
            Options {
                base: weight.clone(),
                ..options.clone()
            },
            Options {
                segments: vec![weight.clone()],
                ..options.clone()
            },
            Options {
                required: weight.clone(),
                ..options.clone()
            },
        ] {
            assert!(encode(&data, &other).is_err());
        }
    }
}

#[test]
fn flatten_subroutines() {
    use opentype::postscript::compact1::FontSet;
    use opentype::postscript::compact1::font_set::Record;
    use opentype::postscript::type2::Program;

    let draw = |set: &FontSet| {
        let Record::CharacterNameKeyed(record) = &set.records[0] else {
            unreachable!();
        };
        let mut glyphs = vec![];
        for code in set.character_strings[0].iter() {
            let mut program = Program::new(code, &set.subroutines, &record.subroutines);
            let mut operations = vec![];
            while let Some(operation) = ok!(program.next()) {
                operations.push(operation);
            }
            glyphs.push(operations);
        }
        glyphs
    };
    let count = |set: &FontSet| {
        let Record::CharacterNameKeyed(record) = &set.records[0] else {
            unreachable!();
        };
        set.subroutines.data.len() + record.subroutines.data.len()
    };
    let read = |data: &[u8]| -> FontSet { ok!(Cursor::new(table(data, b"CFF ")).take()) };

    let data = Fixture::SourceSerifPro.data();
    let original = read(&data);
    assert!(count(&original) > 0);
    let mut sizes = vec![];
    for (mode, flatten) in [
        (Mode::GlyphKeyed(Default::default()), true),
        (Mode::Mixed(Default::default()), true),
        (
            Mode::GlyphKeyed(glyph_keyed::Options {
                flatten_subroutines: false,
                ..Default::default()
            }),
            false,
        ),
    ] {
        let options = Options {
            mode,
            ..segment(&data, 20)
        };
        let encoding = ok!(encode(&data, &options));
        // The initial font has no subroutines by default.
        assert_eq!(count(&read(&encoding.font)) == 0, flatten);
        sizes.push(encoding.font.len());

        // The outlines of the extended font draw the same.
        let mut everything = Definition::from_code_points(0..0x110000);
        everything.feature_tags = feature_tags(&data);
        let font = ok!(extend(&encoding.font, &everything, |url| {
            Ok(ok!(encoding.patches.iter().find(|(other, _)| other == url))
                .1
                .clone())
        }));
        let extended = read(&font);
        assert_eq!(count(&extended) == 0, flatten);
        assert!(draw(&extended) == draw(&original));
    }
    // The initial font is smaller without the subroutines.
    assert!(sizes[0] < sizes[2]);
}

#[test]
fn flavors() {
    // The initial font is marked as an incremental one only when asked for.
    for (fixture, flavor, version) in [
        (Fixture::Gingham, b"IFTT", [0, 1, 0, 0]),
        (Fixture::SourceSerifPro, b"IFTO", *b"OTTO"),
    ] {
        let data = fixture.data();
        for mode in [
            Mode::GlyphKeyed(Default::default()),
            Mode::TableKeyed(Default::default()),
            Mode::Mixed(Default::default()),
        ] {
            let options = Options {
                mode,
                ..segment(&data, 20)
            };
            let encoding = ok!(encode(&data, &options));
            assert_eq!(encoding.font[..4], version);
            let marked = ok!(encode(
                &data,
                &Options {
                    mark: true,
                    ..options.clone()
                }
            ))
            .font;
            assert_eq!(marked[..4], *flavor);
            assert!(marked[4..] == encoding.font[4..]);

            let definition = options.segments[0].clone();
            assert_eq!(
                ok!(select(&marked, &definition)),
                ok!(select(&encoding.font, &definition)),
            );
            let fetch = |url: &str| {
                Ok(ok!(encoding.patches.iter().find(|(other, _)| other == url))
                    .1
                    .clone())
            };
            // The usual version is back once extended.
            let one = ok!(extend(&marked, &definition, fetch));
            let other = ok!(extend(&encoding.font, &definition, fetch));
            assert!(one == other);
        }
    }
}
