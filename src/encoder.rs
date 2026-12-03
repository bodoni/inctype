//! The encoder of [incremental fonts][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#encoding

use std::collections::BTreeSet;
use std::io::Cursor;

use opentype::postscript::compact1::{FontSet, Number, Operator};
use opentype::tables::{ColorGlyphs, GlyphSubstitution};
use truetype::tables::character_mapping::encoding;
use truetype::tables::{CharacterMapping, FontHeader, GlyphData, GlyphMapping, MaximumProfile};
use truetype::tape::Read;
use truetype::{GlyphID, Tag, u24};

use crate::bit_set;
use crate::font::{Font, GLYPH_TAGS};
use crate::patch::glyph_keyed::Patches;
use crate::patch::map::entry;
use crate::patch::{Format, GlyphKeyed, Map};
use crate::subset::Subset;
use crate::value::Write;
use crate::{Result, template, value};

/// An incremental encoding of a font.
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
    base: &Subset,
    segments: &[Subset],
    template: &template::Record,
    compatibility_id: [u32; 4],
) -> Result<Encoding> {
    let mut font = Font::read(font)?;
    let head = match font.take::<FontHeader>(b"head")? {
        Some(value) => value,
        _ => raise!("found no font header"),
    };
    let maxp = match font.take::<MaximumProfile>(b"maxp")? {
        Some(value) => value,
        _ => raise!("found no maximum profile"),
    };
    let glyph_count = maxp.glyph_count();
    let cmap = match font.take::<CharacterMapping>(b"cmap")? {
        Some(value) => value,
        _ => raise!("found no character-to-glyph mapping"),
    };
    let mapping = cmap.select()?.mapping::<u32>()?;
    let variations = cmap
        .encodings
        .iter()
        .find_map(|encoding| match encoding {
            encoding::Record::Format14(encoding) => Some(encoding.mapping::<u32>()),
            _ => None,
        })
        .unwrap_or_default();
    let loca = font.take_given::<GlyphMapping>(b"loca", (&head, &maxp))?;
    let glyf = match loca {
        Some(ref loca) => font.take_given::<GlyphData>(b"glyf", loca)?,
        _ => None,
    };
    let gsub = font.take::<GlyphSubstitution>(b"GSUB")?;
    let colr = font.take::<ColorGlyphs>(b"COLR")?;

    // Compute the glyphs of each subset definition.
    let glyphs = |definition: &Subset| -> Result<BTreeSet<GlyphID>> {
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

    // Collect the data of the glyphs, after placing the charstrings at the end of the CFF table.
    let mut cff_offset = None;
    if let Some(data) = font.get(b"CFF ") {
        let set: FontSet = Cursor::new(data).take()?;
        let data = set.to_bytes()?;
        let operations = FontSet::operations(&mut Cursor::new(&data))?;
        match operations[0].get(Operator::CharStrings) {
            Some([Number::Integer(offset)]) => cff_offset = Some(*offset as u32),
            _ => raise!("found no offset to the charstrings in the CFF table"),
        }
        font.set(b"CFF ", data);
    }
    let mut sources = vec![];
    for tag in GLYPH_TAGS {
        if font.get(tag).is_some() {
            sources.push((Tag(*tag), font.get_glyphs(tag, cff_offset)?));
        }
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
        let table = Patches {
            glyph_ids,
            tags: sources.iter().map(|(tag, _)| *tag).collect(),
            data,
            ..Default::default()
        };
        let patch = GlyphKeyed::from_patches(compatibility_id, &table)?.to_bytes()?;
        let id = entry::ID::Integer(entries.len() as u32 + 1);
        patches.push((template.expand(&id), patch));

        let mut entry = entry::Record::default();
        if !segment.feature_tags.is_empty() || !segment.design_space_segments.is_empty() {
            entry.flags = entry::Flags(entry.flags.0 | 0b0000_0001);
            entry.feature_tags = segment.feature_tags.iter().copied().collect();
            entry.design_space_segments = segment.design_space_segments.clone();
        }
        if let Some(bias) = segment.code_points.first().copied() {
            entry.flags = entry::Flags(
                entry.flags.0
                    | if bias <= u16::MAX as u32 {
                        0b0010_0000
                    } else {
                        0b0011_0000
                    },
            );
            entry.bias = bias;
            entry.code_points = Some(bit_set::Record::from_values(
                segment.code_points.iter().map(|value| value - bias),
                4,
            )?);
        }
        entries.push(entry);
    }

    // Strip the glyphs from the initial font.
    for (tag, source) in sources {
        // A stripped charstring consists of `endchar` only.
        let empty: &[u8] = if tag.0 == *b"CFF " { &[0x0e] } else { &[] };
        let glyphs = source
            .into_iter()
            .enumerate()
            .map(|(glyph_id, data)| {
                if initial.contains(&(glyph_id as GlyphID)) {
                    data
                } else {
                    empty.to_vec()
                }
            })
            .collect();
        font.set_glyphs(&tag.0, cff_offset, glyphs)?;
    }

    // Add the patch map, placing it first so that it can be read before the rest.
    let map = Map {
        format: 2,
        reserved: u24(0),
        compatibility_id,
        patch_format: Format::GlyphKeyed,
        template: template.to_bytes()?,
        cff_offset,
        entries,
        ..Default::default()
    };
    font.tables
        .insert(0, (Tag(*b"IFT "), value::Write::to_bytes(&map)?));

    Ok(Encoding {
        font: font.write()?,
        patches,
    })
}
