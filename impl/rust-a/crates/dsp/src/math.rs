//! Arithmetic shared by the synthesis and the signal chain: the constants of `synthesis.md`
//! (notation) and `signal-chain.md` 0.1, binary32 transcendental functions evaluated in binary64
//! and rounded once (the reference's model), the soft clip (`synthesis.md` 8), and the
//! flush-to-zero guard of the audio thread.

/// 2*pi rounded to f64.
pub const TAU64: f64 = std::f64::consts::TAU;
/// 2*pi rounded to f32 (6.2831855).
pub const TAU32: f32 = std::f32::consts::TAU;
/// pi rounded to f32 (3.1415927).
pub const PI32: f32 = std::f32::consts::PI;
/// pi/4 rounded to f32 (0.7853982).
pub const QPI32: f32 = std::f32::consts::FRAC_PI_4;

/// `tanh` of a binary32 value: `(1 - e) / (1 + e)` with `e = exp(-2|x|)` in binary64 (an
/// odd Taylor polynomial below 0.0625, 1 beyond 9), about twice as fast as the library's
/// `tanh` with the same accuracy (within 1 ulp of the correctly rounded binary32 value).
#[inline]
pub fn tanh32(x: f32) -> f32 {
    let ax = x.abs();
    if ax < 0.0625 {
        let x = x as f64;
        let x2 = x * x;
        return (x * (1.0 + x2 * (-1.0 / 3.0 + x2 * (2.0 / 15.0 - x2 * (17.0 / 315.0))))) as f32;
    }
    if ax > 9.0 {
        // NaN fails both comparisons and is passed on below
        return 1.0f32.copysign(x);
    }
    let e = (-2.0 * ax as f64).exp();
    (((1.0 - e) / (1.0 + e)) as f32).copysign(x)
}

#[inline]
pub fn sin32(x: f32) -> f32 {
    (x as f64).sin() as f32
}

#[inline]
pub fn cos32(x: f32) -> f32 {
    (x as f64).cos() as f32
}

#[inline]
pub fn exp32(x: f32) -> f32 {
    (x as f64).exp() as f32
}

#[inline]
pub fn pow32(x: f32, y: f32) -> f32 {
    (x as f64).powf(y as f64) as f32
}

#[inline]
pub fn log2_32(x: f32) -> f32 {
    (x as f64).log2() as f32
}

#[inline]
pub fn sqrt32(x: f32) -> f32 {
    x.sqrt()
}

/// `clamp(x, lo, hi)` of `signal-chain.md` 0.1 item 6 (a NaN passes through unchanged).
#[inline]
pub fn clampf(x: f32, lo: f32, hi: f32) -> f32 {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

/// `round` half away from zero (f32).
#[inline]
pub fn round_half_away32(x: f32) -> f32 {
    x.round()
}

/// `fract32(x) = x - trunc(x)` in f32.
#[inline]
pub fn fract32(x: f32) -> f32 {
    x - x.trunc()
}

/// `soft_clip(x)` (`synthesis.md` 8, `signal-chain.md` 4.4 step 7): `d = x * 0.85`,
/// `tanh(d + 0.2 * d^3)`.
#[inline]
pub fn soft_clip(x: f32) -> f32 {
    let d = x * 0.85;
    let y = d + 0.2 * ((d * d) * d);
    tanh32(y)
}

/// Sets flush-to-zero and denormals-are-zero for the current thread while alive (x86_64), so
/// fading filter and resonator states never run at subnormal speed (`synthesis.md` 11 and
/// `signal-chain.md` 0.1 allow FTZ/DAZ outside the reverb, which flushes explicitly). The
/// previous control word is restored on drop. Used around every engine block, live and offline,
/// so renders stay deterministic.
pub struct FtzGuard {
    #[cfg(target_arch = "x86_64")]
    saved: u32,
}

impl FtzGuard {
    #[inline]
    pub fn new() -> FtzGuard {
        #[cfg(target_arch = "x86_64")]
        {
            let saved = getcsr();
            setcsr(saved | 0x8040);
            FtzGuard { saved }
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            FtzGuard {}
        }
    }
}

impl Default for FtzGuard {
    fn default() -> Self {
        FtzGuard::new()
    }
}

impl Drop for FtzGuard {
    #[inline]
    fn drop(&mut self) {
        #[cfg(target_arch = "x86_64")]
        setcsr(self.saved);
    }
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn getcsr() -> u32 {
    let mut x: u32 = 0;
    // SAFETY: stmxcsr stores the 32-bit control word into memory we own.
    unsafe { std::arch::asm!("stmxcsr [{}]", in(reg) &mut x as *mut u32, options(nostack, preserves_flags)) };
    x
}

#[cfg(target_arch = "x86_64")]
#[inline]
fn setcsr(x: u32) {
    // SAFETY: ldmxcsr loads a control word derived from the current one (only FTZ/DAZ bits).
    unsafe { std::arch::asm!("ldmxcsr [{}]", in(reg) &x as *const u32, options(nostack, readonly, preserves_flags)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `synthesis.md` 13 test 17 and `signal-chain.md` C1.
    #[test]
    fn synthesis_t17_soft_clip() {
        let cases = [
            (0.0f32, 0.0f32),
            (0.1, 0.084918),
            (0.25, 0.211192),
            (0.5, 0.413937),
            (0.8, 0.630886),
            (1.0, 0.749943),
            (1.5, 0.934088),
            (2.0, 0.990690),
            (-2.0, -0.990690),
            (-0.3, -0.252720),
            (10.0, 1.000000),
        ];
        for (x, want) in cases {
            assert!((soft_clip(x) - want).abs() < 1e-6, "soft_clip({x}) = {}", soft_clip(x));
        }
    }

    #[test]
    fn signal_chain_c1_soft_clip() {
        for (x, want) in [(0.1f32, 0.084918f32), (0.5, 0.413937), (1.0, 0.749943), (2.0, 0.990690), (-2.0, -0.990690), (4.0, 1.0)] {
            assert!((soft_clip(x) - want).abs() < 1e-6);
        }
    }

    #[test]
    fn tanh_accuracy() {
        let mut x = -12.0f32;
        while x < 12.0 {
            let want = (x as f64).tanh();
            let got = tanh32(x) as f64;
            assert!((got - want).abs() <= 6e-8 * want.abs().max(1e-30) + 1e-12, "tanh({x}) = {got} vs {want}");
            x += 0.000731;
        }
        assert_eq!(tanh32(0.0), 0.0);
        assert!(tanh32(f32::NAN).is_nan());
        assert_eq!(tanh32(100.0), 1.0);
        assert_eq!(tanh32(-100.0), -1.0);
    }

    /// The constants have the values `signal-chain.md` 0.1 writes.
    #[test]
    #[allow(clippy::approx_constant)]
    fn constants() {
        assert_eq!(TAU64, 6.283185307179586f64);
        assert_eq!(TAU32, 6.2831855f32);
        assert_eq!(QPI32, 0.7853982f32);
        assert_eq!(PI32, 3.1415927f32);
        let _g = FtzGuard::new();
        let tiny = f32::MIN_POSITIVE;
        let x = std::hint::black_box(tiny) * std::hint::black_box(0.5f32);
        #[cfg(target_arch = "x86_64")]
        assert_eq!(x, 0.0);
        let _ = x;
    }
}
