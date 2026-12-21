use inctype::subset;
use opentype::tables::{HorizontalMetricsVariations, VerticalMetricsVariations};
use opentype::value::Write;
use opentype::variations::item::{Record, Store};
use truetype::GlyphID;

use crate::subsetter::shaping::compare;
use crate::support::{Fixture, extend, glyph_count, mapping, table, take};
use crate::{LATIN, definition, options};

const VARIATIONS: [&[(&str, f32)]; 2] = [&[], &[("wght", 650.0), ("wdth", 110.0)]];

#[test]
fn horizontal() {
    let definition = definition(Fixture::KalniaGlaze);
    for mapped in [true, false] {
        let mut data = Fixture::KalniaGlaze.data();
        if !mapped {
            data = unmap(&data);
        }
        let original: HorizontalMetricsVariations = take(&data, b"HVAR");
        assert_eq!(original.advance_width_map.is_some(), mapped);
        for options in options() {
            let font = ok!(subset(&data, &definition, &options));
            let other: HorizontalMetricsVariations = take(&font, b"HVAR");
            // The advances get a map when the glyphs are renumbered.
            assert_eq!(
                other.advance_width_map.is_some(),
                mapped || options.renumber,
            );
            assert!(other.left_side_bearing_map.is_none());
            assert!(other.right_side_bearing_map.is_none());
            check(
                &data,
                &font,
                |glyph_id, coordinates| original.advance_width(glyph_id, coordinates),
                |glyph_id, coordinates| other.advance_width(glyph_id, coordinates),
            );
            for variations in VARIATIONS {
                compare(&data, &font, LATIN, &[], variations, false, &options);
            }
        }
    }
}

#[test]
fn vertical() {
    let definition = definition(Fixture::KalniaGlaze);
    for mapped in [true, false] {
        let mut data = Fixture::KalniaGlaze.data();
        if !mapped {
            data = unmap(&data);
        }
        let data = verticalize(&data);
        let original: VerticalMetricsVariations = take(&data, b"VVAR");
        assert_eq!(original.advance_height_map.is_some(), mapped);
        assert_eq!(original.top_side_bearing_map.is_some(), mapped);
        for options in options() {
            let font = ok!(subset(&data, &definition, &options));
            let other: VerticalMetricsVariations = take(&font, b"VVAR");
            // The advances get a map when the glyphs are renumbered, and the others stay as is.
            assert_eq!(
                other.advance_height_map.is_some(),
                mapped || options.renumber,
            );
            assert_eq!(other.top_side_bearing_map.is_some(), mapped);
            assert!(other.bottom_side_bearing_map.is_none());
            assert!(other.vertical_origin_map.is_none());
            check(
                &data,
                &font,
                |glyph_id, coordinates| original.advance_height(glyph_id, coordinates),
                |glyph_id, coordinates| other.advance_height(glyph_id, coordinates),
            );
            check(
                &data,
                &font,
                |glyph_id, coordinates| original.top_side_bearing(glyph_id, coordinates),
                |glyph_id, coordinates| other.top_side_bearing(glyph_id, coordinates),
            );
            for variations in VARIATIONS {
                compare(&data, &font, LATIN, &[], variations, true, &options);
            }
        }
    }
}

// Check that the glyphs kept by a subset have the deltas they had in the original font.
fn check<F, G>(original: &[u8], other: &[u8], one: F, another: G)
where
    F: Fn(GlyphID, &[f32]) -> Option<f32>,
    G: Fn(GlyphID, &[f32]) -> Option<f32>,
{
    let glyph_ids = mapping(other);
    assert!(glyph_ids.len() > 1);
    for (code_point, glyph_id) in mapping(original) {
        let Some(other_glyph_id) = glyph_ids.get(&code_point).copied() else {
            continue;
        };
        for coordinates in [[0.3, 0.7], [-0.6, 0.25]] {
            let one = one(glyph_id, &coordinates);
            let another = another(other_glyph_id, &coordinates);
            assert_eq!(one.is_some(), another.is_some());
            if let (Some(one), Some(another)) = (one, another) {
                assert!((one - another).abs() < 1e-3, "{one} != {another}");
            }
        }
    }
}

// Remove the map of advance widths from the variations of horizontal metrics of a font, which
// makes the delta sets indexed by glyph. They are gathered in one record with all regions and
// words only.
fn unmap(data: &[u8]) -> Vec<u8> {
    let mut table: HorizontalMetricsVariations = take(data, b"HVAR");
    let map = ok!(table.advance_width_map.take());
    let region_count = table.variations.regions.records.len();
    let glyph_count = glyph_count(data);
    let mut deltas = Vec::with_capacity(2 * glyph_count * region_count);
    for glyph_id in 0..glyph_count as u32 {
        let (outer, inner) = ok!(map.get(glyph_id));
        let (record, data) = ok!(table.variations.get(outer, inner));
        let word_count = record.word_delta_count as usize;
        assert!(word_count < 0x8000);
        let mut values = vec![0i16; region_count];
        for (i, region_index) in record.region_indices.iter().enumerate() {
            values[*region_index as usize] = if i < word_count {
                i16::from_be_bytes([data[2 * i], data[2 * i + 1]])
            } else {
                data[word_count + i] as i8 as i16
            };
        }
        deltas.extend(values.into_iter().flat_map(i16::to_be_bytes));
    }
    let record = Record {
        item_count: glyph_count as u16,
        word_delta_count: region_count as u16,
        region_index_count: region_count as u16,
        region_indices: (0..region_count as u16).collect(),
        deltas,
    };
    table.variations = Store {
        format: 1,
        regions: (*table.variations.regions).clone().into(),
        record_count: 1,
        records: vec![record.into()],
    }
    .into();
    extend(data, b"HVAR", ok!(table.to_bytes()))
}

// Give a font vertical metrics and their variations by copying the horizontal ones, with the map
// of advances, if any, used for the top side bearings as well.
fn verticalize(data: &[u8]) -> Vec<u8> {
    let other: HorizontalMetricsVariations = take(data, b"HVAR");
    let map = other.advance_width_map.as_deref();
    let other = VerticalMetricsVariations {
        major_version: 1,
        variations: (*other.variations).clone().into(),
        advance_height_map: map.map(|map| map.clone().into()),
        top_side_bearing_map: map.map(|map| map.clone().into()),
        ..Default::default()
    };
    let mut data = data.to_vec();
    for (tag, other_tag) in [(b"hhea", b"vhea"), (b"hmtx", b"vmtx")] {
        let other = table(&data, tag).to_vec();
        data = extend(&data, other_tag, other);
    }
    extend(&data, b"VVAR", ok!(other.to_bytes()))
}
