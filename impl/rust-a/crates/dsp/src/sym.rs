//! The sympathetic strings (`synthesis.md` 7): four partitions (mic, kanun, bass, drums), each a
//! bank of two-pole resonators tuned to the current entry's scale, with the excitation detector
//! and output stage of the reference, and the bounds every implementation keeps (at most 64
//! targeted modes, 256 per partition, no allocation on retune).
//!
//! Comparable realizations (G7 and section 11 allow them):
//! - The drift and the coefficients (`fs`, `rad`, `coef`) are computed at a control rate of
//!   [`CONTROL_FRAMES`] frames on a grid counted in frames the bank has run since the engine
//!   started (never per device block), evaluated at the middle of each interval; `mphase`
//!   itself advances every frame exactly as written. A retune or a decay change recomputes
//!   them at once for the rest of the interval.
//! - A partition whose modes are all exactly at rest and whose drive is exactly 0 skips its mode
//!   loop (its output is exactly 0 either way); the skipped frames' `mphase` advance is caught
//!   up when it runs again.
//! - Mode states below 1e-15 in magnitude (-300 dB) are flushed to 0 so a fading string reaches
//!   rest.
//! - The 8-cent tests use the reference's `1200 * |log2(q / f)| < 8` on the few candidates a
//!   binary search (candidates) or a ratio prefilter (modes) leaves.

use maqam_core::settings::{Harmony, SymChange, SymCmd, SymPart};
use maqam_core::timeline::Id;

use crate::math::{clampf, fract32, log2_32, sqrt32, tanh32, PI32, TAU32};

pub const MAX_MODES: usize = 256;
pub const MAX_TARGETED: usize = 64;
pub const MAX_TARGETS: usize = 64;
const CAND_CAPACITY: usize = 576;
const WEIGHTED_CAPACITY: usize = MAX_TARGETS * 8 + 2;
/// The control interval of the drift and coefficients, in frames.
pub const CONTROL_FRAMES: u64 = 32;

const PARTIALS: [(f32, f32); 9] =
    [(1.0, 1.00), (2.0, 0.92), (3.0, 0.78), (4.0, 0.66), (5.0, 0.56), (6.0, 0.46), (8.0, 0.38), (10.0, 0.30), (12.0, 0.24)];

/// Partition indices.
pub const MIC: usize = 0;
pub const KANUN: usize = 1;
pub const BASS: usize = 2;
pub const DRUMS: usize = 3;

#[inline]
fn within8(q: f32, f: f32) -> bool {
    (1200.0f32 * log2_32(q / f)).abs() < 8.0
}

/// `sin(x)` for `x` in [0, 2 pi): range reduction to [-pi/2, pi/2] and an odd polynomial to
/// x^11 (error about 1e-7 there); used only for the drift (1.7 cents).
#[inline]
fn drift_sin(x: f32) -> f32 {
    let mut x = if x > PI32 { x - TAU32 } else { x };
    let half = PI32 * 0.5;
    if x > half {
        x = PI32 - x;
    } else if x < -half {
        x = -PI32 - x;
    }
    let x2 = x * x;
    x * (1.0 + x2 * (-1.0 / 6.0 + x2 * (1.0 / 120.0 + x2 * (-1.0 / 5040.0 + x2 * (1.0 / 362880.0 - x2 * (1.0 / 39916800.0))))))
}

/// One resonator mode (7.2), as a value (tests and inspection).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mode {
    pub freq: f32,
    pub coupling: f32,
    pub targeted: bool,
    pub mphase: f32,
    pub mrate: f32,
    pub y1: f32,
    pub y2: f32,
}

/// The modes of a partition, structure of arrays, fixed capacity [`MAX_MODES`].
#[derive(Clone, Debug)]
struct Modes {
    n: usize,
    freq: Box<[f32]>,
    coupling: Box<[f32]>,
    /// 1 targeted, 0 untargeted (a multiplier of the drive).
    tmask: Box<[f32]>,
    mphase: Box<[f32]>,
    mrate: Box<[f32]>,
    inc: Box<[f32]>,
    y1: Box<[f32]>,
    y2: Box<[f32]>,
    coef: Box<[f32]>,
    rad2: Box<[f32]>,
    omr: Box<[f32]>,
    /// The undrifted angle `w0 = (TAU32 * freq) / sr32` (its binary32 value), its cosine and
    /// sine, the undrifted decay exponent `e0 = fd / (sr32 * 0.001)` and `rad0 = decay^e0`, in
    /// binary64: the drifted coefficients are expanded around them.
    w0: Box<[f64]>,
    c0: Box<[f64]>,
    s0: Box<[f64]>,
    e0: Box<[f64]>,
    rad0: Box<[f64]>,
}

