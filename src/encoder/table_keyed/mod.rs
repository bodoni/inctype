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

// Encode a font as a subset for the base and a table-keyed patch with full invalidation giving
// the original font.
pub fn encode(data: &[u8], options: &Options) -> Result<Encoding> {
    let base = &options.base;
    let font = Font::read(data)?;
    let closure = Closure::read(&font)?;
    // The rest of the font is needed for any other code point and for any optional feature
    // changing glyphs, which the subset does not follow. An entry with both would require both,
    // and hence there is one entry for each, the second one repeating the identifier.
    let code_points = closure
        .mapping
        .keys()
        .copied()
        .filter(|code_point| !base.code_points.contains(code_point))
        .collect::<BTreeSet<_>>();
    let feature_tags = closure
        .feature_segments(base, &[])
        .into_iter()
        .flat_map(|segment| segment.feature_tags)
        .collect::<BTreeSet<_>>();
    drop(closure);
    let mut entries = vec![];
    if !code_points.is_empty() {
        entries.push(create_entry(&Definition {
            code_points,
            ..Default::default()
        })?);
    }
    if !feature_tags.is_empty() {
        let mut entry = create_entry(&Definition {
            feature_tags,
            ..Default::default()
        })?;
        if !entries.is_empty() {
            // The delta is doubled, with the lowest bit telling if another one follows, and
            // it is relative to the next identifier.
            entry.flags.set_ids();
            entry.id_deltas = vec![u24(0xffffff & (-2i32) as u32)];
        }
        entries.push(entry);
    }
    // There is nothing to load when the base covers the font.
    if entries.is_empty() {
        return Ok(Encoding {
            font: data.to_vec(),
            patches: vec![],
        });
    }

    let subset =
        crate::subsetter::subset(data, base, &crate::subsetter::Options { renumber: true })?;
    let mut initial = Font::read(&subset)?;
    let compatibility_id = derive_compatibility_id(data, options);
    let map = Map {
        format: 2,
        reserved: u24(0),
        compatibility_id,
        patch_format: Format::TableKeyedFull,
        template: options.template.to_bytes()?,
        entries,
        ..Default::default()
    };
    initial.set(b"IFT ", value::Write::to_bytes(&map)?);
    let patch = TableKeyed::from_tables(
        compatibility_id,
        initial.tables.iter().map(|(tag, data)| (*tag, &**data)),
        font.tables.iter().map(|(tag, data)| (*tag, &**data)),
        options.quality,
    )?;
    Ok(Encoding {
        font: initial.write()?,
        patches: vec![(
            options.template.expand(&entry::ID::Integer(1)),
            patch.to_bytes()?,
        )],
    })
}
