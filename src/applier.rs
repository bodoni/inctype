//! The applier of [glyph-keyed patches][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#apply-glyph-keyed

use std::collections::BTreeMap;
use std::io::Cursor;

use opentype::postscript::compact1::Index;
use opentype::tables::GlyphVariations;
use truetype::Tag;
use truetype::tables::glyph_data;
use truetype::tables::{FontHeader, GlyphMapping, MaximumProfile};
use truetype::tape::Read;

use crate::font::Tables;
use crate::glyph_keyed_patch::GlyphKeyedPatch;
use crate::patch_map::{EntryFlags, PatchMap};
use crate::value::Write;
use crate::{Result, value};

/// Apply glyph-keyed patches to a font.
///
/// The patches are given by their URLs and data, and they are applied in one pass. When several
/// patches carry the same glyph, the first one wins, as in the client, googlefonts/fontations.
/// The entries of the patch maps that refer to the patches are marked as ignored.
pub fn apply(font: &[u8], patches: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let (version, mut tables) = Tables::read(font)?;
    // The specification prescribes converting the flavors used for WOFF2 back.
    let version = match &version.0 {
        b"IFTT" => Tag([0, 1, 0, 0]),
        b"IFTO" => Tag(*b"OTTO"),
        _ => version,
    };
    let mut maps = vec![];
    for tag in [b"IFT ", b"IFTX"] {
        if let Some(map) = tables.take::<PatchMap>(tag)? {
            maps.push((*tag, map));
        }
    }
    if maps.is_empty() {
        raise!("found no patch map");
    }

    // Collect the replacements for each table and glyph.
    let mut replacements = BTreeMap::<Tag, BTreeMap<u32, Vec<u8>>>::new();
    let mut urls = Vec::with_capacity(patches.len());
    for (url, data) in patches {
        let patch: GlyphKeyedPatch = Cursor::new(data).take()?;
        let index = match maps
            .iter()
            .position(|(_, map)| map.compatibility_id == patch.compatibility_id)
        {
            Some(index) => index,
            _ => raise!("found a patch incompatible with the font ({url})"),
        };
        urls.push((index, url.clone()));
        let patches = patch.patches()?;
        for (i, tag) in patches.tags.iter().enumerate() {
            match &tag.0 {
                b"CFF " | b"glyf" | b"gvar" => {}
                b"CFF2" => raise!("found a patch for CFF2, which is not supported yet"),
                // The specification prescribes ignoring other tables.
                _ => continue,
            }
            let replacements = replacements.entry(*tag).or_default();
            for (j, glyph_id) in patches.glyph_ids.iter().enumerate() {
                if let Some(data) = patches.get(i, j) {
                    replacements
                        .entry(*glyph_id)
                        .or_insert_with(|| data.to_vec());
                }
            }
        }
    }

    let maxp = match tables.take::<MaximumProfile>(b"maxp")? {
        Some(value) => value,
        _ => raise!("found no maximum profile"),
    };
    let glyph_count = maxp.glyph_count();
    for (tag, replacements) in replacements.iter() {
        if replacements
            .keys()
            .any(|glyph_id| *glyph_id as usize >= glyph_count)
        {
            raise!("found a patch for a glyph beyond the maximum profile");
        }
        let data = match tables.get(&tag.0) {
            Some(data) => data,
            _ => raise!("found a patch for a missing table ({tag:?})"),
        };
        match &tag.0 {
            b"glyf" => {
                let head = match tables.take::<FontHeader>(b"head")? {
                    Some(value) => value,
                    _ => raise!("found no font header"),
                };
                let loca = match tables.take_given::<GlyphMapping>(b"loca", (&head, &maxp))? {
                    Some(value) => value,
                    _ => raise!("found no glyph-to-location mapping"),
                };
                let mut glyphs = glyph_data::split(data, &loca)?;
                for (glyph_id, data) in replacements {
                    glyphs[*glyph_id as usize] = data;
                }
                let (glyf, loca) = glyph_data::join(&head, glyphs)?;
                tables.set(b"glyf", glyf);
                tables.set(b"loca", loca.to_bytes()?);
            }
            b"gvar" => {
                let mut table: GlyphVariations = Cursor::new(data).take()?;
                if table.data.len() != glyph_count {
                    raise!("found a glyph-variations table inconsistent with the maximum profile");
                }
                for (glyph_id, data) in replacements {
                    table.data[*glyph_id as usize] = data.clone();
                }
                tables.set(b"gvar", table.to_bytes()?);
            }
            b"CFF " => {
                // The client, googlefonts/fontations, takes the offset from IFT and not IFTX.
                let offset = match maps.iter().find(|(tag, _)| tag == b"IFT ") {
                    Some((_, map)) => match map.cff_offset {
                        Some(offset) => offset as usize,
                        _ => raise!("found no offset to the charstrings in the patch map"),
                    },
                    _ => raise!("found no IFT table"),
                };
                if offset > data.len() {
                    raise!("found a malformed offset to the charstrings in the patch map");
                }
                let mut tape = Cursor::new(data);
                tape.jump(offset as u64)?;
                let mut index: Index = tape.take()?;
                // The charstrings are required to be the last element of the table.
                if tape.position() as usize != data.len() {
                    raise!("found data after the charstrings in the CFF table");
                }
                if index.data.len() != glyph_count {
                    raise!("found a CFF table inconsistent with the maximum profile");
                }
                for (glyph_id, data) in replacements {
                    index.data[*glyph_id as usize] = data.clone();
                }
                let mut table = data[..offset].to_vec();
                table.extend(index.to_bytes()?);
                tables.set(b"CFF ", table);
            }
            _ => unreachable!(),
        }
    }

    // Mark the entries as ignored.
    for (index, (tag, map)) in maps.iter_mut().enumerate() {
        let entry_urls = map.urls()?;
        let mut modified = false;
        for (entry, entry_urls) in map.entries.iter_mut().zip(entry_urls) {
            let matches = urls
                .iter()
                .any(|(other, url)| *other == index && entry_urls.first() == Some(url));
            if matches && !entry.flags.is_ignored() {
                entry.flags = EntryFlags(entry.flags.0 | 0b0100_0000);
                modified = true;
            }
        }
        if modified {
            tables.set(tag, value::Write::to_bytes(map)?);
        }
    }

    tables.write(version)
}
