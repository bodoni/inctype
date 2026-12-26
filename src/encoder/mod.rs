//! The encoder of [incremental fonts][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#encoding

pub mod glyph_keyed;
pub mod mixed;
pub mod table_keyed;

mod hasher;
mod state;

use std::hash::Hash;

use crate::definition::Definition;
use crate::patch::GlyphKeyed;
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

/// A way of encoding with its options.
#[derive(Clone, Debug, Hash)]
pub enum Mode {
    /// The initial font has all the tables whole except for the outlines, which come by
    /// glyph-keyed patches independent of each other, one for each segment.
    GlyphKeyed(glyph_keyed::Options),
    /// The initial font is a subset for the base with the glyphs renumbered, and table-keyed
    /// patches extend it with the segments in their order and finally give the original font.
    TableKeyed(table_keyed::Options),
    /// The initial font is a subset for the base with the glyphs keeping their identifiers.
    /// The outlines come by glyph-keyed patches and the other tables by table-keyed ones. It
    /// is the default.
    Mixed(mixed::Options),
}

/// Options of the encoder.
///
/// The options that are specific to a way of encoding are given along with it.
#[derive(Clone, Debug)]
pub struct Options {
    /// The way of encoding, which defaults to both glyph-keyed and table-keyed patches.
    pub mode: Mode,
    /// The subset definition covered by the initial font, which defaults to an empty one.
    pub base: Definition,
    /// The subset definitions turned into patches, which defaults to none.
    pub segments: Vec<Definition>,
    /// The subset definition covered by the initial font in addition to the base, whatever the
    /// segments, which defaults to the dotted circle, U+25CC. It is for what a text does not
    /// ask for and gets anyway, as marks without a base, which are shown on the circle.
    pub required: Definition,
    /// The template of the URLs of the patches, which defaults to the identifier followed by
    /// `.ift`.
    pub template: template::Record,
    /// The quality of compression from 0, which is the fastest, to 11, which gives the smallest
    /// patches. It defaults to 8.
    pub quality: u32,
    /// Whether the subroutines of `CFF ` are put into the outlines calling them, which defaults
    /// to true. With table-keyed patches alone, it makes both the initial font and the patches
    /// smaller, since the outlines already loaded stay the same from one patch to another.
    /// With glyph-keyed patches, it makes the initial font smaller, since the subroutines stay
    /// there whole otherwise, and the patches larger.
    pub flatten_subroutines: bool,
    /// Whether the initial font is marked as an incremental one, with its version being `IFTT`
    /// instead of `0x00010000` or `IFTO` instead of `OTTO`, which defaults to false. It is
    /// what the draft of the specification suggests for the flavor when compressing as WOFF2,
    /// and it makes the font unreadable as a usual one.
    ///
    /// TODO: Change the default once the marking is published and clients read such fonts.
    pub mark: bool,
}

/// Compress a glyph-keyed patch anew given a quality of compression from 0 to 11.
///
/// It is for the patches that [`encode`] is [told][glyph_keyed::Options::compress] to leave as
/// they are, and the result is the patch that it gives with the same quality when compressing.
pub fn compress(patch: &[u8], quality: u32) -> Result<Vec<u8>> {
    use crate::tape::Read;

    std::io::Cursor::new(patch)
        .take::<GlyphKeyed>()?
        .compress(quality)?
        .to_bytes()
}

/// Encode a font.
///
/// The initial font covers the base, and the patches bring the segments. Segments for the
/// optional features of the font are added to the glyph-keyed patches automatically. Whatever
/// goes through [`subset`][crate::subset] is subject to its restrictions. The fully expanded
/// font is equivalent to the original one.
pub fn encode(font: &[u8], options: &Options) -> Result<Encoding> {
    let definitions = [&options.base, &options.required];
    if definitions
        .into_iter()
        .chain(&options.segments)
        .any(|definition| !definition.design_space_segments.is_empty())
    {
        raise!("found a definition with design-space segments, which is not supported yet");
    }
    let mut options = options.clone();
    let required = std::mem::take(&mut options.required);
    options.base.extend(&required);
    // What the initial font covers is not to be asked for again.
    for segment in options.segments.iter_mut() {
        segment
            .code_points
            .retain(|code_point| !options.base.code_points.contains(code_point));
        segment
            .feature_tags
            .retain(|tag| !options.base.feature_tags.contains(tag));
    }
    let options = &options;
    let mut encoding = match options.mode {
        Mode::GlyphKeyed(ref specific) => glyph_keyed::encode(font, options, specific)?,
        Mode::TableKeyed(ref specific) => table_keyed::encode(font, options, specific)?,
        Mode::Mixed(ref specific) => mixed::encode(font, options, specific)?,
    };
    if options.mark {
        match encoding.font.get_mut(..4) {
            Some(version) if version == [0, 1, 0, 0] => version.copy_from_slice(b"IFTT"),
            Some(version) if version == b"OTTO" => version.copy_from_slice(b"IFTO"),
            _ => raise!("found a font that cannot be marked as an incremental one"),
        }
    }
    Ok(encoding)
}

impl Default for Mode {
    #[inline]
    fn default() -> Self {
        Self::Mixed(Default::default())
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            mode: Default::default(),
            base: Default::default(),
            segments: Default::default(),
            required: Definition::from_code_points([0x25cc]),
            template: template::Record::from_iter([
                template::Operation::ID32,
                template::Operation::Literal(".ift".into()),
            ]),
            quality: 8,
            flatten_subroutines: true,
            mark: false,
        }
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
    let mut hasher = hasher::Hasher::default();
    font.hash(&mut hasher);
    for definition in std::iter::once(&options.base).chain(&options.segments) {
        definition.code_points.hash(&mut hasher);
        definition.feature_tags.hash(&mut hasher);
    }
    options.template.to_bytes().ok().hash(&mut hasher);
    options.mode.hash(&mut hasher);
    options.quality.hash(&mut hasher);
    options.flatten_subroutines.hash(&mut hasher);
    let value = hasher.value();
    [
        (value >> 96) as u32,
        (value >> 64) as u32,
        (value >> 32) as u32,
        value as u32,
    ]
}
