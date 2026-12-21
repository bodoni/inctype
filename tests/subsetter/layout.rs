use harfrust::Feature;
use inctype::{Definition, subset};
use opentype::tables::GlyphDefinition;
use truetype::{GlyphID, Tag};

use crate::subsetter::shaping::{compare, shape};
use crate::support::{Fixture, glyph_count, take};
use crate::{definition, options};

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
        shape(&data, text, &features, &[], false),
        shape(&data, text, &[], &[], false),
    );
    definition
        .feature_tags
        .extend(tags.iter().map(|tag| Tag(ok!(tag.as_bytes().try_into()))));
    for options in options() {
        let font = ok!(subset(&data, &definition, &options));
        compare(&data, &font, text, &features, &[], false, &options);
    }
}
