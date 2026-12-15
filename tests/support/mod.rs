#![allow(dead_code, unused_macros)]

use std::collections::BTreeSet;
use std::io::Cursor;

use incremental_font_transfer::patchmap::{
    FeatureSet, PatchMap as OtherPatchMap, SubsetDefinition,
};
use inctype::Definition;
use inctype::patch::Map;
use inctype::value::Write;
use read_fonts::FontRef;
use read_fonts::collections::IntSet;
use truetype::Tag;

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
    let font = ok!(opentype::Font::read(&mut Cursor::new(data)));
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
