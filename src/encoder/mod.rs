//! The encoder of [incremental fonts][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#encoding

mod glyph_keyed;
mod mixed;
mod table_keyed;

use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};

use crate::closure::Closure;
use crate::definition::Definition;
use crate::patch::map::entry;
use crate::set;
use crate::value::Write;
use crate::{Result, template};

/// An incremental encoding of a font.
#[derive(Clone, Debug)]
pub struct Encoding {
    /// The initial font.
    pub font: Vec<u8>,
    /// The patches with their URLs.
    pub patches: Vec<(String, Vec<u8>)>,
}

/// A way of encoding.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mode {
    /// The initial font has all the tables whole except for the outlines, which come by
    /// glyph-keyed patches, one for each segment. The patches are independent of each other.
    #[default]
    GlyphKeyed,
    /// The initial font is a subset for the base with the glyphs renumbered, and table-keyed
    /// patches turn it into the subsets for the base extended with the segments one after
    /// another in their order and finally into the original font. Each patch applies only to
    /// the font that the previous one gives, and hence a segment comes with those before it.
    TableKeyed,
    /// The two are combined. The initial font is a subset for the base with the glyphs keeping
    /// their identifiers. Table-keyed patches extend all the tables except for the outlines
    /// with the segments one after another in their order, and the outlines come by
    /// glyph-keyed patches, one for each segment, which are independent of each other and of
    /// the table-keyed ones.
    Mixed,
}

/// Options of the encoder.
#[derive(Clone, Debug)]
pub struct Options {
    /// The way of encoding, which defaults to glyph-keyed patches.
    pub mode: Mode,
    /// The subset definition covered by the initial font, which defaults to an empty one.
    pub base: Definition,
    /// The subset definitions turned into patches, which defaults to none.
    pub segments: Vec<Definition>,
    /// The template of the URLs of the patches, which defaults to the identifier followed by
    /// `.ifgk`.
    pub template: template::Record,
    /// The size in bytes starting from which glyphs needed only by two segments together get a
    /// patch of their own, which defaults to 1024; smaller ones go into the patch of one of the
    /// two segments.
    pub pair_threshold: usize,
    /// The quality of compression from 0, which is the fastest, to 11, which gives the smallest
    /// patches and is the default.
    pub quality: u32,
}

/// Encode a font.
///
/// With glyph-keyed patches, which is the default, the initial font covers the base in terms of
/// outlines, and each segment gets a patch with the glyphs it needs in
/// addition. A segment consists of either code points or feature tags, and segments for the
/// optional features of the font are added automatically. Glyphs needed only by two segments
/// together, such as ligatures, are loaded when both are. The fully expanded font is equivalent to
/// the original one.
///
/// With table-keyed patches, the initial font is what [`subset`][crate::subset] gives for the
/// base with the glyphs renumbered, and it is subject to the same restrictions, as are the
/// fonts that the patches give for the base extended with the segments one after another. The
/// next patch is selected by any code point of the font and any optional feature of `GSUB`
/// that are not covered yet. The last patch gives the tables of the original font and no patch
/// map. The segments that add nothing are skipped.
///
/// With both, the outlines are handled as with glyph-keyed patches and the other tables as
/// with table-keyed patches, except that the glyphs keep their identifiers. The glyph-keyed
/// patches are listed by `IFTX` and the table-keyed ones by `IFT`, with identifiers following
/// those of the former. The fully expanded font is equivalent to the original one.
pub fn encode(font: &[u8], options: &Options) -> Result<Encoding> {
    match options.mode {
        Mode::GlyphKeyed => glyph_keyed::encode(font, options),
        Mode::TableKeyed => table_keyed::encode(font, options),
        Mode::Mixed => mixed::encode(font, options),
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            mode: Default::default(),
            base: Default::default(),
            segments: Default::default(),
            template: template::Record::from_iter([
                template::Operation::ID32,
                template::Operation::Literal(".ifgk".into()),
            ]),
            pair_threshold: 1024,
            quality: 11,
        }
    }
}

impl Closure {
    // Return a segment for each feature of GSUB that is neither a default one nor among the feature
    // tags of the base or of the segments.
    pub(crate) fn feature_segments(
        &self,
        base: &Definition,
        segments: &[Definition],
    ) -> Vec<Definition> {
        let table = match self.gsub {
            Some(ref table) => table,
            _ => return vec![],
        };
        let mut feature_tags = self.feature_tags.clone();
        for definition in std::iter::once(base).chain(segments) {
            feature_tags.extend(definition.feature_tags.iter().copied());
        }
        table
            .features()
            .headers
            .iter()
            .map(|header| header.tag)
            .filter(|tag| !feature_tags.contains(tag))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|tag| Definition {
                feature_tags: BTreeSet::from([tag]),
                ..Default::default()
            })
            .collect()
    }
}

pub(crate) fn create_entry(segment: &Definition) -> Result<entry::Record> {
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
        entry.code_points = Some(set::Record::from_values(
            segment.code_points.iter().map(|value| value - bias),
            4,
        )?);
    }
    Ok(entry)
}

pub(crate) fn derive_compatibility_id(font: &[u8], options: &Options) -> [u32; 4] {
    // Two hashes with different prefixes give the 128 bits needed.
    let mut values = [0; 2];
    for (prefix, value) in values.iter_mut().enumerate() {
        let mut hasher = DefaultHasher::new();
        prefix.hash(&mut hasher);
        font.hash(&mut hasher);
        for definition in std::iter::once(&options.base).chain(&options.segments) {
            definition.code_points.hash(&mut hasher);
            definition.feature_tags.hash(&mut hasher);
        }
        options.template.to_bytes().ok().hash(&mut hasher);
        (options.mode as u8).hash(&mut hasher);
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
