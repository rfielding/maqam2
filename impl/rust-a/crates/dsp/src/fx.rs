//! The effects (`signal-chain.md` 2, 3): flanger, chorus, ping-pong delay, the reverb (3.5, the
//! registry's reference network, followed as written) and the cabinet (3.6), each preallocated
//! for the stream's rate, and the chain that receives settings (2.1) and runs them in the order
//! flanger, chorus, ping-pong, reverb.
//!
//! The reference algorithms are followed in binary32. Comparable realization: the cabinet's
//! convolution is a dot product over a doubled history with eight partial sums (another
//! summation order than the reference's newest-first sum).

use maqam_core::settings::{CabModel, Effect, FxParam, FxSettings};

use crate::math::{clampf, exp32, sin32, PI32, TAU32};

/// The fractional read of 3.1.
#[inline]
fn read(buf: &[f32], pos: usize, d: f32) -> f32 {
    let l = buf.len();
    let mut r = pos as f32 - d;
    if r < 0.0 {
        r += l as f32;
    }
    let fl = r.floor();
    let i0 = (fl as usize) % l;
    let i1 = (i0 + 1) % l;
    let frac = r - fl;
    buf[i0] * (1.0 - frac) + buf[i1] * frac
}

/// The LFO advance of 3.1.
#[inline]
fn lfo_advance(phase: f32, rate: f32, sr_f: f32) -> f32 {
    let next = phase + (TAU32 * rate) / sr_f;
    if next >= TAU32 {
        next - TAU32
    } else {
        next
    }
}

/// Flanger (3.2).
pub struct Flanger {
    bl: Box<[f32]>,
    br: Box<[f32]>,
    pos: usize,
    phase: f32,
    sr_f: f32,
}

impl Flanger {
    pub fn new(sr_f: f32) -> Flanger {
        let n = (sr_f * 0.025).ceil() as usize + 4;
        Flanger { bl: vec![0.0; n].into_boxed_slice(), br: vec![0.0; n].into_boxed_slice(), pos: 0, phase: 0.0, sr_f }
    }

    pub fn len(&self) -> usize {
        self.bl.len()
    }

    pub fn clear(&mut self) {
        self.bl.fill(0.0);
        self.br.fill(0.0);
        self.pos = 0;
        self.phase = 0.0;
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32, s: &FxSettings) -> (f32, f32) {
        let rate = s.get(FxParam::FlangerRate);
        let depth = s.get(FxParam::FlangerDepth);
        let delay = s.get(FxParam::FlangerDelay);
        let fb = s.get(FxParam::FlangerFeedback);
        let mix = s.get(FxParam::FlangerMix);
        let lfo = 0.5 + 0.5 * sin32(self.phase);
        let base = delay * self.sr_f * 0.001;
        let sweep = base * depth;
        let d = clampf(base + sweep * (lfo - 0.5) * 2.0, 1.0, self.bl.len() as f32 - 2.0);
        let wl = read(&self.bl, self.pos, d);
        let wr = read(&self.br, self.pos, d);
        self.bl[self.pos] = clampf(l + wl * fb, -1.0, 1.0);
        self.br[self.pos] = clampf(r + wr * fb, -1.0, 1.0);
        self.pos = (self.pos + 1) % self.bl.len();
        self.phase = lfo_advance(self.phase, rate, self.sr_f);
        let dry = 1.0 - mix;
        (clampf(l * dry + wl * mix, -1.0, 1.0), clampf(r * dry + wr * mix, -1.0, 1.0))
    }
}

/// Chorus (3.3).
pub struct Chorus {
    bl: Box<[f32]>,
    br: Box<[f32]>,
    pos: usize,
    phase: f32,
    sr_f: f32,
}

impl Chorus {
    pub fn new(sr_f: f32) -> Chorus {
        let n = (sr_f * 0.060).ceil() as usize + 4;
        Chorus { bl: vec![0.0; n].into_boxed_slice(), br: vec![0.0; n].into_boxed_slice(), pos: 0, phase: 0.0, sr_f }
    }

    pub fn len(&self) -> usize {
        self.bl.len()
    }

    pub fn clear(&mut self) {
        self.bl.fill(0.0);
        self.br.fill(0.0);
        self.pos = 0;
        self.phase = 0.0;
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32, s: &FxSettings) -> (f32, f32) {
        let rate = s.get(FxParam::ChorusRate);
        let depth = s.get(FxParam::ChorusDepth);
        let delay = s.get(FxParam::ChorusDelay);
        let mix = s.get(FxParam::ChorusMix);
        let lfo_l = 0.5 + 0.5 * sin32(self.phase);
        let lfo_r = 0.5 + 0.5 * sin32(self.phase + PI32 * 0.67);
        let base = delay * self.sr_f * 0.001;
        let sweep = base * depth * 0.75;
        let hi = self.bl.len() as f32 - 2.0;
        let dl = clampf(base + sweep * (lfo_l - 0.5) * 2.0, 1.0, hi);
        let dr = clampf(base + sweep * (lfo_r - 0.5) * 2.0, 1.0, hi);
        let wl = read(&self.bl, self.pos, dl);
        let wr = read(&self.br, self.pos, dr);
        self.bl[self.pos] = l;
        self.br[self.pos] = r;
        self.pos = (self.pos + 1) % self.bl.len();
        self.phase = lfo_advance(self.phase, rate, self.sr_f);
        (clampf(l * (1.0 - mix) + wl * mix, -1.0, 1.0), clampf(r * (1.0 - mix) + wr * mix, -1.0, 1.0))
    }
}

