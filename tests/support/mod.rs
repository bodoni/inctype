#![allow(dead_code, unused_macros)]

use std::collections::BTreeSet;
use std::io::Cursor;

use incremental_font_transfer::patchmap::{PatchMap as OtherPatchMap, SubsetDefinition};
use inctype::patch_map::PatchMap;
use inctype::value::Write;
use read_fonts::FontRef;
use read_fonts::collections::IntSet;
use truetype::Tag;

macro_rules! ok(($result:expr) => ($result.unwrap()));

#[derive(Clone, Copy)]
pub enum Fixture {
    Gingham,
    KalniaGlaze,
    SourceSerifPro,
}

impl Fixture {
    pub fn path(&self) -> std::path::PathBuf {
        let file_name = match *self {
            Fixture::Gingham => "Gingham.ttf",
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

/// Read a patch map using the client by placing it in a font.
pub fn read(table: &PatchMap) -> OtherPatchMap {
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

/// Select the URLs of the entries matching a code point using the client.
pub fn select(table: &OtherPatchMap, code_point: u32) -> Vec<String> {
    let mut code_points = IntSet::<u32>::empty();
    code_points.insert(code_point);
    let patches = ok!(table.intersecting_patches(&SubsetDefinition::codepoints(code_points)));
    patches
        .iter()
        .map(|patch| patch.url().as_str().to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}
