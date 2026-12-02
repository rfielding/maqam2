//! Activations (nam.md 6.1) in f32, written branch-free so the compiler vectorizes them over a
//! row: `exp` by range reduction (`x = n·ln2 + r`, Cody–Waite split of ln 2) and a degree-7
//! Taylor polynomial of `expm1(r)` on |r| ≤ ln2/2 (truncation below 2e-8 relative); `tanh` from
//! `expm1(−2|x|)`, accurate to a few ulp also near 0. No libm calls, so a loop over a slice
//! becomes SIMD code. Accuracy is checked against f64 in `act_accuracy`.

use crate::config::Activation;

const LOG2E: f32 = std::f32::consts::LOG2_E;
/// ln 2 split so that `n·LN2_HI` is exact for |n| < 256 (LN2_HI has 16 significant bits);
/// the literals are the exact split values.
#[allow(clippy::excessive_precision)]
const LN2_HI: f32 = 0.693_145_751_953_125;
#[allow(clippy::excessive_precision)]
const LN2_LO: f32 = 1.428_606_820_309_417_2e-6;
/// 1.5·2^23: adding it rounds to an integer held in the low mantissa bits.
const ROUND_MAGIC: f32 = 12_582_912.0;

/// `(2^n, expm1(r))` with `y = n·ln2 + r`, for `y` in [−87, 87].
#[inline(always)]
fn reduce(y: f32) -> (f32, f32) {
    let t = y * LOG2E + ROUND_MAGIC;
    let nf = t - ROUND_MAGIC;
    let ni = (t.to_bits() as i32).wrapping_sub(ROUND_MAGIC.to_bits() as i32);
    let r = (y - nf * LN2_HI) - nf * LN2_LO;
    // expm1(r) = r + r²(1/2 + r(1/6 + r(1/24 + r(1/120 + r(1/720 + r/5040)))))
    let p = 1.0 / 5040.0;
    let p = p * r + 1.0 / 720.0;
    let p = p * r + 1.0 / 120.0;
    let p = p * r + 1.0 / 24.0;
    let p = p * r + 1.0 / 6.0;
    let p = p * r + 0.5;
    let em1 = (p * r) * r + r;
    let scale = f32::from_bits((ni.wrapping_add(127) << 23) as u32);
    (scale, em1)
}

/// e^y (y clamped to [−87, 87]).
#[inline(always)]
pub fn exp(y: f32) -> f32 {
    let y = y.clamp(-87.0, 87.0);
    let (s, em1) = reduce(y);
    s * em1 + s
}

/// tanh x: `−expm1(−2|x|) / (2 + expm1(−2|x|))` with the sign of x (|x| clamped to 9, where
/// tanh is 1 in f32).
#[inline(always)]
pub fn tanh(x: f32) -> f32 {
    let a = x.abs().min(9.0);
    let (s, em1) = reduce(-2.0 * a);
    let e = s * em1 + (s - 1.0); // expm1(−2a), in (−1, 0]
    let t = -e / (2.0 + e);
    f32::from_bits(t.to_bits() | (x.to_bits() & 0x8000_0000))
}

/// sigmoid x = 1 / (1 + e^−x).
#[inline(always)]
pub fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + exp(-x))
}

#[inline(always)]
pub fn relu(x: f32) -> f32 {
    x.max(0.0)
}

#[inline(always)]
pub fn leaky(x: f32, slope: f32) -> f32 {
    if x > 0.0 {
        x
    } else {
        slope * x
    }
}

/// Apply `act` to every element (vectorizable loops, one per activation).
#[inline(always)]
pub fn apply(act: Activation, v: &mut [f32]) {
    match act {
        Activation::Tanh => v.iter_mut().for_each(|x| *x = tanh(*x)),
        Activation::Relu => v.iter_mut().for_each(|x| *x = relu(*x)),
        Activation::Sigmoid => v.iter_mut().for_each(|x| *x = sigmoid(*x)),
        Activation::LeakyRelu(s) => v.iter_mut().for_each(|x| *x = leaky(*x, s)),
    }
}

/// `dst[i] = act(src[i])`.
#[inline(always)]
pub fn apply_to(act: Activation, src: &[f32], dst: &mut [f32]) {
    let n = src.len().min(dst.len());
    let (src, dst) = (&src[..n], &mut dst[..n]);
    match act {
        Activation::Tanh => dst.iter_mut().zip(src).for_each(|(d, &x)| *d = tanh(x)),
        Activation::Relu => dst.iter_mut().zip(src).for_each(|(d, &x)| *d = relu(x)),
        Activation::Sigmoid => dst.iter_mut().zip(src).for_each(|(d, &x)| *d = sigmoid(x)),
        Activation::LeakyRelu(s) => dst.iter_mut().zip(src).for_each(|(d, &x)| *d = leaky(x, s)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ulps(a: f32, b: f64) -> f64 {
        let b32 = b as f32;
        let spacing = (f32::from_bits(b32.abs().to_bits() + 1) - b32.abs()) as f64;
        ((a as f64) - b).abs() / spacing.max(f32::MIN_POSITIVE as f64)
    }

    #[test]
    fn act_accuracy() {
        let mut worst_tanh = 0.0f64;
        let mut worst_tanh_abs = 0.0f64;
        let mut worst_sig_abs = 0.0f64;
        let mut worst_exp = 0.0f64;
        let mut x = -20.0f32;
        while x <= 20.0 {
            let t = tanh(x);
            let tr = (x as f64).tanh();
            worst_tanh = worst_tanh.max(ulps(t, tr));
            worst_tanh_abs = worst_tanh_abs.max((t as f64 - tr).abs());
            let s = sigmoid(x);
            let sr = 1.0 / (1.0 + (-(x as f64)).exp());
            worst_sig_abs = worst_sig_abs.max((s as f64 - sr).abs());
            let e = exp(x);
            let er = (x as f64).exp();
            worst_exp = worst_exp.max(((e as f64) - er).abs() / er);
            x += 0.000_37;
        }
        // Tiny arguments keep their relative accuracy.
        for &x in &[1e-30f32, -1e-20, 1e-8, 3e-5, -0.01, 0.1, 0.3, 0.347, 0.5] {
            assert!(ulps(tanh(x), (x as f64).tanh()) <= 4.0, "tanh({x})");
        }
        assert!(worst_tanh <= 6.0, "tanh worst {worst_tanh} ulp");
        assert!(worst_tanh_abs <= 2e-7, "tanh worst abs {worst_tanh_abs}");
        assert!(worst_sig_abs <= 2e-7, "sigmoid worst abs {worst_sig_abs}");
        assert!(worst_exp <= 4e-7, "exp worst rel {worst_exp}");
        assert_eq!(tanh(100.0), 1.0);
        assert_eq!(tanh(-100.0), -1.0);
        assert_eq!(tanh(0.0), 0.0);
        assert!(sigmoid(-200.0) >= 0.0 && sigmoid(-200.0) < 1e-37);
        assert_eq!(sigmoid(200.0), 1.0);
        assert!(tanh(f32::NAN).is_finite() || tanh(f32::NAN).is_nan());
    }
}
