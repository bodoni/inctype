use std::io::Cursor;

use opentype::{Builder, Parser, Table};
use truetype::Tag;

use crate::Result;

// Read a font.
pub fn read(data: &[u8]) -> Result<Builder> {
    // The flavors that tell an incremental font compressed as WOFF2 from a usual one stand for
    // the usual versions, and the table directory is read as if it had those.
    let flavor = match data.get(..4) {
        Some(b"IFTT") => Some((*b"IFTT", [0, 1, 0, 0])),
        Some(b"IFTO") => Some((*b"IFTO", *b"OTTO")),
        _ => None,
    };
    let mut tape = Cursor::new(data);
    match flavor {
        Some((flavor, version)) => {
            let count = data
                .get(4..6)
                .map_or(0, |data| u16::from_be_bytes([data[0], data[1]]));
            let mut directory = data[..data.len().min(12 + 16 * count as usize)].to_vec();
            directory[..4].copy_from_slice(&version);
            let mut font = Parser::read(&mut Cursor::new(directory))?.builder(&mut tape)?;
            font.version = Tag(flavor);
            Ok(font)
        }
        _ => Builder::read(&mut tape),
    }
}

// Read a table that has to be present.
pub fn take<T>(font: &Builder) -> Result<T>
where
    T: Table + crate::value::Read,
{
    match font.take::<T>()? {
        Some(table) => Ok(table),
        _ => raise!("found no table ({:?})", T::tag()),
    }
}

// Read a table that has to be present given a parameter.
pub fn take_given<T, U>(font: &Builder, parameter: U) -> Result<T>
where
    T: Table + crate::walue::Read<U>,
{
    match font.take_given::<T, U>(parameter)? {
        Some(table) => Ok(table),
        _ => raise!("found no table ({:?})", T::tag()),
    }
}

// Write a font.
pub fn write(font: &Builder) -> Result<Vec<u8>> {
    let mut tape = Cursor::new(vec![]);
    font.build(&mut tape)?;
    Ok(tape.into_inner())
}
