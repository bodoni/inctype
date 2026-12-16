//! The applier of [patches][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#font-patch-formats

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use opentype::Builder;
use truetype::Tag;
use truetype::tables::MaximumProfile;
use truetype::tape::Read;

use crate::builder;
use crate::definition::Definition;
use crate::glyphs;
use crate::patch::glyph_keyed::Patches;
use crate::patch::map::entry;
use crate::patch::{Format, GlyphKeyed, Map, TableKeyed};
use crate::{Result, value};

// The specification prescribes these limits on the patches applied when extending a font.
const MAX_INVALIDATING_PATCH_COUNT: usize = 100;
const MAX_PATCH_COUNT: usize = 2000;

// The glyph patches of a patch with its URL and the index of the patch map that it belongs to.
struct GlyphPatch<'l> {
    map: usize,
    url: &'l str,
    patches: Patches,
}

// A patch map of a font with its tag and the URL of the patch of each entry, if any.
struct Listing {
    tag: [u8; 4],
    map: Map,
    urls: Vec<Option<String>>,
}

/// Apply patches to a font.
///
/// The patches are given by their URLs and data, as [`select`] asks for. One step is taken: a
/// single table-keyed patch is applied, if any, and the others are left for the next step, or
/// else all the glyph-keyed patches are, the first one winning when several carry a glyph.
pub fn apply(font: &[u8], patches: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut font = builder::read(font)?;
    // The specification prescribes converting the flavors that tell an incremental font
    // compressed as WOFF2 from a usual one back when extending.
    match &font.version.0 {
        b"IFTT" => font.version = Tag([0, 1, 0, 0]),
        b"IFTO" => font.version = Tag(*b"OTTO"),
        _ => {}
    }
    let mut maps = read_maps(&font)?;
    if let Some((index, patch)) = read_table_patch(&maps, patches)? {
        // The specification prescribes the identifier of the patch to be the one of the patch
        // map that lists the patch.
        if patch.compatibility_id != maps[index].map.compatibility_id {
            raise!("found a patch incompatible with the font");
        }
        replace_tables(&mut font, &patch)?;
        return builder::write(&font);
    }
    let patches = read_glyph_patches(&maps, patches)?;
    let replacements = collect_glyph_replacements(&patches)?;
    // The specification requires the offset to the character strings of CFF to be in IFT, and it
    // is taken from there regardless of the patch map that a patch belongs to.
    let cff_offset = maps
        .iter()
        .find(|listing| &listing.tag == b"IFT ")
        .and_then(|listing| listing.map.cff_offset);
    replace_glyphs(&mut font, replacements, cff_offset)?;
    mark_ignored(&mut font, &mut maps, &patches)?;
    builder::write(&font)
}

/// Extend a font to cover a subset definition.
///
/// The patches are selected, fetched by their URLs with the function given, and applied
/// repeatedly until nothing is left to select, as the [specification][1] prescribes.
///
/// [1]: https://www.w3.org/TR/IFT/#extend-font-subset
pub fn extend<F>(font: &[u8], definition: &Definition, mut fetch: F) -> Result<Vec<u8>>
where
    F: FnMut(&str) -> Result<Vec<u8>>,
{
    let mut font = font.to_vec();
    // The specification prescribes not to apply a patch more than once.
    let mut applied = BTreeSet::new();
    let mut invalidating_count = 0;
    loop {
        let maps = match read_maps(&builder::read(&font)?) {
            Ok(maps) => maps,
            // A font that is fully extended might have no patch map.
            _ if !applied.is_empty() => break,
            Err(error) => return Err(error),
        };
        let mut selection = choose(&maps, definition)?;
        selection.retain(|(url, _)| !applied.contains(url));
        // An invalidating patch goes first, and the rest is selected anew after it.
        if selection
            .first()
            .is_some_and(|(_, format)| *format != Format::GlyphKeyed)
        {
            selection.truncate(1);
            invalidating_count += 1;
        }
        if selection.is_empty() {
            break;
        }
        if invalidating_count > MAX_INVALIDATING_PATCH_COUNT
            || applied.len() + selection.len() > MAX_PATCH_COUNT
        {
            raise!("found too many patches to apply");
        }
        let mut patches = Vec::with_capacity(selection.len());
        for (url, _) in selection {
            let data = fetch(&url)?;
            patches.push((url, data));
        }
        font = apply(&font, &patches)?;
        applied.extend(patches.into_iter().map(|(url, _)| url));
    }
    Ok(font)
}

/// Select the patches to apply next to a font in order to cover a subset definition.
///
/// The URLs are given in the order of application, those of the patches with invalidation
/// first. They are to be given to [`apply`] and the selection repeated until it is empty,
/// which is what [`extend`] does.
pub fn select(font: &[u8], definition: &Definition) -> Result<Vec<String>> {
    let maps = read_maps(&builder::read(font)?)?;
    Ok(choose(&maps, definition)?
        .into_iter()
        .map(|(url, _)| url)
        .collect())
}

