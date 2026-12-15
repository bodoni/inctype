use std::io::Cursor;

use truetype::Tag;

use crate::font::Font;
use crate::patch::TableKeyed;
use crate::tape::Read;

macro_rules! ok(($result:expr) => ($result.unwrap()));

#[test]
fn create_patch() {
    let font = |header: &[u8], other: &[u8]| Font {
        version: Tag(*b"OTTO"),
        tables: vec![
            (Tag(*b"head"), header.to_vec()),
            (Tag(*b"name"), other.to_vec()),
        ],
    };
    let patches = |current: &Font, new: &Font| {
        let data = ok!(super::create_patch([0; 4], current, new, 11));
        let table: TableKeyed = ok!(Cursor::new(data).take());
        table
            .patches
            .iter()
            .map(|patch| (patch.tag, patch.flags.is_replacement()))
            .collect::<Vec<_>>()
    };
    let current = font(&[1; 54], &[2; 100]);

    // A font header is given whole, unlike the other tables.
    assert_eq!(
        patches(&current, &font(&[3; 54], &[4; 100])),
        [(Tag(*b"head"), true), (Tag(*b"name"), false)],
    );
    // A font header that stays the same is left out.
    assert_eq!(
        patches(&current, &font(&[1; 54], &[4; 100])),
        [(Tag(*b"name"), false)],
    );
}