/// Ping-pong delay (3.4).
pub struct PingPong {
    pl: Box<[f32]>,
    pr: Box<[f32]>,
    pos: usize,
    pub n_pp: usize,
}

impl PingPong {
    pub fn new(sr_f: f32) -> PingPong {
        let n = (sr_f * 2.0).ceil() as usize + 1;
        PingPong { pl: vec![0.0; n].into_boxed_slice(), pr: vec![0.0; n].into_boxed_slice(), pos: 0, n_pp: 1 }
    }

    pub fn len(&self) -> usize {
        self.pl.len()
    }

    pub fn clear(&mut self) {
        self.pl.fill(0.0);
        self.pr.fill(0.0);
        self.pos = 0;
    }

    /// 2.1 step 1: `n_pp = clamp(round(time * sr_f), 1, L_pp - 1)`.
    pub fn set_time(&mut self, time: f32, sr_f: f32) {
        let n = (time * sr_f).round();
        let hi = (self.pl.len() - 1) as f32;
        self.n_pp = clampf(n, 1.0, hi) as usize;
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32, fb: f32, mix: f32) -> (f32, f32) {
        let len = self.pl.len();
        let j = (self.pos + len - self.n_pp) % len;
        let a = self.pl[j];
        let b = self.pr[j];
        self.pl[self.pos] = clampf(l + b * fb, -1.0, 1.0);
        self.pr[self.pos] = clampf(r + a * fb, -1.0, 1.0);
        self.pos = (self.pos + 1) % len;
        (clampf(l + a * mix, -1.0, 1.0), clampf(r + b * mix, -1.0, 1.0))
    }
}

/// `flush(v)` of 3.5: 0 when `|v| < 1e-15`.
#[inline]
pub fn flush(v: f32) -> f32 {
    if v.abs() < 1e-15 {
        0.0
    } else {
        v
    }
}

/// A delay line of the reverb: read then write at the same position.
struct Line {
    buf: Box<[f32]>,
    pos: usize,
}

impl Line {
    fn new(n: usize) -> Line {
        Line { buf: vec![0.0; n.max(1)].into_boxed_slice(), pos: 0 }
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
        self.pos = 0;
    }

    #[inline]
    fn read(&self) -> f32 {
        self.buf[self.pos]
    }

    #[inline]
    fn write_advance(&mut self, v: f32) {
        self.buf[self.pos] = v;
        self.pos += 1;
        if self.pos == self.buf.len() {
            self.pos = 0;
        }
    }
}

/// `D(ms) = max(1, round(ms * sr / 1000))` in binary64.
pub fn delay_samples(ms: f64, sr: f64) -> usize {
    let v = ((ms * sr) / 1000.0).round();
    if v < 1.0 {
        1
    } else {
        v as usize
    }
}

/// `T60 = 0.25 * 16^(decay / 0.98)` seconds.
pub fn t60(decay: f32) -> f64 {
    0.25 * 16f64.powf(decay as f64 / 0.98)
}

const AP_MS: [f64; 4] = [4.77, 3.59, 12.73, 9.31];
const TANK_MS: [f64; 8] = [29.7, 37.1, 41.1, 43.7, 53.3, 59.9, 67.7, 73.3];

/// The reverb (3.5): the reference feedback delay network, linear, every state write flushed.
pub struct Reverb {
    sr: f64,
    pub a: f32,
    pub c: f32,
    pub k: f32,
    pub g: [f32; 8],
    pub decay: f32,
    /// Per channel: `x1', y1', x2', y2'`.
    hp: [[f32; 4]; 2],
    ap: [[Line; 4]; 2],
    tank: [Line; 8],
    z: [f32; 8],
}

impl Reverb {
    pub fn new(sr: f64) -> Reverb {
        let a = (-2.0 * std::f64::consts::PI * 120.0 / sr).exp() as f32;
        let c = (1.0 - (-2.0 * std::f64::consts::PI * 5000.0 / sr).exp()) as f32;
        let apl = AP_MS.map(|ms| Line::new(delay_samples(ms, sr)));
        let apr = AP_MS.map(|ms| Line::new(delay_samples(1.07 * ms, sr)));
        let tank = TANK_MS.map(|ms| Line::new(delay_samples(ms, sr)));
        let mut rv = Reverb { sr, a, c, k: 0.0, g: [0.0; 8], decay: f32::NAN, hp: [[0.0; 4]; 2], ap: [apl, apr], tank, z: [0.0; 8] };
        rv.set_decay(0.65);
        rv
    }

