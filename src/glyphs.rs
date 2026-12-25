//! The glyph data of the tables that glyph-keyed patches replace.

use std::io::Cursor;

use opentype::Builder;
use opentype::postscript::compact1::Index;
use opentype::tables::GlyphVariations;
use truetype::Tag;
use truetype::tables::glyph_data;
use truetype::tables::{FontHeader, GlyphMapping, MaximumProfile};
use truetype::tape::Read;

use crate::Result;
use crate::builder;
use crate::value::Write;

// The tables in the order of their tags, which is the order required in patches.
pub const TAGS: [&[u8; 4]; 3] = [b"CFF ", b"glyf", b"gvar"];

// Read the data of the glyphs of a table. For CFF, the character strings are expected to start
// at the given offset and to be the last element of the table.
pub fn get(font: &Builder, tag: &[u8; 4], cff_offset: Option<u32>) -> Result<Vec<Vec<u8>>> {
    let data = read_table_data(font, tag)?;
    let glyphs = match tag {
        b"CFF " => read_character_strings(data, cff_offset)?.1.data,
        b"glyf" => {
            let head = builder::take::<FontHeader>(font)?;
            let maxp = builder::take::<MaximumProfile>(font)?;
            let loca = builder::take_given::<GlyphMapping, _>(font, (&head, &maxp))?;
            glyph_data::split(data, &loca)?
                .into_iter()
                .map(<[u8]>::to_vec)
                .collect()
        }
        b"gvar" => Cursor::new(data).take::<GlyphVariations>()?.data,
        _ => raise!("found a table without glyph data ({:?})", Tag(*tag)),
    };
    if glyphs.len() != builder::take::<MaximumProfile>(font)?.glyph_count() {
        raise!(
            "found a table inconsistent with the maximum profile ({:?})",
            Tag(*tag),
        );
    }
    Ok(glyphs)
}

// Write the data of the glyphs of a table. The requirements are the same as for reading. For
// glyf, loca is replaced as well, keeping its format, and the table is never left empty.
pub fn set(
    font: &mut Builder,
    tag: &[u8; 4],
    cff_offset: Option<u32>,
    glyphs: Vec<Vec<u8>>,
) -> Result<()> {
    if glyphs.len() != builder::take::<MaximumProfile>(font)?.glyph_count() {
        raise!(
            "found glyph data inconsistent with the maximum profile ({:?})",
            Tag(*tag),
        );
    }
    match tag {
        b"CFF " => {
            let data = read_table_data(font, tag)?;
            let (offset, mut index) = read_character_strings(data, cff_offset)?;
            index.data = glyphs;
            let mut table = data[..offset].to_vec();
            table.extend(index.to_bytes()?);
            font.insert(tag, table);
        }
        b"glyf" => {
            let (mut glyf, loca) = glyph_data::join(&builder::take::<FontHeader>(font)?, glyphs)?;
            // The glyphs may all be empty, and a table with nothing in it is an error to those
            // who check fonts before making use of them, such as browsers. A byte that no glyph
            // has is enough for it not to be so.
            if glyf.is_empty() {
                glyf.push(0);
            }
            font.insert(b"glyf", glyf);
            font.set(&loca)?;
        }
        b"gvar" => {
            let mut table = Cursor::new(read_table_data(font, tag)?).take::<GlyphVariations>()?;
            table.data = glyphs;
            font.insert(tag, table.to_bytes()?);
        }
        _ => raise!("found a table without glyph data ({:?})", Tag(*tag)),
    }
    Ok(())
}

fn read_character_strings(data: &[u8], offset: Option<u32>) -> Result<(usize, Index)> {
    let offset = match offset {
        Some(offset) => offset as usize,
        _ => raise!("found no offset to the character strings of the CFF table"),
    };
    if offset > data.len() {
        raise!("found a malformed offset to the character strings of the CFF table");
    }
    let mut tape = Cursor::new(data);
    tape.jump(offset as u64)?;
    let index = tape.take::<Index>()?;
    // The character strings are required to be the last element of the table.
    if tape.position() as usize != data.len() {
        raise!("found data after the character strings in the CFF table");
    }
    Ok((offset, index))
}

fn read_table_data<'l>(font: &'l Builder, tag: &[u8; 4]) -> Result<&'l [u8]> {
    match font.get(tag) {
        Some(data) => Ok(data),
        _ => raise!("found no table ({:?})", Tag(*tag)),
    }
}
