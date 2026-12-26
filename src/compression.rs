//! The compression of the streams of patches.

use std::io::Write;

use crate::Result;

// Compress data with a dictionary, which is disregarded when empty, given a quality from 0 to 11
// and the logarithm of the size of the largest window.
pub fn compress(data: &[u8], dictionary: &[u8], quality: u32, limit: u32) -> Result<Vec<u8>> {
    use brotli::enc::backward_references::BrotliEncoderParams;

    if quality > 11 {
        raise!("found an unsupported quality of compression ({quality})");
    }
    let mut stream = vec![];
    if dictionary.is_empty() {
        // The window is kept within what the data need.
        let window = window(data.len(), limit);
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
    let window = window(dictionary.len() + data.len(), limit);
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

// Decompress a stream with a dictionary, which is disregarded when empty, failing when the data
// are larger than a limit, and tell how much follows the stream.
pub fn decompress(stream: &[u8], dictionary: &[u8], limit: usize) -> Result<(Vec<u8>, usize)> {
    use brotli::enc::StandardAlloc;
    use brotli::{BrotliDecompressStream, BrotliResult, BrotliState};

    let mut state = BrotliState::new(
        StandardAlloc::default(),
        StandardAlloc::default(),
        StandardAlloc::default(),
    );
    if !dictionary.is_empty() && !state.attach_dictionary(dictionary.to_vec().into()) {
        raise!("failed to make use of a dictionary");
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
            BrotliResult::NeedsMoreOutput => raise!("found a stream with more than it is to have"),
            _ => raise!("found a malformed stream"),
        }
    }
    data.truncate(offset_out);
    Ok((data, available_in))
}

// Store data as they are in a stream, which has [meta-blocks][1] that are not compressed. The
// bits go from the lowest one of each byte.
//
// [1]: https://www.rfc-editor.org/rfc/rfc7932#section-9.2
pub fn store(data: &[u8]) -> Vec<u8> {
    // The largest block that the format allows.
    const SIZE: usize = 1 << 24;

    let mut stream = Vec::with_capacity(data.len() + 5 * data.len().div_ceil(SIZE) + 1);
    // The window of 16 bits is given by one bit, which is zero, and the first block follows it
    // in the same byte.
    let mut shift = 1;
    for chunk in data.chunks(SIZE) {
        // A block is given by one bit telling that it is not the last one, the number of nibbles
        // of its size less four in two bits, the size less one, and one bit telling that it is
        // not compressed. The data start from the next whole byte.
        let size = chunk.len() as u64 - 1;
        let count = match size {
            0..=0xffff => 4,
            0x10000..=0xfffff => 5,
            _ => 6,
        };
        let header = ((count - 4) << 1 | size << 3 | 1 << (3 + 4 * count)) << shift;
        let length = (shift + 4 + 4 * count as usize).div_ceil(8);
        stream.extend_from_slice(&header.to_le_bytes()[..length]);
        stream.extend_from_slice(chunk);
        shift = 0;
    }
    // The end is given by one bit telling that the block is the last one and another one telling
    // that it is empty.
    stream.push(0b11 << shift);
    stream
}

// Return the logarithm of the size of the smallest window covering data of a given size up to a
// limit, which avoids allocating more memory than needed.
fn window(size: usize, limit: u32) -> u32 {
    let mut window = 10;
    while window < limit && (1 << window) - 16 < size {
        window += 1;
    }
    window
}
