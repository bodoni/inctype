//! The [glyph-keyed patch][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#glyph-keyed

use std::io::{Cursor, Read, Write};

use truetype::{Tag, u24};

use crate::Result;

table! {
    @define
    /// A glyph-keyed patch.
    pub GlyphKeyedPatch { // Glyph keyed patch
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
    /// ignored, which is also what the client, googlefonts/fontations, does.
    pub GlyphPatches { // GlyphPatches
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

impl GlyphKeyedPatch {
    /// Create an instance given a compatibility identifier and glyph patches.
    pub fn from_patches(compatibility_id: [u32; 4], patches: &GlyphPatches) -> Result<Self> {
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
            let mut tape = brotli::CompressorWriter::new(&mut stream, 4096, 11, 22);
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
    pub fn patches(&self) -> Result<GlyphPatches> {
        // The specification prescribes failing when the decompressed data are larger than
        // stated, which is what is done here and in the client, googlefonts/fontations. The
        // client also fails when anything follows the compressed data, which the specification
        // prescribes for table-keyed patches but not for glyph-keyed ones.
        //
        // TODO: Report the omission, and fail here as well if it is confirmed.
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

impl crate::value::Read for GlyphKeyedPatch {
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

impl crate::value::Write for GlyphKeyedPatch {
    fn write<T: crate::tape::Write>(&self, tape: &mut T) -> Result<()> {
        tape.give(&self.format)?;
        tape.give(&self.reserved)?;
        tape.give(&self.flags)?;
        tape.give(&self.compatibility_id[..])?;
        tape.give(&self.max_uncompressed_size)?;
        tape.give_bytes(&self.stream)
    }
}

impl GlyphPatches {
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

impl crate::walue::Read<'static> for GlyphPatches {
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
        // the offsets to be sorted, and the client, googlefonts/fontations, fails otherwise.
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

impl crate::walue::Write<'static> for GlyphPatches {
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
        // What is produced is required to be readable by the client, googlefonts/fontations.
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

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use truetype::Tag;

    use super::{GlyphKeyedPatch, GlyphPatches};
    use crate::tape::Read;
    use crate::value::Write;

    macro_rules! ok(($result:expr) => ($result.unwrap()));

    #[test]
    fn patches() {
        let patches = GlyphPatches {
            glyph_count: 2,
            table_count: 2,
            glyph_ids: vec![2, 7],
            tags: vec![Tag(*b"glyf"), Tag(*b"gvar")],
            data: vec![
                b"abc".to_vec(),
                b"defg".to_vec(),
                b"".to_vec(),
                b"hi".to_vec(),
            ],
        };
        #[rustfmt::skip]
        let data: Vec<u8> = vec![
            0x00, 0x00, 0x00, 0x02, // glyphCount
            0x02, // tableCount
            0x00, 0x02, 0x00, 0x07, // glyphIds
            b'g', b'l', b'y', b'f', b'g', b'v', b'a', b'r', // tables
            0x00, 0x00, 0x00, 0x25, 0x00, 0x00, 0x00, 0x28, // glyphDataOffsets
            0x00, 0x00, 0x00, 0x2C, 0x00, 0x00, 0x00, 0x2C, // glyphDataOffsets
            0x00, 0x00, 0x00, 0x2E, // glyphDataOffsets
            b'a', b'b', b'c', b'd', b'e', b'f', b'g', b'h', b'i', // glyphData
        ];
        assert_eq!(ok!(crate::walue::Write::to_bytes(&patches, false)), data);

        let mut tape = Cursor::new([&[0xFF, 0xFF], &*data].concat());
        ok!(tape.jump(2));
        let other = ok!(tape.take_given::<GlyphPatches>(false));
        assert_eq!(other.glyph_ids, patches.glyph_ids);
        assert_eq!(other.tags, patches.tags);
        assert_eq!(other.data, patches.data);
        assert_eq!(other.get(0, 1), Some(&b"defg"[..]));
        assert_eq!(other.get(1, 0), Some(&b""[..]));
        assert_eq!(other.get(1, 1), Some(&b"hi"[..]));
        assert_eq!(other.get(0, 2), None);
        assert_eq!(other.get(2, 0), None);

        // The identifiers of 24 bits.
        let mut other = patches.clone();
        other.glyph_ids = vec![2, 0x10000];
        assert!(crate::walue::Write::to_bytes(&other, false).is_err());
        let data = ok!(crate::walue::Write::to_bytes(&other, true));
        assert_eq!(data[5..11], [0x00, 0x00, 0x02, 0x01, 0x00, 0x00]);
        let other = ok!(Cursor::new(data).take_given::<GlyphPatches>(true));
        assert_eq!(other.glyph_ids, [2, 0x10000]);
        assert_eq!(other.data, patches.data);
    }

    #[test]
    fn patches_malformed() {
        let patches = GlyphPatches {
            glyph_count: 2,
            table_count: 1,
            glyph_ids: vec![2, 7],
            tags: vec![Tag(*b"glyf")],
            data: vec![b"abc".to_vec(), b"defg".to_vec()],
        };
        let data = ok!(crate::walue::Write::to_bytes(&patches, false));
        assert!(
            Cursor::new(data.clone())
                .take_given::<GlyphPatches>(false)
                .is_ok()
        );

        // The identifiers are not sorted.
        let mut other = data.clone();
        other[6] = 7;
        assert!(
            Cursor::new(other)
                .take_given::<GlyphPatches>(false)
                .is_err()
        );
        let mut other = patches.clone();
        other.glyph_ids = vec![7, 7];
        assert!(crate::walue::Write::to_bytes(&other, false).is_err());

        // The tags are not sorted.
        let mut other = patches.clone();
        other.tags = vec![Tag(*b"gvar"), Tag(*b"glyf")];
        other.data.extend(patches.data.clone());
        assert!(crate::walue::Write::to_bytes(&other, false).is_err());

        // The offsets are not sorted.
        let mut other = data.clone();
        other[20] = 0;
        assert!(
            Cursor::new(other)
                .take_given::<GlyphPatches>(false)
                .is_err()
        );

        // The data are incomplete.
        let mut other = data.clone();
        other.pop();
        assert!(
            Cursor::new(other)
                .take_given::<GlyphPatches>(false)
                .is_err()
        );

        // The data do not match the glyphs and the tables.
        let mut other = patches.clone();
        other.data.pop();
        assert!(crate::walue::Write::to_bytes(&other, false).is_err());
    }

    #[test]
    fn read() {
        let patches = GlyphPatches {
            glyph_count: 3,
            table_count: 1,
            glyph_ids: vec![1, 2, 0x10000],
            tags: vec![Tag(*b"CFF ")],
            data: vec![vec![1; 100], vec![], vec![2; 1000]],
        };
        let table = ok!(GlyphKeyedPatch::from_patches([1, 2, 3, 4], &patches));
        assert!(table.flags.has_wide_glyph_ids());
        assert_eq!(table.max_uncompressed_size, 5 + 9 + 4 + 16 + 1100);
        assert!(table.stream.len() < 100);

        let data = ok!(table.to_bytes());
        assert_eq!(&data[..9], b"ifgk\0\0\0\0\x01");
        assert_eq!(
            data[9..25],
            [0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4]
        );
        assert_eq!(data[25..29], [0, 0, 0x04, 0x6E]);

        let other = ok!(Cursor::new(data.clone()).take::<GlyphKeyedPatch>());
        assert_eq!(other.compatibility_id, [1, 2, 3, 4]);
        assert_eq!(other.stream, table.stream);
        assert_eq!(ok!(other.to_bytes()), data);
        let other = ok!(other.patches());
        assert_eq!(other.glyph_ids, patches.glyph_ids);
        assert_eq!(other.tags, patches.tags);
        assert_eq!(other.data, patches.data);

        // The format is unknown.
        let mut other = data.clone();
        other[3] = b't';
        assert!(Cursor::new(other).take::<GlyphKeyedPatch>().is_err());

        // The decompressed data are larger than stated.
        let mut other = ok!(Cursor::new(data.clone()).take::<GlyphKeyedPatch>());
        other.max_uncompressed_size -= 1;
        assert!(other.patches().is_err());

        // The compressed data are incomplete.
        let mut other = ok!(Cursor::new(data.clone()).take::<GlyphKeyedPatch>());
        other.stream.truncate(other.stream.len() / 2);
        assert!(other.patches().is_err());
    }
}
