//! The random generator of `synthesis.md` 2 (`tuning.md` 7.1). One algorithm serves both the
//! exact evolution generator `E` and the synthesis generator `R`; each engine owns one of each.

/// Initial state `s0` of every generator.
pub const SEED: u64 = 0xDEAD_BEEF_CAFE_F00D;

/// The LCG `s := s * 2862933555777941757 + 3037000493 (mod 2^64)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lcg {
    pub state: u64,
}

impl Default for Lcg {
    fn default() -> Self {
        Lcg { state: SEED }
    }
}

impl Lcg {
    pub const fn new() -> Lcg {
        Lcg { state: SEED }
    }

    /// Reset to `s0` (`--render` before its first frame, the recorder per recording).
    pub fn reseed(&mut self) {
        self.state = SEED;
    }

    /// `next()`: advance and return the new state.
    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_mul(2862933555777941757).wrapping_add(3037000493);
        self.state
    }

    /// `rand_unit()`: in [0, 0.5] (f32).
    #[inline]
    pub fn rand_unit(&mut self) -> f32 {
        let u = (self.next_u64() >> 33) as u32;
        (u as f32) / 4294967296.0f32
    }

    /// `rand_signed()`: in [-1, 0] (f32).
    #[inline]
    pub fn rand_signed(&mut self) -> f32 {
        let u = (self.next_u64() >> 33) as u32;
        (u as f32) / 2147483648.0f32 - 1.0f32
    }

    /// `rand_bool(p)`: one draw, `rand_unit() < p` in f32.
    #[inline]
    pub fn rand_bool(&mut self, p: f32) -> bool {
        self.rand_unit() < p
    }

    /// `rand_range(lo, hi)`: `lo` without drawing when `lo >= hi`.
    #[inline]
    pub fn rand_range(&mut self, lo: u64, hi: u64) -> u64 {
        if lo >= hi {
            lo
        } else {
            lo + (self.next_u64() % (hi - lo))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tuning_t35_first_outputs() {
        let mut e = Lcg::new();
        assert_eq!(e.next_u64(), 0xC28F90157BF12006);
        assert_eq!(e.next_u64(), 0x5AD7617F2675B91B);
        assert_eq!(e.next_u64(), 0xF75572E9262F72DC);
    }

    #[test]
    fn ranges() {
        let mut e = Lcg::new();
        for _ in 0..10000 {
            let u = e.rand_unit();
            assert!((0.0..=0.5).contains(&u));
            let s = e.rand_signed();
            assert!((-1.0..=0.0).contains(&s));
        }
        let before = e;
        assert_eq!(e.rand_range(3, 3), 3);
        assert_eq!(e, before);
    }
}