    /// Delay lengths: (allpass left, allpass right, tank).
    pub fn lengths(&self) -> ([usize; 4], [usize; 4], [usize; 8]) {
        (
            [0, 1, 2, 3].map(|i| self.ap[0][i].buf.len()),
            [0, 1, 2, 3].map(|i| self.ap[1][i].buf.len()),
            [0, 1, 2, 3, 4, 5, 6, 7].map(|i| self.tank[i].buf.len()),
        )
    }

    /// Recompute the line gains and the wet gain for `decay` (2.1 step 2).
    pub fn set_decay(&mut self, decay: f32) {
        if decay.to_bits() == self.decay.to_bits() {
            return;
        }
        self.decay = decay;
        let t = t60(decay);
        for i in 0..8 {
            let d = self.tank[i].buf.len() as f64;
            self.g[i] = 10f64.powf((-3.0 * d) / (self.sr * t)) as f32;
        }
        self.k = (0.6 / t.sqrt()) as f32;
    }

    /// Clear every buffer, filter state and position (the lifecycle of 3.5).
    pub fn clear(&mut self) {
        self.hp = [[0.0; 4]; 2];
        for ch in self.ap.iter_mut() {
            for l in ch.iter_mut() {
                l.clear();
            }
        }
        for l in self.tank.iter_mut() {
            l.clear();
        }
        self.z = [0.0; 8];
    }

    /// One sample of the wet signal (steps 1-5), without the mix.
    #[inline]
    pub fn wet(&mut self, l: f32, r: f32) -> (f32, f32) {
        let a = self.a;
        let mut diffused = [0.0f32; 2];
        for (ch, x) in [l, r].into_iter().enumerate() {
            let h = &mut self.hp[ch];
            let y1 = flush(a * ((h[1] + x) - h[0]));
            h[0] = flush(x);
            h[1] = y1;
            let y2 = flush(a * ((h[3] + y1) - h[2]));
            h[2] = y1;
            h[3] = y2;
            let mut v = y2;
            for line in self.ap[ch].iter_mut() {
                let b = line.read();
                let w = v + 0.6 * b;
                let o = b - 0.6 * w;
                line.write_advance(flush(w));
                v = o;
            }
            diffused[ch] = v;
        }
        let c = self.c;
        for i in 0..8 {
            let s = self.tank[i].read();
            self.z[i] = flush(self.z[i] + c * (self.g[i] * s - self.z[i]));
        }
        let z = &self.z;
        let sum = ((((((z[0] + z[1]) + z[2]) + z[3]) + z[4]) + z[5]) + z[6]) + z[7];
        let h = sum / 4.0;
        for i in 0..8 {
            let input = diffused[i & 1];
            self.tank[i].write_advance(flush((self.z[i] - h) + input));
        }
        let wl = self.k * (((z[0] + z[2]) + z[4]) + z[6]);
        let wr = self.k * (((z[1] + z[3]) + z[5]) + z[7]);
        (wl, wr)
    }

    /// One sample with the mix and the final clamp (step 6).
    #[inline]
    pub fn process(&mut self, l: f32, r: f32, mix: f32) -> (f32, f32) {
        let (wl, wr) = self.wet(l, r);
        (clampf(l * (1.0 - mix) + wl * mix, -1.0, 1.0), clampf(r * (1.0 - mix) + wr * mix, -1.0, 1.0))
    }

    /// Visit every state value (tests: flush and silence checks).
    pub fn for_each_state(&self, f: &mut dyn FnMut(f32)) {
        for h in &self.hp {
            h.iter().for_each(|v| f(*v));
        }
        for ch in &self.ap {
            for l in ch {
                l.buf.iter().for_each(|v| f(*v));
            }
        }
        for l in &self.tank {
            l.buf.iter().for_each(|v| f(*v));
        }
        self.z.iter().for_each(|v| f(*v));
    }
}

/// Cabinet model parameters (low Hz, high Hz, resonance Hz, damping), 3.6.
pub fn cab_params(m: CabModel) -> (f32, f32, f32, f32) {
    match m {
        CabModel::Vintage => (85.0, 5200.0, 115.0, 32.0),
        CabModel::Modern => (105.0, 6400.0, 145.0, 42.0),
        CabModel::Open => (70.0, 7200.0, 92.0, 25.0),
    }
}

/// The impulse response of a cabinet model at `sr_f` (3.6 steps 1-5).
pub fn cab_ir(m: CabModel, sr_f: f32) -> Vec<f32> {
    let (low, high, res, damp) = cab_params(m);
    let s = sr_f.max(8000.0);
    let n = clampf((s * 0.006).round(), 64.0, 384.0) as usize;
    let two_pi = 2.0 * PI32;
    let alpha = 1.0 - exp32(((-2.0 * PI32) * high) / s);
    let beta = exp32(((-2.0 * PI32) * low) / s);
    let mut lp = 0.0f32;
    let mut hs = 0.0f32;
    let mut h = vec![0.0f32; n];
    for (i, hi) in h.iter_mut().enumerate() {
        let t = i as f32 / s;
        let imp = if i == 0 { 1.0 } else { 0.0 };
        let e = imp + (sin32((two_pi * res) * t) * exp32((-damp) * t)) * 0.22;
        lp = lp + alpha * (e - lp);
        let hp = lp - hs;
        hs = lp + beta * hp;
        *hi = hp * exp32(-70.0 * t);
    }
    let peak = h.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(0.000001);
    for v in h.iter_mut() {
        *v /= peak;
    }
    h
}

