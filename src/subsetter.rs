//! The subsetter of fonts.

use std::collections::BTreeSet;
use std::io::Cursor;

use opentype::layout::Class;
use opentype::postscript::compact1::FontSet;
use opentype::tables::{
    ColorGlyphs, GlyphDefinition, GlyphPositioning, GlyphSubstitution, GlyphVariations,
    HorizontalMetricsVariations,
};
use opentype::variations::index::Map;
use opentype::variations::item::NO_VARIATION;
use truetype::glyph::{Mapping, Remap};
use truetype::tables::character_mapping::encoding::{self, Format4, Format12, Format14};
use truetype::tables::{
    CharacterMapping, HorizontalHeader, HorizontalMetrics, Kerning, MaximumProfile, PostScript,
    WindowsMetrics,
};
use truetype::tables::{glyph_data, kerning};
use truetype::tape::Read;
use truetype::{GlyphID, Tag};

use crate::Result;
use crate::closure::Closure;
use crate::definition::Definition;
use crate::font::Font;
use crate::value::Write;

// The tables that are always dropped, which are the signature, no longer valid, and the tables of
// the layout engines that can reach glyphs the closure does not follow and that are rarely used.
const ALWAYS_DROPPED_TAGS: [&[u8; 4]; 7] = [
    b"DSIG", b"Feat", b"Glat", b"Gloc", b"JSTF", b"Silf", b"Sill",
];

// The tables that can reach glyphs the closure does not follow and that shapers rely on when
// present, which makes the result unusable.
const UNFOLLOWED_TAGS: [&[u8; 4]; 3] = [b"MATH", b"mort", b"morx"];

// The tables that are dropped when the glyphs are renumbered, which are the optional ones
// depending on the glyph identifiers and those private to font editors, in addition to the ones
// whose tags start with TSI.
const DROPPED_TAGS: [&[u8; 4]; 5] = [b"Debg", b"FFTM", b"LTSH", b"PfEd", b"hdmx"];

// The tables that do not depend on the glyph identifiers and are kept as they are when the glyphs
// are renumbered. The baselines are among them even though their coordinates in format 2 refer
// to glyphs, which is rare.
const KEPT_TAGS: [&[u8; 4]; 21] = [
    b"BASE", b"CPAL", b"MVAR", b"PCLT", b"STAT", b"TTFA", b"VDMX", b"avar", b"cvar", b"cvt ",
    b"fdsc", b"feat", b"fpgm", b"fvar", b"gasp", b"head", b"ltag", b"meta", b"name", b"prep",
    b"trak",
];

// The tables that are rewritten when the glyphs are renumbered.
const REWRITTEN_TAGS: [&[u8; 4]; 18] = [
    b"CFF ", b"COLR", b"GDEF", b"GPOS", b"GSUB", b"HVAR", b"OS/2", b"cmap", b"glyf", b"gvar",
    b"hhea", b"hmtx", b"kern", b"loca", b"maxp", b"post", b"vhea", b"vmtx",
];

/// Options of the subsetter.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Whether the glyphs kept are given consecutive identifiers in their original order, which
    /// defaults to false. Otherwise, the glyphs keep their identifiers, and the number of glyphs
    /// stays the same.
    pub renumber: bool,
}

