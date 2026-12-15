//! The encoder with both glyph-keyed and table-keyed patches.

use super::table_keyed::{create_map, create_patch, plan};
use super::{Encoding, derive_compatibility_id, glyph_keyed, table_keyed};
use crate::definition::Definition;
use crate::font::{Font, GLYPH_TAGS};
use crate::patch::{Format, Map};
use crate::value::Write;
use crate::{Result, value};

/// Options of the encoder that are specific to both glyph-keyed and table-keyed patches.
#[derive(Clone, Debug, Hash)]
pub struct Options {
    /// The options of the glyph-keyed patches.
    pub glyph_keyed: glyph_keyed::Options,
    /// The options of the table-keyed patches, where the number of segments that each patch
    /// adds defaults to all of them, so that the tables without outlines, which are small next
    /// to the outlines, come in a single step.
    pub table_keyed: table_keyed::Options,
    /// Whether the code points of the font that are in neither the base nor the segments get
    /// a segment of their own, which defaults to true. Otherwise, their outlines stay in the
    /// initial font.
    pub remainder_segment: bool,
}

// The tables that glyph-keyed patches change in addition to those with the glyphs, which makes
// them unfit for table-keyed patches, since these refer to the tables as they were when
// encoding. The font header tells the format of the glyph locations.
const FIXED_TAGS: [&[u8; 4]; 2] = [b"IFTX", b"head"];

impl Default for Options {
    #[inline]
    fn default() -> Self {
        Self {
            glyph_keyed: Default::default(),
            table_keyed: table_keyed::Options {
                segments_per_patch: usize::MAX,
            },
            remainder_segment: true,
        }
    }
}

// Encode a font as a chain of states with the glyphs keeping their identifiers, each reached
// from the previous one by a table-keyed patch with partial invalidation, which is listed by
// IFT, and with the outlines coming by glyph-keyed patches independent of the states, which
// are listed by IFTX. The states are the subsets for the base extended with the segments one
// after another, followed by the original font, as far as the tables without outlines go.
pub(crate) fn encode(
    data: &[u8],
    options: &super::Options,
    specific: &Options,
) -> Result<Encoding> {
    let original = Font::read(data)?;
    let states = plan(&original, options, specific.table_keyed.segments_per_patch)?;
    // The outlines that no segment asks for stay in the initial font unless the code points
    // that neither the base nor the segments have get a segment of their own.
    let mut options = options.clone();
    if specific.remainder_segment
        && let Some(state) = states.first()
    {
        let code_points = state
            .code_points
            .iter()
            .copied()
            .filter(|code_point| {
                options
                    .segments
                    .iter()
                    .all(|segment| !segment.code_points.contains(code_point))
            })
            .collect::<Vec<_>>();
        if !code_points.is_empty() {
            options
                .segments
                .push(Definition::from_code_points(code_points));
        }
    }
    let options = &options;
    let Encoding { font, mut patches } = glyph_keyed::encode(data, options, &specific.glyph_keyed)?;
    // There is nothing to load when the base covers the font.
    if states.is_empty() {
        return Ok(Encoding { font, patches });
    }

    // The tables with the outlines and those changing along with them are the same in all the
    // states, and the patch map of the glyph-keyed patches becomes the second one.
    let mut fixed = Font::read(&font)?;
    let glyphs = match fixed.take::<Map>(b"IFT ")? {
        Some(map) => map,
        _ => raise!("found no patch map"),
    };
    let data_of_glyphs = value::Write::to_bytes(&glyphs)?;
    fixed.remove(b"IFT ");
    fixed.set(b"IFTX", data_of_glyphs);
    fixed.tables.retain(|(tag, _)| {
        GLYPH_TAGS
            .iter()
            .chain(FIXED_TAGS.iter())
            .any(|other| tag == *other)
            || tag == b"loca"
    });
    let compose = |mut state: Font, map: &Map| -> Result<Font> {
        state.tables.retain(|(tag, _)| fixed.get(&tag.0).is_none());
        state.tables.extend(fixed.tables.iter().cloned());
        state.set(b"IFT ", value::Write::to_bytes(map)?);
        Ok(state)
    };

    // The identifiers of the table-keyed patches follow those of the glyph-keyed ones.
    let template = options.template.to_bytes()?;
    let mut compatibility_id = derive_compatibility_id(data, options);
    compatibility_id[2] = !compatibility_id[2];
    let offset = patches.len();
    let mut fonts = Vec::with_capacity(states.len() + 1);
    let mut ids = Vec::with_capacity(states.len());
    for (index, state) in states.iter().enumerate() {
        let (id, mut map) = create_map(
            state,
            offset + index,
            compatibility_id,
            Format::TableKeyedPartial,
            &template,
        )?;
        // The specification requires the offset to the charstrings of CFF to be in IFT.
        map.cff_offset = glyphs.cff_offset;
        let subset = crate::subsetter::subset(
            data,
            &state.definition,
            &crate::subsetter::Options { renumber: false },
        )?;
        fonts.push(compose(Font::read(&subset)?, &map)?);
        ids.push((id, map.compatibility_id));
    }
    // The last state has the tables of the original font and nothing more to offer in terms
    // of tables.
    let mut map = Map {
        format: 2,
        compatibility_id,
        patch_format: Format::TableKeyedPartial,
        template: template.clone(),
        cff_offset: glyphs.cff_offset,
        ..Default::default()
    };
    map.compatibility_id[3] = map.compatibility_id[3].wrapping_add((offset + states.len()) as u32);
    let initial = fonts[0].write()?;
    fonts.push(compose(original, &map)?);
    for ((id, compatibility_id), pair) in ids.into_iter().zip(fonts.windows(2)) {
        patches.push((
            options.template.expand(&id),
            create_patch(compatibility_id, &pair[0], &pair[1], options.quality)?,
        ));
    }
    Ok(Encoding {
        font: initial,
        patches,
    })
}
