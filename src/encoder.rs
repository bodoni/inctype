//! The encoder of [incremental fonts][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#encoding

use std::collections::BTreeSet;
use std::io::Cursor;

use opentype::postscript::compact1::{FontSet, Index, Number, Operator};
use opentype::tables::{ColorGlyphs, GlyphSubstitution, GlyphVariations};
use truetype::tables::character_mapping::Encoding as CharacterEncoding;
use truetype::tables::glyph_data;
use truetype::tables::{CharacterMapping, FontHeader, GlyphData, GlyphMapping, MaximumProfile};
use truetype::tape::Read;
use truetype::{GlyphID, Tag, u24};

use crate::font::Tables;
use crate::glyph_keyed_patch::{GlyphKeyedPatch, GlyphPatches};
use crate::patch_map::{Entry, EntryFlags, EntryID, PatchFormat, PatchMap};
use crate::sparse_bit_set::SparseBitSet;
use crate::subset_definition::SubsetDefinition;
use crate::value::Write;
use crate::{Result, url_template, value};

/// An encoding.
#[derive(Clone, Debug)]
pub struct Encoding {
    /// The initial font.
    pub font: Vec<u8>,
    /// The patches with their URLs.
    pub patches: Vec<(String, Vec<u8>)>,
}

/// Encode a font using glyph-keyed patches.
///
/// The initial font covers the base subset definition, and each of the segments is turned into a
/// patch covering the glyphs needed for that segment in addition to the base. The glyphs needed
/// for a subset definition are those of its code points, including the variation sequences of
/// `cmap`, closed over `GSUB`, `COLR`, and composite glyphs. The feature tags and the design-space
/// segments are stored in the patch map but do not restrict the glyphs. The glyphs needed by none
/// of the segments on their own, which are those needed only when several segments are loaded
/// together and those unreachable from any code point, are placed in the initial font so that the
/// fully expanded font is equivalent to the original one. Segments adding no glyphs are skipped.
/// Entries are given sequential integer identifiers starting from one.
pub fn encode(
    font: &[u8],
    base: &SubsetDefinition,
    segments: &[SubsetDefinition],
    url_template: &[u8],
    compatibility_id: [u32; 4],
) -> Result<Encoding> {
    let (version, mut tables) = Tables::read(font)?;
    let head = match tables.take::<FontHeader>(b"head")? {
        Some(value) => value,
        _ => raise!("found no font header"),
    };
    let maxp = match tables.take::<MaximumProfile>(b"maxp")? {
        Some(value) => value,
        _ => raise!("found no maximum profile"),
    };
    let glyph_count = maxp.glyph_count();
    let cmap = match tables.take::<CharacterMapping>(b"cmap")? {
        Some(value) => value,
        _ => raise!("found no character-to-glyph mapping"),
    };
    let mapping = cmap.select()?.mapping::<u32>()?;
    let variations = cmap
        .encodings
        .iter()
        .find_map(|encoding| match encoding {
            CharacterEncoding::Format14(encoding) => Some(encoding.mapping::<u32>()),
            _ => None,
        })
        .unwrap_or_default();
    let loca = tables.take_given::<GlyphMapping>(b"loca", (&head, &maxp))?;
    let glyf = match loca {
        Some(ref loca) => tables.take_given::<GlyphData>(b"glyf", loca)?,
        _ => None,
    };
    let gsub = tables.take::<GlyphSubstitution>(b"GSUB")?;
    let colr = tables.take::<ColorGlyphs>(b"COLR")?;

    // Compute the glyphs of each subset definition.
    let glyphs = |definition: &SubsetDefinition| -> Result<BTreeSet<GlyphID>> {
        let mut glyph_ids = BTreeSet::from([0]);
        for code_point in definition.code_points.iter() {
            if let Some(glyph_id) = mapping.get(code_point) {
                glyph_ids.insert(*glyph_id);
            }
        }
        for ((code_point, selector), glyph_id) in variations.iter() {
            if definition.code_points.contains(code_point)
                && definition.code_points.contains(selector)
            {
                glyph_ids.insert(*glyph_id);
            }
        }
        loop {
            let mut next = glyph_ids.clone();
            if let Some(ref table) = gsub {
                next = table.closure(&next);
            }
            if let Some(ref table) = colr {
                next = table.closure(&next);
            }
            if let Some(ref table) = glyf {
                next = table.closure(&next);
            }
            if next == glyph_ids {
                break;
            }
            glyph_ids = next;
        }
        if glyph_ids
            .iter()
            .any(|glyph_id| *glyph_id as usize >= glyph_count)
        {
            raise!("found a glyph beyond the maximum profile");
        }
        Ok(glyph_ids)
    };
    let mut initial = glyphs(base)?;
    let mut assigned = initial.clone();
    let mut partition = Vec::with_capacity(segments.len());
    for segment in segments {
        let mut definition = base.clone();
        definition.extend(segment);
        let glyph_ids = glyphs(&definition)?
            .difference(&initial)
            .copied()
            .collect::<BTreeSet<_>>();
        assigned.extend(glyph_ids.iter().copied());
        partition.push((segment, glyph_ids));
    }
    initial.extend((0..glyph_count as GlyphID).filter(|glyph_id| !assigned.contains(glyph_id)));

    // Collect the data of the glyphs.
    let mut sources = Vec::<(Tag, Vec<Vec<u8>>)>::new();
    let mut cff_offset = None;
    if let Some(data) = tables.get(b"CFF ") {
        let set: FontSet = Cursor::new(data).take()?;
        let data = set.to_bytes()?;
        let operations = FontSet::operations(&mut Cursor::new(&data))?;
        let offset = match operations[0].get(Operator::CharStrings) {
            Some([Number::Integer(offset)]) => *offset as u32,
            _ => raise!("found no offset to the charstrings in the CFF table"),
        };
        let mut tape = Cursor::new(&data);
        tape.jump(offset as u64)?;
        let index: Index = tape.take()?;
        if index.data.len() != glyph_count {
            raise!("found a CFF table inconsistent with the maximum profile");
        }
        cff_offset = Some(offset);
        tables.set(b"CFF ", data);
        sources.push((Tag(*b"CFF "), index.data));
    }
    if let (Some(loca), Some(data)) = (loca.as_ref(), tables.get(b"glyf")) {
        let glyphs = glyph_data::split(data, loca)?;
        if glyphs.len() != glyph_count {
            raise!("found a glyph-to-location mapping inconsistent with the maximum profile");
        }
        sources.push((
            Tag(*b"glyf"),
            glyphs.into_iter().map(<[u8]>::to_vec).collect(),
        ));
    }
    if let Some(data) = tables.get(b"gvar") {
        let table: GlyphVariations = Cursor::new(data).take()?;
        if table.data.len() != glyph_count {
            raise!("found a glyph-variations table inconsistent with the maximum profile");
        }
        sources.push((Tag(*b"gvar"), table.data));
    }

    // Create the patches and the entries.
    let mut patches = vec![];
    let mut entries = vec![];
    for (segment, glyph_ids) in partition {
        if glyph_ids.is_empty() {
            continue;
        }
        let glyph_ids = glyph_ids.into_iter().map(u32::from).collect::<Vec<_>>();
        let mut data = Vec::with_capacity(glyph_ids.len() * sources.len());
        for (_, source) in sources.iter() {
            data.extend(
                glyph_ids
                    .iter()
                    .map(|glyph_id| source[*glyph_id as usize].clone()),
            );
        }
        let patch = GlyphPatches {
            glyph_ids,
            tags: sources.iter().map(|(tag, _)| *tag).collect(),
            data,
            ..Default::default()
        };
        let patch = GlyphKeyedPatch::from_patches(compatibility_id, &patch)?.to_bytes()?;
        let id = EntryID::Integer(entries.len() as u32 + 1);
        patches.push((url_template::expand(url_template, &id)?, patch));

        let mut entry = Entry::default();
        if !segment.feature_tags.is_empty() || !segment.design_space_segments.is_empty() {
            entry.flags = EntryFlags(entry.flags.0 | 0b0000_0001);
            entry.feature_tags = segment.feature_tags.iter().copied().collect();
            entry.design_space_segments = segment.design_space_segments.clone();
        }
        if let Some(bias) = segment.code_points.first().copied() {
            entry.flags = EntryFlags(
                entry.flags.0
                    | if bias <= u16::MAX as u32 {
                        0b0010_0000
                    } else {
                        0b0011_0000
                    },
            );
            entry.bias = bias;
            entry.code_points = Some(SparseBitSet::from_values(
                segment.code_points.iter().map(|value| value - bias),
                4,
            )?);
        }
        entries.push(entry);
    }

    // Strip the glyphs from the initial font.
    for (tag, source) in sources.iter() {
        let stripped = |glyph_id: usize, empty: &[u8]| -> Vec<u8> {
            if initial.contains(&(glyph_id as GlyphID)) {
                source[glyph_id].clone()
            } else {
                empty.to_vec()
            }
        };
        match &tag.0 {
            b"CFF " => {
                let data = tables.get(b"CFF ").unwrap();
                let offset = cff_offset.unwrap() as usize;
                let mut table = data[..offset].to_vec();
                let mut tape = Cursor::new(data);
                tape.jump(offset as u64)?;
                let mut index: Index = tape.take()?;
                // A stripped charstring consists of `endchar` only.
                index.data = (0..glyph_count)
                    .map(|glyph_id| stripped(glyph_id, &[0x0e]))
                    .collect();
                table.extend(index.to_bytes()?);
                tables.set(b"CFF ", table);
            }
            b"glyf" => {
                let (glyf, loca) = glyph_data::join(
                    &head,
                    (0..glyph_count).map(|glyph_id| stripped(glyph_id, &[])),
                )?;
                tables.set(b"glyf", glyf);
                tables.set(b"loca", loca.to_bytes()?);
            }
            b"gvar" => {
                let mut table: GlyphVariations =
                    Cursor::new(tables.get(b"gvar").unwrap()).take()?;
                table.data = (0..glyph_count)
                    .map(|glyph_id| stripped(glyph_id, &[]))
                    .collect();
                tables.set(b"gvar", table.to_bytes()?);
            }
            _ => unreachable!(),
        }
    }

    // Add the patch map, placing it first so that it can be read before the rest.
    let map = PatchMap {
        format: 2,
        reserved: u24(0),
        compatibility_id,
        default_patch_format: PatchFormat::GlyphKeyed,
        url_template: url_template.to_vec(),
        cff_offset,
        entries,
        ..Default::default()
    };
    tables
        .0
        .insert(0, (Tag(*b"IFT "), value::Write::to_bytes(&map)?));

    Ok(Encoding {
        font: tables.write(version)?,
        patches,
    })
}
