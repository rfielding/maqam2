//! The one hot kernel of inference, multiply-accumulate over rows ([`Simd::mac_rows`]): for
//! each output row `r` of a group and each frame `t` in `0..n`,
//!
//! `y[r][t] = (y[r][t] if add) + bias[r] + Σ_p w[r][p] · src[off[p] + t]`,
//!
//! the terms `p` in order (for a conv: tap `k` ascending, then input `j` ascending, as nam.md 6.3
//! accumulates). All output rows of a conv group read the same source windows, so a conv group,
//! a 1×1 over channel-major rows and an LSTM's gate vector are each one call. Two realizations:
//! portable Rust (auto-vectorized), and AVX2+FMA, which computes two rows at once so every loaded
//! source vector feeds two accumulators (eight 8-lane accumulators in registers), chosen at run
//! time ([`Simd`] markers).

/// A kernel family. Engine code is generic over it and instantiated once per family inside a
/// function compiled for that family's target features.
pub trait Simd: Copy + 'static {
    /// `rows` output rows; row `r` is `y[r·stride..r·stride + n]` and its weights
    /// `w[r·terms..(r+1)·terms]` with `terms = offs.len()`; `bias` is empty or has `rows` values.
    #[allow(clippy::too_many_arguments)]
    fn mac_rows(
        y: &mut [f32],
        stride: usize,
        rows: usize,
        n: usize,
        add: bool,
        bias: &[f32],
        w: &[f32],
        src: &[f32],
        offs: &[usize],
    );
}