impl Modes {
    fn new() -> Modes {
        let z = || vec![0.0f32; MAX_MODES].into_boxed_slice();
        let z64 = || vec![0.0f64; MAX_MODES].into_boxed_slice();
        Modes {
            n: 0,
            freq: z(),
            coupling: z(),
            tmask: z(),
            mphase: z(),
            mrate: z(),
            inc: z(),
            y1: z(),
            y2: z(),
            coef: z(),
            rad2: z(),
            omr: z(),
            w0: z64(),
            c0: z64(),
            s0: z64(),
            e0: z64(),
            rad0: z64(),
        }
    }

    fn move_mode(&mut self, from: usize, to: usize) {
        macro_rules! mv {
            ($($f:ident),*) => { $( self.$f[to] = self.$f[from]; )* };
        }
        mv!(freq, coupling, tmask, mphase, mrate, inc, y1, y2, coef, rad2, omr, w0, c0, s0, e0, rad0);
    }

    /// Remove mode `i`, keeping the order.
    fn remove(&mut self, i: usize) {
        for k in i + 1..self.n {
            self.move_mode(k, k - 1);
        }
        self.n -= 1;
    }

    /// Keep the modes for which `keep(i)` holds, in order.
    fn retain(&mut self, keep: &dyn Fn(&Modes, usize) -> bool) {
        let mut w = 0;
        for r in 0..self.n {
            if keep(self, r) {
                if w != r {
                    self.move_mode(r, w);
                }
                w += 1;
            }
        }
        self.n = w;
    }

    #[inline]
    fn level(&self, i: usize) -> f32 {
        self.y1[i].abs().max(self.y2[i].abs())
    }

    /// The undrifted terms of mode `i` (at creation, retune, decay change).
    fn base(&mut self, i: usize, decay: f32, sr32: f32) {
        let f = self.freq[i];
        let w0 = ((TAU32 * f) / sr32) as f64;
        self.w0[i] = w0;
        self.c0[i] = w0.cos();
        self.s0[i] = w0.sin();
        let fd = sqrt32((f / 440.0).max(0.5));
        let e0 = (fd / (sr32 * 0.001)) as f64;
        self.e0[i] = e0;
        self.rad0[i] = ((decay as f64).ln() * e0).exp();
    }

    /// The drifted coefficients of every mode with the drift `ahead` frames past the current
    /// `mphase` (7.3 step 9): `fs = freq * pow32(2, drift / 1200)`, `fd`, `rad = pow32(decay,
    /// fd / (sr32 * 0.001))`, `coef = (2 rad) * cos32((TAU32 * fs) / sr32)`, each binary32
    /// rounding as written; `pow` and `cos` are expanded in binary64 around the undrifted terms
    /// (the drift moves the angle by at most 0.1 %), which matches the correctly rounded values.
    fn coefs(&mut self, ahead: f32, decay: f32, sr32: f32) {
        let ln_decay = (decay as f64).ln();
        let ln2 = std::f64::consts::LN_2;
        for i in 0..self.n {
            let mut ph = self.mphase[i] + self.inc[i] * ahead;
            if ph >= TAU32 {
                ph -= TAU32;
            }
            let drift = drift_sin(ph) * 1.7;
            let t = (drift / 1200.0) as f64 * ln2;
            let p2 = (1.0 + t * (1.0 + t * (0.5 + t * (1.0 / 6.0)))) as f32;
            let fs = self.freq[i] * p2;
            let fd = sqrt32((fs / 440.0).max(0.5));
            let e = (fd / (sr32 * 0.001)) as f64;
            let de = (e - self.e0[i]) * ln_decay;
            let rad = (self.rad0[i] * (1.0 + de * (1.0 + de * 0.5))) as f32;
            let angle = ((TAU32 * fs) / sr32) as f64;
            let d = angle - self.w0[i];
            let d2 = d * d;
            let c = self.c0[i] * (1.0 - d2 * (0.5 - d2 * (1.0 / 24.0))) - self.s0[i] * (d * (1.0 - d2 * (1.0 / 6.0)));
            self.coef[i] = (2.0 * rad) * (c as f32);
            self.rad2[i] = rad * rad;
            self.omr[i] = 1.0 - rad;
        }
    }

