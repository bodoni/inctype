use std::io::Cursor;

use truetype::{Tag, u24};

use super::{Table, entry};
use crate::bit_set;
use crate::definition::Definition;
use crate::patch::Format;
use crate::tape::Read;
use crate::value::Write;

macro_rules! ok(($result:expr) => ($result.unwrap()));

#[test]
fn integers() {
    #[rustfmt::skip]
    let data: Vec<u8> = vec![
        0x02, // format
        0x00, 0x00, 0x00, // reserved
        0x01, // flags
        0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, // compatibilityId
        0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x04, // compatibilityId
        0x03, // defaultPatchFormat
        0x00, 0x00, 0x04, // entryCount
        0x00, 0x00, 0x00, 0x2d, // entries
        0x00, 0x00, 0x00, 0x00, // entryIdStringData
        0x00, 0x06, // urlTemplateLength
        0x04, b'f', b'o', b'o', b'/', 0x80, // urlTemplate
        0x00, 0x00, 0x12, 0x34, // cffCharStringsOffset

        0b0001_0000, // formatFlags
        0x0d, 0x03, 0x31, // codePoints

        0b0010_0101, // formatFlags
        0x01, // featureCount
        b'l', b'i', b'g', b'a', // featureTags
        0x00, 0x01, // designSpaceCount
        b'w', b'g', b'h', b't', // designSpaceSegments
        0x00, 0x64, 0x00, 0x00, 0x03, 0x84, 0x00, 0x00, // designSpaceSegments
        0x00, 0x00, 0x04, // entryIdDelta
        0x00, 0x41, // bias
        0x0d, 0x03, 0x31, // codePoints

        0b0100_1110, // formatFlags
        0x82, // childEntryMatchModeAndCount
        0x00, 0x00, 0x00, 0x00, 0x00, 0x01, // childEntryIndices
        0xff, 0xff, 0xf9, 0x00, 0x00, 0x14, // entryIdDelta
        0x01, // patchFormat

        0b0011_0000, // formatFlags
        0x01, 0x00, 0x00, // bias
        0x0e, 0x21, 0x11, 0x01, 0x04, 0x02, 0x08, // codePoints
    ];
    let mut tape = Cursor::new([&[0xff, 0xff], &*data].concat());
    ok!(tape.jump(2));
    let table = ok!(tape.take::<Table>());
    assert_eq!(tape.position() as usize, 2 + data.len());

    assert!(table.flags.has_cff_offset());
    assert!(!table.flags.has_cff2_offset());
    assert_eq!(table.compatibility_id, [1, 2, 3, 4]);
    assert_eq!(table.patch_format, Format::GlyphKeyed);
    assert_eq!(table.entry_count, u24(4));
    assert_eq!(table.template, [0x04, b'f', b'o', b'o', b'/', 0x80]);
    assert_eq!(table.cff_offset, Some(0x1234));
    assert_eq!(table.cff2_offset, None);
    assert_eq!(table.entries.len(), 4);
    assert!(table.string_data.is_empty());

    let entry = &table.entries[0];
    assert_eq!(entry.flags.bias_size(), 0);
    assert_eq!(entry.bias, 0);
    let code_points = ok!(ok!(entry.code_points.as_ref()).values(entry.bias));
    assert_eq!(code_points, (0..=17).collect());

    let entry = &table.entries[1];
    assert_eq!(entry.feature_tags, [Tag(*b"liga")]);
    assert_eq!(entry.design_space_segments.len(), 1);
    assert_eq!(entry.design_space_segments[0].tag, Tag(*b"wght"));
    assert_eq!(f32::from(entry.design_space_segments[0].start), 100.0);
    assert_eq!(f32::from(entry.design_space_segments[0].end), 900.0);
    assert_eq!(entry.id_deltas, [u24(4)]);
    assert_eq!(entry.flags.bias_size(), 2);
    let code_points = ok!(ok!(entry.code_points.as_ref()).values(entry.bias));
    assert_eq!(code_points, (65..=82).collect());

    let entry = &table.entries[2];
    assert!(entry.flags.is_ignored());
    assert!(entry.is_conjunctive());
    assert_eq!(entry.child_indices, [u24(0), u24(1)]);
    assert_eq!(entry.id_deltas, [u24(0xfffff9), u24(0x14)]);
    assert_eq!(entry.patch_format, Some(Format::TableKeyedFull));
    assert!(entry.code_points.is_none());

    let entry = &table.entries[3];
    assert!(!entry.flags.is_ignored());
    assert_eq!(entry.flags.bias_size(), 3);
    let code_points = ok!(ok!(entry.code_points.as_ref()).values(entry.bias));
    assert_eq!(code_points, [0x10002, 0x10021, 0x10143].into());

    assert_eq!(
        ok!(table.ids()),
        [
            vec![entry::ID::Integer(1)],
            vec![entry::ID::Integer(4)],
            vec![entry::ID::Integer(2), entry::ID::Integer(13)],
            vec![entry::ID::Integer(14)],
        ],
    );
    assert_eq!(
        ok!(table.urls()),
        [
            vec!["foo/04"],
            vec!["foo/0G"],
            vec!["foo/08", "foo/1K"],
            vec!["foo/1O"],
        ],
    );

    assert_eq!(ok!(table.to_bytes()), data);
}

