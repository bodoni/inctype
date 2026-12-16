//! The encoder with table-keyed patches.

use std::io::Cursor;

use opentype::postscript::compact1::FontSet;
use truetype::tape::Read;

use super::state::{chain, plan};
use super::{Encoding, derive_compatibility_id};
use crate::Result;
use crate::font::Font;
use crate::patch::Format;
use crate::subsetter::{self, subset};
use crate::value::Write;

/// Options of the encoder that are specific to table-keyed patches.
#[derive(Clone, Debug, Hash)]
pub struct Options {
    /// The number of segments that each patch adds, which defaults to one. A larger number
    /// gives larger patches and fewer of them to fetch one after another.
    pub segments_per_patch: usize,
}

impl Default for Options {
    #[inline]
    fn default() -> Self {
        Self {
            segments_per_patch: 1,
        }
    }
}

// Encode a font as a chain of states, each reached from the previous one by a table-keyed
// patch with full invalidation. The states are the subsets for the base extended with the
// segments one after another, followed by the original font, all of them with the subroutines
// put into the outlines if asked for.
pub(crate) fn encode(
    data: &[u8],
    options: &super::Options,
    specific: &Options,
) -> Result<Encoding> {
    let mut original = Font::read(data)?;
    let states = plan(&original, options, specific.segments_per_patch)?;
    // There is nothing to load when the base covers the font.
    if states.is_empty() {
        return Ok(Encoding {
            font: data.to_vec(),
            patches: vec![],
        });
    }
    let flattened;
    let data = if options.flatten_subroutines && flatten(&mut original)? {
        flattened = original.write()?;
        &flattened
    } else {
        data
    };
    chain(
        &states,
        0,
        derive_compatibility_id(data, options),
        Format::TableKeyedFull,
        options,
        |state, map| {
            let subset = subset(
                data,
                &state.definition,
                &subsetter::Options { renumber: true },
            )?;
            let mut font = Font::read(&subset)?;
            font.set(b"IFT ", map.to_bytes()?);
            Ok(font)
        },
        |_| Ok(original),
    )
}

// Put the subroutines of the CFF table, if any, into the charstrings, and tell if anything
// has changed.
fn flatten(font: &mut Font) -> Result<bool> {
    let mut set: FontSet = match font.get(b"CFF ") {
        Some(data) => Cursor::new(data).take()?,
        _ => return Ok(false),
    };
    if !set.flatten()? {
        return Ok(false);
    }
    font.set(b"CFF ", set.to_bytes()?);
    Ok(true)
}
