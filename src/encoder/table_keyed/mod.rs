//! The encoder with table-keyed patches.

use opentype::Builder;
use opentype::postscript::compact1::FontSet;

use super::state::{chain, plan};
use super::{Encoding, derive_compatibility_id};
use crate::Result;
use crate::builder;
use crate::patch::Format;
use crate::subsetter::{self, prune};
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
    let mut original = builder::read(data)?;
    let states = plan(&original, options, specific.segments_per_patch)?;
    // There is nothing to load when the base covers the font.
    if states.is_empty() {
        return Ok(Encoding {
            font: data.to_vec(),
            patches: vec![],
        });
    }
    if options.flatten_subroutines {
        flatten(&mut original)?;
    }
    chain(
        &states,
        0,
        derive_compatibility_id(data, options),
        Format::TableKeyedFull,
        options,
        |state, map| {
            let mut font = original.clone();
            prune(
                &mut font,
                &state.definition,
                &subsetter::Options {
                    complement: false,
                    limit: None,
                    renumber: true,
                },
            )?;
            font.insert(b"IFT ", map.to_bytes()?);
            Ok(font)
        },
        |_| Ok(original.clone()),
    )
}

// Put the subroutines of the CFF table, if any, into the character strings.
fn flatten(font: &mut Builder) -> Result<()> {
    if let Some(mut set) = font.take::<FontSet>()?
        && set.flatten()?
    {
        font.set(&set)?;
    }
    Ok(())
}
