//! The hasher.

/// A hasher giving the same on any platform and with any version of the standard library,
/// which the default one does not promise.
///
/// Reference:
/// http://www.isthe.com/chongo/tech/comp/fnv/
pub struct Hasher(u64);

impl Default for Hasher {
    #[inline]
    fn default() -> Self {
        Self(0xcbf29ce484222325)
    }
}

impl std::hash::Hasher for Hasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ *byte as u64).wrapping_mul(0x100000001b3);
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
    fn finish() {
        let hash = |data: &[u8]| {
            let mut hasher = Hasher::default();
            hasher.write(data);
            hasher.finish()
        };
        assert_eq!(hash(b""), 0xcbf29ce484222325);
        assert_eq!(hash(b"a"), 0xaf63dc4c8601ec8c);
        assert_eq!(hash(b"foobar"), 0x85944171f73967e8);

        let mut hasher = Hasher::default();
        hasher.write_u32(0x61);
        hasher.write_usize(0x62);
        hasher.write_i16(0x63);
        assert_eq!(hasher.finish(), hash(b"a\0\0\0b\0\0\0\0\0\0\0c\0"));
    }
}
