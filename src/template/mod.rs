//! The [URL template][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#url-templates

#[cfg(test)]
mod tests;

use data_encoding::{BASE32HEX_NOPAD, BASE64URL};

use crate::Result;
use crate::patch::map::entry;

/// A URL template.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Record {
    pub operations: Vec<Operation>,
}

/// An operation of a URL template.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Operation {
    /// Insert a literal.
    Literal(String),
    /// Insert the identifier in base32hex without padding.
    ID32,
    /// Insert the last character of the identifier in base32hex.
    Digit1,
    /// Insert the second-to-last character of the identifier in base32hex.
    Digit2,
    /// Insert the third-to-last character of the identifier in base32hex.
    Digit3,
    /// Insert the fourth-to-last character of the identifier in base32hex.
    Digit4,
    /// Insert the identifier in base64url.
    ID64,
}

impl Record {
    /// Create an instance given the encoded form.
    pub fn from_bytes(mut data: &[u8]) -> Result<Self> {
        let mut operations = vec![];
        while let Some((code, other)) = data.split_first() {
            data = other;
            operations.push(match *code {
                0 => raise!("found a malformed URL template"),
                1..=127 => {
                    let count = *code as usize;
                    if count > data.len() {
                        raise!("found a malformed URL template");
                    }
                    let (literal, other) = data.split_at(count);
                    data = other;
                    match std::str::from_utf8(literal) {
                        Ok(literal) => Operation::Literal(literal.into()),
                        _ => raise!("found a malformed URL template"),
                    }
                }
                128 => Operation::ID32,
                129 => Operation::Digit1,
                130 => Operation::Digit2,
                131 => Operation::Digit3,
                132 => Operation::Digit4,
                133 => Operation::ID64,
                code => raise!("found an unknown operation in the URL template ({code})"),
            });
        }
        Ok(Self { operations })
    }

    /// Expand the template given an entry identifier.
    ///
    /// The characters that the identifier is too short to have are replaced with underscores.
    pub fn expand(&self, id: &entry::ID) -> String {
        let data = match id {
            entry::ID::Integer(value) => {
                let data = value.to_be_bytes();
                let count = data.iter().take(3).take_while(|value| **value == 0).count();
                data[count..].to_vec()
            }
            entry::ID::String(value) => value.clone(),
        };
        let id32 = BASE32HEX_NOPAD.encode(&data);
        let digit = |index: usize| id32.chars().rev().nth(index).unwrap_or('_');
        let mut value = String::new();
        for operation in self.operations.iter() {
            match operation {
                Operation::Literal(literal) => value.push_str(literal),
                Operation::ID32 => value.push_str(&id32),
                Operation::Digit1 => value.push(digit(0)),
                Operation::Digit2 => value.push(digit(1)),
                Operation::Digit3 => value.push(digit(2)),
                Operation::Digit4 => value.push(digit(3)),
                Operation::ID64 => value.push_str(&BASE64URL.encode(&data).replace('=', "%3D")),
            }
        }
        value
    }
}

impl FromIterator<Operation> for Record {
    #[inline]
    fn from_iter<T: IntoIterator<Item = Operation>>(operations: T) -> Self {
        Self {
            operations: operations.into_iter().collect(),
        }
    }
}

impl crate::walue::Read<'static> for Record {
    type Parameter = usize;

    #[inline]
    fn read<T: crate::tape::Read>(tape: &mut T, size: usize) -> Result<Self> {
        Self::from_bytes(&tape.take_bytes(size)?)
    }
}

impl crate::value::Write for Record {
    fn write<T: crate::tape::Write>(&self, tape: &mut T) -> Result<()> {
        for operation in self.operations.iter() {
            tape.give(operation)?;
        }
        Ok(())
    }
}

impl crate::value::Write for Operation {
    /// Write the operation.
    ///
    /// A literal that is longer than what a single operation can hold is written as several
    /// ones, and an empty literal is skipped.
    fn write<T: crate::tape::Write>(&self, tape: &mut T) -> Result<()> {
        match self {
            Self::Literal(literal) => {
                let mut rest = literal.as_str();
                while !rest.is_empty() {
                    let mut count = rest.len().min(127);
                    while !rest.is_char_boundary(count) {
                        count -= 1;
                    }
                    let (chunk, other) = rest.split_at(count);
                    tape.give(&(count as u8))?;
                    tape.give_bytes(chunk.as_bytes())?;
                    rest = other;
                }
                Ok(())
            }
            Self::ID32 => tape.give(&128u8),
            Self::Digit1 => tape.give(&129u8),
            Self::Digit2 => tape.give(&130u8),
            Self::Digit3 => tape.give(&131u8),
            Self::Digit4 => tape.give(&132u8),
            Self::ID64 => tape.give(&133u8),
        }
    }
}

/// Expand a URL template in the encoded form given an entry identifier.
#[inline]
pub fn expand(template: &[u8], id: &entry::ID) -> Result<String> {
    Ok(Record::from_bytes(template)?.expand(id))
}
