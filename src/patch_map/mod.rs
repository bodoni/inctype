//! The [patch map][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#patch-map-table

mod element;

use truetype::u24;

use crate::Result;
use crate::subset_definition::SubsetDefinition;

pub use element::*;

table! {
    @define
    /// A patch map.
    ///
    /// The entries carry the identifiers of string type if the offset to the string data is not
    /// zero and the identifiers of integer type otherwise.
    pub PatchMap { // Patch Map Table
        format               (u8         ), // format
        reserved             (u24        ), // reserved
        flags                (Flags      ), // flags
        compatibility_id     ([u32; 4]   ), // compatibilityId
        default_patch_format (PatchFormat), // defaultPatchFormat
        entry_count          (u24        ), // entryCount
        entry_offset         (u32        ), // entries
        string_offset        (u32        ), // entryIdStringData
        url_template_size    (u16        ), // urlTemplateLength
        url_template         (Vec<u8>    ), // urlTemplate
        cff_offset           (Option<u32>), // cffCharStringsOffset
        cff2_offset          (Option<u32>), // cff2CharStringsOffset

        entries     (Vec<Entry>),
        string_data (Vec<u8>   ),
    }
}

flags! {
    @define
    /// Patch-map flags.
    pub Flags(u8) {
        0b0000_0001 => has_cff_offset,
        0b0000_0010 => has_cff2_offset,
    }
}

flags!(@write pub Flags(u8));

impl PatchMap {
    /// Return the identifiers of each entry.
    pub fn ids(&self) -> Result<Vec<Vec<EntryID>>> {
        let mut values = Vec::with_capacity(self.entries.len());
        if self.string_offset > 0 {
            let mut last: &[u8] = &[];
            let mut position: usize = 0;
            for entry in self.entries.iter() {
                if !entry.flags.has_ids() {
                    values.push(vec![EntryID::String(last.to_vec())]);
                    continue;
                }
                let mut inner = Vec::with_capacity(entry.id_string_sizes.len());
                for size in entry.id_string_sizes.iter() {
                    let size = (size.0 & 0x7FFFFF) as usize;
                    last = match self.string_data.get(position..position + size) {
                        Some(value) => value,
                        _ => raise!("found a malformed entry identifier in the patch map"),
                    };
                    position += size;
                    inner.push(EntryID::String(last.to_vec()));
                }
                values.push(inner);
            }
        } else {
            // The specification prescribes rounding the half of the delta down. The reference
            // implementations, w3c/ift-encoder and googlefonts/fontations, round toward zero
            // instead, which gives an identifier larger by one when the delta is negative and is
            // followed by another delta. The latter is followed here, deviating from the
            // specification, since what is produced is required to be readable by
            // googlefonts/fontations.
            //
            // TODO: Report the discrepancy, and follow whichever way it is resolved. Until then,
            // do not produce negative deltas followed by other deltas when encoding, so that the
            // outcome is the same either way.
            let mut last: i64 = 0;
            let mut next = |delta: i64| -> Result<EntryID> {
                match u32::try_from(last + 1 + delta / 2) {
                    Ok(value) => {
                        last = value as i64;
                        Ok(EntryID::Integer(value))
                    }
                    _ => raise!("found a malformed entry identifier in the patch map"),
                }
            };
            for entry in self.entries.iter() {
                if !entry.flags.has_ids() {
                    values.push(vec![next(0)?]);
                    continue;
                }
                let mut inner = Vec::with_capacity(entry.id_deltas.len());
                for delta in entry.id_deltas.iter() {
                    // The delta is a signed integer of 24 bits.
                    inner.push(next((((delta.0 << 8) as i32) >> 8) as i64)?);
                }
                values.push(inner);
            }
        }
        Ok(values)
    }