/// The cabinet (3.6): all three impulse responses built at creation; a model change switches
/// the response and clears the history, never allocating.
pub struct Cabinet {
    irs: [Box<[f32]>; 3],
    /// Reversed responses for the dot product.
    rev: [Box<[f32]>; 3],
    /// History written twice (`p` and `p + N`) so the window is contiguous.
    hist: Box<[f32]>,
    n: usize,
    p: usize,
    pub model: CabModel,
}

fn model_index(m: CabModel) -> usize {
    match m {
        CabModel::Vintage => 0,
        CabModel::Modern => 1,
        CabModel::Open => 2,
    }
}

impl Cabinet {
    pub fn new(sr_f: f32) -> Cabinet {
        let irs = [CabModel::Vintage, CabModel::Modern, CabModel::Open].map(|m| cab_ir(m, sr_f).into_boxed_slice());
        let n = irs[0].len();
        let rev = [0, 1, 2].map(|i| irs[i].iter().rev().copied().collect::<Vec<f32>>().into_boxed_slice());
        Cabinet { irs, rev, hist: vec![0.0; 2 * n].into_boxed_slice(), n, p: 0, model: CabModel::Vintage }
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn ir(&self, m: CabModel) -> &[f32] {
        &self.irs[model_index(m)]
    }

    pub fn clear_history(&mut self) {
        self.hist.fill(0.0);
        self.p = 0;
    }

    /// 2.1 step 4: switch the response and clear the history when the model differs.
    pub fn set_model(&mut self, m: CabModel) {
        if m != self.model {
            self.model = m;
            self.clear_history();
        }
    }

    /// One sample while the cabinet is on: `x * (1 - m) + wet * m` (the caller clamps).
    #[inline]
    pub fn process(&mut self, x: f32, mix: f32) -> f32 {
        let n = self.n;
        let p = self.p;
        self.hist[p] = x;
        self.hist[p + n] = x;
        let win = &self.hist[p + 1..p + 1 + n];
        let h = &self.rev[model_index(self.model)];
        let mut acc = [0.0f32; 8];
        let chunks = n / 8;
        for c in 0..chunks {
            let w = &win[c * 8..c * 8 + 8];
            let hh = &h[c * 8..c * 8 + 8];
            for j in 0..8 {
                acc[j] += w[j] * hh[j];
            }
        }
        let mut wet = ((acc[0] + acc[1]) + (acc[2] + acc[3])) + ((acc[4] + acc[5]) + (acc[6] + acc[7]));
        for j in chunks * 8..n {
            wet += win[j] * h[j];
        }
        self.p = if p + 1 == n { 0 } else { p + 1 };
        x * (1.0 - mix) + wet * mix
    }
}

/// The effects chain and the cabinet with their settings (2, 2.1, 3.1).
pub struct FxChain {
    pub settings: FxSettings,
    sr_f: f32,
    pub flanger: Flanger,
    pub chorus: Chorus,
    pub pingpong: PingPong,
    pub reverb: Reverb,
    pub cabinet: Cabinet,
}

impl FxChain {
    pub fn new(sr: u32) -> FxChain {
        let sr_f = sr as f32;
        let mut c = FxChain {
            settings: FxSettings::default(),
            sr_f,
            flanger: Flanger::new(sr_f),
            chorus: Chorus::new(sr_f),
            pingpong: PingPong::new(sr_f),
            reverb: Reverb::new(sr as f64),
            cabinet: Cabinet::new(sr_f),
        };
        let s = c.settings;
        c.pingpong.set_time(s.get(FxParam::DelayTime), sr_f);
        c.reverb.set_decay(s.get(FxParam::ReverbDecay));
        c
    }

    /// Receive settings (2.1).
    pub fn receive(&mut self, new: &FxSettings) {
        let was_reverb = self.settings.is_on(Effect::Reverb);
        self.settings = *new;
        self.pingpong.set_time(new.get(FxParam::DelayTime), self.sr_f);
        self.reverb.set_decay(new.get(FxParam::ReverbDecay));
        if !was_reverb && new.is_on(Effect::Reverb) {
            self.reverb.clear();
        }
        // signal-chain.md 2.1 step 4: "changed" compares with the model the cabinet processor uses
        // now (ResetSessionState resets the settings but not the processor's model).
        self.cabinet.set_model(new.cab_model);
    }

