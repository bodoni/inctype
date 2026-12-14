//! The [subset definition][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#font-subset-dfn

use std::collections::BTreeSet;

use truetype::Tag;

use crate::patch::map::segment;

/// The [default feature tags][1].
///
/// The features are those that are considered to be used by default in most shapers, and the
/// specification prescribes clients to typically include them in subset definitions.
///
/// [1]: https://www.w3.org/TR/IFT/#feature-tag-list
#[rustfmt::skip]
pub const DEFAULT_FEATURE_TAGS: [Tag; 68] = [
    Tag(*b"abvf"), Tag(*b"abvm"), Tag(*b"abvs"), Tag(*b"akhn"), Tag(*b"blwf"), Tag(*b"blwm"),
    Tag(*b"blws"), Tag(*b"calt"), Tag(*b"ccmp"), Tag(*b"cfar"), Tag(*b"chws"), Tag(*b"cjct"),
    Tag(*b"clig"), Tag(*b"cswh"), Tag(*b"curs"), Tag(*b"dist"), Tag(*b"dnom"), Tag(*b"dtls"),
    Tag(*b"fin2"), Tag(*b"fin3"), Tag(*b"fina"), Tag(*b"flac"), Tag(*b"frac"), Tag(*b"half"),
    Tag(*b"halt"), Tag(*b"haln"), Tag(*b"init"), Tag(*b"isol"), Tag(*b"jalt"), Tag(*b"kern"),
    Tag(*b"liga"), Tag(*b"ljmo"), Tag(*b"locl"), Tag(*b"ltra"), Tag(*b"ltrm"), Tag(*b"mark"),
    Tag(*b"med2"), Tag(*b"medi"), Tag(*b"mkmk"), Tag(*b"mset"), Tag(*b"nukt"), Tag(*b"numr"),
    Tag(*b"palt"), Tag(*b"pref"), Tag(*b"pres"), Tag(*b"pstf"), Tag(*b"psts"), Tag(*b"rand"),
    Tag(*b"rclt"), Tag(*b"rkrf"), Tag(*b"rlig"), Tag(*b"rphf"), Tag(*b"rtla"), Tag(*b"rtlm"),
    Tag(*b"rvrn"), Tag(*b"ssty"), Tag(*b"stch"), Tag(*b"tjmo"), Tag(*b"valt"), Tag(*b"vatu"),
    Tag(*b"vchw"), Tag(*b"vert"), Tag(*b"vhal"), Tag(*b"vjmo"), Tag(*b"vkrn"), Tag(*b"vpal"),
    Tag(*b"vrt2"), Tag(*b"vrtr"),
];

/// A subset definition.
#[derive(Clone, Debug, Default)]
pub struct Definition {
    /// The code points.
    pub code_points: BTreeSet<u32>,
    /// The feature tags.
    pub feature_tags: BTreeSet<Tag>,
    /// The design-space segments.
    pub design_space_segments: Vec<segment::Record>,
}

impl Definition {
    /// Create an instance given code points.
    #[inline]
    pub fn from_code_points<T: IntoIterator<Item = u32>>(code_points: T) -> Self {
        Self {
            code_points: code_points.into_iter().collect(),
            ..Default::default()
        }
    }

    /// Extend the definition with another one.
    pub fn extend(&mut self, other: &Self) {
        self.code_points.extend(other.code_points.iter().copied());
        self.feature_tags.extend(other.feature_tags.iter().copied());
        self.design_space_segments
            .extend(other.design_space_segments.iter().copied());
    }

    pub(crate) fn intersects_design_space(&self, other: &[segment::Record]) -> bool {
        self.design_space_segments.iter().any(|one| {
            other.iter().any(|another| {
                one.tag == another.tag
                    && one.start.0 <= another.end.0
                    && another.start.0 <= one.end.0
            })
        })
    }
}