    /// Return the indices of the entries intersecting a subset definition.
    ///
    /// The entries marked as ignored are excluded, but they do take part in the evaluation of
    /// the entries that refer to them as children.
    pub fn intersect(&self, definition: &SubsetDefinition) -> Result<Vec<usize>> {
        let mut values = Vec::with_capacity(self.entries.len());
        for (index, entry) in self.entries.iter().enumerate() {
            // A set of the definition intersects a set of the entry if either is empty or if
            // they have a member in common.
            let mut intersects = match entry.code_points {
                Some(ref code_points) if !definition.code_points.is_empty() => {
                    let code_points = code_points.values(entry.bias)?;
                    code_points.is_empty()
                        || code_points
                            .iter()
                            .any(|value| definition.code_points.contains(value))
                }
                _ => true,
            };
            intersects = intersects
                && (definition.feature_tags.is_empty()
                    || entry.feature_tags.is_empty()
                    || entry
                        .feature_tags
                        .iter()
                        .any(|tag| definition.feature_tags.contains(tag)));
            intersects = intersects
                && (definition.design_space_segments.is_empty()
                    || entry.design_space_segments.is_empty()
                    || definition.intersects_design_space(&entry.design_space_segments));
            if intersects && !entry.child_indices.is_empty() {
                let mut children = entry.child_indices.iter().map(|child| -> Result<bool> {
                    match values.get(u32::from(*child) as usize) {
                        Some((_, value)) => Ok(*value),
                        _ => raise!("found a malformed child entry in the patch map"),
                    }
                });
                intersects = if entry.is_conjunctive() {
                    children.all(|value| value.unwrap_or(false))
                } else {
                    children.any(|value| value.unwrap_or(false))
                };
            }
            values.push((index, intersects));
        }
        Ok(values
            .into_iter()
            .zip(self.entries.iter())
            .filter(|((_, intersects), entry)| *intersects && !entry.flags.is_ignored())
            .map(|((index, _), _)| index)
            .collect())
    }

    /// Return the URLs of each entry.
    pub fn urls(&self) -> Result<Vec<Vec<String>>> {
        self.ids()?
            .iter()
            .map(|ids| {
                ids.iter()
                    .map(|id| crate::url_template::expand(&self.url_template, id))
                    .collect()
            })
            .collect()
    }
}

impl crate::value::Read for PatchMap {
    fn read<T: crate::tape::Read>(tape: &mut T) -> Result<Self> {
        let position = tape.position()?;
        let format = tape.take()?;
        if format != 2 {
            raise!("found an unknown format of the patch map ({format})");
        }
        let reserved = tape.take()?;
        let flags = tape.take::<Flags>()?;
        let compatibility_id = [tape.take()?, tape.take()?, tape.take()?, tape.take()?];
        let default_patch_format = tape.take()?;
        let entry_count = tape.take::<u24>()?;
        let entry_offset = tape.take::<u32>()?;
        let string_offset = tape.take::<u32>()?;
        let url_template_size = tape.take::<u16>()?;
        let url_template = tape.take_bytes(url_template_size as usize)?;
        let cff_offset = if flags.has_cff_offset() {
            Some(tape.take()?)
        } else {
            None
        };
        let cff2_offset = if flags.has_cff2_offset() {
            Some(tape.take()?)
        } else {
            None
        };

        tape.jump(position + entry_offset as u64)?;
        let mut entries = vec![];
        let mut string_size: u64 = 0;
        for i in 0..entry_count.0 {
            let entry = tape.take_given::<Entry>(string_offset > 0)?;
            if entry.child_indices.iter().any(|index| index.0 >= i) {
                raise!("found a malformed entry in the patch map");
            }
            string_size += entry
                .id_string_sizes
                .iter()
                .map(|size| (size.0 & 0x7FFFFF) as u64)
                .sum::<u64>();
            entries.push(entry);
        }
        let mut string_data = vec![];
        if string_offset > 0 {
            tape.jump(position + string_offset as u64)?;
            std::io::Read::read_to_end(
                &mut std::io::Read::take(&mut *tape, string_size),
                &mut string_data,
            )?;
            if string_data.len() as u64 != string_size {
                raise!("found a malformed entry identifier in the patch map");
            }
        }
        Ok(Self {
            format,
            reserved,
            flags,
            compatibility_id,
            default_patch_format,
            entry_count,
            entry_offset,
            string_offset,
            url_template_size,
            url_template,
            cff_offset,
            cff2_offset,
            entries,
            string_data,
        })
    }
}

