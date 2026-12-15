//! The encoder with glyph-keyed patches.

use std::collections::BTreeSet;
use std::io::Cursor;

use opentype::postscript::compact1::{FontSet, Number, Operator};
use truetype::tape::Read;
use truetype::{GlyphID, Tag, u24};

use super::{Encoding, create_entry, derive_compatibility_id};
use crate::closure::Closure;
use crate::definition::Definition;
use crate::font::{Font, GLYPH_TAGS};
use crate::patch::glyph_keyed::Patches;
use crate::patch::map::entry;
use crate::patch::{Format, GlyphKeyed, Map};
use crate::value::Write;
use crate::{Result, value};

/// Options of the encoder that are specific to glyph-keyed patches.
#[derive(Clone, Debug, Hash)]
pub struct Options {
    /// The size in bytes starting from which glyphs needed only by two segments together get a
    /// patch of their own, which defaults to 1024; smaller ones go into the patch of one of the
    /// two segments.
    pub pair_threshold: usize,
    /// Whether each optional feature of the font that is in neither the base nor the segments
    /// gets a segment of its own, which defaults to true. Otherwise, the glyphs that only such
    /// features need stay in the initial font.
    pub feature_segments: bool,
}

// The glyphs of the initial font, those of each segment in addition to the base, and those
// needed only when two segments, given by their indices, are loaded together. The glyphs needed
// by none of these are placed in the initial font.
struct Partition<'l> {
    initial: BTreeSet<GlyphID>,
    segments: Vec<(&'l Definition, BTreeSet<GlyphID>)>,
    pairs: Vec<(usize, usize, BTreeSet<GlyphID>)>,
}

