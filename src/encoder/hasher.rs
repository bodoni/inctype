//! The hasher.

/// A hasher giving the same 128 bits on any platform and with any version of the standard
/// library, which the default one does not promise.
///
/// Reference:
/// http://www.isthe.com/chongo/tech/comp/fnv/
pub struct Hasher(u128);

impl Hasher {
    /// Return the hash.
    #[inline]
    pub fn value(&self) -> u128 {
        self.0
    }
}

impl Default for Hasher {
    #[inline]
    fn default() -> Self {
        Self(0x6c62272e07bb014262b821756295c58d)
    }
}

impl std::hash::Hasher for Hasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0 as u64
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ *byte as u128).wrapping_mul(0x1000000000000000000013b);
        }
    }

    // The integers are written in the same order and with the same size everywhere.

    #[inline]
    fn write_u16(&mut self, value: u16) {
        self.write(&value.to_le_bytes());
    }

    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.write(&value.to_le_bytes());
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.write(&value.to_le_bytes());
    }

    #[inline]
    fn write_u128(&mut self, value: u128) {
        self.write(&value.to_le_bytes());
    }

    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }
}

#[cfg(test)]
mod tests {
    use std::hash::Hasher as _;

    use super::Hasher;

    #[test]
    fn value() {
        let hash = |data: &[u8]| {
            let mut hasher = Hasher::default();
            hasher.write(data);
            hasher.value()
        };
        assert_eq!(hash(b""), 0x6c62272e07bb014262b821756295c58d);
        assert_eq!(hash(b"a"), 0xd228cb696f1a8caf78912b704e4a8964);
        assert_eq!(hash(b"foobar"), 0x343e1662793c64bf6f0d3597ba446f18);

        let mut hasher = Hasher::default();
        hasher.write_u32(0x61);
        hasher.write_usize(0x62);
        hasher.write_i16(0x63);
        assert_eq!(hasher.value(), hash(b"a\0\0\0b\0\0\0\0\0\0\0c\0"));
    }
}
