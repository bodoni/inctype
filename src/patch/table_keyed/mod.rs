//! The [table-keyed patch][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#table-keyed

#[cfg(test)]
mod tests;

use std::io::Write;

use truetype::Tag;

use crate::Result;

table! {
    @define
    /// A table-keyed patch.
    pub struct Table { // Table keyed patch
        format: Tag,                // format
        reserved: u32,              // reserved
        compatibility_id: [u32; 4], // compatibilityId
        patch_count: u16,           // patchesCount
        offsets: Vec<u32>,          // patches

        patches: Vec<Patch>,
    }
}

table! {
    @define
    /// A table patch.
    ///
    /// The stream holds the new data of the table compressed on their own when the table is
    /// replaced and compressed with the current data of the table as a dictionary otherwise.
    /// When the table is removed, the stream is ignored.
    pub struct Patch { // TablePatch
        tag: Tag,                   // tag
        flags: Flags,               // flags
        max_uncompressed_size: u32, // maxUncompressedLength
        stream: Vec<u8>,            // brotliStream
    }
}

flags! {
    @define
    /// Table-patch flags.
    pub struct Flags(u8) {
        0b0000_0001 => is_replacement,
        0b0000_0010 => is_removal,
    }
}

flags!(@write pub struct Flags(u8));

const FORMAT: Tag = Tag(*b"iftk");

impl Table {
    /// Create an instance given a compatibility identifier and table patches.
    ///
    /// When several patches are given for a table, only the first one takes effect.
    #[inline]
    pub fn from_patches(compatibility_id: [u32; 4], patches: Vec<Patch>) -> Self {
        Self {
            format: FORMAT,
            compatibility_id,
            patches,
            ..Default::default()
        }
    }