// Encode a font as an initial font with the outlines of the base and a glyph-keyed patch for
// each segment.
pub(crate) fn encode(
    font: &[u8],
    options: &super::Options,
    specific: &Options,
) -> Result<Encoding> {
    let (base, segments) = (&options.base, &options.segments);
    if segments
        .iter()
        .any(|segment| !segment.design_space_segments.is_empty())
    {
        raise!("found a segment with design-space segments, which is not supported yet");
    }
    if segments
        .iter()
        .any(|segment| !segment.code_points.is_empty() && !segment.feature_tags.is_empty())
    {
        raise!(
            "found a segment with both code points and feature tags, which is not supported yet",
        );
    }
    let compatibility_id = derive_compatibility_id(font, options);
    let mut font = Font::read(font)?;
    let closure = Closure::read(&font)?;
    let mut segments = segments.to_vec();
    if specific.feature_segments {
        segments.extend(closure.feature_segments(base, &segments));
    }
    let mut partition = closure.partition(base, &segments)?;

    // Collect the data of the glyphs, after placing the charstrings at the end of the CFF table.
    let cff_offset = normalize_cff(&mut font)?;
    let mut sources = vec![];
    for tag in GLYPH_TAGS {
        if font.get(tag).is_some() {
            sources.push((Tag(*tag), font.get_glyphs(tag, cff_offset)?));
        }
    }

    let pairs = merge_pairs(&mut partition, &sources, specific.pair_threshold);

    // Create the patches and the entries, skipping the segments adding no glyphs.
    let mut patches = vec![];
    let mut entries = vec![];
    let mut indices = Vec::with_capacity(partition.segments.len());
    for (segment, glyph_ids) in partition.segments {
        if glyph_ids.is_empty() {
            indices.push(None);
            continue;
        }
        let id = entry::ID::Integer(entries.len() as u32 + 1);
        let patch = create_patch(&sources, glyph_ids, compatibility_id, options.quality)?;
        patches.push((options.template.expand(&id), patch));
        indices.push(Some(entries.len()));
        entries.push(create_entry(segment)?);
    }
    for (first, second, glyph_ids) in pairs {
        // A pair involving a feature is given by an entry with the code points and the feature
        // tags combined, which requires both to match, and other pairs by an entry requiring both
        // children to match.
        let entry = if is_feature(&segments[first]) || is_feature(&segments[second]) {
            let mut definition = segments[first].clone();
            definition.extend(&segments[second]);
            create_entry(&definition)?
        } else {
            match (indices[first], indices[second]) {
                (Some(first), Some(second)) => create_conjunctive_entry(&[first, second])?,
                _ => raise!("found a pair of segments without patches"),
            }
        };
        let id = entry::ID::Integer(entries.len() as u32 + 1);
        let patch = create_patch(&sources, glyph_ids, compatibility_id, options.quality)?;
        patches.push((options.template.expand(&id), patch));
        entries.push(entry);
    }

    strip(&mut font, sources, &partition.initial, cff_offset)?;

    // Add the patch map, placing it first so that it can be read before the rest.
    let map = Map {
        format: 2,
        reserved: u24(0),
        compatibility_id,
        patch_format: Format::GlyphKeyed,
        template: options.template.to_bytes()?,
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

impl Default for Options {
    #[inline]
    fn default() -> Self {
        Self {
            pair_threshold: 1024,
            feature_segments: true,
        }
    }
}

impl Closure {
    fn partition<'l>(
        &self,
        base: &Definition,
        segments: &'l [Definition],
    ) -> Result<Partition<'l>> {
        let mut initial = self.glyphs(base)?;
        let mut assigned = initial.clone();
        let mut partition = Vec::with_capacity(segments.len());
        for segment in segments {
            let mut definition = base.clone();
            definition.extend(segment);
            let glyph_ids = self
                .glyphs(&definition)?
                .difference(&initial)
                .copied()
                .collect::<BTreeSet<_>>();
            assigned.extend(glyph_ids.iter().copied());
            partition.push((segment, glyph_ids));
        }
        // The segments with code points adding no glyphs cannot add any together with another
        // segment either, since their code points lead to glyphs already in the initial font,
        // which is not the case for the segments with feature tags. The glyphs needed only when
        // two features are loaded together are left to the initial font.
        let mut pairs = vec![];
        for first in 0..segments.len() {
            for second in (first + 1)..segments.len() {
                let skip =
                    |index: usize| !is_feature(&segments[index]) && partition[index].1.is_empty();
                if skip(first)
                    || skip(second)
                    || (is_feature(&segments[first]) && is_feature(&segments[second]))
                {
                    continue;
                }
                let mut definition = base.clone();
                definition.extend(&segments[first]);
                definition.extend(&segments[second]);
                let glyph_ids = self
                    .glyphs(&definition)?
                    .into_iter()
                    .filter(|glyph_id| {
                        !initial.contains(glyph_id)
                            && !partition[first].1.contains(glyph_id)
                            && !partition[second].1.contains(glyph_id)
                    })
                    .collect::<BTreeSet<_>>();
                if !glyph_ids.is_empty() {
                    assigned.extend(glyph_ids.iter().copied());
                    pairs.push((first, second, glyph_ids));
                }
            }
        }
        // The glyphs that cannot be reached without the features of a segment, which are needed
        // when those features are loaded together with several other segments, are placed into
        // the patch of that segment, which is loaded whenever the features are.
        let mut everything = base.clone();
        for segment in segments {
            everything.extend(segment);
        }
        let reachable = self.glyphs(&everything)?;
        for index in 0..segments.len() {
            if !is_feature(&segments[index]) {
                continue;
            }
            let mut definition = everything.clone();
            definition.feature_tags.retain(|tag| {
                base.feature_tags.contains(tag) || !segments[index].feature_tags.contains(tag)
            });
            let other = self.glyphs(&definition)?;
            let glyph_ids = reachable
                .iter()
                .filter(|glyph_id| !assigned.contains(glyph_id) && !other.contains(glyph_id))
                .copied()
                .collect::<BTreeSet<_>>();
            assigned.extend(glyph_ids.iter().copied());
            partition[index].1.extend(glyph_ids);
        }
        initial.extend(
            (0..self.glyph_count as GlyphID).filter(|glyph_id| !assigned.contains(glyph_id)),
        );
        Ok(Partition {
            initial,
            segments: partition,
            pairs,
        })
    }
}

