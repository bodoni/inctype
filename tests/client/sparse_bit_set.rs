use std::collections::BTreeSet;

use inctype::sparse_bit_set::SparseBitSet;
use inctype::value::Write;
use random::Source;
use read_fonts::collections::IntSet;

#[test]
fn values() {
    let mut source = random::default(42);
    let mut next = |limit: u32| source.read::<u32>() % limit;
    for branch_factor in [2, 4, 8, 32] {
        for size in [0, 1, 2, 10, 100, 1000] {
            for limit in [1, 50, 5000, 0x110000, 0x200000] {
                let mut values = (0..size).map(|_| next(limit)).collect::<BTreeSet<_>>();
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
                let data = [&*ok!(table.to_bytes()), &[0xFF, 0xFF]].concat();
                for bias in [0, 1, 1000, 0x10FFFF] {
                    let (other, rest) = ok!(IntSet::<u32>::from_sparse_bit_set_bounded(
                        &data, bias, 0x10FFFF
                    ));
                    assert_eq!(rest, [0xFF, 0xFF]);
                    assert_eq!(
                        other.iter().collect::<BTreeSet<_>>(),
                        ok!(table.values(bias)),
                    );
                }
            }
        }
    }
}
