//! Helpers for fonts.

use std::io::Cursor;

use opentype::Font;
use truetype::Tag;
use truetype::tape::Read;

use crate::Result;

/// The tables of a font in the order of appearance, with their original data.
pub struct Tables(pub Vec<(Tag, Vec<u8>)>);

impl Tables {
    /// Read the tables.
    pub fn read(data: &[u8]) -> Result<(Tag, Self)> {
        let mut tape = Cursor::new(data);
        let font = Font::read(&mut tape)?;
        let mut tables = Vec::with_capacity(font.offsets.records.len());
        for record in font.offsets.records.iter() {
            tape.jump(record.offset as u64)?;
            tables.push((record.tag, tape.take_bytes(record.size as usize)?));
        }
        Ok((Tag::from(font.offsets.header.version), Self(tables)))
    }

    /// Return the data of a table.
    #[inline]
    pub fn get(&self, tag: &[u8; 4]) -> Option<&[u8]> {
        self.0
            .iter()
            .find(|(other, _)| other == tag)
            .map(|(_, data)| data.as_slice())
    }

    /// Parse a table.
    #[inline]
    pub fn take<T: crate::value::Read>(&self, tag: &[u8; 4]) -> Result<Option<T>> {
        self.get(tag)
            .map(|data| Cursor::new(data).take())
            .transpose()
    }

    /// Parse a table given a parameter.
    #[inline]
    pub fn take_given<'l, T: crate::walue::Read<'l>>(
        &self,
        tag: &[u8; 4],
        parameter: T::Parameter,
    ) -> Result<Option<T>> {
        self.get(tag)
            .map(|data| Cursor::new(data).take_given(parameter))
            .transpose()
    }

    /// Replace the data of a table.
    pub fn set(&mut self, tag: &[u8; 4], data: Vec<u8>) {
        match self.0.iter_mut().find(|(other, _)| other == tag) {
            Some((_, value)) => *value = data,
            _ => self.0.push((Tag(*tag), data)),
        }
    }

    /// Write the tables as a font.
    pub fn write(&self, version: Tag) -> Result<Vec<u8>> {
        let mut tape = Cursor::new(vec![]);
        truetype::write(
            &mut tape,
            version,
            self.0.iter().map(|(tag, data)| (*tag, data)),
        )?;
        Ok(tape.into_inner())
    }
}