impl Listing {
    // Return the format of the patch of an entry, which is the one of the patch map unless the
    // entry has its own.
    fn format(&self, entry: &entry::Record) -> Format {
        entry.patch_format.unwrap_or(self.map.patch_format)
    }
}

// Return the URLs and the formats of the patches to apply next in the order of application:
// the first match with full invalidation alone, or else, for each patch map, the first match
// with partial invalidation or all the matches without invalidation. Among several matches
// with invalidation, the largest intersection wins, and the earliest entry among equals.
fn choose(maps: &[Listing], definition: &Definition) -> Result<Vec<(String, Format)>> {
    // The specification forbids the patch maps to share the identifier.
    if let [one, other] = maps
        && one.map.compatibility_id == other.map.compatibility_id
    {
        raise!("found patch maps with the same compatibility identifier");
    }
    let mut full = None;
    let mut partial = vec![None; maps.len()];
    let mut rest = vec![vec![]; maps.len()];
    for (i, listing) in maps.iter().enumerate() {
        let map = &listing.map;
        for j in map.intersect(definition)? {
            let url = match listing.urls[j] {
                Some(ref url) => url,
                _ => continue,
            };
            let format = listing.format(&map.entries[j]);
            // The largest intersection wins, and the earliest entry among equals.
            let slot = match format {
                Format::TableKeyedFull => &mut full,
                Format::TableKeyedPartial => &mut partial[i],
                Format::GlyphKeyed => {
                    rest[i].push(url);
                    continue;
                }
            };
            let size = measure(map, j, definition)?;
            if slot.as_ref().is_none_or(|(other, _)| size > *other) {
                *slot = Some((size, url));
            }
        }
    }
    if let Some((_, url)) = full {
        return Ok(vec![(url.clone(), Format::TableKeyedFull)]);
    }
    let mut selection: Vec<(String, Format)> = vec![];
    for (_, url) in partial.iter().flatten() {
        if selection.iter().all(|(other, _)| other != *url) {
            selection.push(((*url).clone(), Format::TableKeyedPartial));
        }
    }
    for (i, urls) in rest.into_iter().enumerate() {
        if partial[i].is_some() {
            continue;
        }
        for url in urls {
            if selection.iter().all(|(other, _)| other != url) {
                selection.push((url.clone(), Format::GlyphKeyed));
            }
        }
    }
    Ok(selection)
}

