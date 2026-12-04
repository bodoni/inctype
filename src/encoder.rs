//! The encoder of [incremental fonts][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#encoding

use std::collections::{BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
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
use crate::subset::{DEFAULT_FEATURE_TAGS, Subset};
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

// The tables needed for computing the glyphs of a subset definition.
struct Closure {
    glyph_count: usize,
    mapping: HashMap<u32, GlyphID>,
    variations: HashMap<(u32, u32), GlyphID>,
    gsub: Option<GlyphSubstitution>,
    feature_tags: BTreeSet<Tag>,
    colr: Option<ColorGlyphs>,
    glyf: Option<GlyphData>,
}

// The glyphs of the initial font, those of each segment in addition to the base, and those
// needed only when two segments, given by their indices, are loaded together. The glyphs needed
// by none of these are placed in the initial font.
struct Partition<'l> {
    initial: BTreeSet<GlyphID>,
    segments: Vec<(&'l Subset, BTreeSet<GlyphID>)>,
    pairs: Vec<(usize, usize, BTreeSet<GlyphID>)>,
}

/// Options of the encoder.
///
/// The default ones address each patch by its identifier followed by `.ifgk`, derive the
/// compatibility identifier from the input, place the glyphs needed only when two segments are
/// loaded together into a separate patch when they take at least 1024 bytes, and compress at the
/// highest quality.
#[derive(Clone, Debug)]
pub struct Options {
    /// The template of the URLs of the patches.
    pub template: template::Record,
    /// The compatibility identifier.
    ///
    /// When not given, it is derived from a hash of the font, the subset definitions, and the
    /// other options so that different encodings are unlikely to share it.
    pub compatibility_id: Option<[u32; 4]>,
    /// The size in bytes of the glyphs needed only when two segments are loaded together starting
    /// from which they are placed in a separate patch.
    ///
    /// Such a patch is loaded only when both segments are. Below the threshold, the glyphs are
    /// placed in the patch of one of the two segments instead, which saves a request at the cost
    /// of loading the glyphs with that segment even when the other one is not needed.
    pub pair_threshold: usize,
    /// The quality of compression of the patches, ranging from 0, which is the fastest, to 11,
    /// which gives the smallest patches.
    pub quality: u32,
}

/// Encode a font using glyph-keyed patches.
///
/// The initial font covers the base subset definition, and each of the segments is turned into a
/// patch covering the glyphs needed for that segment in addition to the base. The glyphs needed
/// for a subset definition are those of its code points, including the variation sequences of
/// `cmap`, closed over `GSUB`, `COLR`, and composite glyphs, where only the lookups of the
/// [default features](crate::subset::DEFAULT_FEATURE_TAGS) and those of the definition are
/// considered.
///
/// A segment consists of either code points or feature tags. For each feature of `GSUB` that is
/// neither a default one nor among the feature tags of the base or of a segment, a segment with
/// that feature alone is added. Segments with both code points and feature tags or with
/// design-space segments are not supported yet and result in an error.
///
/// The glyphs needed only when two segments are loaded together, such as a ligature whose
/// components belong to different segments or the small capitals of the letters of a segment, are
/// placed either into the patch of one of the two segments or into a separate patch whose entry
/// requires both segments to match, depending on their size; see [`Options::pair_threshold`]. The
/// glyphs needed only when two features or three or more segments are loaded together and those
/// unreachable from any code point are placed in the initial font so that the fully expanded font
/// is equivalent to the original one. Segments adding no glyphs are skipped. Entries are given
/// sequential integer identifiers starting from one, with those of the segments preceding those
/// of the pairs.
pub fn encode(
    font: &[u8],
    base: &Subset,
    segments: &[Subset],
    options: &Options,
) -> Result<Encoding> {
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
            "found a segment with both code points and feature tags, which is not supported yet"
        );
    }
    let compatibility_id = match options.compatibility_id {
        Some(value) => value,
        _ => derive_compatibility_id(font, base, segments, options),
    };
    let mut font = Font::read(font)?;
    let closure = Closure::read(&font)?;
    let mut segments = segments.to_vec();
    segments.extend(closure.feature_segments(base, &segments));
    let mut partition = closure.partition(base, &segments)?;

    // Collect the data of the glyphs, after placing the charstrings at the end of the CFF table.
    let cff_offset = normalize_cff(&mut font)?;
    let mut sources = vec![];
    for tag in GLYPH_TAGS {
        if font.get(tag).is_some() {
            sources.push((Tag(*tag), font.get_glyphs(tag, cff_offset)?));
        }
    }

    let pairs = merge_pairs(&mut partition, &sources, options.pair_threshold);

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
    fn default() -> Self {
        Self {
            template: template::Record::from_iter([
                template::Operation::ID32,
                template::Operation::Literal(".ifgk".into()),
            ]),
            compatibility_id: None,
            pair_threshold: 1024,
            quality: 11,
        }
    }
}