fn create_conjunctive_entry(children: &[usize]) -> Result<entry::Record> {
    let mut entry = entry::Record::default();
    entry.flags.set_children();
    entry.set_conjunctive();
    for child in children {
        match u32::try_from(*child) {
            Ok(value) if value <= 0xffffff => entry.child_indices.push(u24(value)),
            _ => raise!("found too many entries in the patch map"),
        }
    }
    Ok(entry)
}

fn create_patch(
    sources: &[(Tag, Vec<Vec<u8>>)],
    glyph_ids: BTreeSet<GlyphID>,
    compatibility_id: [u32; 4],
    quality: u32,
) -> Result<Vec<u8>> {
    let glyph_ids = glyph_ids.into_iter().map(u32::from).collect::<Vec<_>>();
    let mut data = Vec::with_capacity(glyph_ids.len() * sources.len());
    for (_, source) in sources.iter() {
        data.extend(
            glyph_ids
                .iter()
                .map(|glyph_id| source[*glyph_id as usize].clone()),
        );
    }
    let patches = Patches {
        glyph_ids,
        tags: sources.iter().map(|(tag, _)| *tag).collect(),
        data,
        ..Default::default()
    };
    GlyphKeyed::from_patches(compatibility_id, &patches, quality)?.to_bytes()
}

fn is_feature(segment: &Definition) -> bool {
    segment.code_points.is_empty() && !segment.feature_tags.is_empty()
}

// Place the glyphs of each pair taking less than the threshold into the patch of the segment with
// fewer glyphs among those with a patch, which suffices since the glyphs are needed only when both
// segments are loaded, and return the other pairs.
fn merge_pairs(
    partition: &mut Partition,
    sources: &[(Tag, Vec<Vec<u8>>)],
    threshold: usize,
) -> Vec<(usize, usize, BTreeSet<GlyphID>)> {
    let mut pairs = vec![];
    for (first, second, glyph_ids) in std::mem::take(&mut partition.pairs) {
        let size = glyph_ids
            .iter()
            .flat_map(|glyph_id| {
                sources
                    .iter()
                    .map(|(_, source)| source[*glyph_id as usize].len())
            })
            .sum::<usize>();
        if size >= threshold {
            pairs.push((first, second, glyph_ids));
            continue;
        }
        // A segment adding no glyphs, which can only be one with feature tags, has no patch.
        let (one, other) = (&partition.segments[first].1, &partition.segments[second].1);
        let index = if one.is_empty() || (!other.is_empty() && other.len() < one.len()) {
            second
        } else {
            first
        };
        partition.segments[index].1.extend(glyph_ids);
    }
    pairs
}

// Rewrite the CFF table, if any, so that the charstrings come last, and return the offset to
// them.
fn normalize_cff(font: &mut Font) -> Result<Option<u32>> {
    let data = match font.get(b"CFF ") {
        Some(data) => data,
        _ => return Ok(None),
    };
    let set: FontSet = Cursor::new(data).take()?;
    let data = set.to_bytes()?;
    let operations = FontSet::operations(&mut Cursor::new(&data))?;
    let offset = match operations[0].get(Operator::CharacterStrings) {
        Some([Number::Integer(offset)]) => *offset as u32,
        _ => raise!("found no offset to the charstrings in the CFF table"),
    };
    font.set(b"CFF ", data);
    Ok(Some(offset))
}

// Replace the glyphs that are not in the initial font with empty ones. A stripped charstring
// consists of `endchar` only.
fn strip(
    font: &mut Font,
    sources: Vec<(Tag, Vec<Vec<u8>>)>,
    initial: &BTreeSet<GlyphID>,
    cff_offset: Option<u32>,
) -> Result<()> {
    for (tag, source) in sources {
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
    Ok(())
}
