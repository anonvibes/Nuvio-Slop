//! Kotlin `Random(seed)` (XorWow): the Home banner picks, and the same films and noise in ported tests.

#![cfg_attr(test, allow(dead_code))] // also used by the timing package's tests

pub(crate) struct KotlinRandom {
    x: i32,
    y: i32,
    z: i32,
    w: i32,
    v: i32,
    addend: i32,
}

impl KotlinRandom {
    /// `Random(seed: Int)`.
    pub(crate) fn new(seed: i32) -> Self {
        Self::seeded(seed, seed >> 31)
    }

    /// `Random(seed: Long)`.
    #[cfg(test)]
    pub(crate) fn from_long(seed: i64) -> Self {
        Self::seeded(seed as i32, (seed >> 32) as i32)
    }

    fn seeded(low: i32, high: i32) -> Self {
        let mut random = Self {
            x: low,
            y: high,
            z: 0,
            w: 0,
            v: !low,
            addend: (low << 10) ^ ((high as u32 >> 4) as i32),
        };
        for _ in 0..64 {
            random.next_int();
        }
        random
    }

    fn next_int(&mut self) -> i32 {
        let mut t = self.x;
        t ^= ((t as u32) >> 2) as i32;
        self.x = self.y;
        self.y = self.z;
        self.z = self.w;
        let v0 = self.v;
        self.w = v0;
        t = (t ^ (t << 1)) ^ v0 ^ (v0 << 4);
        self.v = t;
        self.addend = self.addend.wrapping_add(362_437);
        t.wrapping_add(self.addend)
    }

    fn next_bits(&mut self, count: u32) -> i32 {
        let value = self.next_int();
        if count == 0 {
            0
        } else {
            ((value as u32) >> (32 - count)) as i32
        }
    }

    /// `nextLong(until)`.
    #[cfg(test)]
    pub(crate) fn long(&mut self, until: i64) -> i64 {
        let n = until;
        if n & n.wrapping_neg() == n {
            let low = n as i32;
            let high = (n >> 32) as i32;
            return if low != 0 {
                self.next_bits(low.trailing_zeros()) as i64 & 0xFFFF_FFFF
            } else if high == 1 {
                self.next_int() as i64 & 0xFFFF_FFFF
            } else {
                ((self.next_bits(high.trailing_zeros()) as i64) << 32) + (self.next_int() as i64 & 0xFFFF_FFFF)
            };
        }
        loop {
            let raw = ((self.next_int() as i64) << 32).wrapping_add(self.next_int() as i64);
            let bits = ((raw as u64) >> 1) as i64;
            let value = bits % n;
            if bits.wrapping_sub(value).wrapping_add(n - 1) >= 0 {
                return value;
            }
        }
    }

    /// `nextInt(from, until)`.
    pub(crate) fn int(&mut self, from: i32, until: i32) -> i32 {
        let n = until - from;
        if n & n.wrapping_neg() == n {
            return from + self.next_bits(n.trailing_zeros());
        }
        loop {
            let bits = ((self.next_int() as u32) >> 1) as i32;
            let value = bits % n;
            if bits.wrapping_sub(value).wrapping_add(n - 1) >= 0 {
                return from + value;
            }
        }
    }

    /// `nextInt(until)` as an index.
    pub(crate) fn index(&mut self, until: usize) -> usize {
        self.int(0, until as i32) as usize
    }

    pub(crate) fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.index(i + 1);
            items.swap(i, j);
        }
    }

    /// `nextFloat()`.
    #[cfg(test)]
    pub(crate) fn float(&mut self) -> f32 {
        self.next_bits(24) as f32 / (1 << 24) as f32
    }

    /// `nextDouble(from, until)`.
    #[cfg(test)]
    pub(crate) fn double(&mut self, from: f64, until: f64) -> f64 {
        let high = self.next_bits(26) as i64;
        let low = self.next_bits(27) as i64;
        let unit = ((high << 27) + low) as f64 / (1i64 << 53) as f64;
        from + unit * (until - from)
    }
}
