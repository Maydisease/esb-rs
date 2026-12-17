#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct BitSet {
    entries: Vec<u8>,
}

pub fn new_bit_set(bit_count: usize) -> BitSet {
    BitSet { entries: vec![0; bit_count.div_ceil(8)] }
}

impl BitSet {
    #[inline]
    pub fn has_bit(&self, bit: usize) -> bool {
        (self.entries[bit / 8] & (1 << (bit & 7))) != 0
    }

    #[inline]
    pub fn set_bit(&mut self, bit: usize) {
        self.entries[bit / 8] |= 1 << (bit & 7);
    }

    pub fn equals(&self, other: &BitSet) -> bool {
        self.entries == other.entries
    }

    /// The Go version returns the bytes as a string so it can be used as a
    /// map key. A byte slice serves the same purpose here.
    pub fn string(&self) -> &[u8] {
        &self.entries
    }
}