    /// ResetSessionState (2.1, 7): default settings, every effect state cleared, the cabinet's
    /// history and model untouched.
    pub fn reset_session(&mut self) {
        let cab_model = self.cabinet.model;
        self.settings = FxSettings::default();
        self.flanger.clear();
        self.chorus.clear();
        self.pingpong.clear();
        self.reverb.clear();
        let s = self.settings;
        self.pingpong.set_time(s.get(FxParam::DelayTime), self.sr_f);
        self.reverb.set_decay(s.get(FxParam::ReverbDecay));
        self.cabinet.model = cab_model;
    }

    /// The chain is active when flanger, chorus, reverb or ping-pong is on (2).
    #[inline]
    pub fn active(&self) -> bool {
        let e = &self.settings.enabled;
        e[Effect::Flanger as usize] || e[Effect::Chorus as usize] || e[Effect::Reverb as usize] || e[Effect::Delay as usize]
    }

    /// The chain on a stereo pair (3.1 order), each effect skipped while off.
    #[inline]
    pub fn process(&mut self, mut l: f32, mut r: f32) -> (f32, f32) {
        let s = self.settings;
        if s.is_on(Effect::Flanger) {
            (l, r) = self.flanger.process(l, r, &s);
        }
        if s.is_on(Effect::Chorus) {
            (l, r) = self.chorus.process(l, r, &s);
        }
        if s.is_on(Effect::Delay) {
            (l, r) = self.pingpong.process(l, r, s.get(FxParam::DelayFeedback), s.get(FxParam::DelayMix));
        }
        if s.is_on(Effect::Reverb) {
            (l, r) = self.reverb.process(l, r, s.get(FxParam::ReverbMix));
        }
        (l, r)
    }

    /// The cabinet stage of the live input (passes `x` unchanged while off).
    #[inline]
    pub fn cabinet(&mut self, x: f32) -> f32 {
        if self.settings.is_on(Effect::Cab) {
            self.cabinet.process(x, self.settings.get(FxParam::CabMix))
        } else {
            x
        }
    }

    /// The per-tick automation then the receive of 2.1 (2, "Per tick").
    pub fn tick(&mut self) {
        let mut s = self.settings;
        s.tick();
        self.receive(&s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use maqam_core::settings::{FxChange, ValueChange};

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4, "{a} vs {b}");
    }

    fn on(e: Effect) -> FxSettings {
        let mut s = FxSettings::default();
        s.enabled[e as usize] = true;
        s
    }

    #[test]
    fn buffer_lengths() {
        assert_eq!(Flanger::new(48000.0).len(), 1204);
        assert_eq!(Flanger::new(44100.0).len(), 1107);
        assert_eq!(Chorus::new(48000.0).len(), 2884);
        assert_eq!(Chorus::new(44100.0).len(), 2650);
        assert_eq!(PingPong::new(48000.0).len(), 96001);
        assert_eq!(PingPong::new(44100.0).len(), 88201);
    }

    /// C8.
    #[test]
    fn signal_chain_c8_cabinet_response() {
        let want = [
            (CabModel::Vintage, [0.676958, -1.0, 0.822135, -0.893225, 0.843134, -0.850058], -0.024736),
            (CabModel::Modern, [0.646312, -1.0, 0.830571, -0.882050, 0.843747, -0.839168], -0.010660),
            (CabModel::Open, [0.626472, -1.0, 0.843174, -0.889528, 0.860271, -0.857271], -0.043557),
        ];
        for (m, first, last) in want {
            let h = cab_ir(m, 48000.0);
            assert_eq!(h.len(), 288);
            for (i, w) in first.iter().enumerate() {
                near(h[i], *w);
            }
            near(h[287], last);
            assert_eq!(h[1], -1.0);
        }
    }

    /// C9.
    #[test]
    fn signal_chain_c9_cabinet_length() {
        let h = cab_ir(CabModel::Vintage, 44100.0);
        assert_eq!(h.len(), 265);
        near(h[0], 0.664331);
        near(h[1], -1.0);
        for sr in [8000.0, 4000.0] {
            let h = cab_ir(CabModel::Vintage, sr);
            assert_eq!(h.len(), 64);
            near(h[0], 0.531272);
            near(h[1], -1.0);
        }
        let h = cab_ir(CabModel::Vintage, 96000.0);
        assert_eq!(h.len(), 384);
        near(h[0], 0.781046);
        near(h[1], -1.0);
    }

    /// C10.
    #[test]
    fn signal_chain_c10_cabinet_processing() {
        let mut c = FxChain::new(48000);
        let mut s = on(Effect::Cab);
        c.receive(&s);
        let out: Vec<f32> = [1.0, 0.0, 0.0].iter().map(|&x| c.cabinet(x)).collect();
        near(out[0], 0.676958);
        near(out[1], -1.0);
        near(out[2], 0.822135);
        let mut c = FxChain::new(48000);
        s.values[FxParam::CabMix as usize] = 0.5;
        c.receive(&s);
        let out: Vec<f32> = [1.0, 0.0, 0.0].iter().map(|&x| c.cabinet(x)).collect();
        near(out[0], 0.838479);
        near(out[1], -0.5);
        near(out[2], 0.411068);
        let mut c = FxChain::new(48000);
        let mut s = on(Effect::Cab);
        s.cab_model = CabModel::Modern;
        c.receive(&s);
        let out: Vec<f32> = (0..5).map(|_| c.cabinet(0.5)).collect();
        for (o, w) in out.iter().zip([0.323156, -0.176844, 0.238442, -0.202583, 0.219290]) {
            near(*o, w);
        }
        let mut c = FxChain::new(48000);
        assert_eq!(c.cabinet(0.25), 0.25);
        assert!(c.cabinet.hist.iter().all(|v| *v == 0.0), "history not written while off");
    }

