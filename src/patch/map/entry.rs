//! Entries.

use truetype::{Tag, u24};

use crate::Result;
use crate::bit_set;
use crate::patch::Format;
use crate::patch::map::segment;

table! {
    @define
    /// A patch-map entry.
    ///
    /// The fields other than the flags are present in the encoded form as prescribed by the
    /// flags.
    pub struct Record { // Mapping Entry
        flags: Flags,                                // formatFlags
        feature_count: u8,                           // featureCount
        feature_tags: Vec<Tag>,                      // featureTags
        design_space_count: u16,                     // designSpaceCount
        design_space_segments: Vec<segment::Record>, // designSpaceSegments
        child_mode_and_count: u8,                    // childEntryMatchModeAndCount
        child_indices: Vec<u24>,                     // childEntryIndices
        id_deltas: Vec<u24>,                         // entryIdDelta
        id_string_sizes: Vec<u24>,                   // entryIdStringLength
        patch_format: Option<Format>,                // patchFormat
        bias: u32,                                   // bias
        code_points: Option<bit_set::Record>,        // codePoints
    }
}

flags! {
    @define
    /// Entry flags.
    pub struct Flags(u8) {
        0b0000_0001 => has_features,
        0b0000_0010 => has_children,
        0b0000_0100 => has_ids,
        0b0000_1000 => has_patch_format,
        0b0011_0000 => has_code_points,
        0b0100_0000 => is_ignored,
    }
}

flags!(@write pub struct Flags(u8));

/// An entry identifier.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ID {
    /// An integer.
    Integer(u32),
    /// A string.
    String(Vec<u8>),
}

impl Record {
    /// Check if all the children have to match.
    #[inline]
    pub fn is_conjunctive(&self) -> bool {
        self.child_mode_and_count & 0b1000_0000 > 0
    }

    /// Require all the children to match.
    #[inline]
    pub fn set_conjunctive(&mut self) {
        self.child_mode_and_count |= 0b1000_0000;
    }
}

impl crate::walue::Read<bool> for Record {
    fn read<T: crate::tape::Read>(tape: &mut T, strings: bool) -> Result<Self> {
        let mut table = Self {
            flags: tape.take()?,
            ..Default::default()
        };
        if table.flags.has_features() {
            table.feature_count = tape.take()?;
            table.feature_tags = tape.take_given(table.feature_count as usize)?;
            table.design_space_count = tape.take()?;
            table.design_space_segments = tape.take_given(table.design_space_count as usize)?;
            if table
                .design_space_segments
                .iter()
                .any(|segment| segment.start.0 > segment.end.0)
            {
                raise!("found a malformed design-space segment in the patch map");
            }
        }
        if table.flags.has_children() {
            table.child_mode_and_count = tape.take()?;
            table.child_indices =
                tape.take_given((table.child_mode_and_count & 0b0111_1111) as usize)?;
        }
        if table.flags.has_ids() {
            let (values, mask) = if strings {
                (&mut table.id_string_sizes, 0x800000)
            } else {
                (&mut table.id_deltas, 1)
            };
            loop {
                let value = tape.take::<u24>()?;
                values.push(value);
                if value.0 & mask == 0 {
                    break;
                }
            }
        }
        if table.flags.has_patch_format() {
            table.patch_format = Some(tape.take()?);
        }
        if table.flags.has_code_points() {
            table.bias = match table.flags.bias_size() {
                2 => tape.take::<u16>()? as u32,
                3 => tape.take::<u24>()?.into(),
                _ => 0,
            };
            table.code_points = Some(tape.take()?);
        }
        Ok(table)
    }
}

impl crate::value::Write for Record {
    fn write<T: crate::tape::Write>(&self, tape: &mut T) -> Result<()> {
        tape.give(&self.flags)?;
        if self.flags.has_features() {
            match u8::try_from(self.feature_tags.len()) {
                Ok(value) => tape.give(&value)?,
                _ => raise!("found too many features in an entry of the patch map"),
            }
            tape.give(&*self.feature_tags)?;
            match u16::try_from(self.design_space_segments.len()) {
                Ok(value) => tape.give(&value)?,
                _ => raise!("found too many design-space segments in an entry of the patch map"),
            }
            tape.give(&*self.design_space_segments)?;
        }
        if self.flags.has_children() {
            if self.child_indices.len() > 0b0111_1111 {
                raise!("found too many children in an entry of the patch map");
            }
            let value = self.child_mode_and_count & 0b1000_0000 | self.child_indices.len() as u8;
            tape.give(&value)?;
            tape.give(&*self.child_indices)?;
        }
        if self.flags.has_ids() {
            tape.give(&*self.id_deltas)?;
            tape.give(&*self.id_string_sizes)?;
        }
        if self.flags.has_patch_format() {
            match self.patch_format {
                Some(ref value) => tape.give(value)?,
                _ => raise!("found no patch format in an entry of the patch map"),
            }
        }
        if self.flags.has_code_points() {
            match self.flags.bias_size() {
                2 => match u16::try_from(self.bias) {
                    Ok(value) => tape.give(&value)?,
                    _ => raise!("found too large a bias in an entry of the patch map"),
                },
                3 => tape.give(&u24(self.bias))?,
                _ => {}
            }
            match self.code_points {
                Some(ref value) => tape.give(value)?,
                _ => raise!("found no code points in an entry of the patch map"),
            }
        }
        Ok(())
    }
}

impl Flags {
    /// Return the size of the bias in bytes.
    #[inline]
    pub fn bias_size(&self) -> usize {
        match self.0 & 0b0011_0000 {
            0b0010_0000 => 2,
            0b0011_0000 => 3,
            _ => 0,
        }
    }

    /// Mark the presence of children.
    #[inline]
    pub fn set_children(&mut self) {
        self.0 |= 0b0000_0010;
    }

    /// Mark the presence of code points with a bias of a given size in bytes.
    pub fn set_code_points(&mut self, bias_size: usize) -> Result<()> {
        let value = match bias_size {
            0 => 0b0001_0000,
            2 => 0b0010_0000,
            3 => 0b0011_0000,
            _ => raise!("found an unsupported size of the bias ({bias_size})"),
        };
        self.0 = (self.0 & !0b0011_0000) | value;
        Ok(())
    }

    /// Mark the presence of features and design-space segments.
    #[inline]
    pub fn set_features(&mut self) {
        self.0 |= 0b0000_0001;
    }

    /// Mark the presence of identifiers.
    #[inline]
    pub fn set_ids(&mut self) {
        self.0 |= 0b0000_0100;
    }

    /// Mark as ignored.
    #[inline]
    pub fn set_ignored(&mut self) {
        self.0 |= 0b0100_0000;
    }
}

impl crate::value::Read for Flags {
    #[inline]
    fn read<T: crate::tape::Read>(tape: &mut T) -> Result<Self> {
        Ok(Self(tape.take()?))
    }
}
