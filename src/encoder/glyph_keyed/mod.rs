//! The encoder with glyph-keyed patches.

#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::io::Cursor;

use opentype::Builder;
use opentype::postscript::compact1::{FontSet, Number, Operator};
use truetype::{GlyphID, Tag, u24};

use super::{Encoding, create_entry, derive_compatibility_id};
use crate::Result;
use crate::builder;
use crate::closure::Closure;
use crate::definition::Definition;
use crate::glyphs;
use crate::patch::glyph_keyed::Patches;
use crate::patch::map::entry;
use crate::patch::{Format, GlyphKeyed, Map};
use crate::value::Write;

/// Options of the encoder that are specific to glyph-keyed patches.
#[derive(Clone, Debug)]
pub struct Options {
    /// The size in bytes starting from which glyphs needed only by two segments together get a
    /// patch of their own, which defaults to 1024; smaller ones go into the patch of one of the
    /// two segments.
    pub pair_threshold: usize,
    /// Whether each optional feature of the font that is in neither the base nor the segments
    /// gets a segment of its own, which defaults to true. Otherwise, the glyphs that only such
    /// features need stay in the initial font.
    pub feature_segments: bool,
    /// Whether the patches are compressed, which defaults to true. Otherwise, their data are
    /// stored as they are, which takes most of the time of encoding away and leaves the patches
    /// large, and [`compress`][crate::compress] is to make those that are asked for smaller
    /// later on. A client reads either.
    pub compress: bool,
}

// An encoding before the patch map is added to the font.
pub(crate) struct Parts {
    pub font: Builder,
    pub map: Map,
    pub patches: Vec<(String, Vec<u8>)>,
}

// The glyphs of the initial font, those of each segment in addition to the base, and those
// needed only when two segments, given by their indices, are loaded together. The glyphs needed
// by none of these are placed in the initial font.
struct Partition<'l> {
    initial: BTreeSet<GlyphID>,
    segments: Vec<(&'l Definition, BTreeSet<GlyphID>)>,
    pairs: Vec<(usize, usize, BTreeSet<GlyphID>)>,
}

impl Default for Options {
    #[inline]
    fn default() -> Self {
        Self {
            pair_threshold: 1024,
            feature_segments: true,
            compress: true,
        }
    }
}

// The compression is left out, since the patches are what they are with and without it, and so
// is the compatibility identifier, which is where the options go.
impl Hash for Options {
    fn hash<T: Hasher>(&self, state: &mut T) {
        self.pair_threshold.hash(state);
        self.feature_segments.hash(state);
    }
}

impl Parts {
    // Add the patch map to the font, placing it first so that it can be read before the rest.
    pub fn assemble(mut self) -> Result<Encoding> {
        self.font
            .tables
            .insert(0, (Tag(*b"IFT "), self.map.to_bytes()?));
        Ok(Encoding {
            font: builder::write(&self.font)?,
            patches: self.patches,
        })
    }
}

// Encode a font as an initial font with the outlines of the base and a glyph-keyed patch for
// each segment.
pub(crate) fn encode(
    font: &[u8],
    options: &super::Options,
    specific: &Options,
) -> Result<Encoding> {
    prepare(font, options, specific)?.assemble()
}

