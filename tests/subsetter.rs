#[macro_use]
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use harfrust::{Buffer, Feature, ShapeOptions, ShaperFont};
use inctype::subsetter::Options;
use inctype::{Definition, subset};
use opentype::Parser;
use opentype::tables::{ColorGlyphs, GlyphDefinition, GlyphSubstitution};
use read_fonts::model::Font as OtherFont;
use read_fonts::model::glyph::outline::{DrawMemory, DrawOptions, PathSink};
use read_fonts::types::GlyphId;
use truetype::tables::character_mapping::encoding;
use truetype::tables::{CharacterMapping, MaximumProfile, PostScript};
use truetype::{GlyphID, Tag};

use crate::support::Fixture;

const FIXTURES: [Fixture; 5] = [
    Fixture::CrimsonText,
    Fixture::Gingham,
    Fixture::HindMysuru,
    Fixture::KalniaGlaze,
    Fixture::SourceSerifPro,
];

const KANNADA: &str = "ಕನ್ನಡ ಕ್ಷತ್ರಿಯ ಸ್ತ್ರೀ ಶ್ರೀ ಕೃಷ್ಣ ಜ್ಞಾನ ವಿಶ್ವವಿದ್ಯಾಲಯ ಕರ್ನಾಟಕ ರಾಷ್ಟ್ರೀಯ";

const LATIN: &str = "AVATAR Type Waffle office, fjord; affix \"Yo.\" 1/2 (r,) T. V. f) [fi] {fl}";

// The commands of an outline.
#[derive(Debug, Default, PartialEq)]
struct Outline(Vec<(u8, [f32; 6])>);

#[test]
fn characters() {
    for fixture in FIXTURES {
        let data = fixture.data();
        let definition = definition(fixture);
        let original = mapping(&data);
        for options in options() {
            let font = ok!(subset(&data, &definition, &options));
            // The glyphs are found by shaping, which is checked elsewhere.
            let table: CharacterMapping = take(&font, b"cmap");
            let mut count = 0;
            for record in table.records.iter() {
                if !matches!(
                    (record.platform_id, record.encoding_id),
                    (0, _) | (3, 1) | (3, 10),
                ) {
                    continue;
                }
                let code_points: BTreeSet<u32> = match &*record.encoding {
                    encoding::Record::Format14(table) => table
                        .mapping::<u32>()
                        .into_keys()
                        .chain(table.default_sequences::<u32>())
                        .flat_map(|(code_point, selector)| [code_point, selector])
                        .collect(),
                    value => ok!(value.mapping::<u32>()).into_keys().collect(),
                };
                assert!(code_points.is_subset(&definition.code_points));
                count += 1;
            }
            assert!(count > 0);
            // The code points of the definition that the font has stay.
            assert_eq!(
                mapping(&font).into_keys().collect::<BTreeSet<_>>(),
                original
                    .keys()
                    .copied()
                    .filter(|code_point| definition.code_points.contains(code_point))
                    .collect::<BTreeSet<_>>(),
            );
        }
    }
}

#[test]
fn classes() {
    // The glyph classes stay even if none of the glyphs kept is classified, since shapers derive
    // the classes from the characters otherwise.
    let data = Fixture::CrimsonText.data();
    let definition = Definition::from_code_points([0x20]);
    assert!(
        take::<GlyphDefinition>(&data, b"GDEF")
            .glyph_class()
            .is_some()
    );
    for options in options() {
        let font = ok!(subset(&data, &definition, &options));
        let table: GlyphDefinition = take(&font, b"GDEF");
        let classes = ok!(table.glyph_class().ok_or(()));
        assert!((0..glyph_count(&font) as GlyphID).all(|glyph_id| classes.get(glyph_id) == 0));
    }
}

