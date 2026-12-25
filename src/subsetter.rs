//! The subsetter of fonts.

use std::collections::BTreeSet;
use std::io::Cursor;

use bytewise::offset::Offset32;
use opentype::Builder;
use opentype::layout::Class;
use opentype::postscript::compact1::FontSet;
use opentype::tables::{
    ColorGlyphs, GlyphDefinition, GlyphPositioning, GlyphSubstitution, GlyphVariations,
    HorizontalMetricsVariations, VerticalMetricsVariations,
};
use opentype::variations::index::Map;
use opentype::variations::item::{NO_VARIATION, Store};
use truetype::glyph::{Mapping, Remap};
use truetype::tables::character_mapping::encoding::{self, Format4, Format12, Format14};
use truetype::tables::{
    CharacterMapping, HorizontalHeader, HorizontalMetrics, Kerning, MaximumProfile, PostScript,
    WindowsMetrics,
};
use truetype::tables::{glyph_data, kerning};
use truetype::tape::Read;
use truetype::{GlyphID, Tag};

use crate::builder;
use crate::closure::Closure;
use crate::definition::Definition;
use crate::glyphs;
use crate::value::Write;
use crate::{Error, Result};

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
const REWRITTEN_TAGS: [&[u8; 4]; 19] = [
    b"CFF ", b"COLR", b"GDEF", b"GPOS", b"GSUB", b"HVAR", b"OS/2", b"VVAR", b"cmap", b"glyf",
    b"gvar", b"hhea", b"hmtx", b"kern", b"loca", b"maxp", b"post", b"vhea", b"vmtx",
];

/// Options of the subsetter.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Whether the code points kept are those of the font that the definition does not have,
    /// which defaults to false. The features and the rest of the definition apply as they are,
    /// and hence the result is what the subset without this option leaves out, with no code
    /// points in common. A variation sequence is kept by whichever of the two has both of its
    /// code points.
    pub complement: bool,
    /// The share of the glyphs of the font, from zero to one, starting from which the subset is
    /// not made, which defaults to none. The error then holds [`Excess`], and it comes before
    /// anything is rewritten. The glyphs are those kept for the definition as it is given, also
    /// when the complement is taken, and hence a subset and what it leaves out are either both
    /// made or both not.
    pub limit: Option<f64>,
    /// Whether the glyphs kept are given consecutive identifiers in their original order, which
    /// defaults to false. Otherwise, the glyphs keep their identifiers, and the number of glyphs
    /// stays the same.
    pub renumber: bool,
}

/// The error of a subset that is not made due to keeping none of the code points of the font.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Absence;

/// The error of a subset that is not made due to keeping too many of the glyphs of the font.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Excess {
    /// The number of glyphs that the subset would keep, which is the one for the definition as
    /// it is given, also when the complement is taken.
    pub kept: usize,
    /// The number of glyphs that the font has.
    pub total: usize,
}

/// Count the glyphs that subsetting a font would keep and those that the font has.
///
/// The glyphs kept are found as in [`subset`], but nothing is made, which allows for telling
/// beforehand how much of the font a subset would have. The complement is counted when the
/// options say so.
pub fn count(font: &[u8], definition: &Definition, options: &Options) -> Result<(usize, usize)> {
    let font = builder::read(font)?;
    let closure = Closure::read(&font)?;
    let complement;
    let definition = if options.complement {
        complement = closure.complement(definition);
        &complement
    } else {
        definition
    };
    Ok((closure.glyphs(definition)?.len(), closure.glyph_count))
}

/// Subset a font.
///
/// The glyphs kept are those of the code points of the definition closed over the default
/// features and those of the definition, color layers, and components. The other glyphs are
/// emptied or, when renumbering, removed, and the tables are reduced accordingly.
///
/// Fonts with `CFF2`, `MATH`, `mort`, or `morx` are rejected, and so are, when renumbering,
/// those with tables that cannot be rewritten, such as `VORG`. A subset that would keep none of
/// the code points of the font is not made, and the error then holds [`Absence`].
pub fn subset(font: &[u8], definition: &Definition, options: &Options) -> Result<Vec<u8>> {
    let mut font = builder::read(font)?;
    prune(&mut font, definition, options)?;
    builder::write(&font)
}

