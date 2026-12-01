//! The [subset definition][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#font-subset-dfn

use std::collections::BTreeSet;

use truetype::Tag;

use crate::patch_map::DesignSpaceSegment;

/// A subset definition.
#[derive(Clone, Debug, Default)]
pub struct SubsetDefinition {
    /// The code points.
    pub code_points: BTreeSet<u32>,
    /// The feature tags.
    pub feature_tags: BTreeSet<Tag>,
    /// The design-space segments.
    pub design_space_segments: Vec<DesignSpaceSegment>,
}

impl SubsetDefinition {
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

    /// Check if the design-space segments intersect those of another definition.
    pub(crate) fn intersects_design_space(&self, other: &[DesignSpaceSegment]) -> bool {
        self.design_space_segments.iter().any(|one| {
            other.iter().any(|another| {
                one.tag == another.tag
                    && one.start.0 <= another.end.0
                    && another.start.0 <= one.end.0
            })
        })
    }
}
