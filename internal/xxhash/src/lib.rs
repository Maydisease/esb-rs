//! Package xxhash implements the 64-bit variant of xxHash (XXH64) as described
//! at http://cyan4973.github.io/xxHash/.
//!
//! Ported from esbuild's copy of https://github.com/cespare/xxhash (see LICENSE.txt).

const PRIME1: u64 = 11400714785074694791;
const PRIME2: u64 = 14029467366897019727;
const PRIME3: u64 = 1609587929392839161;
const PRIME4: u64 = 9650029242287828579;
const PRIME5: u64 = 2870177450012600261;

// NOTE(caleb): I'm using both consts and vars of the primes. Using consts where
// possible in the Go code is worth a small (but measurable) performance boost
// by avoiding some MOVQs. Vars are needed for the asm and also are useful for
// convenience in the Go code in a few places where we need to intentionally
// avoid constant arithmetic (e.g., v1 := prime1 + prime2 fails because the
// result overflows a uint64).
// Note: Rust's wrapping arithmetic works in constants too.
const INITIAL: [u64; 4] = [PRIME1.wrapping_add(PRIME2), PRIME2, 0, PRIME1.wrapping_neg()];

/// Digest implements hash.Hash64.
///
/// As in Go, use new() or reset() to initialize the digest. Default gives
/// the zero value, which has different accumulators for long inputs.
#[derive(Clone, Default)]
pub struct Digest {
    v: [u64; 4],
    total: u64,
    mem: [u8; 32],
    n: usize, // how much of mem is used
}

/// New creates a new Digest that computes the 64-bit xxHash algorithm.
pub fn new() -> Digest {
    let mut d = Digest::default();
    d.reset();
    d
}

impl Digest {
    /// Reset clears the Digest's state so that it can be reused.
    pub fn reset(&mut self) {
        self.v = INITIAL;
        self.total = 0;
        self.n = 0;
    }

    /// Size always returns 8 bytes.
    pub fn size(&self) -> usize {
        8
    }

    /// BlockSize always returns 32 bytes.
    pub fn block_size(&self) -> usize {
        32
    }

    /// Write adds more data to d. It always returns len(b), nil.
    /// Note: Write and MarshalBinary omit the always-nil error in Rust.
    pub fn write(&mut self, mut b: &[u8]) -> usize {
        let n = b.len();
        self.total = self.total.wrapping_add(n as u64);

        if self.n + n < 32 {
            // This new data doesn't even fill the current block.
            self.mem[self.n..self.n + n].copy_from_slice(b);
            self.n += n;
            return n;
        }

        if self.n > 0 {
            // Finish off the partial block.
            let needed = 32 - self.n;
            self.mem[self.n..].copy_from_slice(&b[..needed]);
            write_blocks(&mut self.v, &self.mem);
            b = &b[needed..];
        }

        if b.len() >= 32 {
            // One or more full blocks left.
            let nw = write_blocks(&mut self.v, b);
            b = &b[nw..];
        }

        // Store any remaining partial block.
        self.mem[..b.len()].copy_from_slice(b);
        self.n = b.len();
        n
    }

    /// Sum appends the current hash to b and returns the resulting slice.
    pub fn sum(&self, mut b: Vec<u8>) -> Vec<u8> {
        b.extend_from_slice(&self.sum64().to_be_bytes());
        b
    }

    /// Sum64 returns the current hash.
    pub fn sum64(&self) -> u64 {
        let h = if self.total >= 32 { merge(self.v) } else { self.v[2].wrapping_add(PRIME5) };
        finish(h.wrapping_add(self.total), &self.mem[..self.n])
    }
}

// Note: The streaming and one-shot implementations share the block loop,
// accumulator merge and finalization. rotate_left replaces Go's rol helpers.
#[inline]
fn merge([v1, v2, v3, v4]: [u64; 4]) -> u64 {
    let mut h = v1
        .rotate_left(1)
        .wrapping_add(v2.rotate_left(7))
        .wrapping_add(v3.rotate_left(12))
        .wrapping_add(v4.rotate_left(18));
    h = merge_round(h, v1);
    h = merge_round(h, v2);
    h = merge_round(h, v3);
    merge_round(h, v4)
}