    /// C11.
    #[test]
    fn signal_chain_c11_flanger_impulse() {
        let mut c = FxChain::new(48000);
        c.receive(&on(Effect::Flanger));
        let mut out = Vec::new();
        for i in 0..400 {
            let x = if i == 0 { 1.0 } else { 0.0 };
            out.push(c.process(x, x));
        }
        let pts = [(0, 0.65), (134, 0.073871), (135, 0.277160), (269, 0.027230), (270, 0.107911), (271, 0.023281)];
        for (i, (l, r)) in out.iter().enumerate() {
            assert_eq!(l, r);
            match pts.iter().find(|p| p.0 == i) {
                Some(&(_, w)) => near(*l, w),
                None => assert_eq!(*l, 0.0, "index {i}"),
            }
        }
    }

    /// C12.
    #[test]
    fn signal_chain_c12_chorus_impulse() {
        let mut c = FxChain::new(48000);
        c.receive(&on(Effect::Chorus));
        let mut out = Vec::new();
        for i in 0..1500 {
            let x = if i == 0 { 1.0 } else { 0.0 };
            out.push(c.process(x, x));
        }
        let lp = [(0, 0.68), (893, 0.278359), (894, 0.052031)];
        let rp = [(0, 0.68), (1150, 0.315273)];
        for (i, (l, r)) in out.iter().enumerate() {
            match lp.iter().find(|p| p.0 == i) {
                Some(&(_, w)) => near(*l, w),
                None => assert_eq!(*l, 0.0, "left {i}"),
            }
            match rp.iter().find(|p| p.0 == i) {
                Some(&(_, w)) => near(*r, w),
                None => assert_eq!(*r, 0.0, "right {i}"),
            }
        }
    }

    /// C13.
    #[test]
    fn signal_chain_c13_pingpong() {
        let mut c = FxChain::new(48000);
        c.receive(&on(Effect::Delay));
        assert_eq!(c.pingpong.n_pp, 13440);
        let c44 = FxChain::new(44100);
        assert_eq!(c44.pingpong.n_pp, 12348);
        let mut out = Vec::new();
        for i in 0..45000 {
            out.push(c.process(if i == 0 { 1.0 } else { 0.0 }, 0.0));
        }
        let lp = [(0, 1.0), (13440, 0.22), (40320, 0.038808)];
        let rp = [(26880, 0.0924)];
        for (i, (l, r)) in out.iter().enumerate() {
            match lp.iter().find(|p| p.0 == i) {
                Some(&(_, w)) => near(*l, w),
                None => assert_eq!(*l, 0.0, "left {i}"),
            }
            match rp.iter().find(|p| p.0 == i) {
                Some(&(_, w)) => near(*r, w),
                None => assert_eq!(*r, 0.0, "right {i}"),
            }
        }
    }

    /// C14.
    #[test]
    fn signal_chain_c14_reverb_constants() {
        let mut r = Reverb::new(48000.0);
        let (al, ar, tank) = r.lengths();
        assert_eq!(al, [229, 172, 611, 447]);
        assert_eq!(ar, [245, 184, 654, 478]);
        assert_eq!(tank, [1426, 1781, 1973, 2098, 2558, 2875, 3250, 3518]);
        near(r.a, 0.984415);
        near(r.c, 0.480297);
        near(r.k, 0.478471);
        for (g, w) in r.g.iter().zip([0.877653, 0.849597, 0.834799, 0.825304, 0.791281, 0.768655, 0.742723, 0.724728]) {
            near(*g, w);
        }
        assert!((t60(0.65) - 1.572501).abs() < 1e-6);
        r.set_decay(0.0);
        assert!((t60(0.0) - 0.25).abs() < 1e-12);
        near(r.k, 1.2);
        near(r.g[0], 0.440048);
        near(r.g[1], 0.358715);
        assert!(r.g.iter().all(|g| *g < 1.0));
        r.set_decay(0.98);
        assert!((t60(0.98) - 4.0).abs() < 1e-6, "decay is the widened binary32 0.98");
        near(r.k, 0.3);
        near(r.g[0], 0.949989);
        near(r.g[1], 0.937933);
        assert!(r.g.iter().all(|g| *g < 1.0));
        let r44 = Reverb::new(44100.0);
        let (al, ar, tank) = r44.lengths();
        assert_eq!(al, [210, 158, 561, 411]);
        assert_eq!(ar, [225, 169, 601, 439]);
        assert_eq!(tank, [1310, 1636, 1813, 1927, 2351, 2642, 2986, 3233]);
    }

