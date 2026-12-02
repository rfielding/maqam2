//! The VCF (`signal-chain.md` 1.2): a resonant four-pole low-pass ladder, followed as the
//! reference algorithm in binary32. One comparable realization: the coefficient `g` is reused
//! while the smoothed cutoff `fc` is unchanged (the glide settles to exactly `ct` in binary32),
//! which gives the same values as recomputing it.

use maqam_core::settings::VcfPartition;

use crate::math::{clampf, exp32, tanh32, TAU32};

/// One mono ladder.
#[derive(Clone, Copy, Debug)]
pub struct Ladder {
    pub cs: f32,
    pub ct: f32,
    pub res: f32,
    pub drive: f32,
    pub z: [f32; 4],
    pub a_s: f32,
    sr_f: f32,
    last_fc: f32,
    g: f32,
}

impl Ladder {
    /// Creation (1.2): cutoff 1200 (smoothed and target), res 0.35, drive 1.5, state 0.
    pub fn new(sr_f: f32) -> Ladder {
        let a_s = exp32(-1.0 / (0.005 * sr_f));
        Ladder { cs: 1200.0, ct: 1200.0, res: 0.35, drive: 1.5, z: [0.0; 4], a_s, sr_f, last_fc: f32::NAN, g: 0.0 }
    }

    /// `update`: new target cutoff, resonance and drive; the cutoff glides.
    pub fn update(&mut self, cutoff: f32, res: f32, drive: f32) {
        self.ct = clampf(cutoff, 10.0, self.sr_f * 0.45);
        self.res = clampf(res, 0.0, 0.98);
        self.drive = clampf(drive, 0.1, 12.0);
    }

    /// `set`: `update`, then the state to 0.
    pub fn set(&mut self, cutoff: f32, res: f32, drive: f32) {
        self.update(cutoff, res, drive);
        self.reset();
    }

    /// Reset: `z1..z4 = 0` only.
    #[inline]
    pub fn reset(&mut self) {
        self.z = [0.0; 4];
    }

    /// One sample (1.2 steps 1-9).
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        self.cs = self.ct + self.a_s * (self.cs - self.ct);
        let fc = clampf(self.cs, 10.0, self.sr_f * 0.45);
        if fc != self.last_fc {
            self.last_fc = fc;
            self.g = clampf(1.0 - exp32((-TAU32 * fc) / self.sr_f), 0.0001, 0.98);
        }
        let g = self.g;
        let k = self.res * 1.65;
        let u = clampf(x - k * self.z[3], -8.0, 8.0);
        let mut y = tanh32(u * self.drive);
        for i in 0..3 {
            let zi = self.z[i] + g * (y - self.z[i]);
            let zi = zi * 0.9995;
            self.z[i] = zi;
            y = tanh32(zi);
        }
        let z4 = self.z[3] + g * (y - self.z[3]);
        let z4 = z4 * 0.9995;
        self.z[3] = z4;
        let makeup = 1.0 + 0.15 * self.res;
        clampf(z4 * makeup, -1.0, 1.0)
    }
}

/// A stereo filter: two independent ladders with the same parameters.
#[derive(Clone, Copy, Debug)]
pub struct StereoFilter {
    pub l: Ladder,
    pub r: Ladder,
}

impl StereoFilter {
    pub fn new(sr_f: f32) -> StereoFilter {
        StereoFilter { l: Ladder::new(sr_f), r: Ladder::new(sr_f) }
    }

    pub fn update_from(&mut self, p: &VcfPartition) {
        self.l.update(p.cutoff, p.resonance, p.drive);
        self.r.update(p.cutoff, p.resonance, p.drive);
    }

    pub fn set_from(&mut self, p: &VcfPartition) {
        self.l.set(p.cutoff, p.resonance, p.drive);
        self.r.set(p.cutoff, p.resonance, p.drive);
    }

    #[inline]
    pub fn reset(&mut self) {
        self.l.reset();
        self.r.reset();
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        (self.l.process(l), self.r.process(r))
    }

    pub fn is_zero(&self) -> bool {
        self.l.z == [0.0; 4] && self.r.z == [0.0; 4]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4 * b.abs().max(1.0) || (a - b).abs() < 1e-6, "{a} vs {b}");
    }

    /// `signal-chain.md` C2.
    #[test]
    fn signal_chain_c2_ladder_step() {
        let mut l = Ladder::new(48000.0);
        l.set(1200.0, 0.35, 1.5);
        let out: Vec<f32> = (0..4800).map(|_| l.process(0.5)).collect();
        let want = [0.000297, 0.001308, 0.003454, 0.007096, 0.012495, 0.019802, 0.029058, 0.040209];
        for (i, w) in want.iter().enumerate() {
            near(out[i], *w);
        }
        near(out[47], 0.391818);
        near(out[479], 0.372487);
        near(out[4799], 0.372487);
    }

    /// `signal-chain.md` C3.
    #[test]
    fn signal_chain_c3_ladder_impulse_44100() {
        let mut l = Ladder::new(44100.0);
        l.set(900.0, 0.65, 3.5);
        let mut out = Vec::new();
        for i in 0..(44100 * 4) {
            out.push(l.process(if i == 0 { 1.0 } else { 0.0 }));
        }
        let want = [0.000659, 0.002216, 0.004657, 0.007822, 0.011478, 0.015367, 0.019236, 0.022854];
        for (i, w) in want.iter().enumerate() {
            near(out[i], *w);
        }
        let (imax, vmax) = out[..=2000].iter().enumerate().fold((0, f32::MIN), |a, (i, &v)| if v > a.1 { (i, v) } else { a });
        let (imin, vmin) = out[..=2000].iter().enumerate().fold((0, f32::MAX), |a, (i, &v)| if v < a.1 { (i, v) } else { a });
        near(vmax, 0.031536);
        assert_eq!(imax, 12);
        near(vmin, -0.025935);
        assert_eq!(imin, 30);
        assert!(out[44100 * 3..].iter().all(|v| v.abs() < 0.001));
    }

    /// `signal-chain.md` C4.
    #[test]
    fn signal_chain_c4_cutoff_glide() {
        let mut l = Ladder::new(48000.0);
        l.set(5000.0, 0.35, 1.5);
        l.process(0.0);
        assert!((l.cs - 1215.800537).abs() < 1e-3, "{}", l.cs);
        for _ in 1..240 {
            l.process(0.0);
        }
        assert!((l.cs - 3602.064453).abs() < 1e-2, "{}", l.cs);
    }

    /// `signal-chain.md` C5.
    #[test]
    fn signal_chain_c5_cutoff_clamp() {
        let mut l = Ladder::new(48000.0);
        l.set(22000.0, 0.35, 1.5);
        assert_eq!(l.ct, 21600.0);
        assert!((l.a_s - 0.995842).abs() < 1e-6);
    }
}