#[inline]
fn finish(mut h: u64, mut b: &[u8]) -> u64 {
    while b.len() >= 8 {
        let k1 = round(0, u64(b));
        h ^= k1;
        h = h.rotate_left(27).wrapping_mul(PRIME1).wrapping_add(PRIME4);
        b = &b[8..];
    }
    if b.len() >= 4 {
        h ^= (u32(b) as u64).wrapping_mul(PRIME1);
        h = h.rotate_left(23).wrapping_mul(PRIME2).wrapping_add(PRIME3);
        b = &b[4..];
    }
    for &byte in b {
        h ^= (byte as u64).wrapping_mul(PRIME5);
        h = h.rotate_left(11).wrapping_mul(PRIME1);
    }

    h ^= h >> 33;
    h = h.wrapping_mul(PRIME2);
    h ^= h >> 29;
    h = h.wrapping_mul(PRIME3);
    h ^= h >> 32;
    h
}

const MAGIC: &[u8] = b"xxh\x06";
const MARSHALED_SIZE: usize = MAGIC.len() + 8 * 5 + 32;

impl Digest {
    /// MarshalBinary implements the encoding.BinaryMarshaler interface.
    pub fn marshal_binary(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(MARSHALED_SIZE);
        b.extend_from_slice(MAGIC);
        for &x in &self.v {
            append_uint64(&mut b, x);
        }
        append_uint64(&mut b, self.total);
        b.extend_from_slice(&self.mem[..self.n]);
        b.resize(MARSHALED_SIZE, 0);
        b
    }

    /// UnmarshalBinary implements the encoding.BinaryUnmarshaler interface.
    pub fn unmarshal_binary(&mut self, mut b: &[u8]) -> Result<(), &'static str> {
        if !b.starts_with(MAGIC) {
            return Err("xxhash: invalid hash state identifier");
        }
        if b.len() != MARSHALED_SIZE {
            return Err("xxhash: invalid hash state size");
        }
        b = &b[MAGIC.len()..];
        for x in &mut self.v {
            *x = consume_uint64(&mut b);
        }
        self.total = consume_uint64(&mut b);
        self.mem.copy_from_slice(b);
        self.n = (self.total % self.mem.len() as u64) as usize;
        Ok(())
    }
}

fn append_uint64(b: &mut Vec<u8>, x: u64) {
    b.extend_from_slice(&x.to_le_bytes());
}

fn consume_uint64(b: &mut &[u8]) -> u64 {
    let x = u64(b);
    *b = &b[8..];
    x
}

fn u64(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}

fn u32(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}

#[inline]
fn round(acc: u64, input: u64) -> u64 {
    acc.wrapping_add(input.wrapping_mul(PRIME2)).rotate_left(31).wrapping_mul(PRIME1)
}

#[inline]
fn merge_round(acc: u64, val: u64) -> u64 {
    (acc ^ round(0, val)).wrapping_mul(PRIME1).wrapping_add(PRIME4)
}

/// Sum64 computes the 64-bit xxHash digest of b.
pub fn sum64(mut b: &[u8]) -> u64 {
    // A simpler version would be
    //   d := New()
    //   d.Write(b)
    //   return d.Sum64()
    // but this is faster, particularly for small inputs.
    let n = b.len();
    let h = if n >= 32 {
        let mut v = INITIAL;
        let nw = write_blocks(&mut v, b);
        b = &b[nw..];
        merge(v)
    } else {
        PRIME5
    };
    finish(h.wrapping_add(n as u64), b)
}

#[inline]
fn write_blocks(v: &mut [u64; 4], mut b: &[u8]) -> usize {
    let [mut v1, mut v2, mut v3, mut v4] = *v;
    let n = b.len();
    while b.len() >= 32 {
        v1 = round(v1, u64(&b[..8]));
        v2 = round(v2, u64(&b[8..16]));
        v3 = round(v3, u64(&b[16..24]));
        v4 = round(v4, u64(&b[24..32]));
        b = &b[32..];
    }
    *v = [v1, v2, v3, v4];
    n - b.len()
}