    /// Catch `mphase` up by `frames` frames the mode loop skipped (at rest).
    fn catch_up(&mut self, frames: u64) {
        if frames == 0 {
            return;
        }
        let k = frames as f64;
        for i in 0..self.n {
            self.mphase[i] = ((self.mphase[i] as f64 + k * self.inc[i] as f64) % TAU32 as f64) as f32;
        }
    }
}

/// Eight modes of 7.3 step 9 (the resonator, its clamp and the sum), lane by lane: the sum
/// and the levels are kept per lane (the sum's order is not the reference's, a comparable
/// reordering) so the loop vectorizes.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn step8(
    y1: &mut [f32; 8],
    y2: &mut [f32; 8],
    coef: &[f32; 8],
    rad2: &[f32; 8],
    omr: &[f32; 8],
    cpl: &[f32; 8],
    tm: &[f32; 8],
    sus_x: f32,
    strike_d: f32,
    acc: &mut [f32; 8],
    lvl: &mut [f32; 8],
    rm: &mut [f32; 8],
) {
    for j in 0..8 {
        let drive = tm[j] * (sus_x * omr[j] + strike_d);
        let old = y1[j];
        let y = ((coef[j] * old) - (rad2[j] * y2[j])) + drive * cpl[j];
        let y = y.max(-4.0).min(4.0);
        let y = if y.abs() < 1e-15 { 0.0 } else { y };
        y2[j] = old;
        y1[j] = y;
        acc[j] += y * cpl[j];
        let l = y.abs().max(old.abs());
        lvl[j] = lvl[j].max(l);
        let silent = if l <= 0.00001 { 1.0 } else { 0.0 };
        rm[j] = rm[j].max((1.0 - tm[j]) * silent);
    }
}

/// One partition (7.1, 7.3).
#[derive(Clone, Debug)]
pub struct Partition {
    pub enabled: bool,
    pub amount: f32,
    pub decay: f32,
    pub gain: f32,
    env: f32,
    prev_env: f32,
    floor: f32,
    gate: f32,
    prev_in: f32,
    modes: Modes,
    energy: bool,
    at_rest: bool,
    untargeted: bool,
    /// Frames the mode loop skipped (at rest) whose `mphase` advance is still owed.
    skipped: u64,
    coef_dirty: bool,
    base_dirty: bool,
}

impl Partition {
    fn new(amount: f32) -> Partition {
        Partition {
            enabled: true,
            amount,
            decay: 0.999,
            gain: 2.0,
            env: 0.0,
            prev_env: 0.0,
            floor: 0.002,
            gate: 0.0,
            prev_in: 0.0,
            modes: Modes::new(),
            energy: false,
            at_rest: true,
            untargeted: false,
            skipped: 0,
            coef_dirty: true,
            base_dirty: false,
        }
    }

    /// Back to the default state with no modes, keeping the allocation.
    fn reset(&mut self, amount: f32) {
        self.enabled = true;
        self.amount = amount;
        self.decay = 0.999;
        self.gain = 2.0;
        self.env = 0.0;
        self.prev_env = 0.0;
        self.floor = 0.002;
        self.gate = 0.0;
        self.prev_in = 0.0;
        self.modes.n = 0;
        self.energy = false;
        self.at_rest = true;
        self.untargeted = false;
        self.skipped = 0;
        self.coef_dirty = true;
        self.base_dirty = false;
    }

    /// The number of modes.
    pub fn mode_count(&self) -> usize {
        self.modes.n
    }

    /// Mode `i` as a value.
    pub fn mode(&self, i: usize) -> Mode {
        let m = &self.modes;
        Mode {
            freq: m.freq[i],
            coupling: m.coupling[i],
            targeted: m.tmask[i] != 0.0,
            mphase: m.mphase[i],
            mrate: m.mrate[i],
            y1: m.y1[i],
            y2: m.y2[i],
        }
    }

    /// Every mode as values (allocates: tests and inspection only).
    pub fn modes(&self) -> Vec<Mode> {
        (0..self.modes.n).map(|i| self.mode(i)).collect()
    }

    /// Some mode has `max(|y1|, |y2|) > 0.00001`.
    pub fn has_energy(&self) -> bool {
        self.energy
    }

    pub fn set_decay(&mut self, d: f32) {
        let d = clampf(d, 0.9, 0.99999);
        if d != self.decay {
            self.decay = d;
            self.base_dirty = true;
            self.coef_dirty = true;
        }
    }

    pub fn set_gain(&mut self, g: f32) {
        self.gain = clampf(g, 0.0, 512.0);
    }