#[test]
fn features() {
    let data = Fixture::SourceSerifPro.data();
    let mut definition = definition(Fixture::SourceSerifPro);
    let tags = ["smcp", "onum", "zero"];
    let features = tags
        .iter()
        .map(|tag| Feature::new(harfrust::Tag::new(ok!(tag.as_bytes().try_into())), 1, ..))
        .collect::<Vec<_>>();
    let text = "Small Capitals 0123456789";
    // The features change the glyphs.
    assert_ne!(
        shape(&data, text, &features, &[]),
        shape(&data, text, &[], &[]),
    );
    definition
        .feature_tags
        .extend(tags.iter().map(|tag| Tag(ok!(tag.as_bytes().try_into()))));
    for options in options() {
        let font = ok!(subset(&data, &definition, &options));
        compare(&data, &font, text, &features, &[], &options);
    }
}

#[test]
fn glyphs() {
    for fixture in FIXTURES {
        let data = fixture.data();
        let definition = definition(fixture);
        let original = glyph_count(&data);
        let fonts = options().map(|options| ok!(subset(&data, &definition, &options)));

        // With the identifiers kept, the number of glyphs stays, and otherwise only the glyphs
        // kept remain, none of which is empty beyond those empty originally.
        assert_eq!(glyph_count(&fonts[0]), original);
        let count = glyph_count(&fonts[1]);
        assert!(count > 1 && count < original);
        assert!(fonts[1].len() < fonts[0].len());
        assert!(fonts[0].len() < data.len());
        let outlines = |data: &[u8]| {
            let font = ok!(OtherFont::new(data.to_vec(), 0).ok_or(()));
            (0..glyph_count(data))
                .map(|glyph_id| draw(&font, glyph_id as u32))
                .collect::<Vec<_>>()
        };
        let empty = |outlines: &[Outline]| {
            outlines
                .iter()
                .filter(|outline| outline.0.is_empty())
                .count()
        };
        let kept = outlines(&fonts[0]);
        let renumbered = outlines(&fonts[1]);
        assert_eq!(original - empty(&kept), count - empty(&renumbered));
        // The glyphs kept are those renumbered, in the same order.
        let nonempty =
            |outlines: Vec<Outline>| outlines.into_iter().filter(|outline| !outline.0.is_empty());
        assert!(nonempty(kept).eq(nonempty(renumbered)));

        for font in fonts.iter() {
            // The glyph names are dropped, and so is the signature.
            assert!(matches!(
                take::<PostScript>(font, b"post"),
                PostScript::Version3(_),
            ));
            assert!(find(font, b"DSIG").is_none());
            // The substitutions and the layers of color glyphs stay within the glyphs.
            let count = glyph_count(font);
            let glyph_ids = (0..count as GlyphID).collect::<BTreeSet<_>>();
            if let Some(data) = find(font, b"GSUB") {
                let table: GlyphSubstitution = ok!(opentype::value::Read::read(&mut data.clone()));
                assert_eq!(table.closure(&glyph_ids), glyph_ids);
            }
            if let Some(data) = find(font, b"COLR") {
                let table: ColorGlyphs = ok!(opentype::value::Read::read(&mut data.clone()));
                assert_eq!(table.closure(&glyph_ids), glyph_ids);
            }
        }
    }
}

#[test]
fn shaping() {
    for fixture in FIXTURES {
        let data = fixture.data();
        let definition = definition(fixture);
        let printable = (0x20u8..0x7f).map(char::from).collect::<String>();
        let mut texts = vec![LATIN, &printable];
        if let Fixture::HindMysuru = fixture {
            texts.push(KANNADA);
        }
        let variations: &[&[(&str, f32)]] = match fixture {
            Fixture::Gingham => &[&[], &[("wght", 700.0), ("wdth", 150.0)]],
            Fixture::KalniaGlaze => &[&[], &[("wght", 650.0), ("wdth", 110.0)]],
            _ => &[&[]],
        };
        for options in options() {
            let font = ok!(subset(&data, &definition, &options));
            for text in texts.iter() {
                for variations in variations {
                    compare(&data, &font, text, &[], variations, &options);
                }
            }
        }
    }
}