/// Bounds of every read and write; panics (a bug, never input-dependent) if any is out of range.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn check(y: &[f32], stride: usize, rows: usize, n: usize, bias: &[f32], w: &[f32], src: &[f32], offs: &[usize]) {
    if rows == 0 || n == 0 {
        return;
    }
    let terms = offs.len();
    assert!((rows - 1) * stride + n <= y.len(), "mac: output out of range");
    assert!(w.len() >= rows * terms, "mac: weights out of range");
    assert!(bias.is_empty() || bias.len() >= rows, "mac: bias out of range");
    if terms > 0 {
        let max = offs.iter().copied().max().unwrap_or(0);
        assert!(max + n <= src.len(), "mac: term out of range");
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Portable;

impl Simd for Portable {
    #[inline(always)]
    fn mac_rows(
        y: &mut [f32],
        stride: usize,
        rows: usize,
        n: usize,
        add: bool,
        bias: &[f32],
        w: &[f32],
        src: &[f32],
        offs: &[usize],
    ) {
        check(y, stride, rows, n, bias, w, src, offs);
        let terms = offs.len();
        const L: usize = 16;
        for r in 0..rows {
            let b = if bias.is_empty() { 0.0 } else { bias[r] };
            let wr = &w[r * terms..(r + 1) * terms];
            let yr = &mut y[r * stride..r * stride + n];
            let mut t = 0;
            while t + L <= n {
                let mut acc = [b; L];
                if add {
                    for (a, &v) in acc.iter_mut().zip(&yr[t..t + L]) {
                        *a += v;
                    }
                }
                for (q, &wv) in wr.iter().enumerate() {
                    let s: &[f32; L] = src[offs[q] + t..offs[q] + t + L].try_into().expect("tile");
                    for i in 0..L {
                        acc[i] += wv * s[i];
                    }
                }
                yr[t..t + L].copy_from_slice(&acc);
                t += L;
            }
            while t < n {
                let mut a = if add { yr[t] + b } else { b };
                for (q, &wv) in wr.iter().enumerate() {
                    a += wv * src[offs[q] + t];
                }
                yr[t] = a;
                t += 1;
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
pub use x86::Avx2;

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::{check, Simd};
    use std::arch::x86_64::*;

    /// AVX2 + FMA. Only instantiated after `is_x86_feature_detected!` said both are present.
    #[derive(Clone, Copy, Debug)]
    pub struct Avx2;

    impl Avx2 {
        pub fn available() -> bool {
            is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma")
        }
    }

    impl Simd for Avx2 {
        #[inline(always)]
        fn mac_rows(
            y: &mut [f32],
            stride: usize,
            rows: usize,
            n: usize,
            add: bool,
            bias: &[f32],
            w: &[f32],
            src: &[f32],
            offs: &[usize],
        ) {
            check(y, stride, rows, n, bias, w, src, offs);
            // SAFETY: `Avx2` is only used after run-time detection of AVX2 and FMA; `check`
            // proved every access of `mac_rows_avx2` in bounds.
            unsafe { mac_rows_avx2(y.as_mut_ptr(), stride, rows, n, add, bias, w.as_ptr(), src.as_ptr(), offs) }
        }
    }

    /// Two rows at a time (each source vector loaded once for both), then a single last row.
    ///
    /// SAFETY: the caller guarantees (`check`) `(rows−1)·stride + n ≤ len(y)`,
    /// `len(w) ≥ rows·terms`, `max(offs) + n ≤ len(src)`, `bias` empty or `≥ rows` long.
    #[target_feature(enable = "avx2,fma")]
    #[allow(clippy::too_many_arguments)]
    unsafe fn mac_rows_avx2(
        yp: *mut f32,
        stride: usize,
        rows: usize,
        n: usize,
        add: bool,
        bias: &[f32],
        wp: *const f32,
        sp: *const f32,
        offs: &[usize],
    ) {
        let terms = offs.len();
        let op = offs.as_ptr();
        let b = |r: usize| if bias.is_empty() { 0.0 } else { *bias.get_unchecked(r) };
        let mut r = 0;
        while r + 2 <= rows {
            let (y0, y1) = (yp.add(r * stride), yp.add((r + 1) * stride));
            let (w0, w1) = (wp.add(r * terms), wp.add((r + 1) * terms));
            let (b0, b1) = (b(r), b(r + 1));
            let mut t = 0usize;
            macro_rules! tile2 {
                ($l:expr) => {
                    while t + 8 * $l <= n {
                        let mut a0 = [_mm256_set1_ps(b0); $l];
                        let mut a1 = [_mm256_set1_ps(b1); $l];
                        if add {
                            for i in 0..$l {
                                a0[i] = _mm256_add_ps(_mm256_loadu_ps(y0.add(t + 8 * i)), a0[i]);
                                a1[i] = _mm256_add_ps(_mm256_loadu_ps(y1.add(t + 8 * i)), a1[i]);
                            }
                        }
                        for q in 0..terms {
                            let s = sp.add(*op.add(q) + t);
                            let v0 = _mm256_set1_ps(*w0.add(q));
                            let v1 = _mm256_set1_ps(*w1.add(q));
                            for i in 0..$l {
                                let x = _mm256_loadu_ps(s.add(8 * i));
                                a0[i] = _mm256_fmadd_ps(v0, x, a0[i]);
                                a1[i] = _mm256_fmadd_ps(v1, x, a1[i]);
                            }
                        }
                        for i in 0..$l {
                            _mm256_storeu_ps(y0.add(t + 8 * i), a0[i]);
                            _mm256_storeu_ps(y1.add(t + 8 * i), a1[i]);
                        }
                        t += 8 * $l;
                    }
                };
            }
            tile2!(4);
            tile2!(2);
            tile2!(1);
            while t < n {
                let mut a0 = if add { *y0.add(t) + b0 } else { b0 };
                let mut a1 = if add { *y1.add(t) + b1 } else { b1 };
                for q in 0..terms {
                    let x = *sp.add(*op.add(q) + t);
                    a0 = (*w0.add(q)).mul_add(x, a0);
                    a1 = (*w1.add(q)).mul_add(x, a1);
                }
                *y0.add(t) = a0;
                *y1.add(t) = a1;
                t += 1;
            }
            r += 2;
        }
        if r < rows {
            let y0 = yp.add(r * stride);
            let w0 = wp.add(r * terms);
            let b0 = b(r);
            let mut t = 0usize;
            macro_rules! tile1 {
                ($l:expr) => {
                    while t + 8 * $l <= n {
                        let mut a0 = [_mm256_set1_ps(b0); $l];
                        if add {
                            for i in 0..$l {
                                a0[i] = _mm256_add_ps(_mm256_loadu_ps(y0.add(t + 8 * i)), a0[i]);
                            }
                        }
                        for q in 0..terms {
                            let s = sp.add(*op.add(q) + t);
                            let v0 = _mm256_set1_ps(*w0.add(q));
                            for i in 0..$l {
                                a0[i] = _mm256_fmadd_ps(v0, _mm256_loadu_ps(s.add(8 * i)), a0[i]);
                            }
                        }
                        for i in 0..$l {
                            _mm256_storeu_ps(y0.add(t + 8 * i), a0[i]);
                        }
                        t += 8 * $l;
                    }
                };
            }
            tile1!(8);
            tile1!(4);
            tile1!(2);
            tile1!(1);
            while t < n {
                let mut a0 = if add { *y0.add(t) + b0 } else { b0 };
                for q in 0..terms {
                    a0 = (*w0.add(q)).mul_add(*sp.add(*op.add(q) + t), a0);
                }
                *y0.add(t) = a0;
                t += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn naive(y: &mut [f32], stride: usize, rows: usize, n: usize, add: bool, bias: &[f32], w: &[f32], src: &[f32], offs: &[usize]) {
        let terms = offs.len();
        for r in 0..rows {
            for t in 0..n {
                let b = if bias.is_empty() { 0.0 } else { bias[r] as f64 };
                let mut a = if add { y[r * stride + t] as f64 + b } else { b };
                for q in 0..terms {
                    a += w[r * terms + q] as f64 * src[offs[q] + t] as f64;
                }
                y[r * stride + t] = a as f32;
            }
        }
    }

    #[test]
    fn mac_matches_naive_for_every_shape() {
        let src: Vec<f32> = (0..2000).map(|i| ((i * 37 % 101) as f32 - 50.0) / 50.0).collect();
        let offs: Vec<usize> = (0..13).map(|i| i * 97 + (i % 3)).collect();
        let stride = 144;
        for rows in [1usize, 2, 3, 5] {
            let w: Vec<f32> = (0..13 * rows).map(|i| (i as f32 - 6.0) / 7.0).collect();
            let bias: Vec<f32> = (0..rows).map(|r| r as f32 * 0.3 - 0.2).collect();
            for n in 0..140 {
                for (add, bias) in [(false, &bias[..]), (true, &bias[..]), (true, &[][..]), (false, &[][..])] {
                    let y0: Vec<f32> = (0..rows * stride).map(|i| i as f32 * 0.001).collect();
                    let mut want = y0.clone();
                    naive(&mut want, stride, rows, n, add, bias, &w, &src, &offs);
                    let mut got = y0.clone();
                    Portable::mac_rows(&mut got, stride, rows, n, add, bias, &w, &src, &offs);
                    for (a, b) in got.iter().zip(&want) {
                        assert!((a - b).abs() < 1e-5, "portable rows={rows} n={n}");
                    }
                    #[cfg(target_arch = "x86_64")]
                    if Avx2::available() {
                        let mut got = y0.clone();
                        Avx2::mac_rows(&mut got, stride, rows, n, add, bias, &w, &src, &offs);
                        for (a, b) in got.iter().zip(&want) {
                            assert!((a - b).abs() < 1e-5, "avx2 rows={rows} n={n}");
                        }
                    }
                }
            }
        }
    }
}
