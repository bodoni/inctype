#![allow(dead_code, unused_macros)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use incremental_font_transfer::patchmap::{
    FeatureSet, PatchMap as OtherPatchMap, SubsetDefinition,
};
use inctype::Definition;
use inctype::encoder::{Mode, Options};
use inctype::patch::Map;
use inctype::value::Write;
use opentype::Parser;
use opentype::postscript::compact1::FontSet;
use opentype::tables::GlyphVariations;
use read_fonts::FontRef;
use read_fonts::collections::IntSet;
use truetype::tables::glyph_data;
use truetype::tables::{CharacterMapping, FontHeader, GlyphMapping, MaximumProfile};
use truetype::tape::Read;
use truetype::{GlyphID, Tag};

macro_rules! ok(($result:expr) => ($result.unwrap()));

#[derive(Clone, Copy)]
pub enum Fixture {
    CrimsonText,
    Gingham,
    HindMysuru,
    KalniaGlaze,
    SourceSerifPro,
}

impl Fixture {
    pub fn path(&self) -> std::path::PathBuf {
        let file_name = match *self {
            Fixture::CrimsonText => "CrimsonText-Regular.ttf",
            Fixture::Gingham => "Gingham.ttf",
            Fixture::HindMysuru => "HindMysuru-Regular.ttf",
            Fixture::KalniaGlaze => "KalniaGlaze[wdth,wght].ttf",
            Fixture::SourceSerifPro => "SourceSerifPro-Regular.otf",
        };
        std::path::PathBuf::from("tests")
            .join("fixtures")
            .join(file_name)
    }

    pub fn data(&self) -> Vec<u8> {
        ok!(std::fs::read(self.path()))
    }
}

// Read a patch map using the client by placing it in a font.
pub fn read(table: &Map) -> OtherPatchMap {
    let mut tape = Cursor::new(vec![]);
    ok!(truetype::write(
        &mut tape,
        Tag([0, 1, 0, 0]),
        [
            (Tag(*b"IFT "), ok!(table.to_bytes())),
            (Tag(*b"head"), vec![0; 54]),
        ],
    ));
    let data = tape.into_inner();
    ok!(OtherPatchMap::new(&ok!(FontRef::new(&data))))
}

// Select the URLs of the entries matching a code point using the client.
pub fn select(table: &OtherPatchMap, code_point: u32) -> Vec<String> {
    select_code_points(table, &[code_point])
}

// Select the URLs of the entries matching code points using the client.
pub fn select_code_points(table: &OtherPatchMap, code_points: &[u32]) -> Vec<String> {
    select_subset(
        table,
        &Definition::from_code_points(code_points.iter().copied()),
    )
}