    /// Retune the modes to the kept candidates (7.2 "Modes").
    fn retune(&mut self, kept: &[(f32, f32)], sr32: f32) {
        let m = &mut self.modes;
        for i in 0..m.n {
            m.tmask[i] = 0.0;
        }
        for &(q, a) in kept {
            let lo = q * (1.0 / 1.006);
            let hi = q * 1.006;
            let found = (0..m.n).find(|&i| m.freq[i] > lo && m.freq[i] < hi && within8(q, m.freq[i]));
            match found {
                Some(i) => {
                    m.freq[i] = q;
                    m.coupling[i] = a;
                    m.tmask[i] = 1.0;
                    m.base(i, self.decay, sr32);
                }
                None => {
                    if m.n >= MAX_MODES {
                        let mut best: Option<(usize, f32)> = None;
                        for i in 0..m.n {
                            if m.tmask[i] == 0.0 {
                                let l = m.level(i);
                                if best.map(|(_, b)| l < b).unwrap_or(true) {
                                    best = Some((i, l));
                                }
                            }
                        }
                        // one always exists: at most 64 modes are targeted
                        let (i, _) = best.expect("an untargeted mode");
                        m.remove(i);
                    }
                    let i = m.n;
                    m.n += 1;
                    let mrate = 0.08 + fract32(q * 0.013) * 0.24;
                    m.freq[i] = q;
                    m.coupling[i] = a;
                    m.tmask[i] = 1.0;
                    m.mphase[i] = fract32(q * 0.071) * TAU32;
                    m.mrate[i] = mrate;
                    m.inc[i] = (TAU32 * mrate) / sr32;
                    m.y1[i] = 0.0;
                    m.y2[i] = 0.0;
                    m.base(i, self.decay, sr32);
                }
            }
        }
        self.untargeted = (0..m.n).any(|i| m.tmask[i] == 0.0);
        self.coef_dirty = true;
    }

    /// One sample (7.3). `ctl` marks the first frame of a control interval.
    #[inline]
    fn process(&mut self, x: f32, ctl: bool, sr32: f32) -> f32 {
        let d = tanh32(x * self.gain);
        let m = d.abs();
        self.env += (m - self.env) * 0.0025;
        let onset = (self.env - self.prev_env).max(0.0);
        self.prev_env = self.env;
        if self.env < self.floor * 2.0 {
            self.floor += (self.env - self.floor) * 0.0002;
        }
        self.floor = clampf(self.floor, 0.00005, 0.05);
        let thr = (self.floor * 3.5).max(0.0015);
        let want = if self.env > thr { 1.0 } else { 0.0 };
        let rate = if want > self.gate { 0.01 } else { 0.0008 };
        self.gate += (want - self.gate) * rate;
        let edge = d - self.prev_in;
        self.prev_in = d;
        let sus_x = (d * 0.72 + edge * 3.5) * self.gate;
        let strike = onset * 300.0;
        if self.modes.n == 0 {
            self.energy = false;
            return 0.0;
        }
        if self.at_rest && sus_x == 0.0 && strike == 0.0 {
            // every mode stays exactly at 0; only mphase would move (caught up later)
            self.skipped += 1;
            if self.untargeted {
                self.modes.retain(&|m, i| m.tmask[i] != 0.0);
                self.untargeted = false;
            }
            self.energy = false;
            return 0.0;
        }
        if self.skipped > 0 {
            self.modes.catch_up(self.skipped);
            self.skipped = 0;
            self.coef_dirty = true;
        }
        {
            // mphase := fmod32(mphase + (TAU32 * mrate) / sr32, TAU32), every frame
            let md = &mut self.modes;
            let n = md.n;
            for (p, inc) in md.mphase[..n].iter_mut().zip(&md.inc[..n]) {
                let x = *p + *inc;
                *p = if x >= TAU32 { x - TAU32 } else { x };
            }
        }
        if ctl || self.coef_dirty {
            if self.base_dirty {
                for i in 0..self.modes.n {
                    self.modes.base(i, self.decay, sr32);
                }
                self.base_dirty = false;
            }
            self.modes.coefs((CONTROL_FRAMES - 1) as f32 * 0.5, self.decay, sr32);
            self.coef_dirty = false;
        }
        let strike_d = strike * 0.003;
        let md = &mut self.modes;
        let n = md.n;
        let n8 = n - n % 8;
        let mut acc = [0.0f32; 8];
        let mut lvl = [0.0f32; 8];
        let mut rm = [0.0f32; 8];
        let mut c = 0;
        while c < n8 {
            let r = c..c + 8;
            step8(
                (&mut md.y1[r.clone()]).try_into().unwrap(),
                (&mut md.y2[r.clone()]).try_into().unwrap(),
                (&md.coef[r.clone()]).try_into().unwrap(),
                (&md.rad2[r.clone()]).try_into().unwrap(),
                (&md.omr[r.clone()]).try_into().unwrap(),
                (&md.coupling[r.clone()]).try_into().unwrap(),
                (&md.tmask[r]).try_into().unwrap(),
                sus_x,
                strike_d,
                &mut acc,
                &mut lvl,
                &mut rm,
            );
            c += 8;
        }
        let mut sum = ((acc[0] + acc[1]) + (acc[2] + acc[3])) + ((acc[4] + acc[5]) + (acc[6] + acc[7]));
        let mut level = lvl.iter().fold(0.0f32, |a, b| a.max(*b));
        let mut remove = rm.iter().any(|v| *v != 0.0);
        for i in n8..n {
            let tm = md.tmask[i];
            let drive = tm * (sus_x * md.omr[i] + strike_d);
            let old = md.y1[i];
            let y = ((md.coef[i] * old) - (md.rad2[i] * md.y2[i])) + drive * md.coupling[i];
            let y = clampf(y, -4.0, 4.0);
            let y = if y.abs() < 1e-15 { 0.0 } else { y };
            md.y2[i] = old;
            md.y1[i] = y;
            sum += y * md.coupling[i];
            let l = y.abs().max(old.abs());
            level = level.max(l);
            remove |= tm == 0.0 && l <= 0.00001;
        }
        let any = level;
        self.energy = level > 0.00001;
        self.at_rest = any == 0.0;
        if remove {
            // step 11: drop untargeted modes that fell silent
            md.retain(&|m, i| m.tmask[i] != 0.0 || m.level(i) > 0.00001);
            self.untargeted = (0..md.n).any(|i| md.tmask[i] == 0.0);
        }
        let raw = (sum / 8.0) * 0.65;
        tanh32(raw + tanh32(raw * 3.0) * 0.22)
    }
}

