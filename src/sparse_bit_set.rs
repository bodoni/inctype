//! The [sparse bit set][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#sparse-bit-set-decoding

use std::collections::{BTreeSet, VecDeque};

use crate::Result;

table! {
    @define
    /// A sparse bit set.
    pub SparseBitSet { // Sparse Bit Set
        header (u8     ), // header
        data   (Vec<u8>), // treeData
    }
}

const BRANCH_FACTORS: [u32; 4] = [2, 4, 8, 32];
const MAXIMUM_HEIGHTS: [u32; 4] = [31, 16, 11, 7];
const MAXIMUM_VALUE: u64 = 0x10FFFF;

impl SparseBitSet {
    /// Create an instance given values and a branch factor.
    pub fn new<T: IntoIterator<Item = u32>>(values: T, branch_factor: u32) -> Result<Self> {
        let index = match BRANCH_FACTORS
            .iter()
            .position(|value| *value == branch_factor)
        {
            Some(index) => index,
            _ => raise!("found an unknown branch factor of the sparse bit set ({branch_factor})"),
        };
        let values = values
            .into_iter()
            .map(u64::from)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let factor = branch_factor as u64;
        let mut height = 0;
        if let Some(value) = values.last() {
            height = 1;
            while factor.pow(height) <= *value {
                height += 1;
            }
        }
        if height > MAXIMUM_HEIGHTS[index] {
            raise!("found too large a value for the sparse bit set");
        }
        let mut data = vec![];
        let mut buffer: u64 = 0;
        let mut bit_count = 0;
        let mut give = |node: u64| {
            buffer |= node << bit_count;
            bit_count += branch_factor;
            while bit_count >= 8 {
                data.push(buffer as u8);
                buffer >>= 8;
                bit_count -= 8;
            }
        };
        let mut queue = VecDeque::new();
        if height > 0 {
            queue.push_back((0, 1, 0, values.len()));
        }
        while let Some((start, depth, mut first, last)) = queue.pop_front() {
            if (last - first) as u64 == factor.pow(height - depth + 1) {
                give(0);
                continue;
            }
            let size = factor.pow(height - depth);
            let mut node = 0;
            for i in 0..factor {
                let end = start + (i + 1) * size;
                let middle = first + values[first..last].partition_point(|value| *value < end);
                if middle > first {
                    node |= 1 << i;
                    if depth < height {
                        queue.push_back((start + i * size, depth + 1, first, middle));
                    }
                }
                first = middle;
            }
            give(node);
        }
        if bit_count > 0 {
            data.push(buffer as u8);
        }
        Ok(Self {
            header: index as u8 | (height as u8) << 2,
            data,
        })
    }

    /// Return the branch factor.
    #[inline]
    pub fn branch_factor(&self) -> u32 {
        BRANCH_FACTORS[(self.header & 0b11) as usize]
    }

    /// Return the height.
    #[inline]
    pub fn height(&self) -> u32 {
        // The specification does not say what to do when the reserved bit is set. It is ignored
        // here, as it is in the reference implementation, w3c/ift-encoder.
        //
        // TODO: Revisit once the specification assigns a meaning to the bit.
        ((self.header >> 2) & 0b1_1111) as u32
    }