impl crate::value::Write for PatchMap {
    /// Write the patch map.
    ///
    /// The entries are written immediately after the header, and the string data, if any,
    /// immediately after the entries. The counts, the sizes, and the offsets are regenerated.
    fn write<T: crate::tape::Write>(&self, tape: &mut T) -> Result<()> {
        let entry_count = match u32::try_from(self.entries.len()) {
            Ok(value) if value <= 0xFFFFFF => u24(value),
            _ => raise!("found too many entries in the patch map"),
        };
        let url_template_size = match u16::try_from(self.url_template.len()) {
            Ok(value) => value,
            _ => raise!("found too large a URL template in the patch map"),
        };
        let mut entries = vec![];
        for entry in self.entries.iter() {
            entries.extend(crate::value::Write::to_bytes(entry)?);
        }
        let mut flags = self.flags.0 & !0b11;
        let mut entry_offset = 35 + url_template_size as u64;
        if self.cff_offset.is_some() {
            flags |= 0b01;
            entry_offset += 4;
        }
        if self.cff2_offset.is_some() {
            flags |= 0b10;
            entry_offset += 4;
        }
        let string_offset = if self.string_offset > 0 {
            entry_offset + entries.len() as u64
        } else {
            0
        };
        let (entry_offset, string_offset) =
            match (u32::try_from(entry_offset), u32::try_from(string_offset)) {
                (Ok(entry_offset), Ok(string_offset)) => (entry_offset, string_offset),
                _ => raise!("found too large a patch map"),
            };

        tape.give(&self.format)?;
        tape.give(&self.reserved)?;
        tape.give(&flags)?;
        tape.give(&self.compatibility_id[..])?;
        tape.give(&self.default_patch_format)?;
        tape.give(&entry_count)?;
        tape.give(&entry_offset)?;
        tape.give(&string_offset)?;
        tape.give(&url_template_size)?;
        tape.give_bytes(&self.url_template)?;
        if let Some(value) = self.cff_offset {
            tape.give(&value)?;
        }
        if let Some(value) = self.cff2_offset {
            tape.give(&value)?;
        }
        tape.give_bytes(&entries)?;
        if string_offset > 0 {
            tape.give_bytes(&self.string_data)?;
        }
        Ok(())
    }
}