/// The bank of four partitions (7).
pub struct SymBank {
    /// Master enable (`sym on|off`).
    pub master: bool,
    pub parts: [Partition; 4],
    targets: Vec<f64>,
    pub interval: f64,
    pub harmony: Option<Harmony>,
    /// The id of the entry the bank was last tuned for.
    pub tuned_id: Option<Id>,
    sr32: f32,
    run_frames: u64,
    weighted: Vec<(f64, f32)>,
    cands: Vec<(f32, f32)>,
    sorted: Vec<u16>,
    kept: Vec<(f32, f32)>,
}

const DEFAULT_AMOUNTS: [f32; 4] = [1.0, 0.0, 0.0, 0.0];

impl SymBank {
    pub fn new(sr: u32) -> SymBank {
        SymBank {
            master: false,
            parts: DEFAULT_AMOUNTS.map(Partition::new),
            targets: Vec::with_capacity(MAX_TARGETS),
            interval: 1.0,
            harmony: None,
            tuned_id: None,
            sr32: sr as f32,
            run_frames: 0,
            weighted: Vec::with_capacity(WEIGHTED_CAPACITY),
            cands: Vec::with_capacity(CAND_CAPACITY),
            sorted: Vec::with_capacity(CAND_CAPACITY),
            kept: Vec::with_capacity(MAX_TARGETED),
        }
    }

    /// ResetSessionState: a bank in the default state with no modes (7.1), in place.
    pub fn reset(&mut self) {
        self.master = false;
        for (p, a) in self.parts.iter_mut().zip(DEFAULT_AMOUNTS) {
            p.reset(a);
        }
        self.targets.clear();
        self.interval = 1.0;
        self.harmony = None;
        self.tuned_id = None;
    }

    pub fn targets(&self) -> &[f64] {
        &self.targets
    }

    /// Store a new target list (the current entry's scale; empty for a control or jump) and
    /// retune.
    pub fn set_targets(&mut self, scale: &[f64]) {
        self.targets.clear();
        let n = scale.len().min(MAX_TARGETS);
        self.targets.extend_from_slice(&scale[..n]);
        self.retune();
    }

    /// The weighted list of 7.2 (for tests and the retune).
    pub fn weighted(&mut self) -> &[(f64, f32)] {
        self.build_weighted();
        &self.weighted
    }

