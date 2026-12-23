//! The encoder with both glyph-keyed and table-keyed patches.

use opentype::Builder;
use truetype::Tag;

use super::state::{chain, plan};
use super::{Encoding, derive_compatibility_id, glyph_keyed, table_keyed};
use crate::Result;
use crate::builder;
use crate::definition::Definition;
use crate::patch::{Format, Map};
use crate::subsetter::{self, prune};
use crate::value::Write;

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

// The tables that glyph-keyed patches change, which makes them unfit for table-keyed patches,
// since these refer to the tables as they were when encoding. The font header tells the format
// of the glyph locations.
const FIXED_TAGS: [&[u8; 4]; 5] = [b"CFF ", b"glyf", b"gvar", b"head", b"loca"];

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
    let original = builder::read(data)?;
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
    let parts = glyph_keyed::prepare(data, options, &specific.glyph_keyed)?;
    // There is nothing to load when the base covers the font.
    if states.is_empty() {
        return parts.assemble();
    }
    let glyph_keyed::Parts {
        font,
        map: glyphs,
        mut patches,
    } = parts;

    // The tables with the outlines and those changing along with them are the same in all the
    // states, and the patch map of the glyph-keyed patches becomes the second one.
    let mut fixed = font.tables;
    fixed.retain(|(tag, _)| FIXED_TAGS.iter().any(|other| tag == *other));
    fixed.push((Tag(*b"IFTX"), glyphs.to_bytes()?));
    // The specification requires the offset to the character strings of CFF to be in IFT.
    let compose = |mut state: Builder, mut map: Map| -> Result<Builder> {
        map.cff_offset = glyphs.cff_offset;
        state
            .tables
            .retain(|(tag, _)| fixed.iter().all(|(other, _)| other != tag));
        state.tables.extend(fixed.iter().cloned());
        state.insert(b"IFT ", map.to_bytes()?);
        Ok(state)
    };

    // The identifiers of the table-keyed patches follow those of the glyph-keyed ones, and
    // the last state has the tables of the original font.
    let mut compatibility_id = derive_compatibility_id(data, options);
    compatibility_id[2] = !compatibility_id[2];
    let Encoding {
        font,
        patches: others,
    } = chain(
        &states,
        patches.len(),
        compatibility_id,
        Format::TableKeyedPartial,
        options,
        |state, map| {
            let mut font = original.clone();
            prune(
                &mut font,
                &state.definition,
                &subsetter::Options {
                    complement: false,
                    limit: None,
                    renumber: false,
                },
            )?;
            compose(font, map)
        },
        |map| compose(original.clone(), map),
    )?;
    patches.extend(others);
    Ok(Encoding { font, patches })
}