    /// Return the values.
    ///
    /// The bias is added to each value, and the values that are larger than the largest code point
    /// are ignored.
    pub fn values(&self, bias: u32) -> Result<BTreeSet<u32>> {
        let (branch_factor, height) = (self.branch_factor(), self.height());
        let factor = branch_factor as u64;
        let bias = bias as u64;
        let mut values = BTreeSet::new();
        let mut position = 0;
        let mut queue = VecDeque::new();
        if height > 0 {
            queue.push_back((0, 1));
        }
        while let Some((start, depth)) = queue.pop_front() {
            if position + branch_factor as usize > 8 * self.data.len() {
                raise!("found a malformed sparse bit set");
            }
            let mut node: u64 = 0;
            for i in 0..branch_factor as usize {
                let bit = (self.data[(position + i) / 8] >> ((position + i) % 8)) & 1;
                node |= (bit as u64) << i;
            }
            position += branch_factor as usize;
            if node == 0 {
                // The specification prescribes going to the step that empties the set at this
                // point, which is taken to be a mistake, as it contradicts the examples given
                // there. The values larger than the largest code point are ignored as
                // prescribed, whereas the reference implementation, w3c/ift-encoder, keeps them.
                //
                // TODO: Report the mistake, and check that it is corrected as assumed here.
                let first = start + bias;
                let last = (first + factor.pow(height - depth + 1) - 1).min(MAXIMUM_VALUE);
                values.extend((first..=last).map(|value| value as u32));
                continue;
            }
            let size = factor.pow(height - depth);
            for i in (0..factor).filter(|i| node >> i & 1 == 1) {
                if depth < height {
                    queue.push_back((start + i * size, depth + 1));
                } else if start + bias + i <= MAXIMUM_VALUE {
                    values.insert((start + bias + i) as u32);
                }
            }
        }
        Ok(values)
    }
}

impl crate::value::Read for SparseBitSet {
    fn read<T: crate::tape::Read>(tape: &mut T) -> Result<Self> {
        let mut table = Self {
            header: tape.take()?,
            data: vec![],
        };
        let (branch_factor, height) = (table.branch_factor(), table.height());
        if height > MAXIMUM_HEIGHTS[(table.header & 0b11) as usize] {
            raise!("found a malformed sparse bit set");
        }
        // The size of the data is not known in advance. Each node that is not zero has as many
        // children as it has bits set, which gives the number of nodes at the next level.
        let mut buffer: u64 = 0;
        let mut bit_count = 0;
        let mut node_count: u64 = if height > 0 { 1 } else { 0 };
        for _ in 0..height {
            let mut next_count = 0;
            for _ in 0..node_count {
                while bit_count < branch_factor {
                    let value = tape.take::<u8>()?;
                    table.data.push(value);
                    buffer |= (value as u64) << bit_count;
                    bit_count += 8;
                }
                let node = buffer & ((1 << branch_factor) - 1);
                buffer >>= branch_factor;
                bit_count -= branch_factor;
                next_count += node.count_ones() as u64;
            }
            node_count = next_count;
        }
        Ok(table)
    }
}

impl crate::value::Write for SparseBitSet {
    fn write<T: crate::tape::Write>(&self, tape: &mut T) -> Result<()> {
        tape.give(&self.header)?;
        tape.give_bytes(&self.data)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::io::Cursor;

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
    fn new() {
        for (values, branch_factor, data) in EXAMPLES.iter().copied() {
            let table = ok!(SparseBitSet::new(values.iter().copied(), branch_factor));
            assert_eq!(ok!(table.to_bytes()), data);
        }

        assert!(SparseBitSet::new([1], 16).is_err());
        assert!(SparseBitSet::new([0x7FFF_FFFF], 2).is_ok());
        assert!(SparseBitSet::new([0x8000_0000], 2).is_err());

        let mut state: u32 = 1;
        let mut next = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state >> 8
        };
        for branch_factor in [2, 4, 8, 32] {
            for size in [1, 2, 10, 100, 1000] {
                for limit in [1, 50, 5000, 0x110000] {
                    let mut values = (0..size).map(|_| next() % limit).collect::<BTreeSet<_>>();
                    // Add a run to have subtrees that are filled completely.
                    values.extend(
                        (0..size)
                            .map(|i| limit / 2 + i)
                            .filter(|value| *value < limit),
                    );
                    let table = ok!(SparseBitSet::new(values.iter().copied(), branch_factor));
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
        let table = ok!(SparseBitSet::new([0, 0x10FFFF, 0x110000], 4));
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
}