#[test]
fn intersect() {
    // The entries are those of the table in the specification, with the ones that are referred
    // to as children placed first.
    let map = Table {
        entries: vec![
            entry::Record {
                flags: entry::Flags(0b0001_0000),
                code_points: Some(ok!(bit_set::Record::from_values([1, 2, 3], 4))),
                ..Default::default()
            },
            entry::Record {
                flags: entry::Flags(0b0001_0000),
                code_points: Some(ok!(bit_set::Record::from_values([4, 5, 6], 4))),
                ..Default::default()
            },
            entry::Record {
                flags: entry::Flags(0b0001_0010),
                child_mode_and_count: 0,
                child_indices: vec![u24(1)],
                code_points: Some(ok!(bit_set::Record::from_values([1, 2, 3], 4))),
                ..Default::default()
            },
            entry::Record {
                flags: entry::Flags(0b0000_0010),
                child_mode_and_count: 0b1000_0000,
                child_indices: vec![u24(0), u24(1)],
                ..Default::default()
            },
            entry::Record {
                flags: entry::Flags(0b0101_0000),
                code_points: Some(ok!(bit_set::Record::from_values([1, 2, 3], 4))),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mut definition = Definition::from_code_points([2]);
    assert_eq!(ok!(map.intersect(&definition)), [0]);
    definition.feature_tags.insert(Tag(*b"smcp"));
    assert_eq!(ok!(map.intersect(&definition)), [0]);
    // An entry with code points does not intersect a definition without any.
    let definition = Definition {
        feature_tags: [Tag(*b"smcp")].into_iter().collect(),
        ..Default::default()
    };
    assert!(ok!(map.intersect(&definition)).is_empty());
    let definition = Definition::from_code_points([5]);
    assert_eq!(ok!(map.intersect(&definition)), [1]);
    let definition = Definition::from_code_points([2, 6]);
    assert_eq!(ok!(map.intersect(&definition)), [0, 1, 2, 3]);
    let definition = Definition::from_code_points([7]);
    assert!(ok!(map.intersect(&definition)).is_empty());
}

#[test]
fn malformed() {
    #[rustfmt::skip]
    let data: Vec<u8> = vec![
        0x02, // format
        0x00, 0x00, 0x00, // reserved
        0x00, // flags
        0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, // compatibilityId
        0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x04, // compatibilityId
        0x03, // defaultPatchFormat
        0x00, 0x00, 0x01, // entryCount
        0x00, 0x00, 0x00, 0x24, // entries
        0x00, 0x00, 0x00, 0x00, // entryIdStringData
        0x00, 0x01, // urlTemplateLength
        0x80, // urlTemplate

        0b0000_0100, // formatFlags
        0x00, 0x00, 0x00, // entryIdDelta
    ];
    let table = ok!(Cursor::new(data.clone()).take::<Table>());
    assert_eq!(ok!(table.ids()), [vec![entry::ID::Integer(1)]]);

    // The format is unknown.
    let mut other = data.clone();
    other[0] = 1;
    assert!(Cursor::new(other).take::<Table>().is_err());

    // The default patch format is unknown.
    let mut other = data.clone();
    other[21] = 4;
    assert!(Cursor::new(other).take::<Table>().is_err());

    // The identifier is negative.
    let mut other = data.clone();
    other[37..40].copy_from_slice(&[0xff, 0xff, 0xfc]);
    let table = ok!(Cursor::new(other).take::<Table>());
    assert!(table.ids().is_err());

    // The child refers to itself.
    let mut other = data.clone();
    other.truncate(36);
    other.extend([0b0000_0010, 0x01, 0x00, 0x00, 0x00]);
    assert!(Cursor::new(other).take::<Table>().is_err());

    // The design-space segment ends before it starts.
    let mut other = data.clone();
    other.truncate(36);
    other.extend([0b0000_0001, 0x00, 0x00, 0x01]);
    other.extend(*b"wght");
    other.extend([0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00]);
    assert!(Cursor::new(other).take::<Table>().is_err());

    // The entry is incomplete.
    let mut other = data.clone();
    other.truncate(38);
    assert!(Cursor::new(other).take::<Table>().is_err());
}

#[test]
fn strings() {
    #[rustfmt::skip]
    let data: Vec<u8> = vec![
        0x02, // format
        0x00, 0x00, 0x00, // reserved
        0x00, // flags
        0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, // compatibilityId
        0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x04, // compatibilityId
        0x01, // defaultPatchFormat
        0x00, 0x00, 0x04, // entryCount
        0x00, 0x00, 0x00, 0x24, // entries
        0x00, 0x00, 0x00, 0x31, // entryIdStringData
        0x00, 0x01, // urlTemplateLength
        0x80, // urlTemplate

        0b0000_0000, // formatFlags

        0b0000_0100, // formatFlags
        0x00, 0x00, 0x03, // entryIdStringLength

        0b0000_0000, // formatFlags

        0b0000_0100, // formatFlags
        0x80, 0x00, 0x01, 0x00, 0x00, 0x02, // entryIdStringLength

        b'a', b'b', b'c', b'd', b'e', b'f', // entryIdStringData
    ];
    let table = ok!(Cursor::new(data.clone()).take::<Table>());
    assert_eq!(table.patch_format, Format::TableKeyedFull);
    assert_eq!(table.entries.len(), 4);
    assert_eq!(table.entries[1].id_string_sizes, [u24(3)]);
    assert_eq!(table.entries[3].id_string_sizes, [u24(0x800001), u24(2)]);
    assert_eq!(table.string_data, b"abcdef");
    assert_eq!(
        ok!(table.ids()),
        [
            vec![entry::ID::String(b"".to_vec())],
            vec![entry::ID::String(b"abc".to_vec())],
            vec![entry::ID::String(b"abc".to_vec())],
            vec![
                entry::ID::String(b"d".to_vec()),
                entry::ID::String(b"ef".to_vec()),
            ],
        ],
    );
    assert_eq!(
        ok!(table.urls()),
        [vec![""], vec!["C5H66"], vec!["C5H66"], vec!["CG", "CLJ0"]],
    );
    assert_eq!(ok!(table.to_bytes()), data);

    // The string data are incomplete.
    let mut other = data.clone();
    other.pop();
    assert!(Cursor::new(other).take::<Table>().is_err());
}
