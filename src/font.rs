use std::io::Cursor;

use opentype::postscript::compact1::Index;
use opentype::tables::GlyphVariations;
use truetype::Tag;
use truetype::tables::glyph_data;
use truetype::tables::{FontHeader, GlyphMapping, MaximumProfile};
use truetype::tape::Read;

use crate::Result;
use crate::value::Write;

// The tables whose glyph data glyph-keyed patches replace, in the order of their tags, which is
// the order required in patches.
pub const GLYPH_TAGS: [&[u8; 4]; 3] = [b"CFF ", b"glyf", b"gvar"];

// A font given by its version and its tables in the order of appearance, with their original
// data.
pub struct Font {
    pub version: Tag,
    pub tables: Vec<(Tag, Vec<u8>)>,
}

impl Font {
    pub fn read(data: &[u8]) -> Result<Self> {
        // The flavors that tell an incremental font compressed as WOFF2 from a usual one stand
        // for the usual versions, and the table directory is read as if it had those.
        let flavor = match data.get(..4) {
            Some(b"IFTT") => Some((*b"IFTT", [0, 1, 0, 0])),
            Some(b"IFTO") => Some((*b"IFTO", *b"OTTO")),
            _ => None,
        };
        let mut tape = Cursor::new(data);
        let (version, font) = match flavor {
            Some((flavor, version)) => {
                let count = data
                    .get(4..6)
                    .map_or(0, |data| u16::from_be_bytes([data[0], data[1]]));
                let mut directory = data[..data.len().min(12 + 16 * count as usize)].to_vec();
                directory[..4].copy_from_slice(&version);
                (
                    Tag(flavor),
                    opentype::Font::read(&mut Cursor::new(directory))?,
                )
            }
            _ => {
                let font = opentype::Font::read(&mut tape)?;
                (Tag::from(font.offsets.version), font)
            }
        };
        let mut tables = Vec::with_capacity(font.offsets.records.len());
        for record in font.offsets.records.iter() {
            tape.jump(record.offset as u64)?;
            tables.push((record.tag, tape.take_bytes(record.size as usize)?));
        }
        Ok(Self { version, tables })
    }

    #[inline]
    pub fn get(&self, tag: &[u8; 4]) -> Option<&[u8]> {
        self.tables
            .iter()
            .find(|(other, _)| other == tag)
            .map(|(_, data)| data.as_slice())
    }

    #[inline]
    pub fn take<T: crate::value::Read>(&self, tag: &[u8; 4]) -> Result<Option<T>> {
        self.get(tag)
            .map(|data| Cursor::new(data).take())
            .transpose()
    }

    #[inline]
    pub fn take_given<T: crate::walue::Read<U>, U>(
        &self,
        tag: &[u8; 4],
        parameter: U,
    ) -> Result<Option<T>> {
        self.get(tag)
            .map(|data| Cursor::new(data).take_given(parameter))
            .transpose()
    }

    pub fn remove(&mut self, tag: &[u8; 4]) {
        self.tables.retain(|(other, _)| other != tag);
    }

    pub fn set(&mut self, tag: &[u8; 4], data: Vec<u8>) {
        match self.tables.iter_mut().find(|(other, _)| other == tag) {
            Some((_, value)) => *value = data,
            _ => self.tables.push((Tag(*tag), data)),
        }
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        let mut tape = Cursor::new(vec![]);
        truetype::write(
            &mut tape,
            self.version,
            self.tables.iter().map(|(tag, data)| (*tag, data)),
        )?;
        Ok(tape.into_inner())
    }

    pub fn font_header(&self) -> Result<FontHeader> {
        match self.take::<FontHeader>(b"head")? {
            Some(value) => Ok(value),
            _ => raise!("found no font header"),
        }
    }

    pub fn glyph_count(&self) -> Result<usize> {
        Ok(self.maximum_profile()?.glyph_count())
    }

    pub fn maximum_profile(&self) -> Result<MaximumProfile> {
        match self.take::<MaximumProfile>(b"maxp")? {
            Some(value) => Ok(value),
            _ => raise!("found no maximum profile"),
        }
    }

    // For CFF, the charstrings are expected to start at the given offset and to be the last
    // element of the table.
    pub fn get_glyphs(&self, tag: &[u8; 4], cff_offset: Option<u32>) -> Result<Vec<Vec<u8>>> {
        let data = self.require(tag)?;
        let glyphs = match tag {
            b"CFF " => charstrings(data, cff_offset)?.1.data,
            b"glyf" => {
                let head = self.font_header()?;
                let maxp = self.maximum_profile()?;
                let loca = match self.take_given::<GlyphMapping, _>(b"loca", (&head, &maxp))? {
                    Some(value) => value,
                    _ => raise!("found no glyph-to-location mapping"),
                };
                glyph_data::split(data, &loca)?
                    .into_iter()
                    .map(<[u8]>::to_vec)
                    .collect()
            }
            b"gvar" => Cursor::new(data).take::<GlyphVariations>()?.data,
            _ => raise!("found a table without glyph data ({:?})", Tag(*tag)),
        };
        if glyphs.len() != self.glyph_count()? {
            raise!(
                "found a table inconsistent with the maximum profile ({:?})",
                Tag(*tag),
            );
        }
        Ok(glyphs)
    }

    // The requirements are the same as for get_glyphs. For glyf, loca is replaced as well,
    // keeping its format.
    pub fn set_glyphs(
        &mut self,
        tag: &[u8; 4],
        cff_offset: Option<u32>,
        glyphs: Vec<Vec<u8>>,
    ) -> Result<()> {
        if glyphs.len() != self.glyph_count()? {
            raise!(
                "found glyph data inconsistent with the maximum profile ({:?})",
                Tag(*tag),
            );
        }
        match tag {
            b"CFF " => {
                let data = self.require(tag)?;
                let (offset, mut index) = charstrings(data, cff_offset)?;
                index.data = glyphs;
                let mut table = data[..offset].to_vec();
                table.extend(index.to_bytes()?);
                self.set(tag, table);
            }
            b"glyf" => {
                let (glyf, loca) = glyph_data::join(&self.font_header()?, glyphs)?;
                self.set(b"glyf", glyf);
                self.set(b"loca", loca.to_bytes()?);
            }
            b"gvar" => {
                let mut table = Cursor::new(self.require(tag)?).take::<GlyphVariations>()?;
                table.data = glyphs;
                self.set(tag, table.to_bytes()?);
            }
            _ => raise!("found a table without glyph data ({:?})", Tag(*tag)),
        }
        Ok(())
    }

    fn require(&self, tag: &[u8; 4]) -> Result<&[u8]> {
        match self.get(tag) {
            Some(data) => Ok(data),
            _ => raise!("found no table ({:?})", Tag(*tag)),
        }
    }
}

fn charstrings(data: &[u8], offset: Option<u32>) -> Result<(usize, Index)> {
    let offset = match offset {
        Some(offset) => offset as usize,
        _ => raise!("found no offset to the charstrings of the CFF table"),
    };
    if offset > data.len() {
        raise!("found a malformed offset to the charstrings of the CFF table");
    }
    let mut tape = Cursor::new(data);
    tape.jump(offset as u64)?;
    let index = tape.take::<Index>()?;
    // The charstrings are required to be the last element of the table.
    if tape.position() as usize != data.len() {
        raise!("found data after the charstrings in the CFF table");
    }
    Ok((offset, index))
}