// Return the font with the outlines of the base, the patch map, which is yet to be added, and
// a glyph-keyed patch for each segment.
pub(crate) fn prepare(font: &[u8], options: &super::Options, specific: &Options) -> Result<Parts> {
    let (base, segments) = (&options.base, &options.segments);
    if segments
        .iter()
        .any(|segment| !segment.code_points.is_empty() && !segment.feature_tags.is_empty())
    {
        raise!(
            "found a segment with both code points and feature tags, which is not supported yet",
        );
    }
    let compatibility_id = derive_compatibility_id(font, options);
    let mut font = builder::read(font)?;
    let closure = Closure::read(&font)?;
    let mut segments = segments.to_vec();
    if specific.feature_segments {
        // Each optional feature that is asked for nowhere gets a segment of its own.
        let feature_tags = closure.optional_feature_tags(std::iter::once(base).chain(&segments));
        segments.extend(feature_tags.into_iter().map(|tag| Definition {
            feature_tags: [tag].into(),
            ..Default::default()
        }));
    }
    let mut partition = partition(&closure, base, &segments)?;

    // Collect the data of the glyphs, after placing the character strings at the end of the CFF
    // table.
    let cff_offset = normalize_cff(&mut font, options.flatten_subroutines)?;
    let mut sources = vec![];
    for tag in glyphs::TAGS {
        if font.get(tag).is_some() {
            sources.push((Tag(*tag), glyphs::get(&font, tag, cff_offset)?));
        }
    }

    let pairs = merge_pairs(&mut partition, &sources, specific.pair_threshold);

    // Create the patches and the entries, skipping the segments adding no glyphs.
    let quality = specific.compress.then_some(options.quality);
    let mut patches = vec![];
    let mut entries = vec![];
    let mut indices = Vec::with_capacity(partition.segments.len());
    for (segment, glyph_ids) in partition.segments {
        if glyph_ids.is_empty() {
            indices.push(None);
            continue;
        }
        let id = entry::ID::Integer(entries.len() as u32 + 1);
        let patch = create_patch(&sources, glyph_ids, compatibility_id, quality)?;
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
        let patch = create_patch(&sources, glyph_ids, compatibility_id, quality)?;
        patches.push((options.template.expand(&id), patch));
        entries.push(entry);
    }

    strip(&mut font, sources, &partition.initial, cff_offset)?;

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
    Ok(Parts { font, map, patches })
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
    quality: Option<u32>,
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

// Return the pairs of segments without feature tags that might need glyphs that neither segment
// of a pair needs alone, given the glyphs of the initial font and those that each segment adds.
// There might be more pairs than those that do need such glyphs but not fewer.
//
// The glyphs of a definition are found from one code point or glyph at a time except for the
// variation sequences, which need a code point and a selector, and for the ligatures, which need
// all their glyphs. Hence two segments need more than the glyphs of either only if a variation
// sequence has its code point in one and its selector in the other or if a ligature has all its
// glyphs among those of the two but not among those of either.
fn find_pairs(
    closure: &Closure,
    base: &Definition,
    initial: &BTreeSet<GlyphID>,
    partition: &[(&Definition, BTreeSet<GlyphID>)],
) -> BTreeSet<(usize, usize)> {
    let mut pairs = BTreeSet::new();
    let mut insert = |first: usize, second: usize| {
        if first != second {
            pairs.insert((first.min(second), first.max(second)));
        }
    };

    let mut code_points = HashMap::<u32, Vec<usize>>::new();
    let mut glyph_ids = HashMap::<GlyphID, Vec<usize>>::new();
    for (index, (segment, values)) in partition.iter().enumerate() {
        if is_feature(segment) {
            continue;
        }
        for code_point in segment.code_points.iter() {
            code_points.entry(*code_point).or_default().push(index);
        }
        for glyph_id in values.iter() {
            glyph_ids.entry(*glyph_id).or_default().push(index);
        }
    }

    // A code point of the base needs no segment, and the sequence is then of the initial font or
    // of the segment with the other code point.
    for (code_point, selector) in closure.variations.keys() {
        if base.code_points.contains(code_point) || base.code_points.contains(selector) {
            continue;
        }
        if let (Some(one), Some(other)) = (code_points.get(code_point), code_points.get(selector)) {
            for first in one.iter() {
                for second in other.iter() {
                    insert(*first, *second);
                }
            }
        }
    }

    for mut values in closure.ligatures(base) {
        // The glyphs of the initial font need no segment.
        values.retain(|glyph_id| !initial.contains(glyph_id));
        values.sort_unstable();
        values.dedup();
        let has = |index: usize, glyph_id: &GlyphID| partition[index].1.contains(glyph_id);
        // One of the two segments has the first glyph, and the other one has what remains.
        for first in values
            .first()
            .and_then(|glyph_id| glyph_ids.get(glyph_id))
            .into_iter()
            .flatten()
        {
            let mut rest = values.iter().filter(|glyph_id| !has(*first, glyph_id));
            let Some(glyph_id) = rest.next() else {
                continue;
            };
            for second in glyph_ids.get(glyph_id).into_iter().flatten() {
                if rest.clone().all(|glyph_id| has(*second, glyph_id))
                    && !values.iter().all(|glyph_id| has(*second, glyph_id))
                {
                    insert(*first, *second);
                }
            }
        }
    }
    pairs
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

// Rewrite the CFF table, if any, so that the character strings come last, and return the offset
// to them. The subroutines are put into the character strings if asked for and possible.
fn normalize_cff(font: &mut Builder, flatten: bool) -> Result<Option<u32>> {
    let mut set = match font.take::<FontSet>()? {
        Some(set) => set,
        _ => return Ok(None),
    };
    if flatten {
        set.flatten()?;
    }
    let data = set.to_bytes()?;
    let operations = FontSet::operations(&mut Cursor::new(&data))?;
    let offset = match operations[0].get(Operator::CharacterStrings) {
        Some([Number::Integer(offset)]) => *offset as u32,
        _ => raise!("found no offset to the character strings in the CFF table"),
    };
    font.insert(b"CFF ", data);
    Ok(Some(offset))
}

// Assign the glyphs to the initial font, the segments, and the pairs of segments.
fn partition<'l>(
    closure: &Closure,
    base: &Definition,
    segments: &'l [Definition],
) -> Result<Partition<'l>> {
    let mut initial = closure.glyphs(base)?;
    let mut assigned = initial.clone();
    let mut partition = Vec::with_capacity(segments.len());
    for segment in segments {
        let mut definition = base.clone();
        definition.extend(segment);
        let glyph_ids = closure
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
    // Two segments with code points need the glyphs of either and nothing else unless they are
    // among the candidates, and hence the other pairs of such segments are left out.
    let candidates = find_pairs(closure, base, &initial, &partition);
    let mut pairs = vec![];
    for first in 0..segments.len() {
        for second in (first + 1)..segments.len() {
            let skip =
                |index: usize| !is_feature(&segments[index]) && partition[index].1.is_empty();
            if skip(first)
                || skip(second)
                || (is_feature(&segments[first]) && is_feature(&segments[second]))
                || (!is_feature(&segments[first])
                    && !is_feature(&segments[second])
                    && !candidates.contains(&(first, second)))
            {
                continue;
            }
            let mut definition = base.clone();
            definition.extend(&segments[first]);
            definition.extend(&segments[second]);
            let glyph_ids = closure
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
    let reachable = closure.glyphs(&everything)?;
    for index in 0..segments.len() {
        if !is_feature(&segments[index]) {
            continue;
        }
        let mut definition = everything.clone();
        definition.feature_tags.retain(|tag| {
            base.feature_tags.contains(tag) || !segments[index].feature_tags.contains(tag)
        });
        let other = closure.glyphs(&definition)?;
        let glyph_ids = reachable
            .iter()
            .filter(|glyph_id| !assigned.contains(glyph_id) && !other.contains(glyph_id))
            .copied()
            .collect::<BTreeSet<_>>();
        assigned.extend(glyph_ids.iter().copied());
        partition[index].1.extend(glyph_ids);
    }
    initial.extend(
        (0..closure.glyph_count as GlyphID).filter(|glyph_id| !assigned.contains(glyph_id)),
    );
    Ok(Partition {
        initial,
        segments: partition,
        pairs,
    })
}

// Replace the glyphs that are not in the initial font with empty ones. A stripped character
// string consists of `endchar` only.
fn strip(
    font: &mut Builder,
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
        glyphs::set(font, &tag.0, cff_offset, glyphs)?;
    }
    Ok(())
}
