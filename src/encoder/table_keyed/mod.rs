//! The encoder with table-keyed patches.

use std::collections::BTreeSet;

use truetype::u24;

use super::{Encoding, Options, create_entry, derive_compatibility_id};
use crate::closure::Closure;
use crate::definition::Definition;
use crate::font::Font;
use crate::patch::map::entry;
use crate::patch::{Format, Map, TableKeyed};
use crate::value::Write;
use crate::{Result, value};

// Encode a font as a chain of states, each reached from the previous one by a table-keyed
// patch with full invalidation. The states are the subsets for the base extended with the
// segments one after another, followed by the original font.
pub fn encode(data: &[u8], options: &Options) -> Result<Encoding> {
    let font = Font::read(data)?;
    let closure = Closure::read(&font)?;
    // Each state needs the next one for any code point and any optional feature changing glyphs
    // that it does not cover. The states stop where nothing is needed, and the segments that add
    // nothing are skipped.
    let mut definition = options.base.clone();
    let mut states = vec![];
    for segment in std::iter::once(None).chain(options.segments.iter().map(Some)) {
        if let Some(segment) = segment {
            if !segment.design_space_segments.is_empty() {
                raise!("found a segment with design-space segments, which is not supported yet");
            }
            definition.extend(segment);
        }
        let code_points = closure
            .mapping
            .keys()
            .copied()
            .filter(|code_point| !definition.code_points.contains(code_point))
            .collect::<BTreeSet<_>>();
        let feature_tags = closure
            .feature_segments(&definition, &[])
            .into_iter()
            .flat_map(|segment| segment.feature_tags)
            .collect::<BTreeSet<_>>();
        if code_points.is_empty() && feature_tags.is_empty() {
            break;
        }
        if states
            .last()
            .is_some_and(|(_, other)| *other == (code_points.clone(), feature_tags.clone()))
        {
            continue;
        }
        states.push((definition.clone(), (code_points, feature_tags)));
    }
    drop(closure);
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
    for (index, (definition, (code_points, feature_tags))) in states.into_iter().enumerate() {
        // The patch has an identifier of its own, which is given to the first entry relative
        // to the one it would have otherwise. An entry with both code points and feature tags
        // would require both, and hence there is one entry for each, the second one repeating
        // the identifier. The delta is doubled, with the lowest bit telling if another one
        // follows.
        let index = match u32::try_from(index) {
            Ok(index) if index < 1 << 22 => index,
            _ => raise!("found too many segments"),
        };
        let mut entries = vec![];
        if !code_points.is_empty() {
            entries.push(create_entry(&Definition {
                code_points,
                ..Default::default()
            })?);
        }
        if !feature_tags.is_empty() {
            entries.push(create_entry(&Definition {
                feature_tags,
                ..Default::default()
            })?);
        }
        for (entry, delta) in entries.iter_mut().zip([2 * index as i32, -2]) {
            if delta != 0 {
                entry.flags.set_ids();
                entry.id_deltas = vec![u24(0xffffff & delta as u32)];
            }
        }
        // The specification prescribes a new identifier for each state.
        let mut compatibility_id = compatibility_id;
        compatibility_id[3] = compatibility_id[3].wrapping_add(index);
        let map = Map {
            format: 2,
            reserved: u24(0),
            compatibility_id,
            patch_format: Format::TableKeyedFull,
            template: template.clone(),
            entries,
            ..Default::default()
        };
        let subset = crate::subsetter::subset(
            data,
            &definition,
            &crate::subsetter::Options { renumber: true },
        )?;
        let mut state = Font::read(&subset)?;
        state.set(b"IFT ", value::Write::to_bytes(&map)?);
        fonts.push(state);
        ids.push((entry::ID::Integer(index + 1), compatibility_id));
    }
    let initial = fonts[0].write()?;
    fonts.push(font);
    let mut patches = Vec::with_capacity(ids.len());
    for ((id, compatibility_id), pair) in ids.into_iter().zip(fonts.windows(2)) {
        let patch = TableKeyed::from_tables(
            compatibility_id,
            pair[0].tables.iter().map(|(tag, data)| (*tag, &**data)),
            pair[1].tables.iter().map(|(tag, data)| (*tag, &**data)),
            options.quality,
        )?;
        patches.push((options.template.expand(&id), patch.to_bytes()?));
    }
    Ok(Encoding {
        font: initial,
        patches,
    })
}