/// Subset a font.
///
/// The glyphs kept are those of the code points of the definition closed over the substitutions
/// of the default features and those of the definition, the layers of color glyphs, and the
/// components of composite glyphs. The other glyphs are emptied or, when renumbering, removed.
/// The character-to-glyph mapping is reduced to the code points of the definition, the layout
/// tables (`GSUB`, `GPOS`, `GDEF`, `kern`, and `COLR`) to the glyphs kept, and the glyph names,
/// the digital signature, the justification table, and the Graphite tables are dropped. The
/// other tables are kept as they are. Fonts with `MATH`, `mort`, or `morx` are rejected, since
/// these tables refer to glyphs that the closure does not follow.
///
/// When renumbering, the tables indexed by glyph are rewritten, including the metrics and their
/// variations, and the tables known not to depend on the glyph identifiers are kept as they are.
/// Any other table is rejected, such as `VORG` and `VVAR`, except for `hdmx`, `LTSH`, and the
/// tables private to font editors, which are dropped. Kerning subtables in formats other than 0
/// are rejected as well.
///
/// There is support for neither `CFF2` nor design-space segments.
pub fn subset(font: &[u8], definition: &Definition, options: &Options) -> Result<Vec<u8>> {
    if !definition.design_space_segments.is_empty() {
        raise!("found a definition with design-space segments, which is not supported yet");
    }
    let mut font = Font::read(font)?;
    if font.get(b"CFF2").is_some() {
        raise!(
            "found a table that is not supported yet ({:?})",
            Tag(*b"CFF2"),
        );
    }
    let closure = Closure::read(&font)?;
    let glyph_ids = closure.glyphs(definition)?;
    let code_points = definition
        .code_points
        .iter()
        .copied()
        .filter(|code_point| closure.mapping.contains_key(code_point))
        .collect::<BTreeSet<_>>();
    let glyph_count = closure.glyph_count;
    drop(closure);
    let mapping = if options.renumber {
        Mapping::consecutive(glyph_ids)
    } else {
        Mapping::identity(glyph_ids)
    };

    for tag in UNFOLLOWED_TAGS {
        if font.get(tag).is_some() {
            raise!(
                "found a table whose glyphs cannot be followed ({:?})",
                Tag(*tag),
            );
        }
    }
    font.tables
        .retain(|(tag, _)| !ALWAYS_DROPPED_TAGS.contains(&&tag.0));
    if options.renumber {
        font.tables
            .retain(|(tag, _)| !DROPPED_TAGS.contains(&&tag.0) && !tag.0.starts_with(b"TSI"));
        // Any other table might depend on the glyph identifiers.
        for (tag, _) in font.tables.iter() {
            if !KEPT_TAGS.contains(&&tag.0) && !REWRITTEN_TAGS.contains(&&tag.0) {
                raise!("found a table that cannot be rewritten with glyphs renumbered ({tag:?})");
            }
        }
    }

    prune_outlines(&mut font, &mapping, glyph_count, options.renumber)?;
    prune_characters(&mut font, &mapping, definition, &code_points)?;
    prune_layout(&mut font, &mapping, options.renumber)?;
    if let Some(table) = font.take::<PostScript>(b"post")? {
        font.set(
            b"post",
            PostScript::Version3(table.to_version3()).to_bytes()?,
        );
    }
    font.write()
}

// Reduce the character-to-glyph mapping to the code points of the definition whose glyphs are
// kept, and the ranges of characters to those code points.
fn prune_characters(
    font: &mut Font,
    mapping: &Mapping,
    definition: &Definition,
    code_points: &BTreeSet<u32>,
) -> Result<()> {
    let mut table = match font.take::<CharacterMapping>(b"cmap")? {
        Some(value) => value,
        _ => raise!("found no character-to-glyph mapping"),
    };
    // The encodings that cannot be written are dropped.
    table
        .records
        .retain(|record| !matches!(&*record.encoding, encoding::Record::Unknown(_)));
    for record in table.records.iter_mut() {
        // The characters of the other encodings are not code points, and such encodings are
        // reduced to the glyphs kept only, which is done for all encodings later on.
        let unicode = matches!(
            (record.platform_id, record.encoding_id),
            (0, _) | (3, 1) | (3, 10),
        );
        let value = match &*record.encoding {
            encoding::Record::Format4(table) if unicode => {
                let pairs = table
                    .mapping::<u16>()
                    .into_iter()
                    .filter(|(code, _)| code_points.contains(&(*code as u32)));
                let mut value = Format4::from_mapping(pairs)?;
                value.language = table.language;
                encoding::Record::Format4(value)
            }
            encoding::Record::Format12(table) if unicode => {
                let pairs = table
                    .mapping::<u32>()
                    .into_iter()
                    .filter(|(code, _)| code_points.contains(code));
                let mut value = Format12::from_mapping(pairs)?;
                value.language = table.language;
                encoding::Record::Format12(value)
            }
            // The code points of the variation sequences may be absent from the other encodings.
            encoding::Record::Format14(table) => {
                let keep = |(code, selector): &(u32, u32)| {
                    definition.code_points.contains(code)
                        && definition.code_points.contains(selector)
                };
                encoding::Record::Format14(Format14::from_mapping(
                    table
                        .mapping::<u32>()
                        .into_iter()
                        .filter(|(sequence, _)| keep(sequence)),
                    table.default_sequences::<u32>().into_iter().filter(keep),
                )?)
            }
            _ => continue,
        };
        *record.encoding = value;
    }
    table.remap(mapping);
    table.record_count = match u16::try_from(table.records.len()) {
        Ok(value) => value,
        _ => raise!("found too many character-to-glyph encodings"),
    };
    font.set(b"cmap", table.to_bytes()?);

    if let Some(mut table) = font.take::<WindowsMetrics>(b"OS/2")? {
        table.prune(code_points.iter().copied());
        font.set(b"OS/2", table.to_bytes()?);
    }
    Ok(())
}

