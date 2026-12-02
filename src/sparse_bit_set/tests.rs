use std::collections::BTreeSet;
use std::io::Cursor;

use random::Source;

use super::SparseBitSet;
use crate::tape::Read;
use crate::value::Write;

macro_rules! ok(($result:expr) => ($result.unwrap()));

// The examples are from the specification.
const EXAMPLES: &[(&[u32], u32, &[u8])] = &[
    (
        &[2, 33, 323],
        8,
        &[0x0E, 0x21, 0x11, 0x01, 0x04, 0x02, 0x08],
    ),
    (&[], 2, &[0x00]),
    (
        &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17],
        4,
        &[0x0D, 0x03, 0x31],
    ),
];

#[test]
fn from_values() {
    for (values, branch_factor, data) in EXAMPLES.iter().copied() {
        let table = ok!(SparseBitSet::from_values(
            values.iter().copied(),
            branch_factor
        ));
        assert_eq!(ok!(table.to_bytes()), data);
    }

    assert!(SparseBitSet::from_values([1], 16).is_err());
    assert!(SparseBitSet::from_values([0x7FFF_FFFF], 2).is_ok());
    assert!(SparseBitSet::from_values([0x8000_0000], 2).is_err());

    let mut source = random::default(42);
    for branch_factor in [2, 4, 8, 32] {
        for size in [1, 2, 10, 100, 1000] {
            for limit in [1, 50, 5000, 0x110000] {
                let mut values = (0..size)
                    .map(|_| source.read::<u32>() % limit)
                    .collect::<BTreeSet<_>>();
                // Add a run to have subtrees that are filled completely.
                values.extend(
                    (0..size)
                        .map(|i| limit / 2 + i)
                        .filter(|value| *value < limit),
                );
                let table = ok!(SparseBitSet::from_values(
                    values.iter().copied(),
                    branch_factor
                ));
                assert_eq!(table.branch_factor(), branch_factor);
                assert_eq!(ok!(table.values(0)), values);

                let mut data = ok!(table.to_bytes());
                let size = data.len();
                data.push(0xFF);
                let mut tape = Cursor::new(data);
                let other = ok!(tape.take::<SparseBitSet>());
                assert_eq!(tape.position() as usize, size);
                assert_eq!(other.header, table.header);
                assert_eq!(other.data, table.data);
            }
        }
    }
}

#[test]
fn read() {
    for (_, branch_factor, data) in EXAMPLES.iter().copied() {
        let mut tape = Cursor::new([data, &[0xFF, 0xFF]].concat());
        let table = ok!(tape.take::<SparseBitSet>());
        assert_eq!(tape.position() as usize, data.len());
        assert_eq!(table.branch_factor(), branch_factor);
        assert_eq!(table.header, data[0]);
        assert_eq!(table.data, &data[1..]);
    }

    // The data are incomplete.
    assert!(
        Cursor::new(vec![0x0E, 0x21, 0x11, 0x01, 0x04, 0x02])
            .take::<SparseBitSet>()
            .is_err()
    );
    // The height is larger than what is allowed for the branch factor.
    assert!(
        Cursor::new(vec![0b0010_0011, 0, 0, 0, 0])
            .take::<SparseBitSet>()
            .is_err()
    );
    assert!(
        Cursor::new(vec![0b0001_1111, 0, 0, 0, 0])
            .take::<SparseBitSet>()
            .is_ok()
    );
}

#[test]
fn values() {
    for (values, _, data) in EXAMPLES.iter().copied() {
        let table = ok!(Cursor::new(data).take::<SparseBitSet>());
        assert_eq!(ok!(table.values(0)), values.iter().copied().collect());
        assert_eq!(
            ok!(table.values(100)),
            values.iter().map(|value| value + 100).collect(),
        );
    }

    // The values that are larger than the largest code point are ignored.
    let table = ok!(SparseBitSet::from_values([0, 0x10FFFF, 0x110000], 4));
    assert_eq!(ok!(table.values(0)), [0, 0x10FFFF].into());
    assert_eq!(ok!(table.values(1)), [1].into());
    let table = SparseBitSet {
        header: 0b0001_1111,
        data: vec![0, 0, 0, 0],
    };
    let values = ok!(table.values(0x10FFF0));
    assert_eq!(values.len(), 16);
    assert_eq!(values.first(), Some(&0x10FFF0));
    assert_eq!(values.last(), Some(&0x10FFFF));

    // The data are incomplete.
    let table = SparseBitSet {
        header: 0x0E,
        data: vec![0x21, 0x11, 0x01, 0x04, 0x02],
    };
    assert!(table.values(0).is_err());
}