// Return the replacements for each table and glyph. When several patches carry the same glyph,
// the first one wins.
fn collect_glyph_replacements(
    patches: &[GlyphPatch],
) -> Result<BTreeMap<Tag, BTreeMap<u32, Vec<u8>>>> {
    let mut replacements = BTreeMap::<Tag, BTreeMap<u32, Vec<u8>>>::new();
    for GlyphPatch { patches, .. } in patches {
        for (i, tag) in patches.tags.iter().enumerate() {
            match &tag.0 {
                tag if glyphs::TAGS.contains(&tag) => {}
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
    Ok(replacements)
}

// Mark the entries that refer to the patches as ignored, and write the patch maps that changed.
fn mark_ignored(font: &mut Builder, maps: &mut [Listing], patches: &[GlyphPatch]) -> Result<()> {
    for (index, listing) in maps.iter_mut().enumerate() {
        let mut modified = false;
        for (entry, url) in listing.map.entries.iter_mut().zip(&listing.urls) {
            let matches = patches
                .iter()
                .any(|patch| patch.map == index && url.as_deref() == Some(patch.url));
            if matches && !entry.flags.is_ignored() {
                entry.flags.set_ignored();
                modified = true;
            }
        }
        if modified {
            font.insert(&listing.tag, value::Write::to_bytes(&listing.map)?);
        }
    }
    Ok(())
}

// Return the size of the intersection of an entry, together with those it refers to, with a
// subset definition, which is the numbers of code points and of feature tags in common.
//
// TODO: The specification prescribes comparing the design spaces as well.
fn measure(map: &Map, index: usize, definition: &Definition) -> Result<(usize, usize)> {
    fn collect(
        map: &Map,
        index: usize,
        definition: &Definition,
        code_points: &mut BTreeSet<u32>,
        feature_tags: &mut BTreeSet<Tag>,
    ) -> Result<()> {
        let entry = match map.entries.get(index) {
            Some(entry) => entry,
            _ => raise!("found a malformed child entry in the patch map"),
        };
        if let Some(ref values) = entry.code_points {
            code_points.extend(
                values
                    .values(entry.bias)?
                    .into_iter()
                    .filter(|value| definition.code_points.contains(value)),
            );
        }
        feature_tags.extend(
            entry
                .feature_tags
                .iter()
                .filter(|tag| definition.feature_tags.contains(tag)),
        );
        for child in entry.child_indices.iter() {
            // The children precede their parents, and hence the recursion ends.
            match u32::from(*child) as usize {
                child if child < index => {
                    collect(map, child, definition, code_points, feature_tags)?
                }
                _ => raise!("found a malformed child entry in the patch map"),
            }
        }
        Ok(())
    }

    let (mut code_points, mut feature_tags) = Default::default();
    collect(map, index, definition, &mut code_points, &mut feature_tags)?;
    Ok((code_points.len(), feature_tags.len()))
}

// Return the glyph patches, which belong to the patch maps with the same compatibility
// identifiers.
fn read_glyph_patches<'l>(
    maps: &[Listing],
    patches: &'l [(String, Vec<u8>)],
) -> Result<Vec<GlyphPatch<'l>>> {
    let mut values = Vec::with_capacity(patches.len());
    for (url, data) in patches {
        let patch: GlyphKeyed = Cursor::new(data).take()?;
        let index = match maps
            .iter()
            .position(|listing| listing.map.compatibility_id == patch.compatibility_id)
        {
            Some(index) => index,
            _ => raise!("found a patch incompatible with the font ({url})"),
        };
        values.push(GlyphPatch {
            map: index,
            url,
            patches: patch.patches()?,
        });
    }
    Ok(values)
}

fn read_maps(font: &Builder) -> Result<Vec<Listing>> {
    let mut maps = vec![];
    for tag in [b"IFT ", b"IFTX"] {
        if let Some(data) = font.get(tag) {
            let map: Map = Cursor::new(data).take()?;
            // Only the first URL of an entry is made use of.
            let urls = map.urls()?;
            let urls = urls.into_iter().map(|urls| urls.into_iter().next());
            maps.push(Listing {
                tag: *tag,
                urls: urls.collect(),
                map,
            });
        }
    }
    if maps.is_empty() {
        raise!("found no patch map");
    }
    Ok(maps)
}

// Return the table-keyed patch to apply next, if any, with the index of the patch map that lists
// it: the first one with full invalidation, or else the first one listed by each patch map in
// their order.
fn read_table_patch(
    maps: &[Listing],
    patches: &[(String, Vec<u8>)],
) -> Result<Option<(usize, TableKeyed)>> {
    let mut found: Option<(bool, usize, &[u8])> = None;
    for (url, data) in patches {
        if !data.starts_with(b"iftk") {
            continue;
        }
        let mut listed = false;
        for (index, listing) in maps.iter().enumerate() {
            for (entry, other) in listing.map.entries.iter().zip(&listing.urls) {
                if entry.flags.is_ignored() || other.as_ref() != Some(url) {
                    continue;
                }
                let partial = match listing.format(entry) {
                    Format::TableKeyedFull => false,
                    Format::TableKeyedPartial => true,
                    Format::GlyphKeyed => continue,
                };
                listed = true;
                if found.is_none_or(|other| (partial, index) < (other.0, other.1)) {
                    found = Some((partial, index, data));
                }
            }
        }
        if !listed {
            raise!("found a patch that is not listed by the font ({url})");
        }
    }
    match found {
        Some((_, index, data)) => Ok(Some((index, Cursor::new(data).take()?))),
        _ => Ok(None),
    }
}

fn replace_glyphs(
    font: &mut Builder,
    replacements: BTreeMap<Tag, BTreeMap<u32, Vec<u8>>>,
    cff_offset: Option<u32>,
) -> Result<()> {
    let glyph_count = builder::take::<MaximumProfile>(font)?.glyph_count();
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
        let mut glyphs = glyphs::get(font, &tag.0, cff_offset)?;
        for (glyph_id, data) in replacements {
            glyphs[glyph_id as usize] = data;
        }
        glyphs::set(font, &tag.0, cff_offset, glyphs)?;
    }
    Ok(())
}

// Apply the table patches in their order. When several patches are given for a table, the
// first one wins. The other tables are kept, and the patch maps are those that result.
fn replace_tables(font: &mut Builder, patch: &TableKeyed) -> Result<()> {
    let mut seen = BTreeSet::new();
    let mut changes = Vec::with_capacity(patch.patches.len());
    for patch in patch.patches.iter() {
        if !seen.insert(patch.tag) {
            continue;
        }
        // Each patch refers to the table as it is before any change.
        changes.push((patch.tag, patch.apply(font.get(&patch.tag.0))?));
    }
    for (tag, data) in changes {
        match data {
            Some(data) => font.insert(&tag.0, data),
            _ => font.remove(&tag.0),
        };
    }
    Ok(())
}
