//! The encoder with table-keyed patches.

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use truetype::u24;

use super::{Encoding, create_entry, derive_compatibility_id};
use crate::closure::Closure;
use crate::definition::Definition;
use crate::font::Font;
use crate::patch::map::entry;
use crate::patch::{Format, Map, TableKeyed};
use crate::value::Write;
use crate::{Result, value};

/// Options of the encoder that are specific to table-keyed patches.
#[derive(Clone, Debug, Hash)]
pub struct Options {
    /// The number of segments that each patch adds, which defaults to one. A larger number
    /// gives larger patches and fewer of them to fetch one after another.
    pub segments_per_patch: usize,
}

// A state of the font short of the original one, given by what it covers and by the code points
// and the optional features changing glyphs that it does not, for which the next state is
// needed.
pub(crate) struct State {
    pub definition: Definition,
    pub code_points: BTreeSet<u32>,
    pub feature_tags: BTreeSet<truetype::Tag>,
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
// segments one after another, followed by the original font.
pub(crate) fn encode(
    data: &[u8],
    options: &super::Options,
    specific: &Options,
) -> Result<Encoding> {
    let font = Font::read(data)?;
    let states = plan(&font, options, specific.segments_per_patch)?;
    // There is nothing to load when the base covers the font.
    if states.is_empty() {
        return Ok(Encoding {
            font: data.to_vec(),
            patches: vec![],
        });
    }

    let template = options.template.to_bytes()?;
    let compatibility_id = derive_compatibility_id(data, options);
    let mut fonts = Vec::with_capacity(states.len() + 1);
    let mut ids = Vec::with_capacity(states.len());
    for (index, state) in states.iter().enumerate() {
        let (id, map) = create_map(
            state,
            index,
            compatibility_id,
            Format::TableKeyedFull,
            &template,
        )?;
        let subset = crate::subsetter::subset(
            data,
            &state.definition,
            &crate::subsetter::Options { renumber: true },
        )?;
        let mut state = Font::read(&subset)?;
        state.set(b"IFT ", value::Write::to_bytes(&map)?);
        fonts.push(state);
        ids.push((id, map.compatibility_id));
    }
    let initial = fonts[0].write()?;
    fonts.push(font);
    let mut patches = Vec::with_capacity(ids.len());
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

// Create the patch map of a state given the index of its patch among all the patches, an
// identifier to derive the one of the state from, and the format of the patch, and return it
// with the identifier of the patch.
pub(crate) fn create_map(
    state: &State,
    index: usize,
    mut compatibility_id: [u32; 4],
    format: Format,
    template: &[u8],
) -> Result<(entry::ID, Map)> {
    let index = match u32::try_from(index) {
        Ok(index) if index < 1 << 22 => index,
        _ => raise!("found too many segments"),
    };
    // An entry with both code points and feature tags would require both, and hence there is
    // one entry for each, the second one repeating the identifier.
    let mut entries = vec![];
    if !state.code_points.is_empty() {
        entries.push(create_entry(&Definition {
            code_points: state.code_points.clone(),
            ..Default::default()
        })?);
    }
    if !state.feature_tags.is_empty() {
        entries.push(create_entry(&Definition {
            feature_tags: state.feature_tags.clone(),
            ..Default::default()
        })?);
    }
    // The patch has an identifier of its own, which is given to the first entry relative to
    // the one it would have otherwise. The delta is doubled, with the lowest bit telling if
    // another one follows.
    for (entry, delta) in entries.iter_mut().zip([2 * index as i32, -2]) {
        if delta != 0 {
            entry.flags.set_ids();
            entry.id_deltas = vec![u24(0xffffff & delta as u32)];
        }
    }
    // The specification prescribes a new identifier for each state.
    compatibility_id[3] = compatibility_id[3].wrapping_add(index);
    let map = Map {
        format: 2,
        reserved: u24(0),
        compatibility_id,
        patch_format: format,
        template: template.to_vec(),
        entries,
        ..Default::default()
    };
    Ok((entry::ID::Integer(index + 1), map))
}

// Create a patch turning one font into another, leaving out the tables that are the same. The
// font header is given whole when it changes and not as a difference, since the one at hand
// cannot be relied on: it is altered when a font is compressed and decompressed on the way.
pub(crate) fn create_patch(
    compatibility_id: [u32; 4],
    current: &Font,
    new: &Font,
    quality: u32,
) -> Result<Vec<u8>> {
    let header = new.get(b"head");
    TableKeyed::from_tables(
        compatibility_id,
        current
            .tables
            .iter()
            .map(|(tag, data)| (*tag, &**data))
            .filter(|(tag, data)| tag != b"head" || header.is_none_or(|other| other == *data)),
        new.tables.iter().map(|(tag, data)| (*tag, &**data)),
        quality,
    )?
    .to_bytes()
}

// Return the states short of the original font, which cover the base extended with the segments a
// given number at a time. Each state needs the next one for any code point that it does not cover
// and any optional feature that would add glyphs to it. The states stop where nothing is needed,
// and the segments that add nothing are skipped.
pub(crate) fn plan(
    font: &Font,
    options: &super::Options,
    segments_per_patch: usize,
) -> Result<Vec<State>> {
    if segments_per_patch == 0 {
        raise!("found a patch without segments to add");
    }
    let closure = Closure::read(font)?;
    let mut definition = options.base.clone();
    let mut states: Vec<State> = vec![];
    let segments = std::iter::once(None).chain(options.segments.iter().map(Some));
    for (index, segment) in segments.enumerate() {
        if let Some(segment) = segment {
            if !segment.design_space_segments.is_empty() {
                raise!("found a segment with design-space segments, which is not supported yet");
            }
            definition.extend(segment);
        }
        // A state follows each given number of segments.
        if index % segments_per_patch != 0 {
            continue;
        }
        let code_points = closure
            .mapping
            .keys()
            .copied()
            .filter(|code_point| !definition.code_points.contains(code_point))
            .collect::<BTreeSet<_>>();
        // A feature that adds no glyphs works as it is, since its rules are kept whole.
        let glyph_ids = closure.glyphs(&definition)?;
        let mut feature_tags = BTreeSet::new();
        for segment in closure.feature_segments(&definition, &[]) {
            let mut other = definition.clone();
            other.extend(&segment);
            if closure.glyphs(&other)? != glyph_ids {
                feature_tags.extend(segment.feature_tags);
            }
        }
        if code_points.is_empty() && feature_tags.is_empty() {
            break;
        }
        if states.last().is_some_and(|state| {
            state.code_points == code_points && state.feature_tags == feature_tags
        }) {
            continue;
        }
        states.push(State {
            definition: definition.clone(),
            code_points,
            feature_tags,
        });
    }
    Ok(states)
}