    fn build_weighted(&mut self) {
        self.weighted.clear();
        match &self.harmony {
            None => {
                for &t in &self.targets {
                    self.weighted.push((t * self.interval, 1.0));
                }
                if let Some(&t0) = self.targets.first() {
                    let x0 = t0 * self.interval;
                    self.weighted.push(((x0 * 4.0) / 3.0, 1.0));
                    self.weighted.push(((x0 * 3.0) / 2.0, 1.0));
                }
            }
            Some(h) => {
                let comps = h.components();
                let mut sum = 0.0f32;
                for &(_, w) in comps {
                    sum += w.max(0.0);
                }
                let wsum = sum.max(1.0);
                for &t in &self.targets {
                    for &(ratio, w) in comps {
                        self.weighted.push((t * ratio, w.max(0.0) / wsum));
                    }
                }
            }
        }
    }

    fn find_cand(&self, q: f32) -> Option<usize> {
        let lo = q * (1.0 / 1.006);
        let hi = q * 1.006;
        let start = self.sorted.partition_point(|&i| self.cands[i as usize].0 < lo);
        let mut best: Option<usize> = None;
        for &i in &self.sorted[start..] {
            let f = self.cands[i as usize].0;
            if f > hi {
                break;
            }
            if within8(q, f) {
                let i = i as usize;
                best = Some(best.map_or(i, |b| b.min(i)));
            }
        }
        best
    }

    /// Retune every partition (7.2): weighted list, partials merged within 8 cents, the 64
    /// lowest kept, then each partition's modes.
    pub fn retune(&mut self) {
        self.build_weighted();
        self.cands.clear();
        self.sorted.clear();
        for wi in 0..self.weighted.len() {
            let (freq, weight) = self.weighted[wi];
            let w = weight.max(0.0);
            if w <= f32::EPSILON || !freq.is_finite() || freq <= 0.0 {
                continue;
            }
            let mut h = freq as f32;
            // synthesis.md 7.2: skipped when f32(frequency) is infinite or 0 (it would never fold).
            if !h.is_finite() || h <= 0.0 {
                continue;
            }
            while h >= 320.0 {
                h *= 0.5;
            }
            while h < 320.0 {
                h *= 2.0;
            }
            for (k, c) in PARTIALS {
                let q = h * k;
                if q > 4500.0 {
                    continue;
                }
                let c2 = c * w;
                match self.find_cand(q) {
                    Some(i) => self.cands[i].1 += c2,
                    None => {
                        if self.cands.len() < CAND_CAPACITY {
                            let idx = self.cands.len() as u16;
                            self.cands.push((q, c2));
                            let pos = self.sorted.partition_point(|&i| self.cands[i as usize].0 <= q);
                            self.sorted.insert(pos, idx);
                        }
                    }
                }
            }
        }
        self.kept.clear();
        for &i in self.sorted.iter().take(MAX_TARGETED) {
            self.kept.push(self.cands[i as usize]);
        }
        let sr32 = self.sr32;
        let kept = &self.kept;
        for p in self.parts.iter_mut() {
            p.retune(kept, sr32);
        }
    }

    /// `SetSympathetics(b)` / `sym on|off`.
    pub fn set_master(&mut self, on: bool) {
        self.master = on;
    }

    /// `SetSympatheticDecay(x)`: every partition.
    pub fn set_decay_all(&mut self, d: f32) {
        for p in self.parts.iter_mut() {
            p.set_decay(d);
        }
    }

    /// `SetSympatheticGain(x)`: every partition.
    pub fn set_gain_all(&mut self, g: f32) {
        for p in self.parts.iter_mut() {
            p.set_gain(g);
        }
    }

    /// A sym change (7.1): without a partition (or `all`) decay, gain and amount go to all
    /// four and on/off to the master; with one, to that partition (on/off its `enabled`); the
    /// sends set amounts; interval then harmony, either retunes.
    pub fn apply_change(&mut self, c: &SymChange) {
        let part = match c.target {
            None | Some(SymPart::All) => None,
            Some(SymPart::Mic) => Some(MIC),
            Some(SymPart::Kanun) => Some(KANUN),
            Some(SymPart::Bass) => Some(BASS),
            Some(SymPart::Drums) => Some(DRUMS),
        };
        match part {
            None => {
                if let Some(d) = c.decay {
                    self.set_decay_all(d);
                }
                if let Some(g) = c.drive {
                    self.set_gain_all(g);
                }
                if let Some(a) = c.amount {
                    for p in self.parts.iter_mut() {
                        p.amount = clampf(a, 0.0, 512.0);
                    }
                }
                if let Some(e) = c.enabled {
                    self.master = e;
                }
            }
            Some(i) => {
                let p = &mut self.parts[i];
                if let Some(d) = c.decay {
                    p.set_decay(d);
                }
                if let Some(g) = c.drive {
                    p.set_gain(g);
                }
                if let Some(a) = c.amount {
                    p.amount = clampf(a, 0.0, 512.0);
                }
                if let Some(e) = c.enabled {
                    p.enabled = e;
                }
            }
        }
        // synthesis.md 7.1: `amount` first, then the per-partition sends, whatever their order.
        for (send, i) in [(c.mic, MIC), (c.kanun, KANUN), (c.bass, BASS), (c.drums, DRUMS)] {
            if let Some(a) = send {
                self.parts[i].amount = clampf(a, 0.0, 512.0);
            }
        }
        let mut retune = false;
        if let Some(iv) = c.interval {
            self.interval = iv;
            self.harmony = None;
            retune = true;
        }
        if let Some(h) = c.harmony {
            self.harmony = Some(h);
            retune = true;
        }
        if retune {
            self.retune();
        }
    }

