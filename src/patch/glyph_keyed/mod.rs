//! The [glyph-keyed patch][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#glyph-keyed

#[cfg(test)]
mod tests;

use std::io::{Cursor, Read, Write};

use truetype::{Tag, u24};

use crate::Result;

table! {
    @define
    /// A glyph-keyed patch.
    pub Table { // Glyph keyed patch
        format                (Tag     ), // format
        reserved              (u32     ), // reserved
        flags                 (Flags   ), // flags
        compatibility_id      ([u32; 4]), // compatibilityId
        max_uncompressed_size (u32     ), // maxUncompressedLength
        stream                (Vec<u8> ), // brotliStream
    }
}

table! {
    @define
    /// Glyph patches.
    ///
    /// The data are given for each table and, within each table, for each glyph. According to the
    /// specification, only `glyf`, `gvar`, `CFF`, and `CFF2` are patched, and other tables are
    /// ignored.
    pub Patches { // GlyphPatches
        glyph_count (u32         ), // glyphCount
        table_count (u8          ), // tableCount
        glyph_ids   (Vec<u32>    ), // glyphIds
        tags        (Vec<Tag>    ), // tables
        data        (Vec<Vec<u8>>), // glyphData
    }
}

flags! {
    @define
    /// Glyph-keyed-patch flags.
    pub Flags(u8) {
        0b0000_0001 => has_wide_glyph_ids,
    }
}

flags!(@write pub Flags(u8));

const FORMAT: Tag = Tag(*b"ifgk");

impl Table {
    /// Create an instance given a compatibility identifier, glyph patches, and a quality of
    /// compression.
    ///
    /// The quality ranges from 0, which is the fastest, to 11, which gives the smallest patches.
    pub fn from_patches(
        compatibility_id: [u32; 4],
        patches: &Patches,
        quality: u32,
    ) -> Result<Self> {
        if quality > 11 {
            raise!("found an unsupported quality of compression ({quality})");
        }
        // As in the reference encoder, w3c/ift-encoder, the identifiers are 24 bits wide only
        // when they do not fit otherwise, and the largest size of the decompressed data is the
        // exact one. That encoder also refuses to create a patch without any glyphs, which the
        // specification does not forbid, and which is allowed here.
        let wide = patches.glyph_ids.iter().any(|value| *value > 0xFFFF);
        let data = crate::walue::Write::to_bytes(patches, wide)?;
        let max_uncompressed_size = match u32::try_from(data.len()) {
            Ok(value) => value,
            _ => raise!("found too large a glyph-keyed patch"),
        };
        // The specification prescribes the plain format without any dictionary, and the window
        // is kept within what that format allows.
        let mut stream = vec![];
        {
            let window = window(data.len());
            let mut tape = brotli::CompressorWriter::new(&mut stream, 4096, quality, window);
            tape.write_all(&data)?;
        }
        Ok(Self {
            format: FORMAT,
            reserved: 0,
            flags: Flags(wide as u8),
            compatibility_id,
            max_uncompressed_size,
            stream,
        })
    }

    /// Decompress the glyph patches.
    pub fn patches(&self) -> Result<Patches> {
        // The specification prescribes failing when the decompressed data are larger than
        // stated.
        //
        // TODO: The client also fails when anything follows the compressed data, which the
        // specification prescribes for table-keyed patches but not for glyph-keyed ones. Report
        // the omission, and fail here as well if it is confirmed.
        let mut data = vec![];
        brotli::Decompressor::new(&*self.stream, 4096)
            .take(self.max_uncompressed_size as u64 + 1)
            .read_to_end(&mut data)?;
        if data.len() as u64 > self.max_uncompressed_size as u64 {
            raise!("found too large a glyph-keyed patch");
        }
        crate::walue::Read::read(&mut Cursor::new(data), self.flags.has_wide_glyph_ids())
    }
}

impl crate::value::Read for Table {
    fn read<T: crate::tape::Read>(tape: &mut T) -> Result<Self> {
        let format = tape.take()?;
        if format != FORMAT {
            raise!("found an unknown format of the glyph-keyed patch ({format:?})");
        }
        let mut table = Self {
            format,
            reserved: tape.take()?,
            flags: tape.take()?,
            compatibility_id: [tape.take()?, tape.take()?, tape.take()?, tape.take()?],
            max_uncompressed_size: tape.take()?,
            stream: vec![],
        };
        tape.read_to_end(&mut table.stream)?;
        Ok(table)
    }
}

impl crate::value::Write for Table {
    fn write<T: crate::tape::Write>(&self, tape: &mut T) -> Result<()> {
        tape.give(&self.format)?;
        tape.give(&self.reserved)?;
        tape.give(&self.flags)?;
        tape.give(&self.compatibility_id[..])?;
        tape.give(&self.max_uncompressed_size)?;
        tape.give_bytes(&self.stream)
    }
}