// Reduce the layout tables to the glyphs kept.
fn prune_layout(font: &mut Font, mapping: &Mapping, renumber: bool) -> Result<()> {
    if let Some(mut table) = font.take::<GlyphSubstitution>(b"GSUB")? {
        table.remap(mapping);
        font.set(b"GSUB", table.to_bytes()?);
    }
    let mut positioning = font.take::<GlyphPositioning>(b"GPOS")?;
    if let Some(table) = positioning.as_mut() {
        table.remap(mapping);
    }
    // The delta sets of the definitions that are no longer referred to are dropped, and the
    // references of the positioning are renumbered.
    if let Some(mut table) = font.take::<GlyphDefinition>(b"GDEF")? {
        let classified = table.glyph_class().is_some();
        table.remap(mapping);
        // Without the glyph classes, shapers derive them from the characters, which is not the
        // same as having none of the glyphs kept classified, so the classes stay, even if empty.
        let classes = match &mut table {
            GlyphDefinition::Version1_0(table) => &mut table.glyph_class,
            GlyphDefinition::Version1_2(table) => &mut table.glyph_class,
            GlyphDefinition::Version1_3(table) => &mut table.glyph_class,
        };
        if classified && classes.is_none() {
            *classes = Some(Class::from_classes([]).into());
        }
        table.prune_variations(positioning.as_mut());
        font.set(b"GDEF", table.to_bytes()?);
    }
    if let Some(table) = positioning {
        font.set(b"GPOS", table.to_bytes()?);
    }
    if let Some(mut table) = font.take::<Kerning>(b"kern")? {
        // The subtables in other formats are not parsed and would be dropped.
        if renumber
            && table
                .records
                .iter()
                .any(|record| !matches!(record, kerning::Record::Format0(_)))
        {
            raise!("found a kerning subtable that cannot be rewritten with glyphs renumbered");
        }
        table.remap(mapping);
        if table.records.is_empty() {
            font.remove(b"kern");
        } else {
            table.record_count = match u16::try_from(table.records.len()) {
                Ok(value) => value,
                _ => raise!("found too many kerning subtables"),
            };
            font.set(b"kern", table.to_bytes()?);
        }
    }
    if let Some(mut table) = font.take::<ColorGlyphs>(b"COLR")? {
        table.remap(mapping);
        font.set(b"COLR", table.to_bytes()?);
    }
    Ok(())
}

// Empty the glyphs that are not kept or, when renumbering, remove them and rewrite the tables
// indexed by glyph.
fn prune_outlines(
    font: &mut Font,
    mapping: &Mapping,
    glyph_count: usize,
    renumber: bool,
) -> Result<()> {
    let glyf = match font.get(b"glyf") {
        Some(_) => Some(font.get_glyphs(b"glyf", None)?),
        _ => None,
    };
    let gvar = font.take::<GlyphVariations>(b"gvar")?;
    // The vertical header and metrics have the layouts of the horizontal ones, except for the
    // version of the header, which is set aside.
    let mut metrics = vec![];
    for (header_tag, tag) in [(b"hhea", b"hmtx"), (b"vhea", b"vmtx")] {
        let Some(mut data) = font.get(header_tag).map(<[u8]>::to_vec) else {
            if renumber && font.get(tag).is_some() {
                raise!("found metrics without a header ({:?})", Tag(*tag));
            }
            continue;
        };
        if data.len() < 4 {
            raise!(
                "found a malformed header of metrics ({:?})",
                Tag(*header_tag),
            );
        }
        let version = [data[0], data[1], data[2], data[3]];
        data[..4].copy_from_slice(&[0, 1, 0, 0]);
        let header: HorizontalHeader = Cursor::new(&data).take()?;
        let profile = match font.take::<MaximumProfile>(b"maxp")? {
            Some(value) => value,
            _ => raise!("found no maximum profile"),
        };
        if let Some(table) = font.take_given::<HorizontalMetrics, _>(tag, (&header, &profile))? {
            metrics.push((header_tag, tag, version, header, table));
        }
    }

    if renumber {
        // The maximum profile goes first, as the glyphs are checked against it.
        if let Some(mut table) = font.take::<MaximumProfile>(b"maxp")? {
            table.remap(mapping);
            font.set(b"maxp", table.to_bytes()?);
        }
        if let Some(mut table) = font.take::<HorizontalMetricsVariations>(b"HVAR")? {
            remap_variations(&mut table, mapping)?;
            font.set(b"HVAR", table.to_bytes()?);
        }
    }
    // The metrics of the glyphs that are not kept are zeroed if the identifiers are kept, in which
    // case the number of glyphs stays.
    for (header_tag, tag, version, mut header, mut table) in metrics {
        table.remap(mapping);
        if !renumber {
            let count = glyph_count.saturating_sub(table.records.len());
            table.left_side_bearings.resize(count, 0);
        }
        header.horizontal_metric_count = table.records.len() as u16;
        let mut data = header.to_bytes()?;
        data[..4].copy_from_slice(&version);
        font.set(header_tag, data);
        font.set(tag, table.to_bytes()?);
    }
    if let Some(glyphs) = glyf {
        let glyphs = if renumber {
            glyph_data::remap(&glyphs, mapping)?
        } else {
            keep(glyphs, mapping)
        };
        font.set_glyphs(b"glyf", None, glyphs)?;
    }
    if let Some(mut table) = gvar {
        if renumber {
            table.remap(mapping);
        } else {
            table.data = keep(std::mem::take(&mut table.data), mapping);
        }
        font.set(b"gvar", table.to_bytes()?);
    }
    if let Some(data) = font.get(b"CFF ") {
        let mut table: FontSet = Cursor::new(data).take()?;
        // The number of glyphs follows from the largest identifier. In order to keep it with the
        // identifiers kept, the last glyph is kept as well and emptied afterward if needed.
        let last = glyph_count.saturating_sub(1) as GlyphID;
        let extra =
            (!renumber && glyph_count > 0 && mapping.get(last).is_none()).then_some((last, last));
        table.remap(mapping.iter().chain(extra))?;
        if extra.is_some()
            && let Some(value) = table
                .character_strings
                .first_mut()
                .and_then(|value| value.data.last_mut())
        {
            *value = vec![0x0e];
        }
        font.set(b"CFF ", table.to_bytes()?);
    }
    Ok(())
}