    /// A Y| control row or a typed sym command.
    pub fn apply_cmd(&mut self, c: &SymCmd) {
        match c {
            SymCmd::On(b) => self.set_master(*b),
            SymCmd::Decay(d) => self.set_decay_all(*d),
            SymCmd::Drive(g) => self.set_gain_all(*g),
            SymCmd::Change(ch) => self.apply_change(ch),
        }
    }

    /// One frame of the bank (9 step 10): `sources` = (mic_in, kanun sum, bass sum, drums sum)
    /// before the amounts; returns `mic + kanun + bass + drums`.
    #[inline]
    pub fn process(&mut self, sources: [f32; 4]) -> f32 {
        let ctl = self.run_frames % CONTROL_FRAMES == 0;
        self.run_frames += 1;
        let sr32 = self.sr32;
        let master = self.master;
        let mut out = 0.0f32;
        for (p, s) in self.parts.iter_mut().zip(sources) {
            let x = if master && p.enabled { s * p.amount } else { 0.0 };
            out += p.process(x, ctl, sr32);
        }
        out
    }

    /// The strings have energy (some partition has).
    #[inline]
    pub fn has_energy(&self) -> bool {
        self.parts.iter().any(|p| p.energy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::sin32;

    fn near(a: f32, b: f32, tol: f32) {
        assert!((a - b).abs() <= tol, "{a} vs {b}");
    }

    fn bank(targets: &[f64]) -> SymBank {
        let mut b = SymBank::new(48000);
        b.set_targets(targets);
        b
    }

    /// One partition alone (the mic partition with amount 1 and the master on).
    fn run_mic(b: &mut SymBank, x: f32) -> f32 {
        let ctl = b.run_frames % CONTROL_FRAMES == 0;
        b.run_frames += 1;
        let sr32 = b.sr32;
        b.parts[MIC].process(x, ctl, sr32)
    }

    #[test]
    fn synthesis_t22_tuned_to_220() {
        let b = bank(&[220.0]);
        let m = b.parts[MIC].modes();
        let want = [
            (330.0, 1.0),
            (440.0, 1.0),
            (586.6667, 1.0),
            (660.0, 0.92),
            (880.0, 0.92),
            (990.0, 0.78),
            (1173.3334, 0.92),
            (1320.0, 1.44),
            (1650.0, 0.56),
            (1760.0, 1.44),
            (1980.0, 0.46),
            (2200.0, 0.56),
            (2346.6667, 0.66),
            (2640.0, 0.84),
            (2933.3335, 0.56),
            (3300.0, 0.30),
            (3520.0, 0.84),
            (3960.0, 0.24),
            (4400.0, 0.30),
        ];
        assert_eq!(m.len(), 19);
        for (md, (f, c)) in m.iter().zip(want) {
            near(md.freq, f, 1e-3);
            near(md.coupling, c, 1e-5);
        }
        near(m[0].mphase, 2.701772, 1e-5);
        near(m[0].mrate, 0.149600, 1e-6);
        for p in &b.parts {
            assert_eq!(p.modes().len(), 19, "all four tuned identically");
        }
    }

    #[test]
    fn synthesis_t23_tuned_to_scale() {
        let b = bank(&[293.6648, 330.3729, 348.0, 391.5531]);
        let m = b.parts[MIC].modes();
        assert_eq!(m.len(), 34);
        near(m[0].freq, 330.3729, 1e-3);
        near(m[33].freq, 4404.9717, 1e-2);
        for (md, (f, c)) in m.iter().zip([(330.3729, 1.0), (348.0, 1.0), (391.5531, 2.0), (440.4972, 1.0)]) {
            near(md.freq, f, 1e-3);
            near(md.coupling, c, 1e-5);
        }
    }

    #[test]
    fn synthesis_t24_impulse() {
        let mut b = bank(&[220.0, 275.0, 330.0]);
        assert_eq!(b.parts[MIC].modes().len(), 22);
        let mut y = Vec::new();
        for i in 0..48001 {
            y.push(run_mic(&mut b, if i == 0 { 0.2 } else { 0.0 }));
        }
        for (i, w) in [(0, 0.003789), (1, 0.007394), (2, 0.010654), (10, 0.020097), (100, -0.007819), (480, 0.006630), (4800, 0.002798), (24000, 0.003978), (48000, 0.000278)] {
            near(y[i], w, 1e-4);
        }
    }

    #[test]
    fn synthesis_t25_decay() {
        for (d, w, energy) in [(0.9f32, 0.0f32, false), (0.999, -0.000211, true), (0.99999, -0.000257, true)] {
            let mut b = bank(&[220.0]);
            b.parts[MIC].set_decay(d);
            let mut y = Vec::new();
            for i in 0..48001 {
                y.push(run_mic(&mut b, if i == 0 { 0.2 } else { 0.0 }));
            }
            near(y[4800], w, 1e-4);
            assert_eq!(b.parts[MIC].has_energy(), energy, "decay {d}");
        }
    }

    #[test]
    fn synthesis_t26_matching_input() {
        let mut b = bank(&[440.0]);
        let mut peak = 0.0f32;
        let mut y24000 = 0.0;
        for n in 0..48000 {
            let x = if n < 12000 { 0.05 * sin32(TAU32 * 440.0 * n as f32 / 48000.0) } else { 0.0 };
            let y = run_mic(&mut b, x);
            peak = peak.max(y.abs());
            if n == 24000 {
                y24000 = y;
            }
        }
        near(peak, 0.273284, 1e-3);
        near(y24000, 0.073022, 1e-3);
    }

    #[test]
    fn synthesis_t27_retune_keeps_ringing() {
        let mut b = bank(&[440.0]);
        for n in 0..4800 {
            run_mic(&mut b, 0.1 * sin32(TAU32 * 440.0 * n as f32 / 48000.0));
        }
        b.set_targets(&[554.0]);
        let m = b.parts[MIC].modes();
        assert_eq!(m.len(), 38);
        assert_eq!(m.iter().filter(|m| !m.targeted).count(), 19);
        let y = run_mic(&mut b, 0.0);
        near(y, -0.057053, 1e-3);
        assert!(y != 0.0);
    }

    #[test]
    fn synthesis_t28_silent_bank() {
        let mut b = SymBank::new(48000);
        assert_eq!(run_mic(&mut b, 0.5), 0.0);
        let mut b = bank(&[440.0]);
        for _ in 0..100 {
            assert_eq!(run_mic(&mut b, 0.0), 0.0);
        }
    }

    #[test]
    fn synthesis_t29_harmony_weights() {
        let mut b = bank(&[220.0]);
        let mut h = Harmony { len: 3, comps: [(0.0, 0.0); 8] };
        h.comps[0] = (1.0, 0.50);
        h.comps[1] = (6.0 / 5.0, 0.25);
        h.comps[2] = (3.0 / 2.0, 0.25);
        b.harmony = Some(h);
        let w = b.weighted().to_vec();
        assert_eq!(w.len(), 3);
        for (p, (f, wt)) in w.iter().zip([(220.0, 0.50), (264.0, 0.25), (330.0, 0.25)]) {
            assert!((p.0 - f).abs() < 1e-9);
            near(p.1, wt, 1e-7);
        }
        let s: f32 = w.iter().map(|p| p.1).sum();
        near(s, 1.0, 1e-7);
    }

    #[test]
    fn full_partition_replaces_quietest_untargeted() {
        let mut b = SymBank::new(48000);
        // many distinct retunes push untargeted modes until the list is full
        let mut f = 100.0;
        for _ in 0..40 {
            b.set_targets(&[f, f * 1.1, f * 1.21]);
            for _ in 0..10 {
                b.process([0.3, 0.0, 0.0, 0.0]);
            }
            b.master = true;
            f *= 1.017;
        }
        for p in &b.parts {
            assert!(p.modes().len() <= MAX_MODES);
            assert!(p.modes().iter().filter(|m| m.targeted).count() <= MAX_TARGETED);
        }
    }
}
