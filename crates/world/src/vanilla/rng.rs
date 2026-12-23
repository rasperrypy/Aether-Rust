//! Java-compatible random sources used by vanilla 26.3 world generation.
//!
//! Mirrors `XoroshiroRandomSource`, `Xoroshiro128PlusPlus`,
//! `XoroshiroPositionalRandomFactory` and `RandomSupport` (Stafford-13
//! seeding and MD5 string seeds).

/// SplitMix-style Stafford-13 mix used by `RandomSupport.mixStafford13`.
pub fn mix_stafford13(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

const GOLDEN_RATIO_64: u64 = 0x9E37_79B9_7F4A_7C15; // -7046029254386353131

/// `RandomSupport.upgradeSeedTo128bit` (unmixed halves).
pub fn upgrade_seed_to_128bit_unmixed(seed: i64) -> (u64, u64) {
    let low = (seed as u64) ^ 0x6A09_E667_F3BC_C909;
    let high = low.wrapping_add(GOLDEN_RATIO_64);
    (low, high)
}

/// `RandomSupport.upgradeSeedTo128bit` (mixed halves).
pub fn upgrade_seed_to_128bit(seed: i64) -> (u64, u64) {
    let (low, high) = upgrade_seed_to_128bit_unmixed(seed);
    (mix_stafford13(low), mix_stafford13(high))
}

/// `RandomSupport.seedFromHashOf`: MD5 of the UTF-8 string, big-endian halves.
pub fn seed_from_hash_of(input: &str) -> (u64, u64) {
    let digest = md5(input.as_bytes());
    let lo = u64::from_be_bytes(digest[0..8].try_into().unwrap());
    let hi = u64::from_be_bytes(digest[8..16].try_into().unwrap());
    (lo, hi)
}

/// Minimal MD5 (RFC 1321) for 16-byte seeds.
fn md5(message: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    let mut data = message.to_vec();
    let bit_len = (message.len() as u64).wrapping_mul(8);
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_le_bytes());
    let (mut a0, mut b0, mut c0, mut d0) =
        (0x6745_2301u32, 0xefcd_ab89u32, 0x98ba_dcfeu32, 0x1032_5476u32);
    for chunk in data.chunks_exact(64) {
        let mut m = [0u32; 16];
        for (i, word) in m.iter_mut().enumerate() {
            *word = u32::from_le_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(K[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

/// `Xoroshiro128PlusPlus`.
#[derive(Clone, Debug)]
pub struct Xoroshiro128PlusPlus {
    seed_lo: u64,
    seed_hi: u64,
}

impl Xoroshiro128PlusPlus {
    pub fn new(seed_lo: u64, seed_hi: u64) -> Self {
        Xoroshiro128PlusPlus { seed_lo, seed_hi }
    }

    pub fn next_long(&mut self) -> i64 {
        let s0 = self.seed_lo;
        let s1 = self.seed_hi;
        let result = s0.wrapping_add(s1).rotate_left(17).wrapping_add(s0);
        self.seed_hi = s1 ^ s0;
        self.seed_lo = s0.rotate_left(49) ^ self.seed_hi ^ (self.seed_hi << 21);
        self.seed_hi = self.seed_hi.rotate_left(28);
        result as i64
    }
}

/// Java `XoroshiroRandomSource` subset needed by world generation.
#[derive(Clone, Debug)]
pub struct XoroshiroRandomSource {
    bits: Xoroshiro128PlusPlus,
}

impl XoroshiroRandomSource {
    pub fn new(seed: i64) -> Self {
        let (lo, hi) = upgrade_seed_to_128bit(seed);
        Self::from_raw(lo, hi)
    }

    pub fn from_raw(seed_lo: u64, seed_hi: u64) -> Self {
        XoroshiroRandomSource { bits: Xoroshiro128PlusPlus::new(seed_lo, seed_hi) }
    }

    pub fn from_seed_lo_hi(seed_lo: i64, seed_hi: i64) -> Self {
        Self::from_raw(seed_lo as u64, seed_hi as u64)
    }

    pub fn next_long(&mut self) -> i64 {
        self.bits.next_long()
    }

    pub fn next_int(&mut self) -> i32 {
        self.next_long() as i32
    }

    /// `XoroshiroRandomSource.nextInt(bound)` (Lemire-style multiply).
    pub fn next_int_bound(&mut self, bound: i32) -> i32 {
        assert!(bound > 0, "bound must be positive");
        let bound_u = bound as u32 as u64;
        let mut random_bits = self.next_int() as u32 as u64;
        let mut multiplied = random_bits.wrapping_mul(bound_u);
        let mut fractional = multiplied & 0xFFFF_FFFF;
        if fractional < bound_u {
            let threshold = ((bound as u32).wrapping_neg() % (bound as u32)) as u64;
            while fractional < threshold {
                random_bits = self.next_int() as u32 as u64;
                multiplied = random_bits.wrapping_mul(bound_u);
                fractional = multiplied & 0xFFFF_FFFF;
            }
        }
        (multiplied >> 32) as i32
    }

    fn next_bits(&mut self, bits: u32) -> u64 {
        (self.next_long() as u64) >> (64 - bits)
    }

    pub fn next_double(&mut self) -> f64 {
        let unit = 1.110223e-16f32 as f64;
        self.next_bits(53) as f64 * unit
    }

    pub fn next_float(&mut self) -> f32 {
        self.next_bits(24) as f32 * 5.9604645e-8f32
    }

    /// `RandomSource.forkPositional()` for Xoroshiro sources.
    pub fn fork_positional(&mut self) -> XoshiroPositionalRandomFactory {
        XoshiroPositionalRandomFactory {
            seed_lo: self.next_long() as u64,
            seed_hi: self.next_long() as u64,
        }
    }
}

/// `XoroshiroPositionalRandomFactory`.
#[derive(Clone, Debug)]
pub struct XoshiroPositionalRandomFactory {
    seed_lo: u64,
    seed_hi: u64,
}

impl XoshiroPositionalRandomFactory {
    pub fn from_hash_of(&self, name: &str) -> XoroshiroRandomSource {
        let (lo, hi) = seed_from_hash_of(name);
        XoroshiroRandomSource::from_raw(lo ^ self.seed_lo, hi ^ self.seed_hi)
    }

    pub fn from_seed(&self, seed: i64) -> XoroshiroRandomSource {
        let s = seed as u64;
        XoroshiroRandomSource::from_raw(s ^ self.seed_lo, s ^ self.seed_hi)
    }

    /// `XoroshiroPositionalRandomFactory.at(x, y, z)`.
    pub fn at(&self, x: i32, y: i32, z: i32) -> XoroshiroRandomSource {
        let mut seed = (x.wrapping_mul(3129871) as i64)
            ^ ((z as i64).wrapping_mul(116129781))
            ^ (y as i64);
        seed = seed
            .wrapping_mul(seed)
            .wrapping_mul(42317861)
            .wrapping_add(seed.wrapping_mul(11));
        let positional_seed = seed >> 16;
        XoroshiroRandomSource::from_seed_lo_hi(
            positional_seed ^ self.seed_lo as i64,
            self.seed_hi as i64,
        )
    }
}

/// Worldgen root random factory: `XOROSHIRO.newInstance(seed).forkPositional()`.
pub fn worldgen_root(seed: i64) -> XoshiroPositionalRandomFactory {
    XoroshiroRandomSource::new(seed).fork_positional()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_matches_vanilla_26_3_vectors() {
        let mut src = XoroshiroRandomSource::new(12345);
        assert_eq!(src.next_long(), -8118485274630516485);
        assert_eq!(src.next_long(), 8241557746459281790);
        assert_eq!(src.next_long(), 4143755034716878659);

        let mut src = XoroshiroRandomSource::new(12345);
        assert_eq!(src.next_int(), 57184507);
        assert_eq!(src.next_int_bound(256), 209);
        assert_eq!(src.next_int_bound(256), 224);
        assert_eq!(src.next_double(), f64::from_bits(0x3fb1_0567_2904_b628));
        assert_eq!(src.next_float(), f32::from_bits(0x3f10_4054));
    }

    #[test]
    fn positional_hash_seed_matches_vanilla() {
        let mut root = worldgen_root(12345);
        let mut terrain = root.from_hash_of("minecraft:terrain");
        assert_eq!(terrain.next_long(), 2469905110261187857);
        assert_eq!(terrain.next_double(), f64::from_bits(0x3fe8_68c3_5038_13c4));

        let mut temp = root.from_hash_of("minecraft:temperature");
        let _ = temp.next_long();
    }
}
