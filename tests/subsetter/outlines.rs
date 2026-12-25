use std::collections::BTreeSet;

use inctype::{Definition, subset};
use opentype::tables::{ColorGlyphs, GlyphSubstitution};
use read_fonts::model::Font as OtherFont;
use truetype::GlyphID;
use truetype::tables::PostScript;

use crate::subsetter::shaping::{Outline, draw};
use crate::support::{Fixture, get, glyph_count, take};
use crate::{FIXTURES, definition, options};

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
            assert!(get(font, b"DSIG").is_none());
            // The substitutions and the layers of color glyphs stay within the glyphs.
            let count = glyph_count(font);
            let glyph_ids = (0..count as GlyphID).collect::<BTreeSet<_>>();
            if get(font, b"GSUB").is_some() {
                let table: GlyphSubstitution = take(font, b"GSUB");
                assert_eq!(table.closure(&glyph_ids), glyph_ids);
            }
            if get(font, b"COLR").is_some() {
                let table: ColorGlyphs = take(font, b"COLR");
                assert_eq!(table.closure(&glyph_ids), glyph_ids);
            }
        }
    }
}

#[test]
fn glyphs_empty() {
    // The glyphs kept for a space have no outlines in a font whose missing glyph has none, and
    // the table with them is still not empty, as browsers refuse a font with an empty one.
    let data = Fixture::Gingham.data();
    let definition = Definition::from_code_points([0x20]);
    for options in options() {
        let font = ok!(subset(&data, &definition, &options));
        assert_eq!(ok!(get(&font, b"glyf")), [0]);
        ok!(OtherFont::new(font, 0).ok_or(()));
    }
}