#[test]
fn unsupported() {
    let data = Fixture::CrimsonText.data();
    let definition = definition(Fixture::CrimsonText);
    let options = options();
    // With the glyphs renumbered, the tables private to font editors are dropped, and the tables
    // that might depend on the glyph identifiers are rejected, known or not.
    let font = extend(&data, b"PfEd");
    assert!(find(&ok!(subset(&font, &definition, &options[0])), b"PfEd").is_some());
    assert!(find(&ok!(subset(&font, &definition, &options[1])), b"PfEd").is_none());
    let font = extend(&data, b"TSI1");
    assert!(find(&ok!(subset(&font, &definition, &options[1])), b"TSI1").is_none());
    for tag in [b"VORG", b"VVAR", b"abcd"] {
        let font = extend(&data, tag);
        assert!(find(&ok!(subset(&font, &definition, &options[0])), tag).is_some());
        assert!(subset(&font, &definition, &options[1]).is_err());
    }
    // The tables referring to glyphs that the closure does not follow are rejected or, if they
    // are rarely used, dropped.
    for tag in [b"MATH", b"morx"] {
        let font = extend(&data, tag);
        assert!(subset(&font, &definition, &options[0]).is_err());
        assert!(subset(&font, &definition, &options[1]).is_err());
    }
    for tag in [b"JSTF", b"Silf"] {
        let font = extend(&data, tag);
        assert!(find(&ok!(subset(&font, &definition, &options[0])), tag).is_none());
        assert!(find(&ok!(subset(&font, &definition, &options[1])), tag).is_none());
    }
    // The tables that do not depend on the glyph identifiers are kept.
    let font = ok!(subset(&data, &definition, &options[1]));
    for tag in [b"cvt ", b"fpgm", b"gasp", b"head", b"name", b"prep"] {
        assert!(find(&font, tag).is_some());
    }
}

impl PathSink for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push((0, [x, y, 0.0, 0.0, 0.0, 0.0]));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push((1, [x, y, 0.0, 0.0, 0.0, 0.0]));
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.0.push((2, [cx0, cy0, x, y, 0.0, 0.0]));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.push((3, [cx0, cy0, cx1, cy1, x, y]));
    }

    fn close(&mut self) {
        self.0.push((4, [0.0; 6]));
    }
}

// Check that a text is shaped by a subset as by the original font, with the glyphs having the
// same positions and outlines, and those of their layers if they are color glyphs.
fn compare(
    original: &[u8],
    other: &[u8],
    text: &str,
    features: &[Feature],
    variations: &[(&str, f32)],
    options: &Options,
) {
    let one = shape(original, text, features, variations);
    let another = shape(other, text, features, variations);
    assert_eq!(one.len(), another.len());
    let mut pairs = BTreeMap::new();
    for ((glyph_id, one), (other_glyph_id, another)) in one.into_iter().zip(another) {
        assert_eq!(
            one, another,
            "{text:?} {variations:?} {options:?} {glyph_id}"
        );
        assert_eq!(
            *pairs.entry(glyph_id).or_insert(other_glyph_id),
            other_glyph_id
        );
    }
    assert!(pairs.len() > 1);

    let layers = |data: &[u8], glyph_id: u32| -> BTreeSet<GlyphID> {
        match find(data, b"COLR") {
            Some(data) => {
                let table: ColorGlyphs = ok!(opentype::value::Read::read(&mut data.clone()));
                table.closure(&BTreeSet::from([glyph_id as GlyphID]))
            }
            _ => BTreeSet::from([glyph_id as GlyphID]),
        }
    };
    let instance = |data: &[u8]| {
        ok!(OtherFont::new(data.to_vec(), 0).ok_or(()))
            .instance_builder()
            .variations(variations.iter().copied())
            .build()
    };
    let (one, another) = (instance(original), instance(other));
    let mut previous = None;
    for (glyph_id, other_glyph_id) in pairs {
        // The glyphs keep their identifiers or their order.
        if options.renumber {
            assert!(other_glyph_id <= glyph_id);
            assert!(previous < Some(other_glyph_id));
            previous = Some(other_glyph_id);
        } else {
            assert_eq!(glyph_id, other_glyph_id);
        }
        // The order is kept, so the layers correspond to each other.
        let glyph_ids = layers(original, glyph_id);
        let other_glyph_ids = layers(other, other_glyph_id);
        assert_eq!(glyph_ids.len(), other_glyph_ids.len());
        for (glyph_id, other_glyph_id) in glyph_ids.into_iter().zip(other_glyph_ids) {
            assert_eq!(
                draw(&one, glyph_id as u32),
                draw(&another, other_glyph_id as u32),
                "{glyph_id} {other_glyph_id}",
            );
        }
    }
}