/// Subset a font in place.
///
/// It is [`subset`] for a font whose tables have already been read, which allows for editing
/// them as part of subsetting, without reading the font a second time.
pub fn prune(font: &mut Builder, definition: &Definition, options: &Options) -> Result<()> {
    if !definition.design_space_segments.is_empty() {
        raise!("found a definition with design-space segments, which is not supported yet");
    }
    if font.get(b"CFF2").is_some() {
        raise!(
            "found a table that is not supported yet ({:?})",
            Tag(*b"CFF2"),
        );
    }
    let closure = Closure::read(font)?;
    let complement;
    let (given, definition) = if options.complement {
        complement = closure.complement(definition);
        (definition, &complement)
    } else {
        (definition, definition)
    };
    let glyph_ids = closure.glyphs(definition)?;
    if let Some(limit) = options.limit {
        // The limit is for the definition as it is given.
        let kept = match options.complement {
            true => closure.glyphs(given)?.len(),
            _ => glyph_ids.len(),
        };
        let total = closure.glyph_count;
        if kept as f64 >= limit * total as f64 {
            return Err(Error::other(Excess { kept, total }));
        }
    }
    let code_points = definition
        .code_points
        .iter()
        .copied()
        .filter(|code_point| closure.mapping.contains_key(code_point))
        .collect::<BTreeSet<_>>();
    // A font with no code points is of no use, and it has tables with nothing in them, which is
    // an error to those who check fonts before making use of them, such as browsers.
    if code_points.is_empty() {
        return Err(Error::other(Absence));
    }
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

    prune_outlines(font, &mapping, glyph_count, options.renumber)?;
    prune_characters(font, &mapping, definition, &code_points)?;
    prune_layout(font, &mapping, options.renumber)?;
    if let Some(table) = font.take::<PostScript>()? {
        font.set(&PostScript::Version3(table.to_version3()))?;
    }
    Ok(())
}

// Reduce the character-to-glyph mapping to the code points of the definition whose glyphs are
// kept, and the ranges of characters to those code points.
fn prune_characters(
    font: &mut Builder,
    mapping: &Mapping,
    definition: &Definition,
    code_points: &BTreeSet<u32>,
) -> Result<()> {
    let mut table = match font.take::<CharacterMapping>()? {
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
    // An encoding with no variation sequences left is dropped, since having none is an error
    // to those who check fonts before making use of them, such as browsers.
    table.records.retain(|record| {
        !matches!(&*record.encoding, encoding::Record::Format14(table) if table.selectors.is_empty())
    });
    table.remap(mapping);
    table.record_count = match u16::try_from(table.records.len()) {
        Ok(value) => value,
        _ => raise!("found too many character-to-glyph encodings"),
    };
    font.set(&table)?;

    if let Some(mut table) = font.take::<WindowsMetrics>()? {
        table.prune(code_points.iter().copied());
        font.set(&table)?;
    }
    Ok(())
}

// Reduce the layout tables to the glyphs kept.
fn prune_layout(font: &mut Builder, mapping: &Mapping, renumber: bool) -> Result<()> {
    if let Some(mut table) = font.take::<GlyphSubstitution>()? {
        table.remap(mapping);
        font.set(&table)?;
    }
    let mut positioning = font.take::<GlyphPositioning>()?;
    if let Some(table) = positioning.as_mut() {
        table.remap(mapping);
    }
    // The delta sets of the definitions that are no longer referred to are dropped, and the
    // references of the positioning are renumbered.
    if let Some(mut table) = font.take::<GlyphDefinition>()? {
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
        font.set(&table)?;
    }
    if let Some(table) = positioning {
        font.set(&table)?;
    }
    if let Some(mut table) = font.take::<Kerning>()? {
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
            font.set(&table)?;
        }
    }
    if let Some(mut table) = font.take::<ColorGlyphs>()? {
        table.remap(mapping);
        font.set(&table)?;
    }
    Ok(())
}