    fn c15_run(c: &mut FxChain, n: usize, amp: f32) -> Vec<(f32, f32)> {
        (0..n).map(|i| if i == 0 { c.process(amp, amp) } else { c.process(0.0, 0.0) }).collect()
    }

    /// C15.
    #[test]
    fn signal_chain_c15_reverb_impulse() {
        let mut c = FxChain::new(48000);
        c.receive(&on(Effect::Reverb));
        let out = c15_run(&mut c, 4000, 1.0);
        near(out[0].0, 0.82);
        near(out[0].1, 0.82);
        assert!(out[1..1426].iter().all(|o| o.0 == 0.0));
        assert!(out[1..1781].iter().all(|o| o.1 == 0.0));
        for (i, w) in [(1426, 0.004560), (1427, 0.002227), (1428, 0.001019)] {
            near(out[i].0, w);
        }
        for (i, w) in [(1781, 0.004414), (1782, 0.002156), (1783, 0.000986)] {
            near(out[i].1, w);
        }
        near(out[2000].0, 0.001398);
        near(out[2000].1, 0.000142);
        near(out[3999].0, -0.000170);
        near(out[3999].1, -0.000055);
        for _ in 0..(48000 * 10) {
            c.process(0.0, 0.0);
        }
        c.reverb.for_each_state(&mut |v| assert_eq!(v, 0.0));
    }

    /// C16.
    #[test]
    fn signal_chain_c16_reverb_restart() {
        let mut fresh = FxChain::new(48000);
        fresh.receive(&on(Effect::Reverb));
        let want = c15_run(&mut fresh, 4000, 1.0);
        let mut c = FxChain::new(48000);
        let mut s = on(Effect::Reverb);
        c.receive(&s);
        c15_run(&mut c, 2000, 1.0);
        s.enabled[Effect::Reverb as usize] = false;
        c.receive(&s);
        let mut ch = FxChange::default();
        ch.enabled[Effect::Reverb as usize] = Some(true);
        s.apply(&ch).unwrap();
        c.receive(&s);
        assert_eq!(c15_run(&mut c, 4000, 1.0), want);
        // after ResetSessionState, turned on again
        c15_run(&mut c, 2000, 1.0);
        c.reset_session();
        c.receive(&on(Effect::Reverb));
        assert_eq!(c15_run(&mut c, 4000, 1.0), want);
    }

    /// C17.
    #[test]
    fn signal_chain_c17_reverb_linearity() {
        let mut s = on(Effect::Reverb);
        s.values[FxParam::ReverbMix as usize] = 1.0;
        let mut a = FxChain::new(48000);
        a.receive(&s);
        let mut b = FxChain::new(48000);
        b.receive(&s);
        let x = c15_run(&mut a, 10000, 1.0);
        let y = c15_run(&mut b, 10000, 0.5);
        for (p, q) in x.iter().zip(&y) {
            assert_eq!(p.0 * 0.5, q.0);
            assert_eq!(p.1 * 0.5, q.1);
        }
    }

    /// C28 (the effect side): ticks clamp, `n_pp` follows.
    #[test]
    fn signal_chain_c28_fx_ticks() {
        let mut c = FxChain::new(48000);
        let mut s = FxSettings::default();
        let mut ch = FxChange::default();
        ch.enabled[Effect::Delay as usize] = Some(true);
        ch.values[FxParam::DelayTime as usize] = Some(ValueChange::Set(0.01));
        s.apply(&ch).unwrap();
        let mut ch = FxChange::default();
        ch.enabled[Effect::Delay as usize] = Some(true);
        ch.values[FxParam::DelayTime as usize] = Some(ValueChange::Tick(0.5));
        s.apply(&ch).unwrap();
        c.receive(&s);
        for _ in 0..5 {
            c.tick();
        }
        assert_eq!(c.settings.get(FxParam::DelayTime), 2.0);
        assert_eq!(c.pingpong.n_pp, 96000);
        let mut s = FxSettings::default();
        let mut ch = FxChange::default();
        ch.enabled[Effect::Flanger as usize] = Some(true);
        ch.values[FxParam::FlangerFeedback as usize] = Some(ValueChange::Set(0.9));
        s.apply(&ch).unwrap();
        let mut ch = FxChange::default();
        ch.values[FxParam::FlangerFeedback as usize] = Some(ValueChange::Tick(0.1));
        s.apply(&ch).unwrap();
        c.receive(&s);
        c.tick();
        near(c.settings.get(FxParam::FlangerFeedback), 0.95);
        // `cab mix=+0.1t` is accepted and the mix never moves
        let mut s = FxSettings::default();
        let mut ch = FxChange::default();
        ch.enabled[Effect::Cab as usize] = Some(true);
        ch.values[FxParam::CabMix as usize] = Some(ValueChange::Set(0.5));
        s.apply(&ch).unwrap();
        let mut ch = FxChange::default();
        ch.values[FxParam::CabMix as usize] = Some(ValueChange::Tick(0.1));
        s.apply(&ch).unwrap();
        c.receive(&s);
        for _ in 0..5 {
            c.tick();
        }
        assert_eq!(c.settings.get(FxParam::CabMix), 0.5);
    }