impl Patches {
    /// Return the data of a glyph in a table given their indices.
    #[inline]
    pub fn get(&self, table_index: usize, glyph_index: usize) -> Option<&[u8]> {
        if glyph_index >= self.glyph_ids.len() {
            return None;
        }
        self.data
            .get(table_index * self.glyph_ids.len() + glyph_index)
            .map(Vec::as_slice)
    }
}

impl crate::walue::Read<'static> for Patches {
    type Parameter = bool;

    fn read<T: crate::tape::Read>(tape: &mut T, wide: bool) -> Result<Self> {
        let position = tape.position()?;
        let glyph_count = tape.take::<u32>()?;
        let table_count = tape.take::<u8>()?;
        let glyph_ids = (0..glyph_count)
            .map(|_| {
                if wide {
                    tape.take::<u24>().map(u32::from)
                } else {
                    tape.take::<u16>().map(u32::from)
                }
            })
            .collect::<Result<Vec<_>>>()?;
        let tags: Vec<Tag> = tape.take_given(table_count as usize)?;
        // The specification prescribes the identifiers and the tags to be sorted and unique and
        // the offsets to be sorted.
        if glyph_ids.windows(2).any(|pair| pair[0] >= pair[1])
            || tags.windows(2).any(|pair| pair[0] >= pair[1])
        {
            raise!("found a malformed glyph-keyed patch");
        }
        let offsets = (0..(glyph_count as u64 * table_count as u64 + 1))
            .map(|_| tape.take())
            .collect::<Result<Vec<u32>>>()?;
        let mut data = Vec::with_capacity(offsets.len() - 1);
        for pair in offsets.windows(2) {
            if pair[0] > pair[1] {
                raise!("found a malformed glyph-keyed patch");
            }
            tape.jump(position + pair[0] as u64)?;
            let mut value = vec![];
            std::io::Read::read_to_end(
                &mut std::io::Read::take(&mut *tape, (pair[1] - pair[0]) as u64),
                &mut value,
            )?;
            if value.len() != (pair[1] - pair[0]) as usize {
                raise!("found a malformed glyph-keyed patch");
            }
            data.push(value);
        }
        Ok(Self {
            glyph_count,
            table_count,
            glyph_ids,
            tags,
            data,
        })
    }
}

impl crate::walue::Write<'static> for Patches {
    type Parameter = bool;

    /// Write the glyph patches.
    ///
    /// The data are written immediately after the offsets in the order of the latter, as the
    /// reference encoder, w3c/ift-encoder, does, which the specification does not prescribe. The
    /// counts and the offsets are regenerated.
    fn write<T: crate::tape::Write>(&self, tape: &mut T, wide: bool) -> Result<()> {
        let glyph_count = match u32::try_from(self.glyph_ids.len()) {
            Ok(value) => value,
            _ => raise!("found too many glyphs in the glyph-keyed patch"),
        };
        let table_count = match u8::try_from(self.tags.len()) {
            Ok(value) => value,
            _ => raise!("found too many tables in the glyph-keyed patch"),
        };
        if self.data.len() as u64 != glyph_count as u64 * table_count as u64 {
            raise!("found a malformed glyph-keyed patch");
        }
        // The specification prescribes the identifiers and the tags to be sorted and unique.
        if self.glyph_ids.windows(2).any(|pair| pair[0] >= pair[1])
            || self.tags.windows(2).any(|pair| pair[0] >= pair[1])
        {
            raise!("found unsorted glyphs or tables in the glyph-keyed patch");
        }
        let limit = if wide { 0xFFFFFF } else { 0xFFFF };
        if self.glyph_ids.iter().any(|value| *value > limit) {
            raise!("found too large a glyph identifier in the glyph-keyed patch");
        }
        let mut offset = 5
            + (if wide { 3 } else { 2 }) * glyph_count as u64
            + 4 * table_count as u64
            + 4 * (self.data.len() as u64 + 1);
        let mut offsets = Vec::with_capacity(self.data.len() + 1);
        for data in self.data.iter() {
            offsets.push(offset);
            offset += data.len() as u64;
        }
        offsets.push(offset);
        if offset > u32::MAX as u64 {
            raise!("found too large a glyph-keyed patch");
        }

        tape.give(&glyph_count)?;
        tape.give(&table_count)?;
        for value in self.glyph_ids.iter() {
            if wide {
                tape.give(&u24(*value))?;
            } else {
                tape.give(&(*value as u16))?;
            }
        }
        tape.give(&*self.tags)?;
        for offset in offsets {
            tape.give(&(offset as u32))?;
        }
        for data in self.data.iter() {
            tape.give_bytes(data)?;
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

// Return the logarithm of the size of the smallest window covering data of a given size, which
// avoids allocating more memory than needed.
fn window(size: usize) -> u32 {
    let mut window = 10;
    while window < 22 && (1 << window) - 16 < size {
        window += 1;
    }
    window
}
