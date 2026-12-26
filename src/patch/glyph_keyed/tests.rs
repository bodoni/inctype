use std::io::Cursor;

use truetype::Tag;

use super::{Patches, Table};
use crate::tape::Read;
use crate::value::Write;

macro_rules! ok(($result:expr) => ($result.unwrap()));

#[test]
fn patches() {
    let patches = Patches {
        glyph_count: 2,
        table_count: 2,
        glyph_ids: vec![2, 7],
        tags: vec![Tag(*b"glyf"), Tag(*b"gvar")],
        data: vec![
            b"abc".to_vec(),
            b"defg".to_vec(),
            b"".to_vec(),
            b"hi".to_vec(),
        ],
    };
    #[rustfmt::skip]
    let data: Vec<u8> = vec![
        0x00, 0x00, 0x00, 0x02, // glyphCount
        0x02, // tableCount
        0x00, 0x02, 0x00, 0x07, // glyphIds
        b'g', b'l', b'y', b'f', b'g', b'v', b'a', b'r', // tables
        0x00, 0x00, 0x00, 0x25, 0x00, 0x00, 0x00, 0x28, // glyphDataOffsets
        0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x2c, // glyphDataOffsets
        0x00, 0x00, 0x00, 0x2e, // glyphDataOffsets
        b'a', b'b', b'c', b'd', b'e', b'f', b'g', b'h', b'i', // glyphData
    ];
    assert_eq!(ok!(crate::walue::Write::to_bytes(&patches, false)), data);

    let mut tape = Cursor::new([&[0xff, 0xff], &*data].concat());
    ok!(tape.jump(2));
    let other = ok!(tape.take_given::<Patches, _>(false));
    assert_eq!(other.glyph_ids, patches.glyph_ids);
    assert_eq!(other.tags, patches.tags);
    assert_eq!(other.data, patches.data);
    assert_eq!(other.get(0, 1), Some(&b"defg"[..]));
    assert_eq!(other.get(1, 0), Some(&b""[..]));
    assert_eq!(other.get(1, 1), Some(&b"hi"[..]));
    assert_eq!(other.get(0, 2), None);
    assert_eq!(other.get(2, 0), None);

    // The identifiers of 24 bits.
    let mut other = patches.clone();
    other.glyph_ids = vec![2, 0x10000];
    assert!(crate::walue::Write::to_bytes(&other, false).is_err());
    let data = ok!(crate::walue::Write::to_bytes(&other, true));
    assert_eq!(data[5..11], [0x00, 0x00, 0x02, 0x01, 0x00, 0x00]);
    let other = ok!(Cursor::new(data).take_given::<Patches, _>(true));
    assert_eq!(other.glyph_ids, [2, 0x10000]);
    assert_eq!(other.data, patches.data);
}

#[test]
fn patches_malformed() {
    let patches = Patches {
        glyph_count: 2,
        table_count: 1,
        glyph_ids: vec![2, 7],
        tags: vec![Tag(*b"glyf")],
        data: vec![b"abc".to_vec(), b"defg".to_vec()],
    };
    let data = ok!(crate::walue::Write::to_bytes(&patches, false));
    assert!(
        Cursor::new(data.clone())
            .take_given::<Patches, _>(false)
            .is_ok(),
    );

    // The identifiers are not sorted.
    let mut other = data.clone();
    other[6] = 7;
    assert!(Cursor::new(other).take_given::<Patches, _>(false).is_err());
    let mut other = patches.clone();
    other.glyph_ids = vec![7, 7];
    assert!(crate::walue::Write::to_bytes(&other, false).is_err());

    // The tags are not sorted.
    let mut other = patches.clone();
    other.tags = vec![Tag(*b"gvar"), Tag(*b"glyf")];
    other.data.extend(patches.data.clone());
    assert!(crate::walue::Write::to_bytes(&other, false).is_err());

    // The offsets are not sorted.
    let mut other = data.clone();
    other[20] = 0;
    assert!(Cursor::new(other).take_given::<Patches, _>(false).is_err());

    // The data are incomplete.
    let mut other = data.clone();
    other.pop();
    assert!(Cursor::new(other).take_given::<Patches, _>(false).is_err());

    // The data do not match the glyphs and the tables.
    let mut other = patches.clone();
    other.data.pop();
    assert!(crate::walue::Write::to_bytes(&other, false).is_err());
}

#[test]
fn read() {
    let patches = Patches {
        glyph_count: 3,
        table_count: 1,
        glyph_ids: vec![1, 2, 0x10000],
        tags: vec![Tag(*b"CFF ")],
        data: vec![vec![1; 100], vec![], vec![2; 1000]],
    };
    let table = ok!(Table::from_patches([1, 2, 3, 4], &patches, Some(11)));
    assert!(table.flags.has_wide_glyph_ids());
    assert_eq!(table.max_uncompressed_size, 5 + 9 + 4 + 16 + 1100);
    assert!(table.stream.len() < 100);

    let data = ok!(table.to_bytes());
    assert_eq!(&data[..9], b"ifgk\0\0\0\0\x01");
    assert_eq!(
        data[9..25],
        [0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 4],
    );
    assert_eq!(data[25..29], [0, 0, 0x04, 0x6e]);

    let other = ok!(Cursor::new(data.clone()).take::<Table>());
    assert_eq!(other.compatibility_id, [1, 2, 3, 4]);
    assert_eq!(other.stream, table.stream);
    assert_eq!(ok!(other.to_bytes()), data);
    let other = ok!(other.patches());
    assert_eq!(other.glyph_ids, patches.glyph_ids);
    assert_eq!(other.tags, patches.tags);
    assert_eq!(other.data, patches.data);

    // The format is unknown.
    let mut other = data.clone();
    other[3] = b't';
    assert!(Cursor::new(other).take::<Table>().is_err());

    // The decompressed data are larger than stated.
    let mut other = ok!(Cursor::new(data.clone()).take::<Table>());
    other.max_uncompressed_size -= 1;
    assert!(other.patches().is_err());

    // The compressed data are incomplete.
    let mut other = ok!(Cursor::new(data.clone()).take::<Table>());
    other.stream.truncate(other.stream.len() / 2);
    assert!(other.patches().is_err());
}

#[test]
fn store() {
    // The sizes are around those where the blocks change.
    for size in [
        0,
        1,
        0x10000 - 25,
        0x10000 - 24,
        0x100000 - 24,
        0x1000000 - 24,
        0x1000000,
    ] {
        let patches = Patches {
            glyph_count: 1,
            table_count: 1,
            glyph_ids: vec![1],
            tags: vec![Tag(*b"glyf")],
            data: vec![(0..size).map(|value| (value % 251) as u8).collect()],
        };
        let table = ok!(Table::from_patches([1, 2, 3, 4], &patches, None));
        assert_eq!(table.max_uncompressed_size as usize, 5 + 2 + 4 + 8 + size);
        assert!(table.stream.len() > table.max_uncompressed_size as usize);
        assert!(table.stream.len() <= table.max_uncompressed_size as usize + 10);

        let other = ok!(Cursor::new(ok!(table.to_bytes())).take::<Table>());
        assert_eq!(ok!(other.patches()).data, patches.data);

        // The data are the same once compressed.
        if size < 0x100000 {
            let other = ok!(Table::from_patches([1, 2, 3, 4], &patches, Some(5)));
            assert!(other.stream.len() < table.stream.len() || size < 100);
            assert_eq!(
                ok!(ok!(table.compress(5)).to_bytes()),
                ok!(other.to_bytes())
            );
        }
    }
}
