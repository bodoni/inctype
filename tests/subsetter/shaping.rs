use std::collections::{BTreeMap, BTreeSet};

use harfrust::{Buffer, Direction, Feature, ShapeOptions, ShaperFont};
use inctype::subset;
use inctype::subsetter::Options;
use opentype::tables::ColorGlyphs;
use read_fonts::model::Font as OtherFont;
use read_fonts::model::glyph::outline::{DrawMemory, DrawOptions, PathSink};
use read_fonts::types::GlyphId;
use truetype::GlyphID;

use crate::support::{Fixture, get, take};
use crate::{FIXTURES, KANNADA, LATIN, definition, options};

// The commands of an outline.
#[derive(Debug, Default, PartialEq)]
pub struct Outline(pub Vec<(u8, [f32; 6])>);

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
                    compare(&data, &font, text, &[], variations, false, &options);
                }
            }
        }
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
pub fn compare(
    original: &[u8],
    other: &[u8],
    text: &str,
    features: &[Feature],
    variations: &[(&str, f32)],
    vertical: bool,
    options: &Options,
) {
    let one = shape(original, text, features, variations, vertical);
    let another = shape(other, text, features, variations, vertical);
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
        match get(data, b"COLR") {
            Some(_) => {
                let table: ColorGlyphs = take(data, b"COLR");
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

pub fn draw(font: &OtherFont, glyph_id: u32) -> Outline {
    let mut outline = Outline::default();
    if let Some(glyph) = font.outline_glyphs().get(GlyphId::new(glyph_id)) {
        ok!(glyph.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut outline));
    }
    outline
}

// Shape a text, from top to bottom if asked, and return the glyphs with their clusters, advances,
// and offsets.
pub fn shape(
    data: &[u8],
    text: &str,
    features: &[Feature],
    variations: &[(&str, f32)],
    vertical: bool,
) -> Vec<(u32, [i64; 5])> {
    let font = ok!(OtherFont::new(data.to_vec(), 0).ok_or(()))
        .instance_builder()
        .variations(variations.iter().copied())
        .build();
    let font = ShaperFont::new(&font);
    let mut buffer = Buffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    if vertical {
        buffer.set_direction(Direction::TopToBottom);
    }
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
