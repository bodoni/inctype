use std::io::Cursor;

use truetype::Tag;

use super::{Flags, Patch, Table};
use crate::tape::Read;
use crate::value::Write;

macro_rules! ok(($result:expr) => ($result.unwrap()));

// Streams giving the new data with and without the current data as a dictionary.
//
// Reference:
// https://github.com/googlefonts/fontations/blob/47a301615fd95acf0da9fb7dbcd0ea7c7df36943/shared-brotli-patch-decoder/src/lib.rs
const CURRENT: &[u8] = b"abcdef\n";
const NEW: &[u8] = b"hijkabcdeflmnohijkabcdeflmno\n";
const DIFFERENCE: [u8; 23] = [
    0xa1, 0xe0, 0x00, 0xc0, 0x2f, 0x3a, 0x38, 0xf4, 0x01, 0xd1, 0xaf, 0x54, 0x84, 0x14, 0x71, 0x2a,
    0x80, 0x04, 0xa2, 0x1c, 0xd3, 0xdd, 0x07,
];
const REPLACEMENT: [u8; 26] = [
    0xa1, 0xe0, 0x00, 0xc0, 0x2f, 0x96, 0x1c, 0xf3, 0x03, 0xb1, 0xcf, 0x45, 0x95, 0x22, 0x4a, 0xc5,
    0x03, 0x21, 0xb2, 0x9a, 0x58, 0xd4, 0x7c, 0xf6, 0x1e, 0x00,
];

#[test]
fn apply() {
    let patch = |flags: u8, stream: &[u8], size: usize| Patch {
        tag: Tag(*b"tab1"),
        flags: Flags(flags),
        max_uncompressed_size: size as u32,
        stream: stream.to_vec(),
    };

    // The current table serves as a dictionary unless the table is replaced.
    let difference = patch(0, &DIFFERENCE, NEW.len());
    assert_eq!(ok!(difference.apply(Some(CURRENT))), Some(NEW.to_vec()));
    assert!(difference.apply(None).is_err());
    let replacement = patch(0b01, &REPLACEMENT, NEW.len());
    assert_eq!(ok!(replacement.apply(Some(CURRENT))), Some(NEW.to_vec()));
    assert_eq!(ok!(replacement.apply(None)), Some(NEW.to_vec()));

    // The removal takes precedence, and the stream is then ignored.
    assert_eq!(ok!(patch(0b10, &[], 0).apply(Some(CURRENT))), None);
    assert_eq!(ok!(patch(0b11, &[0xff], 0).apply(None)), None);

    // The data cannot be larger than stated, but they can be smaller.
    assert!(
        patch(0, &DIFFERENCE, NEW.len() - 1)
            .apply(Some(CURRENT))
            .is_err()
    );
    assert!(
        patch(0b01, &REPLACEMENT, NEW.len() - 1)
            .apply(None)
            .is_err()
    );
    assert_eq!(
        ok!(patch(0b01, &REPLACEMENT, NEW.len() + 100_000).apply(None)),
        Some(NEW.to_vec()),
    );

    // Nothing can follow the stream, and the stream cannot be cut short.
    let stream = [&REPLACEMENT[..], &[0]].concat();
    assert!(patch(0b01, &stream, NEW.len()).apply(None).is_err());
    assert!(
        patch(0b01, &REPLACEMENT[..20], NEW.len())
            .apply(None)
            .is_err()
    );
    assert!(patch(0b01, &[], 0).apply(None).is_err());
}

#[test]
fn create() {
    for quality in [0, 5, 11] {
        let patch = ok!(Patch::from_data(Tag(*b"tab1"), NEW, quality));
        assert!(patch.flags.is_replacement() && !patch.flags.is_removal());
        assert_eq!(patch.max_uncompressed_size as usize, NEW.len());
        assert_eq!(ok!(patch.apply(None)), Some(NEW.to_vec()));

        let patch = ok!(Patch::from_difference(Tag(*b"tab1"), CURRENT, NEW, quality));
        assert!(!patch.flags.is_replacement() && !patch.flags.is_removal());
        assert_eq!(ok!(patch.apply(Some(CURRENT))), Some(NEW.to_vec()));

        // An empty table cannot serve as a dictionary, and an empty one can be produced.
        let patch = ok!(Patch::from_difference(Tag(*b"tab1"), b"", NEW, quality));
        assert!(patch.flags.is_replacement());
        assert_eq!(ok!(patch.apply(Some(b""))), Some(NEW.to_vec()));
        let patch = ok!(Patch::from_difference(Tag(*b"tab1"), CURRENT, b"", quality));
        assert_eq!(ok!(patch.apply(Some(CURRENT))), Some(vec![]));
    }
    assert!(Patch::from_data(Tag(*b"tab1"), NEW, 12).is_err());
    assert!(Patch::from_difference(Tag(*b"tab1"), CURRENT, NEW, 12).is_err());

    // The dictionary pays off.
    let current = (0..20_000u32)
        .flat_map(|value| (value * value).to_be_bytes())
        .collect::<Vec<_>>();
    let mut new = current.clone();
    new.splice(40_000..40_010, *b"something else");
    let difference = ok!(Patch::from_difference(Tag(*b"tab1"), &current, &new, 9));
    let replacement = ok!(Patch::from_data(Tag(*b"tab1"), &new, 9));
    assert!(difference.stream.len() * 100 < replacement.stream.len());
    assert_eq!(ok!(difference.apply(Some(&current))), Some(new.clone()));
    assert_eq!(ok!(replacement.apply(None)), Some(new));
}

