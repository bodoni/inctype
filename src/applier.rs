//! The applier of [glyph-keyed patches][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#apply-glyph-keyed

use std::collections::BTreeMap;
use std::io::Cursor;

use truetype::Tag;
use truetype::tape::Read;

use crate::font::Font;
use crate::patch::map::entry;
use crate::patch::{GlyphKeyed, Map};
use crate::{Result, value};

/// Apply glyph-keyed patches to a font.
///
/// The patches are given by their URLs and data, and they are applied in one pass. When several
/// patches carry the same glyph, the first one wins, as in the client, googlefonts/fontations.
/// The entries of the patch maps that refer to the patches are marked as ignored.
pub fn apply(font: &[u8], patches: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut font = Font::read(font)?;
    // The specification prescribes converting the flavors used for WOFF2 back.
    match &font.version.0 {
        b"IFTT" => font.version = Tag([0, 1, 0, 0]),
        b"IFTO" => font.version = Tag(*b"OTTO"),
        _ => {}
    }
    let mut maps = vec![];
    for tag in [b"IFT ", b"IFTX"] {
        if let Some(map) = font.take::<Map>(tag)? {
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
        let patch: GlyphKeyed = Cursor::new(data).take()?;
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

    // The specification requires the offset to the charstrings of CFF to be in IFT, and it is
    // taken from there regardless of the patch map that a patch belongs to.
    let cff_offset = maps
        .iter()
        .find(|(tag, _)| tag == b"IFT ")
        .and_then(|(_, map)| map.cff_offset);

    // Replace the glyphs.
    let glyph_count = font.glyph_count()?;
    for (tag, replacements) in replacements {
        if replacements
            .keys()
            .any(|glyph_id| *glyph_id as usize >= glyph_count)
        {
            raise!("found a patch for a glyph beyond the maximum profile");
        }
        if font.get(&tag.0).is_none() {
            raise!("found a patch for a missing table ({tag:?})");
        }
        let mut glyphs = font.get_glyphs(&tag.0, cff_offset)?;
        for (glyph_id, data) in replacements {
            glyphs[glyph_id as usize] = data;
        }
        font.set_glyphs(&tag.0, cff_offset, glyphs)?;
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
                entry.flags = entry::Flags(entry.flags.0 | 0b0100_0000);
                modified = true;
            }
        }
        if modified {
            font.set(tag, value::Write::to_bytes(map)?);
        }
    }

    font.write()
}