// Select the URLs of the entries matching a subset definition using the client.
pub fn select_subset(table: &OtherPatchMap, definition: &Definition) -> Vec<String> {
    let mut code_points = IntSet::<u32>::empty();
    code_points.extend(definition.code_points.iter().copied());
    let feature_tags = definition
        .feature_tags
        .iter()
        .map(|tag| read_fonts::types::Tag::new(&tag.0))
        .collect();
    let definition = SubsetDefinition::new(
        code_points,
        FeatureSet::Set(feature_tags),
        Default::default(),
    );
    let patches = ok!(table.intersecting_patches(&definition));
    patches
        .iter()
        .map(|patch| patch.url().as_str().to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

// Return the tables of a font in the order of appearance.
pub fn tables(data: &[u8]) -> Vec<(Tag, Vec<u8>)> {
    let font = ok!(opentype::Parser::read(&mut Cursor::new(data)));
    font.offsets
        .records
        .iter()
        .map(|record| {
            let range = record.offset as usize..(record.offset + record.size) as usize;
            (record.tag, data[range].to_vec())
        })
        .collect()
}

// Return the feature tags of the substitution table of a font.
#[allow(dead_code)]
pub fn feature_tags(data: &[u8]) -> std::collections::BTreeSet<Tag> {
    use opentype::tables::GlyphSubstitution;
    use truetype::tape::Read;

    tables(data)
        .into_iter()
        .find(|(tag, _)| tag == b"GSUB")
        .map(|(_, data)| {
            let table: GlyphSubstitution = ok!(std::io::Cursor::new(data).take());
            table
                .features()
                .headers
                .iter()
                .map(|header| header.tag)
                .collect()
        })
        .unwrap_or_default()
}

// The glyphs of a font as stored in the tables that glyph-keyed patches apply to.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Glyphs {
    pub glyf: Vec<Vec<u8>>,
    pub gvar: Vec<Vec<u8>>,
    pub cff: Option<Vec<Vec<u8>>>,
}

impl Glyphs {
    pub fn read(data: &[u8]) -> Self {
        let mut glyphs = Self::default();
        let head: FontHeader = ok!(Cursor::new(table(data, b"head")).take());
        let maxp: MaximumProfile = ok!(Cursor::new(table(data, b"maxp")).take());
        if let Some(loca) = get(data, b"loca") {
            let loca: GlyphMapping = ok!(Cursor::new(loca).take_given((&head, &maxp)));
            glyphs.glyf = ok!(glyph_data::split(table(data, b"glyf"), &loca))
                .into_iter()
                .map(<[u8]>::to_vec)
                .collect();
        }
        if let Some(gvar) = get(data, b"gvar") {
            let gvar: GlyphVariations = ok!(Cursor::new(gvar).take());
            glyphs.gvar = gvar.data;
        }
        if let Some(cff) = get(data, b"CFF ") {
            let set: FontSet = ok!(Cursor::new(cff).take());
            glyphs.cff = Some(set.character_strings[0].data.clone());
        }
        glyphs
    }
}

// Add a table to a font, replacing the one with the same tag, if present.
pub fn extend(data: &[u8], tag: &[u8; 4], table: Vec<u8>) -> Vec<u8> {
    let mut tables = tables(data);
    tables.retain(|(other, _)| other != tag);
    tables.push((Tag(*tag), table));
    let mut tape = Cursor::new(vec![]);
    ok!(truetype::write(&mut tape, Tag([0, 1, 0, 0]), tables));
    tape.into_inner()
}

// Return a table of a font, if present.
pub fn get<'l>(data: &'l [u8], tag: &[u8; 4]) -> Option<&'l [u8]> {
    let font = ok!(Parser::read(&mut Cursor::new(data)));
    font.offsets
        .records
        .iter()
        .find(|record| record.tag == Tag(*tag))
        .map(|record| &data[record.offset as usize..(record.offset + record.size) as usize])
}

// Return the number of glyphs of a font.
pub fn glyph_count(data: &[u8]) -> usize {
    take::<MaximumProfile>(data, b"maxp").glyph_count()
}

// Return the glyphs of the code points of a font.
pub fn mapping(data: &[u8]) -> BTreeMap<u32, GlyphID> {
    let table: CharacterMapping = take(data, b"cmap");
    ok!(ok!(table.select()).mapping::<u32>())
        .into_iter()
        .collect()
}

// Return options with the code points of a font split into a base and segments of a given size.
pub fn segment(data: &[u8], size: usize) -> Options {
    let cmap: CharacterMapping = ok!(Cursor::new(table(data, b"cmap")).take());
    let code_points = ok!(ok!(cmap.select()).mapping::<u32>())
        .into_keys()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let (base, rest) = code_points.split_at(size.min(code_points.len()));
    Options {
        mode: Mode::GlyphKeyed(Default::default()),
        base: Definition::from_code_points(base.iter().copied()),
        // The states are compared with subsets for exactly what is asked for.
        required: Default::default(),
        // The outlines are compared with the original ones as they are.
        flatten_subroutines: false,
        segments: rest
            .chunks(size)
            .map(|chunk| Definition::from_code_points(chunk.iter().copied()))
            .collect(),
        ..Default::default()
    }
}

// Return a table of a font.
pub fn table<'l>(data: &'l [u8], tag: &[u8; 4]) -> &'l [u8] {
    ok!(get(data, tag))
}

// Read a table of a font.
pub fn take<T: opentype::value::Read>(data: &[u8], tag: &[u8; 4]) -> T {
    ok!(T::read(&mut Cursor::new(table(data, tag))))
}