// Empty the glyphs that are not kept or, when renumbering, remove them and rewrite the tables
// indexed by glyph.
fn prune_outlines(
    font: &mut Builder,
    mapping: &Mapping,
    glyph_count: usize,
    renumber: bool,
) -> Result<()> {
    let glyf = match font.get(b"glyf") {
        Some(_) => Some(glyphs::get(font, b"glyf", None)?),
        _ => None,
    };
    let gvar = font.take::<GlyphVariations>()?;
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
        let profile = builder::take::<MaximumProfile>(font)?;
        if let Some(data) = font.get(tag) {
            let table: HorizontalMetrics = Cursor::new(data).take_given((&header, &profile))?;
            metrics.push((header_tag, tag, version, header, table));
        }
    }

    if renumber {
        // The maximum profile goes first, as the glyphs are checked against it.
        if let Some(mut table) = font.take::<MaximumProfile>()? {
            table.remap(mapping);
            font.set(&table)?;
        }
        if let Some(mut table) = font.take::<HorizontalMetricsVariations>()? {
            remap_variations(
                &mut table.variations,
                &mut table.advance_width_map,
                &mut [
                    &mut table.left_side_bearing_map,
                    &mut table.right_side_bearing_map,
                ],
                mapping,
            )?;
            font.set(&table)?;
        }
        if let Some(mut table) = font.take::<VerticalMetricsVariations>()? {
            remap_variations(
                &mut table.variations,
                &mut table.advance_height_map,
                &mut [
                    &mut table.top_side_bearing_map,
                    &mut table.bottom_side_bearing_map,
                    &mut table.vertical_origin_map,
                ],
                mapping,
            )?;
            font.set(&table)?;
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
        font.insert(header_tag, data);
        font.insert(tag, table.to_bytes()?);
    }
    if let Some(glyphs) = glyf {
        let glyphs = if renumber {
            glyph_data::remap(&glyphs, mapping)?
        } else {
            keep(glyphs, mapping)
        };
        glyphs::set(font, b"glyf", None, glyphs)?;
        // The glyphs kept may all be empty, and a table with nothing in it is an error to those
        // who check fonts before making use of them, such as browsers. A byte that no glyph has
        // is enough for it not to be so.
        if font.get(b"glyf").is_some_and(<[u8]>::is_empty) {
            font.insert(b"glyf", vec![0]);
        }
    }
    if let Some(mut table) = gvar {
        if renumber {
            table.remap(mapping);
        } else {
            table.data = keep(std::mem::take(&mut table.data), mapping);
        }
        font.set(&table)?;
    }
    if let Some(mut table) = font.take::<FontSet>()? {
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
        font.set(&table)?;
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

// Rewrite the variations of horizontal or vertical metrics for renumbered glyphs, dropping the
// delta sets of the other glyphs. The advances get a map, since without one, the delta sets are
// indexed by glyph, and the other maps are rewritten when present.
fn remap_variations(
    variations: &mut Store,
    advance_map: &mut Option<Offset32<Map>>,
    other_maps: &mut [&mut Option<Offset32<Map>>],
    mapping: &Mapping,
) -> Result<()> {
    let collect = |map: Option<&Map>| -> Vec<(u16, u16)> {
        mapping
            .iter()
            .map(|(glyph_id, _)| match map {
                Some(map) => map.get(glyph_id as u32).unwrap_or(NO_VARIATION),
                _ => (0, glyph_id),
            })
            .collect()
    };
    let advances = collect(advance_map.as_deref());
    let others = other_maps
        .iter()
        .map(|map| map.as_deref().map(|map| collect(Some(map))))
        .collect::<Vec<_>>();
    let indices = advances
        .iter()
        .chain(others.iter().flatten().flatten())
        .copied()
        .collect::<BTreeSet<_>>();
    let indices = variations.prune(&indices);
    let create = |values: Vec<(u16, u16)>| {
        let values = values
            .into_iter()
            .map(|value| indices.get(&value).copied().unwrap_or(NO_VARIATION))
            .collect::<Vec<_>>();
        create_map(&values)
    };
    *advance_map = Some(create(advances)?.into());
    for (map, values) in other_maps.iter_mut().zip(others) {
        **map = match values {
            Some(values) => Some(create(values)?.into()),
            _ => None,
        };
    }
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

impl std::error::Error for Absence {}

impl std::fmt::Display for Absence {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("found a subset with none of the code points of the font")
    }
}

impl std::error::Error for Excess {}

impl std::fmt::Display for Excess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "found a subset with {} of {} glyphs, which is over the limit",
            self.kept, self.total,
        )
    }
}