// Create a delta-set index map given the outer and inner indices of each glyph.
fn create_map(indices: &[(u16, u16)]) -> Result<Map> {
    let entry_count = match u16::try_from(indices.len()) {
        Ok(value) => value as u32,
        _ => raise!("found too many entries for a delta-set index map"),
    };
    let bit_count = |value: u16| (16 - value.leading_zeros()).max(1);
    let outer = indices.iter().map(|(outer, _)| *outer).max().unwrap_or(0);
    let inner = indices.iter().map(|(_, inner)| *inner).max().unwrap_or(0);
    let inner_bit_count = bit_count(inner);
    let size = (inner_bit_count + bit_count(outer)).div_ceil(8) as usize;
    let mut data = Vec::with_capacity(indices.len() * size);
    for (outer, inner) in indices {
        let entry = ((*outer as u32) << inner_bit_count) | *inner as u32;
        data.extend_from_slice(&entry.to_be_bytes()[4 - size..]);
    }
    Ok(Map {
        format: 0,
        entry_format: ((size as u8 - 1) << 4) | (inner_bit_count as u8 - 1),
        entry_count,
        data,
    })
}

// Rewrite the variations of horizontal metrics for renumbered glyphs, dropping the delta sets of
// the other glyphs. The advance widths get a map, since without one, the delta sets are indexed
// by glyph.
fn remap_variations(table: &mut HorizontalMetricsVariations, mapping: &Mapping) -> Result<()> {
    let collect = |map: Option<&Map>| -> Vec<(u16, u16)> {
        mapping
            .iter()
            .map(|(glyph_id, _)| match map {
                Some(map) => map.get(glyph_id as u32).unwrap_or(NO_VARIATION),
                _ => (0, glyph_id),
            })
            .collect()
    };
    let advance_widths = collect(table.advance_width_map.as_deref());
    let left_side_bearings = table
        .left_side_bearing_map
        .as_deref()
        .map(|map| collect(Some(map)));
    let right_side_bearings = table
        .right_side_bearing_map
        .as_deref()
        .map(|map| collect(Some(map)));
    let indices = advance_widths
        .iter()
        .chain(left_side_bearings.iter().flatten())
        .chain(right_side_bearings.iter().flatten())
        .copied()
        .collect::<BTreeSet<_>>();
    let indices = table.variations.prune(&indices);
    let create = |values: Vec<(u16, u16)>| {
        let values = values
            .into_iter()
            .map(|value| indices.get(&value).copied().unwrap_or(NO_VARIATION))
            .collect::<Vec<_>>();
        create_map(&values)
    };
    table.advance_width_map = Some(create(advance_widths)?.into());
    table.left_side_bearing_map = match left_side_bearings {
        Some(values) => Some(create(values)?.into()),
        _ => None,
    };
    table.right_side_bearing_map = match right_side_bearings {
        Some(values) => Some(create(values)?.into()),
        _ => None,
    };
    Ok(())
}

// Empty the data of the glyphs that are not kept.
fn keep(mut glyphs: Vec<Vec<u8>>, mapping: &Mapping) -> Vec<Vec<u8>> {
    for (glyph_id, glyph) in glyphs.iter_mut().enumerate() {
        if GlyphID::try_from(glyph_id)
            .ok()
            .and_then(|glyph_id| mapping.get(glyph_id))
            .is_none()
        {
            glyph.clear();
        }
    }
    glyphs
}
