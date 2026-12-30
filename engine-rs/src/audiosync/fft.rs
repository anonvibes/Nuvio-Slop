//! Port of Fft.kt.

use std::f64::consts::PI;
use std::sync::Arc;

use parking_lot::Mutex;

const CACHED_SIZES: usize = 4;

static CACHE: Mutex<Vec<Arc<Fft>>> = Mutex::new(Vec::new());

/// Iterative in-place radix-2 complex FFT with precomputed twiddles and bit-reversal table.
pub struct Fft {
    pub size: usize,
    cos_table: Vec<f64>,
    sin_table: Vec<f64>,
    bit_reversed: Vec<usize>,
}

impl Fft {
    pub fn new(size: usize) -> Self {
        assert!(size >= 2 && size.is_power_of_two(), "FFT size must be a power of two: {size}");
        let cos_table = (0..size / 2).map(|i| (2.0 * PI * i as f64 / size as f64).cos()).collect();
        let sin_table = (0..size / 2).map(|i| (2.0 * PI * i as f64 / size as f64).sin()).collect();
        let bits = size.trailing_zeros();
        let bit_reversed = (0..size)
            .map(|index| {
                let mut reversed = 0;
                let mut value = index;
                for _ in 0..bits {
                    reversed = (reversed << 1) | (value & 1);
                    value >>= 1;
                }
                reversed
            })
            .collect();
        Self { size, cos_table, sin_table, bit_reversed }
    }

    /// Forward transform (e^{-i...}) when `inverse` is false. The inverse is unnormalized.
    pub fn transform(&self, re: &mut [f64], im: &mut [f64], inverse: bool) {
        for i in 0..self.size {
            let j = self.bit_reversed[i];
            if j > i {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let sign = if inverse { 1.0 } else { -1.0 };
        let mut half = 1;
        while half < self.size {
            let step = self.size / (half * 2);
            let mut start = 0;
            while start < self.size {
                let mut k = 0;
                for j in start..start + half {
                    let wr = self.cos_table[k];
                    let wi = sign * self.sin_table[k];
                    let l = j + half;
                    let xr = re[l] * wr - im[l] * wi;
                    let xi = re[l] * wi + im[l] * wr;
                    re[l] = re[j] - xr;
                    im[l] = im[j] - xi;
                    re[j] += xr;
                    im[j] += xi;
                    k += step;
                }
                start += half * 2;
            }
            half *= 2;
        }
    }

    /// A shared instance for `size`; `transform` only reads the tables.
    pub fn of(size: usize) -> Arc<Fft> {
        let mut cache = CACHE.lock();
        let fft = match cache.iter().position(|f| f.size == size) {
            Some(index) => cache.remove(index),
            None => Arc::new(Fft::new(size)),
        };
        cache.push(fft.clone());
        if cache.len() > CACHED_SIZES {
            cache.remove(0);
        }
        fft
    }

    pub fn size_for(minimum: usize) -> usize {
        let mut n = 2;
        while n < minimum {
            n <<= 1;
        }
        n
    }
}