#[test]
fn tables() {
    let current: [(Tag, &[u8]); 4] = [
        (Tag(*b"tab1"), CURRENT),
        (Tag(*b"tab2"), b"same"),
        (Tag(*b"tab3"), b"gone"),
        (Tag(*b"tab4"), b""),
    ];
    let new: [(Tag, &[u8]); 4] = [
        (Tag(*b"tab5"), b"fresh"),
        (Tag(*b"tab4"), b"filled"),
        (Tag(*b"tab2"), b"same"),
        (Tag(*b"tab1"), NEW),
    ];
    let table = ok!(Table::from_tables([1, 2, 3, 4], current, new, 11));
    assert_eq!(table.compatibility_id, [1, 2, 3, 4]);
    assert_eq!(
        table
            .patches
            .iter()
            .map(|patch| (&patch.tag.0, patch.flags.0))
            .collect::<Vec<_>>(),
        [
            (b"tab5", 0b01),
            (b"tab4", 0b01),
            (b"tab1", 0b00),
            (b"tab3", 0b10)
        ],
    );
    assert_eq!(ok!(table.patches[0].apply(None)), Some(b"fresh".to_vec()));
    assert_eq!(
        ok!(table.patches[1].apply(Some(b""))),
        Some(b"filled".to_vec())
    );
    assert_eq!(
        ok!(table.patches[2].apply(Some(CURRENT))),
        Some(NEW.to_vec())
    );
    assert_eq!(ok!(table.patches[3].apply(Some(b"gone"))), None);
}

#[test]
fn table() {
    let table = Table::from_patches(
        [1, 2, 3, 4],
        vec![
            Patch {
                tag: Tag(*b"tab1"),
                flags: Flags(0),
                max_uncompressed_size: NEW.len() as u32,
                stream: DIFFERENCE.to_vec(),
            },
            Patch::from_removal(Tag(*b"tab2")),
            Patch {
                tag: Tag(*b"tab3"),
                flags: Flags(0b01),
                max_uncompressed_size: NEW.len() as u32,
                stream: REPLACEMENT.to_vec(),
            },
        ],
    );
    #[rustfmt::skip]
    let mut data: Vec<u8> = vec![
        b'i', b'f', b't', b'k', // format
        0x00, 0x00, 0x00, 0x00, // reserved
        0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, // compatibilityId
        0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x04, // compatibilityId
        0x00, 0x03, // patchesCount
        0x00, 0x00, 0x00, 0x2a, 0x00, 0x00, 0x00, 0x4a, // patches
        0x00, 0x00, 0x00, 0x53, 0x00, 0x00, 0x00, 0x76, // patches
        b't', b'a', b'b', b'1', 0x00, 0x00, 0x00, 0x00, 0x1d, // tag, flags, maxUncompressedLength
    ];
    data.extend(DIFFERENCE);
    data.extend([b't', b'a', b'b', b'2', 0x02, 0x00, 0x00, 0x00, 0x00]);
    data.extend([b't', b'a', b'b', b'3', 0x01, 0x00, 0x00, 0x00, 0x1d]);
    data.extend(REPLACEMENT);
    assert_eq!(ok!(table.to_bytes()), data);

    let mut tape = Cursor::new([&[0xff, 0xff], &*data].concat());
    ok!(tape.jump(2));
    let other = ok!(tape.take::<Table>());
    assert_eq!(other.compatibility_id, table.compatibility_id);
    assert_eq!(other.patch_count, 3);
    assert_eq!(other.offsets, [0x2a, 0x4a, 0x53, 0x76]);
    assert_eq!(other.patches.len(), 3);
    for (one, other) in other.patches.iter().zip(table.patches.iter()) {
        assert_eq!(one.tag, other.tag);
        assert_eq!(one.flags.0, other.flags.0);
        assert_eq!(one.max_uncompressed_size, other.max_uncompressed_size);
        assert_eq!(one.stream, other.stream);
    }

    // The format, the order of the offsets, and the extent of the streams are checked.
    let mut other = data.clone();
    other[3] = b'g';
    assert!(Cursor::new(other).take::<Table>().is_err());
    let mut other = data.clone();
    other[33] = 0x20;
    assert!(Cursor::new(other).take::<Table>().is_err());
    assert!(
        Cursor::new(&data[..data.len() - 1])
            .take::<Table>()
            .is_err()
    );
}