    // The reverb's measured requirements (3.5 requirements 1-5, C31-C35), for every
    // implementation.

    fn wet_impulse(decay: f32, amp: f32, n: usize) -> (Vec<f32>, Vec<f32>) {
        let mut r = Reverb::new(48000.0);
        r.set_decay(decay);
        let mut l = Vec::with_capacity(n);
        let mut rr = Vec::with_capacity(n);
        for i in 0..n {
            let x = if i == 0 { amp } else { 0.0 };
            let (a, b) = r.process(x, x, 1.0);
            l.push(a);
            rr.push(b);
        }
        (l, rr)
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / x.len() as f64).sqrt()
    }

    fn db(a: f64, b: f64) -> f64 {
        20.0 * (a / b).log10()
    }

    /// C31: the tail follows its decay.
    #[test]
    fn signal_chain_c31_reverb_tail() {
        for decay in [0.0f32, 0.65, 0.98] {
            let t = t60(decay);
            let n = ((1.5 * t + 0.1) * 48000.0) as usize;
            let (l, r) = wet_impulse(decay, 1.0, n);
            for ch in [&l, &r] {
                let w = 2400;
                let early = rms(&ch[1440..3840]);
                let at = |sec: f64| {
                    let i = (sec * 48000.0) as usize;
                    rms(&ch[i..i + w])
                };
                let late = at(1.5 * t);
                let mid = at(0.5 * t);
                assert!(late == 0.0 || db(late, early) <= -60.0, "decay {decay}: 1.5 T60 is {:.1} dB", db(late, early));
                assert!(db(mid, early) > -60.0, "decay {decay}: 0.5 T60 is {:.1} dB", db(mid, early));
            }
        }
    }

    /// C32: dense and wide.
    #[test]
    fn signal_chain_c32_reverb_density_width() {
        let (l, r) = wet_impulse(0.65, 1.0, 9600);
        let (a, b) = (&l[4800..9600], &r[4800..9600]);
        assert!(a.iter().all(|v| *v != 0.0) && b.iter().all(|v| *v != 0.0));
        let ma = a.iter().map(|v| *v as f64).sum::<f64>() / a.len() as f64;
        let mb = b.iter().map(|v| *v as f64).sum::<f64>() / b.len() as f64;
        let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
        for (x, y) in a.iter().zip(b) {
            let (dx, dy) = (*x as f64 - ma, *y as f64 - mb);
            sab += dx * dy;
            saa += dx * dx;
            sbb += dy * dy;
        }
        let rho = sab / (saa * sbb).sqrt();
        assert!(rho.abs() < 0.3, "rho {rho}");
    }

    /// C33: linear (and the loop gains below 1, C14).
    #[test]
    fn signal_chain_c33_reverb_linearity() {
        for decay in [0.0f32, 0.65, 0.98] {
            let n = (10.0 * t60(decay) * 48000.0) as usize;
            let (l1, r1) = wet_impulse(decay, 1.0, n);
            let (l2, r2) = wet_impulse(decay, 0.5, n);
            for i in 0..n {
                assert!((l2[i] as f64 - 0.5 * l1[i] as f64).abs() <= 1e-9, "left {i}");
                assert!((r2[i] as f64 - 0.5 * r1[i] as f64).abs() <= 1e-9, "right {i}");
            }
            let mut rv = Reverb::new(48000.0);
            rv.set_decay(decay);
            assert!(rv.g.iter().all(|g| *g < 1.0 && *g > 0.0));
        }
    }

    /// C34: a clean low end.
    #[test]
    fn signal_chain_c34_reverb_low_end() {
        let level = |hz: f64| {
            let mut r = Reverb::new(48000.0);
            r.set_decay(0.65);
            let mut out = Vec::new();
            for n in 0..(3 * 48000) {
                let x = (0.5 * (2.0 * std::f64::consts::PI * hz * n as f64 / 48000.0).sin()) as f32;
                let (a, _) = r.process(x, x, 1.0);
                if n >= 2 * 48000 {
                    out.push(a);
                }
            }
            rms(&out)
        };
        let d = db(level(40.0), level(1000.0));
        assert!(d <= -12.0, "40 Hz is only {d:.1} dB below 1 kHz");
    }

    /// C35: no denormals; silence after the tail.
    #[test]
    fn signal_chain_c35_reverb_denormals() {
        for decay in [0.0f32, 0.65, 0.98] {
            let mut r = Reverb::new(48000.0);
            r.set_decay(decay);
            r.process(1.0, 1.0, 1.0);
            let n = ((10.0 + 3.0 * t60(decay)) * 48000.0) as usize;
            for i in 0..n {
                r.process(0.0, 0.0, 1.0);
                if i % 4800 == 0 {
                    r.for_each_state(&mut |v| assert!(v == 0.0 || v.abs() >= 1e-15, "{v} written at {i}"));
                }
            }
            r.for_each_state(&mut |v| assert_eq!(v, 0.0));
        }
    }
}
