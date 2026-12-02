//! The [patch map][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#patch-map-table

mod element;

#[cfg(test)]
mod tests;

use truetype::u24;

use crate::Result;
use crate::subset::Subset;

pub use element::*;

table! {
    @define
    /// A patch map.
    ///
    /// The entries carry the identifiers of string type if the offset to the string data is not
    /// zero and the identifiers of integer type otherwise.
    pub Map { // Patch Map Table
        format               (u8         ), // format
        reserved             (u24        ), // reserved
        flags                (Flags      ), // flags
        compatibility_id     ([u32; 4]   ), // compatibilityId
        default_patch_format (Format     ), // defaultPatchFormat
        entry_count          (u24        ), // entryCount
        entry_offset         (u32        ), // entries
        string_offset        (u32        ), // entryIdStringData
        template_size        (u16        ), // urlTemplateLength
        template             (Vec<u8>    ), // urlTemplate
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

impl Map {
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
    pub fn intersect(&self, definition: &Subset) -> Result<Vec<usize>> {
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
                    .map(|id| crate::template::expand(&self.template, id))
                    .collect()
            })
            .collect()
    }
}

impl crate::value::Read for Map {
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
        let template_size = tape.take::<u16>()?;
        let template = tape.take_bytes(template_size as usize)?;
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
            template_size,
            template,
            cff_offset,
            cff2_offset,
            entries,
            string_data,
        })
    }
}

impl crate::value::Write for Map {
    /// Write the patch map.
    ///
    /// The entries are written immediately after the header, and the string data, if any,
    /// immediately after the entries. The counts, the sizes, and the offsets are regenerated.
    fn write<T: crate::tape::Write>(&self, tape: &mut T) -> Result<()> {
        let entry_count = match u32::try_from(self.entries.len()) {
            Ok(value) if value <= 0xFFFFFF => u24(value),
            _ => raise!("found too many entries in the patch map"),
        };
        let template_size = match u16::try_from(self.template.len()) {
            Ok(value) => value,
            _ => raise!("found too large a URL template in the patch map"),
        };
        let mut entries = vec![];
        for entry in self.entries.iter() {
            entries.extend(crate::value::Write::to_bytes(entry)?);
        }
        let mut flags = self.flags.0 & !0b11;
        let mut entry_offset = 35 + template_size as u64;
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
        tape.give(&template_size)?;
        tape.give_bytes(&self.template)?;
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