    /// Create an instance turning one set of tables into another given a compatibility
    /// identifier and a quality of compression.
    ///
    /// The tables that are the same in both sets are left out. The tables that are missing from
    /// the new set are removed. The other ones are compressed with the current data as a
    /// dictionary when there are any and on their own otherwise. The patches are given in the
    /// order of the new tables followed by the removed ones in the order of the current tables.
    ///
    /// The quality ranges from 0, which is the fastest, to 11, which gives the smallest patches.
    pub fn from_tables<'l, T, U>(
        compatibility_id: [u32; 4],
        current: T,
        new: U,
        quality: u32,
    ) -> Result<Self>
    where
        T: IntoIterator<Item = (Tag, &'l [u8])>,
        U: IntoIterator<Item = (Tag, &'l [u8])>,
    {
        let current = current.into_iter().collect::<Vec<_>>();
        let new = new.into_iter().collect::<Vec<_>>();
        let find = |tables: &[(Tag, &'l [u8])], tag: Tag| {
            tables
                .iter()
                .find(|(other, _)| *other == tag)
                .map(|(_, data)| *data)
        };
        let mut patches = vec![];
        for (tag, data) in new.iter().copied() {
            match find(&current, tag) {
                Some(other) if other == data => {}
                Some(other) => patches.push(Patch::from_difference(tag, other, data, quality)?),
                _ => patches.push(Patch::from_data(tag, data, quality)?),
            }
        }
        for (tag, _) in current.iter().copied() {
            if find(&new, tag).is_none() {
                patches.push(Patch::from_removal(tag));
            }
        }
        Ok(Self::from_patches(compatibility_id, patches))
    }
}

impl crate::value::Read for Table {
    fn read<T: crate::tape::Read>(tape: &mut T) -> Result<Self> {
        let position = tape.position()?;
        let format = tape.take()?;
        if format != FORMAT {
            raise!("found an unknown format of the table-keyed patch ({format:?})");
        }
        let reserved = tape.take()?;
        let compatibility_id = [tape.take()?, tape.take()?, tape.take()?, tape.take()?];
        let patch_count = tape.take::<u16>()?;
        let offsets = (0..patch_count as usize + 1)
            .map(|_| tape.take())
            .collect::<Result<Vec<u32>>>()?;
        let mut patches = Vec::with_capacity(patch_count as usize);
        for pair in offsets.windows(2) {
            // The specification prescribes the stream of a patch to extend to the offset of
            // the next one.
            let size = match pair[1].checked_sub(pair[0]) {
                Some(size) if size >= 9 => (size - 9) as usize,
                _ => raise!("found a malformed table-keyed patch"),
            };
            tape.jump(position + pair[0] as u64)?;
            let mut patch = Patch {
                tag: tape.take()?,
                flags: tape.take()?,
                max_uncompressed_size: tape.take()?,
                stream: vec![],
            };
            std::io::Read::read_to_end(
                &mut std::io::Read::take(&mut *tape, size as u64),
                &mut patch.stream,
            )?;
            if patch.stream.len() != size {
                raise!("found a malformed table-keyed patch");
            }
            patches.push(patch);
        }
        Ok(Self {
            format,
            reserved,
            compatibility_id,
            patch_count,
            offsets,
            patches,
        })
    }
}

impl crate::value::Write for Table {
    /// Write the table-keyed patch.
    ///
    /// The patches are written immediately after the offsets in the order of the latter. The
    /// count and the offsets are regenerated.
    fn write<T: crate::tape::Write>(&self, tape: &mut T) -> Result<()> {
        let patch_count = match u16::try_from(self.patches.len()) {
            Ok(value) => value,
            _ => raise!("found too many tables in the table-keyed patch"),
        };
        let mut offset = 26 + 4 * (patch_count as u64 + 1);
        let mut offsets = Vec::with_capacity(self.patches.len() + 1);
        for patch in self.patches.iter() {
            offsets.push(offset);
            offset += 9 + patch.stream.len() as u64;
        }
        offsets.push(offset);
        if offset > u32::MAX as u64 {
            raise!("found too large a table-keyed patch");
        }

        tape.give(&self.format)?;
        tape.give(&self.reserved)?;
        tape.give(&self.compatibility_id[..])?;
        tape.give(&patch_count)?;
        for offset in offsets {
            tape.give(&(offset as u32))?;
        }
        for patch in self.patches.iter() {
            tape.give(&patch.tag)?;
            tape.give(&patch.flags)?;
            tape.give(&patch.max_uncompressed_size)?;
            tape.give_bytes(&patch.stream)?;
        }
        Ok(())
    }
}

impl Patch {
    /// Create an instance replacing a table given its new data and a quality of compression.
    pub fn from_data(tag: Tag, data: &[u8], quality: u32) -> Result<Self> {
        Ok(Self {
            tag,
            flags: Flags(0b01),
            max_uncompressed_size: size(data)?,
            stream: compress(data, &[], quality)?,
        })
    }

    /// Create an instance turning the current data of a table into new ones given a quality of
    /// compression.
    ///
    /// The table is replaced when it is currently empty.
    pub fn from_difference(tag: Tag, current: &[u8], new: &[u8], quality: u32) -> Result<Self> {
        // The specification allows for an empty table to be referred to, which gives nothing,
        // but the client, googlefonts/fontations, fails then.
        if current.is_empty() {
            return Self::from_data(tag, new, quality);
        }
        Ok(Self {
            tag,
            flags: Flags(0),
            max_uncompressed_size: size(new)?,
            stream: compress(new, current, quality)?,
        })
    }

    /// Create an instance removing a table.
    #[inline]
    pub fn from_removal(tag: Tag) -> Self {
        Self {
            tag,
            flags: Flags(0b10),
            ..Default::default()
        }
    }

    /// Apply the patch to the current data of the table, if any, and return the new ones, if
    /// any.
    pub fn apply(&self, current: Option<&[u8]>) -> Result<Option<Vec<u8>>> {
        // The specification prescribes the removal to take precedence.
        if self.flags.is_removal() {
            return Ok(None);
        }
        let dictionary = if self.flags.is_replacement() {
            &[]
        } else {
            match current {
                Some(current) => current,
                _ => raise!(
                    "found a table-keyed patch for a missing table ({:?})",
                    self.tag
                ),
            }
        };
        decompress(
            &self.stream,
            dictionary,
            self.max_uncompressed_size as usize,
        )
        .map(Some)
    }
}

impl crate::value::Read for Flags {
    #[inline]
    fn read<T: crate::tape::Read>(tape: &mut T) -> Result<Self> {
        Ok(Self(tape.take()?))
    }
}

// Compress data with a dictionary, which is disregarded when empty.
fn compress(data: &[u8], dictionary: &[u8], quality: u32) -> Result<Vec<u8>> {
    use brotli::enc::backward_references::BrotliEncoderParams;

    if quality > 11 {
        raise!("found an unsupported quality of compression ({quality})");
    }
    let mut stream = vec![];
    if dictionary.is_empty() {
        // The window is kept within what the data need.
        let window = window(data.len());
        let mut tape = brotli::CompressorWriter::new(&mut stream, 4096, quality, window);
        tape.write_all(data)?;
        return {
            drop(tape);
            Ok(stream)
        };
    }
    // The dictionary is referred to as if it preceded the data, and hence the window has to
    // cover both for the whole of the dictionary to be of use. Only the end of the dictionary
    // that fits in the window is made use of otherwise.
    let window = window(dictionary.len() + data.len());
    let dictionary = &dictionary[dictionary.len().saturating_sub((1 << window) - 16)..];
    let parameters = BrotliEncoderParams {
        quality: quality as i32,
        lgwin: window as i32,
        size_hint: data.len(),
        ..Default::default()
    };
    let mut input = [0; 4096];
    let mut output = [0; 4096];
    brotli::BrotliCompressCustomIoCustomDict(
        &mut brotli::IoReaderWrapper(&mut &*data),
        &mut brotli::IoWriterWrapper(&mut stream),
        &mut input,
        &mut output,
        &parameters,
        brotli::enc::StandardAlloc::default(),
        &mut |_: &mut brotli::interface::PredictionModeContextMap<brotli::InputReferenceMut>,
              _: &mut [brotli::interface::StaticCommand],
              _: brotli::InputPair,
              _: &mut brotli::enc::StandardAlloc| (),
        dictionary,
        std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "found a truncated stream",
        ),
    )?;
    Ok(stream)
}

// Decompress a stream with a dictionary, which is disregarded when empty, failing when the
// data are larger than a limit or when anything follows the stream, as the specification
// prescribes.
fn decompress(stream: &[u8], dictionary: &[u8], limit: usize) -> Result<Vec<u8>> {
    use brotli::enc::StandardAlloc;
    use brotli::{BrotliDecompressStream, BrotliResult, BrotliState};

    let mut state = BrotliState::new(
        StandardAlloc::default(),
        StandardAlloc::default(),
        StandardAlloc::default(),
    );
    if !dictionary.is_empty() && !state.attach_dictionary(dictionary.to_vec().into()) {
        raise!("failed to make use of the current table as a dictionary");
    }
    // The limit is not trusted for allocation.
    let mut data = vec![0; limit.min(1 << 16)];
    let (mut available_in, mut offset_in) = (stream.len(), 0);
    let (mut offset_out, mut total) = (0, 0);
    loop {
        let mut available_out = data.len() - offset_out;
        let result = BrotliDecompressStream(
            &mut available_in,
            &mut offset_in,
            stream,
            &mut available_out,
            &mut offset_out,
            &mut data,
            &mut total,
            &mut state,
        );
        match result {
            BrotliResult::ResultSuccess => break,
            BrotliResult::NeedsMoreOutput if data.len() < limit => {
                let size = data.len().saturating_mul(2).clamp(1, limit);
                data.resize(size, 0);
            }
            BrotliResult::NeedsMoreOutput => raise!("found too large a table-keyed patch"),
            _ => raise!("found a malformed stream in the table-keyed patch"),
        }
    }
    if available_in > 0 {
        raise!("found data past the end of a stream in the table-keyed patch");
    }
    data.truncate(offset_out);
    Ok(data)
}

fn size(data: &[u8]) -> Result<u32> {
    match u32::try_from(data.len()) {
        Ok(value) => Ok(value),
        _ => raise!("found too large a table for the table-keyed patch"),
    }
}

// Return the logarithm of the size of the smallest window covering data of a given size, which
// avoids allocating more memory than needed.
fn window(size: usize) -> u32 {
    let mut window = 10;
    while window < 24 && (1 << window) - 16 < size {
        window += 1;
    }
    window
}