impl crate::value::Read for Flags {
    #[inline]
    fn read<T: crate::tape::Read>(tape: &mut T) -> Result<Self> {
        Ok(Self(tape.take()?))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use truetype::{Tag, u24};

    use super::{Entry, EntryFlags, EntryID, PatchFormat, PatchMap};
    use crate::sparse_bit_set::SparseBitSet;
    use crate::subset_definition::SubsetDefinition;
    use crate::tape::Read;
    use crate::value::Write;

    macro_rules! ok(($result:expr) => ($result.unwrap()));

    #[test]
    fn integers() {
        #[rustfmt::skip]
        let data: Vec<u8> = vec![
            0x02, // format
            0x00, 0x00, 0x00, // reserved
            0x01, // flags
            0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, // compatibilityId
            0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x04, // compatibilityId
            0x03, // defaultPatchFormat
            0x00, 0x00, 0x04, // entryCount
            0x00, 0x00, 0x00, 0x2D, // entries
            0x00, 0x00, 0x00, 0x00, // entryIdStringData
            0x00, 0x06, // urlTemplateLength
            0x04, b'f', b'o', b'o', b'/', 0x80, // urlTemplate
            0x00, 0x00, 0x12, 0x34, // cffCharStringsOffset

            0b0001_0000, // formatFlags
            0x0D, 0x03, 0x31, // codePoints

            0b0010_0101, // formatFlags
            0x01, // featureCount
            b'l', b'i', b'g', b'a', // featureTags
            0x00, 0x01, // designSpaceCount
            b'w', b'g', b'h', b't', // designSpaceSegments
            0x00, 0x64, 0x00, 0x00, 0x03, 0x84, 0x00, 0x00, // designSpaceSegments
            0x00, 0x00, 0x04, // entryIdDelta
            0x00, 0x41, // bias
            0x0D, 0x03, 0x31, // codePoints

            0b0100_1110, // formatFlags
            0x82, // childEntryMatchModeAndCount
            0x00, 0x00, 0x00, 0x00, 0x00, 0x01, // childEntryIndices
            0xFF, 0xFF, 0xF9, 0x00, 0x00, 0x14, // entryIdDelta
            0x01, // patchFormat

            0b0011_0000, // formatFlags
            0x01, 0x00, 0x00, // bias
            0x0E, 0x21, 0x11, 0x01, 0x04, 0x02, 0x08, // codePoints
        ];
        let mut tape = Cursor::new([&[0xFF, 0xFF], &*data].concat());
        ok!(tape.jump(2));
        let table = ok!(tape.take::<PatchMap>());
        assert_eq!(tape.position() as usize, 2 + data.len());

        assert!(table.flags.has_cff_offset());
        assert!(!table.flags.has_cff2_offset());
        assert_eq!(table.compatibility_id, [1, 2, 3, 4]);
        assert_eq!(table.default_patch_format, PatchFormat::GlyphKeyed);
        assert_eq!(table.entry_count, u24(4));
        assert_eq!(table.url_template, [0x04, b'f', b'o', b'o', b'/', 0x80]);
        assert_eq!(table.cff_offset, Some(0x1234));
        assert_eq!(table.cff2_offset, None);
        assert_eq!(table.entries.len(), 4);
        assert!(table.string_data.is_empty());

        let entry = &table.entries[0];
        assert_eq!(entry.flags.bias_size(), 0);
        assert_eq!(entry.bias, 0);
        let code_points = ok!(ok!(entry.code_points.as_ref()).values(entry.bias));
        assert_eq!(code_points, (0..=17).collect());

        let entry = &table.entries[1];
        assert_eq!(entry.feature_tags, [Tag(*b"liga")]);
        assert_eq!(entry.design_space_segments.len(), 1);
        assert_eq!(entry.design_space_segments[0].tag, Tag(*b"wght"));
        assert_eq!(f32::from(entry.design_space_segments[0].start), 100.0);
        assert_eq!(f32::from(entry.design_space_segments[0].end), 900.0);
        assert_eq!(entry.id_deltas, [u24(4)]);
        assert_eq!(entry.flags.bias_size(), 2);
        let code_points = ok!(ok!(entry.code_points.as_ref()).values(entry.bias));
        assert_eq!(code_points, (65..=82).collect());

        let entry = &table.entries[2];
        assert!(entry.flags.is_ignored());
        assert!(entry.is_conjunctive());
        assert_eq!(entry.child_indices, [u24(0), u24(1)]);
        assert_eq!(entry.id_deltas, [u24(0xFFFFF9), u24(0x14)]);
        assert_eq!(entry.patch_format, Some(PatchFormat::TableKeyedFull));
        assert!(entry.code_points.is_none());

        let entry = &table.entries[3];
        assert!(!entry.flags.is_ignored());
        assert_eq!(entry.flags.bias_size(), 3);
        let code_points = ok!(ok!(entry.code_points.as_ref()).values(entry.bias));
        assert_eq!(code_points, [0x10002, 0x10021, 0x10143].into());

        assert_eq!(
            ok!(table.ids()),
            [
                vec![EntryID::Integer(1)],
                vec![EntryID::Integer(4)],
                vec![EntryID::Integer(2), EntryID::Integer(13)],
                vec![EntryID::Integer(14)],
            ],
        );
        assert_eq!(
            ok!(table.urls()),
            [
                vec!["foo/04"],
                vec!["foo/0G"],
                vec!["foo/08", "foo/1K"],
                vec!["foo/1O"],
            ],
        );

        assert_eq!(ok!(table.to_bytes()), data);
    }

    #[test]
    fn intersect() {
        // The entries are those of the table in the specification, with the ones that are referred
        // to as children placed first.
        let map = PatchMap {
            entries: vec![
                Entry {
                    flags: EntryFlags(0b0001_0000),
                    code_points: Some(ok!(SparseBitSet::from_values([1, 2, 3], 4))),
                    ..Default::default()
                },
                Entry {
                    flags: EntryFlags(0b0001_0000),
                    code_points: Some(ok!(SparseBitSet::from_values([4, 5, 6], 4))),
                    ..Default::default()
                },
                Entry {
                    flags: EntryFlags(0b0001_0010),
                    child_mode_and_count: 0,
                    child_indices: vec![u24(1)],
                    code_points: Some(ok!(SparseBitSet::from_values([1, 2, 3], 4))),
                    ..Default::default()
                },
                Entry {
                    flags: EntryFlags(0b0000_0010),
                    child_mode_and_count: 0b1000_0000,
                    child_indices: vec![u24(0), u24(1)],
                    ..Default::default()
                },
                Entry {
                    flags: EntryFlags(0b0101_0000),
                    code_points: Some(ok!(SparseBitSet::from_values([1, 2, 3], 4))),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut definition = SubsetDefinition::from_code_points([2]);
        assert_eq!(ok!(map.intersect(&definition)), [0]);
        definition.feature_tags.insert(Tag(*b"smcp"));
        assert_eq!(ok!(map.intersect(&definition)), [0]);
        let definition = SubsetDefinition {
            feature_tags: [Tag(*b"smcp")].into_iter().collect(),
            ..Default::default()
        };
        assert_eq!(ok!(map.intersect(&definition)), [0, 1, 2, 3]);
        let definition = SubsetDefinition::from_code_points([5]);
        assert_eq!(ok!(map.intersect(&definition)), [1]);
        let definition = SubsetDefinition::from_code_points([2, 6]);
        assert_eq!(ok!(map.intersect(&definition)), [0, 1, 2, 3]);
        let definition = SubsetDefinition::from_code_points([7]);
        assert!(ok!(map.intersect(&definition)).is_empty());
    }

    #[test]
    fn malformed() {
        #[rustfmt::skip]
        let data: Vec<u8> = vec![
            0x02, // format
            0x00, 0x00, 0x00, // reserved
            0x00, // flags
            0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, // compatibilityId
            0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x04, // compatibilityId
            0x03, // defaultPatchFormat
            0x00, 0x00, 0x01, // entryCount
            0x00, 0x00, 0x00, 0x24, // entries
            0x00, 0x00, 0x00, 0x00, // entryIdStringData
            0x00, 0x01, // urlTemplateLength
            0x80, // urlTemplate

            0b0000_0100, // formatFlags
            0x00, 0x00, 0x00, // entryIdDelta
        ];
        let table = ok!(Cursor::new(data.clone()).take::<PatchMap>());
        assert_eq!(ok!(table.ids()), [vec![EntryID::Integer(1)]]);

        // The format is unknown.
        let mut other = data.clone();
        other[0] = 1;
        assert!(Cursor::new(other).take::<PatchMap>().is_err());

        // The default patch format is unknown.
        let mut other = data.clone();
        other[21] = 4;
        assert!(Cursor::new(other).take::<PatchMap>().is_err());

        // The identifier is negative.
        let mut other = data.clone();
        other[37..40].copy_from_slice(&[0xFF, 0xFF, 0xFC]);
        let table = ok!(Cursor::new(other).take::<PatchMap>());
        assert!(table.ids().is_err());

        // The child refers to itself.
        let mut other = data.clone();
        other.truncate(36);
        other.extend([0b0000_0010, 0x01, 0x00, 0x00, 0x00]);
        assert!(Cursor::new(other).take::<PatchMap>().is_err());

        // The design-space segment ends before it starts.
        let mut other = data.clone();
        other.truncate(36);
        other.extend([0b0000_0001, 0x00, 0x00, 0x01]);
        other.extend(*b"wght");
        other.extend([0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00]);
        assert!(Cursor::new(other).take::<PatchMap>().is_err());

        // The entry is incomplete.
        let mut other = data.clone();
        other.truncate(38);
        assert!(Cursor::new(other).take::<PatchMap>().is_err());
    }

    #[test]
    fn strings() {
        #[rustfmt::skip]
        let data: Vec<u8> = vec![
            0x02, // format
            0x00, 0x00, 0x00, // reserved
            0x00, // flags
            0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, // compatibilityId
            0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x04, // compatibilityId
            0x01, // defaultPatchFormat
            0x00, 0x00, 0x04, // entryCount
            0x00, 0x00, 0x00, 0x24, // entries
            0x00, 0x00, 0x00, 0x31, // entryIdStringData
            0x00, 0x01, // urlTemplateLength
            0x80, // urlTemplate

            0b0000_0000, // formatFlags

            0b0000_0100, // formatFlags
            0x00, 0x00, 0x03, // entryIdStringLength

            0b0000_0000, // formatFlags

            0b0000_0100, // formatFlags
            0x80, 0x00, 0x01, 0x00, 0x00, 0x02, // entryIdStringLength

            b'a', b'b', b'c', b'd', b'e', b'f', // entryIdStringData
        ];
        let table = ok!(Cursor::new(data.clone()).take::<PatchMap>());
        assert_eq!(table.default_patch_format, PatchFormat::TableKeyedFull);
        assert_eq!(table.entries.len(), 4);
        assert_eq!(table.entries[1].id_string_sizes, [u24(3)]);
        assert_eq!(table.entries[3].id_string_sizes, [u24(0x800001), u24(2)]);
        assert_eq!(table.string_data, b"abcdef");
        assert_eq!(
            ok!(table.ids()),
            [
                vec![EntryID::String(b"".to_vec())],
                vec![EntryID::String(b"abc".to_vec())],
                vec![EntryID::String(b"abc".to_vec())],
                vec![
                    EntryID::String(b"d".to_vec()),
                    EntryID::String(b"ef".to_vec()),
                ],
            ],
        );
        assert_eq!(
            ok!(table.urls()),
            [vec![""], vec!["C5H66"], vec!["C5H66"], vec!["CG", "CLJ0"]],
        );
        assert_eq!(ok!(table.to_bytes()), data);

        // The string data are incomplete.
        let mut other = data.clone();
        other.pop();
        assert!(Cursor::new(other).take::<PatchMap>().is_err());
    }
}
