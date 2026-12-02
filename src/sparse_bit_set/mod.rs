//! The [sparse bit set][1].
//!
//! [1]: https://www.w3.org/TR/IFT/#sparse-bit-set-decoding

#[cfg(test)]
mod tests;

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
    pub fn from_values<T: IntoIterator<Item = u32>>(values: T, branch_factor: u32) -> Result<Self> {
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
        // here, as it is in googlefonts/fontations.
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
                // there.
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