fn definition(fixture: Fixture) -> Definition {
    let mut definition = Definition::from_code_points(0x20..0x7f);
    if let Fixture::HindMysuru = fixture {
        definition.extend(&Definition::from_code_points(
            (0xc80..0xd00).chain([0x200c, 0x200d, 0x25cc]),
        ));
    }
    definition
}

fn draw(font: &OtherFont, glyph_id: u32) -> Outline {
    let mut outline = Outline::default();
    if let Some(glyph) = font.outline_glyphs().get(GlyphId::new(glyph_id)) {
        ok!(glyph.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut outline));
    }
    outline
}

// Add a table to a font.
fn extend(data: &[u8], tag: &[u8; 4]) -> Vec<u8> {
    let font = ok!(Parser::read(&mut Cursor::new(data)));
    let mut tables = font
        .offsets
        .records
        .iter()
        .map(|record| {
            let (start, size) = (record.offset as usize, record.size as usize);
            (record.tag, data[start..start + size].to_vec())
        })
        .collect::<Vec<_>>();
    tables.push((Tag(*tag), vec![0; 8]));
    let mut tape = Cursor::new(vec![]);
    ok!(truetype::write(&mut tape, Tag([0, 1, 0, 0]), tables));
    tape.into_inner()
}

fn find<'l>(data: &'l [u8], tag: &[u8; 4]) -> Option<Cursor<&'l [u8]>> {
    let font = ok!(Parser::read(&mut Cursor::new(data)));
    font.offsets
        .records
        .iter()
        .find(|record| record.tag == tag)
        .map(|record| {
            let (start, size) = (record.offset as usize, record.size as usize);
            Cursor::new(&data[start..start + size])
        })
}

fn glyph_count(data: &[u8]) -> usize {
    take::<MaximumProfile>(data, b"maxp").glyph_count()
}

fn mapping(data: &[u8]) -> BTreeMap<u32, GlyphID> {
    let table: CharacterMapping = take(data, b"cmap");
    ok!(ok!(table.select()).mapping::<u32>())
        .into_iter()
        .collect()
}

fn options() -> [Options; 2] {
    [Options { renumber: false }, Options { renumber: true }]
}

// Shape a text and return the glyphs with their clusters, advances, and offsets.
fn shape(
    data: &[u8],
    text: &str,
    features: &[Feature],
    variations: &[(&str, f32)],
) -> Vec<(u32, [i64; 5])> {
    let font = ok!(OtherFont::new(data.to_vec(), 0).ok_or(()))
        .instance_builder()
        .variations(variations.iter().copied())
        .build();
    let font = ShaperFont::new(&font);
    let mut buffer = Buffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    ok!(harfrust::shape(
        &font,
        &mut buffer,
        ShapeOptions::new().features(features),
    ));
    buffer
        .glyph_infos()
        .iter()
        .zip(buffer.glyph_positions())
        .map(|(info, position)| {
            (
                info.glyph_id,
                [
                    info.cluster as i64,
                    position.x_advance as i64,
                    position.y_advance as i64,
                    position.x_offset as i64,
                    position.y_offset as i64,
                ],
            )
        })
        .collect()
}

fn take<T: opentype::value::Read>(data: &[u8], tag: &[u8; 4]) -> T {
    ok!(T::read(&mut ok!(find(data, tag).ok_or(()))))
}