impl Closure {
    fn read(font: &Font) -> Result<Self> {
        let head = match font.take::<FontHeader>(b"head")? {
            Some(value) => value,
            _ => raise!("found no font header"),
        };
        let maxp = match font.take::<MaximumProfile>(b"maxp")? {
            Some(value) => value,
            _ => raise!("found no maximum profile"),
        };
        let cmap = match font.take::<CharacterMapping>(b"cmap")? {
            Some(value) => value,
            _ => raise!("found no character-to-glyph mapping"),
        };
        let variations = cmap
            .encodings
            .iter()
            .find_map(|encoding| match encoding {
                encoding::Record::Format14(encoding) => Some(encoding.mapping::<u32>()),
                _ => None,
            })
            .unwrap_or_default();
        let glyf = match font.take_given::<GlyphMapping>(b"loca", (&head, &maxp))? {
            Some(ref loca) => font.take_given::<GlyphData>(b"glyf", loca)?,
            _ => None,
        };
        Ok(Self {
            glyph_count: maxp.glyph_count(),
            mapping: cmap.select()?.mapping::<u32>()?,
            variations,
            gsub: font.take(b"GSUB")?,
            feature_tags: DEFAULT_FEATURE_TAGS.into_iter().collect(),
            colr: font.take(b"COLR")?,
            glyf,
        })
    }

    // Return a segment for each feature of GSUB that is neither a default one nor among the feature
    // tags of the base or of the segments.
    fn feature_segments(&self, base: &Subset, segments: &[Subset]) -> Vec<Subset> {
        let table = match self.gsub {
            Some(ref table) => table,
            _ => return vec![],
        };
        let mut feature_tags = self.feature_tags.clone();
        for definition in std::iter::once(base).chain(segments) {
            feature_tags.extend(definition.feature_tags.iter().copied());
        }
        table
            .features
            .headers
            .iter()
            .map(|header| header.tag)
            .filter(|tag| !feature_tags.contains(tag))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|tag| Subset {
                feature_tags: BTreeSet::from([tag]),
                ..Default::default()
            })
            .collect()
    }

    // Return the glyphs of the code points, including the variation sequences, closed over GSUB
    // given the default features and those of the definition, COLR, and composite glyphs.
    fn glyphs(&self, definition: &Subset) -> Result<BTreeSet<GlyphID>> {
        let mut glyph_ids = BTreeSet::from([0]);
        for code_point in definition.code_points.iter() {
            if let Some(glyph_id) = self.mapping.get(code_point) {
                glyph_ids.insert(*glyph_id);
            }
        }
        for ((code_point, selector), glyph_id) in self.variations.iter() {
            if definition.code_points.contains(code_point)
                && definition.code_points.contains(selector)
            {
                glyph_ids.insert(*glyph_id);
            }
        }
        let mut feature_tags = self.feature_tags.clone();
        feature_tags.extend(definition.feature_tags.iter().copied());
        loop {
            let mut next = glyph_ids.clone();
            if let Some(ref table) = self.gsub {
                next = table.closure_given(&next, &feature_tags);
            }
            if let Some(ref table) = self.colr {
                next = table.closure(&next);
            }
            if let Some(ref table) = self.glyf {
                next = table.closure(&next);
            }
            if next == glyph_ids {
                break;
            }
            glyph_ids = next;
        }
        if glyph_ids
            .iter()
            .any(|glyph_id| *glyph_id as usize >= self.glyph_count)
        {
            raise!("found a glyph beyond the maximum profile");
        }
        Ok(glyph_ids)
    }

    fn partition<'l>(&self, base: &Subset, segments: &'l [Subset]) -> Result<Partition<'l>> {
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
            Ok(value) if value <= 0xFFFFFF => entry.child_indices.push(u24(value)),
            _ => raise!("found too many entries in the patch map"),
        }
    }
    Ok(entry)
}

fn create_entry(segment: &Subset) -> Result<entry::Record> {
    let mut entry = entry::Record::default();
    if !segment.feature_tags.is_empty() {
        entry.flags.set_features();
        entry.feature_tags = segment.feature_tags.iter().copied().collect();
    }
    if let Some(bias) = segment.code_points.first().copied() {
        entry
            .flags
            .set_code_points(if bias <= u16::MAX as u32 { 2 } else { 3 })?;
        entry.bias = bias;
        entry.code_points = Some(bit_set::Record::from_values(
            segment.code_points.iter().map(|value| value - bias),
            4,
        )?);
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

fn derive_compatibility_id(
    font: &[u8],
    base: &Subset,
    segments: &[Subset],
    options: &Options,
) -> [u32; 4] {
    // Two hashes with different prefixes give the 128 bits needed.
    let mut values = [0; 2];
    for (prefix, value) in values.iter_mut().enumerate() {
        let mut hasher = DefaultHasher::new();
        prefix.hash(&mut hasher);
        font.hash(&mut hasher);
        for definition in std::iter::once(base).chain(segments) {
            definition.code_points.hash(&mut hasher);
            definition.feature_tags.hash(&mut hasher);
        }
        options.template.to_bytes().ok().hash(&mut hasher);
        options.pair_threshold.hash(&mut hasher);
        options.quality.hash(&mut hasher);
        *value = hasher.finish();
    }
    [
        (values[0] >> 32) as u32,
        values[0] as u32,
        (values[1] >> 32) as u32,
        values[1] as u32,
    ]
}

fn is_feature(segment: &Subset) -> bool {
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
    let offset = match operations[0].get(Operator::CharStrings) {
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
