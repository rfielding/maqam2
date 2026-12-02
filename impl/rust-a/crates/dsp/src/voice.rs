//! Voices (`synthesis.md` 1, 3, 5, 6): the six kinds, their parameters, one sample of each kind,
//! the pan law, the 1024-voice pool, `snap`, spawning at milestones and events, and the onset
//! record (3.4).
//!
//! Spawning, lifetimes, the pool and the onset record are the exact tier and are computed as
//! written. The waveforms follow the reference with two comparable realizations, both well
//! inside 1e-4 of the reference: the phase accumulator is kept in [0, 1) (the reference lets it
//! grow; `W` only sees its fractional part or `sin(phase * TAU64)`), and the kanun's
//! `sin(2p)`, `sin(3p)` come from one `sin_cos(p)` (double- and triple-angle identities).

use maqam_core::rng::Lcg;
use maqam_core::sequencer::Milestone;
use maqam_core::settings::Wave;

use crate::math::{clampf, cos32, sin32, QPI32, TAU64};

/// The voice pool's capacity (`synthesis.md` 6, G3).
pub const POOL_CAPACITY: usize = 1024;

/// The six voice kinds (`synthesis.md` 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceKind {
    /// MelodyFm.
    Kanun,
    /// SubBass.
    Bass,
    /// FloorTom.
    Kick,
    Snare,
    Crash,
    /// The phrase-change tom.
    PhraseChange,
}

impl VoiceKind {
    /// The onset record's `voice` (3.4).
    pub fn name(self) -> &'static str {
        match self {
            VoiceKind::Kanun => "kanun",
            VoiceKind::Bass => "bass",
            VoiceKind::Kick => "kick",
            VoiceKind::Snare => "snare",
            VoiceKind::Crash => "crash",
            VoiceKind::PhraseChange => "phrase-change-tom",
        }
    }

    /// Default gains (3.2).
    pub fn default_gain(self) -> f32 {
        match self {
            VoiceKind::Kick => 0.65,
            VoiceKind::Snare => 0.28,
            VoiceKind::Crash => 0.42,
            VoiceKind::PhraseChange => 0.50,
            VoiceKind::Kanun => 0.20,
            VoiceKind::Bass => 0.50,
        }
    }

    /// The routing slot (section 1, section 9 step 9); snare, crash and the phrase-change tom
    /// have none (always dry).
    pub fn slot(self) -> Option<Slot> {
        match self {
            VoiceKind::Kanun => Some(Slot::Kanun),
            VoiceKind::Bass => Some(Slot::Bass),
            VoiceKind::Kick => Some(Slot::Drums),
            _ => None,
        }
    }

    /// The sympathetic partition the voice excites (7.4): kanun 1, bass 2, drums 3, none.
    pub fn sym_partition(self) -> Option<usize> {
        match self {
            VoiceKind::Kanun => Some(1),
            VoiceKind::Bass => Some(2),
            VoiceKind::Kick | VoiceKind::Snare | VoiceKind::Crash => Some(3),
            VoiceKind::PhraseChange => None,
        }
    }
}

/// A routing slot: the bus a voice goes to while that bus's VCF is on (and `vcf all` off).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Bass = 0,
    Kanun = 1,
    Drums = 2,
}

impl Slot {
    pub const ALL: [Slot; 3] = [Slot::Bass, Slot::Kanun, Slot::Drums];

    /// The bus index (`signal-chain.md` 0.2: bass 2, kanun 3, drums 4).
    pub fn bus_index(self) -> usize {
        self as usize + 2
    }

    pub fn name(self) -> &'static str {
        match self {
            Slot::Bass => "bass",
            Slot::Kanun => "kanun",
            Slot::Drums => "drums",
        }
    }
}

/// One voice (3.2).
#[derive(Clone, Copy, Debug)]
pub struct Voice {
    pub kind: VoiceKind,
    pub age: u64,
    pub freq: f64,
    /// Phase in cycles, kept in [0, 1).
    pub phase: f64,
    pub sus: f64,
    pub gain: f32,
    pub pan: f32,
    /// `cos32((pan + 1) * QPI32)` and `sin32(...)`, computed once (5.9).
    pub pl: f32,
    pub pr: f32,
    pub done: bool,
}

/// `W(phase)` (5.1) with the phase already in [0, 1).
#[inline]
fn wave_at(phase: f64, wave: Option<Wave>) -> f32 {
    match wave {
        Some(Wave::Tri) => (1.0 - 4.0 * (phase - 0.5).abs()) as f32,
        Some(Wave::Squ) => {
            if phase < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        Some(Wave::Saw) => (2.0 * phase - 1.0) as f32,
        // sin override and no override are the same function of the wrapped phase
        _ => (phase * TAU64).sin() as f32,
    }
}

impl Voice {
    pub fn new(kind: VoiceKind, freq: f64, sus: f64, gain: f32, pan: f32) -> Voice {
        let a = (pan + 1.0) * QPI32;
        Voice { kind, age: 0, freq, phase: 0.0, sus, gain, pan, pl: cos32(a), pr: sin32(a), done: false }
    }

    #[inline]
    fn advance(&mut self, inc: f64) {
        let p = self.phase + inc;
        self.phase = if p >= 1.0 { p - p.floor() } else { p };
    }

    /// One sample (5.1-5.7): `out`, before panning. `wave` is the override of the voice's
    /// slot (section 9 step 9), ignored by the kinds that are never overridden. Snare and crash
    /// draw from `r` once per sample.
    #[inline]
    pub fn sample(&mut self, dt: f64, wave: Option<Wave>, r: &mut Lcg) -> f32 {
        let t = self.age as f64 * dt;
        let (osc, amp, fin) = match self.kind {
            VoiceKind::Kick => {
                let f = self.freq * (1.0 + 1.8 * (-t * 12.0).exp());
                self.advance(f * dt);
                (wave_at(self.phase, wave), (-t * 7.0).exp() as f32, t > 0.55)
            }
            VoiceKind::PhraseChange => {
                let f = self.freq * 3.0 * (1.0 + 1.5 * (-t * 20.0).exp());
                self.advance(f * dt);
                (wave_at(self.phase, None), (-t * 14.0).exp() as f32, t > 0.25)
            }
            VoiceKind::Snare => (r.rand_signed(), (-t * 28.0).exp() as f32, t > 0.14),
            VoiceKind::Crash => {
                self.advance((self.freq * 10.0) * dt);
                let shimmer = (self.phase * TAU64).sin() as f32;
                let noise = r.rand_signed();
                let osc = noise * 0.7 + shimmer * 0.3;
                let amp = if t < 0.004 { (t / 0.004) as f32 } else { (-t * 5.0).exp() as f32 };
                (osc, amp, t > 0.80)
            }
            VoiceKind::Kanun => {
                self.advance(self.freq * dt);
                let osc = if wave.is_some() {
                    wave_at(self.phase, wave)
                } else {
                    let (s, c) = (self.phase * TAU64).sin_cos();
                    let s2 = 2.0 * s * c;
                    let s3 = s * (3.0 - 4.0 * s * s);
                    (((s + s2 * 0.25) + s3 * 0.10) as f32) / 1.35f32
                };
                let sus = self.sus;
                let amp = if t < 0.015 {
                    t / 0.015
                } else if t < 0.20 {
                    1.0 - ((t - 0.015) / 0.185) * 0.5
                } else if t < sus {
                    0.50
                } else if t < sus + 0.5 {
                    (0.5 * (1.0 - (t - sus) / 0.5)).max(0.0)
                } else {
                    0.0
                };
                (osc, amp as f32, t > sus + 0.55)
            }
            VoiceKind::Bass => {
                self.advance(self.freq * dt);
                let sus = self.sus;
                let amp = if t < 0.10 {
                    t / 0.10
                } else if t < sus {
                    1.0
                } else if t < sus + 0.20 {
                    (1.0 - (t - sus) / 0.20).max(0.0)
                } else {
                    0.0
                };
                (wave_at(self.phase, wave), amp as f32, t > sus + 0.25)
            }
        };
        self.age += 1;
        if fin {
            self.done = true;
        }
        clampf(((osc * amp) * self.gain) * 1.0, -1.0, 1.0)
    }
}

/// The voice pool (section 6): an ordered list of at most [`POOL_CAPACITY`] voices,
/// preallocated; nothing on the audio path allocates.
pub struct Pool {
    voices: Vec<Voice>,
}

impl Default for Pool {
    fn default() -> Self {
        Pool::new()
    }
}

impl Pool {
    pub fn new() -> Pool {
        Pool { voices: Vec::with_capacity(POOL_CAPACITY) }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.voices.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.voices.is_empty()
    }

    #[inline]
    pub fn is_full(&self) -> bool {
        self.voices.len() >= POOL_CAPACITY
    }

    /// Append a voice; `false` (and nothing created) when full.
    #[inline]
    pub fn push(&mut self, v: Voice) -> bool {
        if self.is_full() {
            false
        } else {
            self.voices.push(v);
            true
        }
    }

    pub fn voices(&self) -> &[Voice] {
        &self.voices
    }

    pub fn voices_mut(&mut self) -> &mut [Voice] {
        &mut self.voices
    }

    /// End of frame: remove finished voices keeping the order.
    #[inline]
    pub fn remove_done(&mut self) {
        if self.voices.iter().any(|v| v.done) {
            self.voices.retain(|v| !v.done);
        }
    }

    /// Clear (`timeline.md`): empty the pool.
    pub fn clear(&mut self) {
        self.voices.clear();
    }
}

/// `snap(x, scale)` (3.2): the scale frequency times 2^k (k = -2..2) nearest `x` by
/// `max(c / x, x / c)`, the first on ties; `x` itself for an empty scale.
pub fn snap(x: f64, scale: &[f64]) -> f64 {
    const POW: [f64; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];
    let mut best: Option<(f64, f64)> = None;
    for &f in scale {
        for p in POW {
            let c = f * p;
            let d = (c / x).max(x / c);
            match best {
                None => best = Some((c, d)),
                Some((_, bd)) if d < bd => best = Some((c, d)),
                _ => {}
            }
        }
    }
    best.map(|(c, _)| c).unwrap_or(x)
}

/// The sub-bass ladder's (factor, gain) pairs (3.3.2).
pub const LADDER: [(f64, f32); 6] = [(1.0, 0.04), (0.5, 0.10), (0.25, 0.15), (0.125, 0.11), (0.0625, 0.06), (0.03125, 0.02)];

/// The inputs of one frame's spawning (3.2, 3.3).
#[derive(Clone, Copy, Debug)]
pub struct SpawnInput<'a> {
    pub milestone: Option<Milestone>,
    /// The event's `hz` and whether it is a kick.
    pub event: Option<(f64, bool)>,
    pub paused: bool,
    /// The current sustain `S`.
    pub sustain: f64,
    /// Scale and root of the entry current after the tick.
    pub scale: &'a [f64],
    pub root: f64,
    /// One subdivision in seconds (`60 / (bpm * 2)`, the recorder 0.25).
    pub sub: f64,
    /// The phrase duration `P` of the sub-bass ladder.
    pub ladder_p: f64,
}

/// Spawn one frame's voices (3.3) in order, appending to `pool`: [`spawn_phrase_start`] then
/// [`spawn_event`]. Pans draw from `r` even when the pool is full. `created` is called for every
/// voice actually created (the onset record).
pub fn spawn(input: &SpawnInput, pool: &mut Pool, r: &mut Lcg, created: &mut dyn FnMut(&Voice)) {
    spawn_phrase_start(input, pool, r, created);
    spawn_event(input, pool, r, created);
}

fn add(
    kind: VoiceKind,
    freq: f64,
    sus: f64,
    gain: Option<f32>,
    panned: bool,
    pool: &mut Pool,
    r: &mut Lcg,
    created: &mut dyn FnMut(&Voice),
) {
    let pan = if panned { (r.rand_unit() - 0.5) * 1.8 } else { 0.0 };
    let v = Voice::new(kind, freq, sus, gain.unwrap_or(kind.default_gain()), pan);
    if pool.push(v) {
        created(&v);
    }
}

/// 3.3 (a): with a PhraseStart milestone and not paused, the phrase-start voices (3.3.1) and the
/// sub-bass ladder (3.3.2) with `P = input.ladder_p`.
pub fn spawn_phrase_start(input: &SpawnInput, pool: &mut Pool, r: &mut Lcg, created: &mut dyn FnMut(&Voice)) {
    if input.milestone != Some(Milestone::PhraseStart) || input.paused {
        return;
    }
    let s = input.sustain;
    let root = input.root;
    add(VoiceKind::Kanun, root, s * 2.5, Some(0.22), false, pool, r, created);
    add(VoiceKind::Kanun, root * 0.5, s * 2.0, Some(0.14), false, pool, r, created);
    for (factor, gain) in LADDER {
        let f = root * factor;
        if f < 8.0 {
            break;
        }
        add(VoiceKind::Bass, f, input.ladder_p, Some(gain), false, pool, r, created);
    }
}

/// 3.3 (b): with an event and not paused, the milestone voices (3.3.3) then the event voices
/// (3.3.4).
pub fn spawn_event(input: &SpawnInput, pool: &mut Pool, r: &mut Lcg, created: &mut dyn FnMut(&Voice)) {
    let Some((hz, kick)) = input.event else { return };
    if input.paused {
        return;
    }
    let s = input.sustain;
    let root = input.root;
    match input.milestone {
        Some(Milestone::Turnaround) => {
            add(VoiceKind::Kick, 35.0, 0.0, None, false, pool, r, created);
            add(VoiceKind::Bass, ((root * 0.5) * 3.0) / 4.0, input.sub * 0.5, Some(0.45), false, pool, r, created);
        }
        Some(Milestone::CrossPhraseWarning) => add(VoiceKind::Kick, 60.0, 0.0, None, false, pool, r, created),
        Some(Milestone::PhraseStart) => add(VoiceKind::Crash, 400.0, 0.0, None, false, pool, r, created),
        Some(Milestone::PhraseChange) => add(VoiceKind::PhraseChange, 60.0, 0.0, None, false, pool, r, created),
        None => {}
    }
    if kick {
        add(VoiceKind::Kick, 40.0, 0.0, None, false, pool, r, created);
        add(VoiceKind::Kanun, hz, s, None, true, pool, r, created);
        add(VoiceKind::Kanun, snap(root / 8.0, input.scale), s * 0.85, Some(0.1), true, pool, r, created);
        add(VoiceKind::Kanun, snap(root / 4.0, input.scale), s * 0.20, Some(0.1), true, pool, r, created);
        add(VoiceKind::Bass, root * 0.5, input.sub * 0.95, Some(0.15), false, pool, r, created);
    } else {
        add(VoiceKind::Snare, 0.0, 0.0, None, true, pool, r, created);
        add(VoiceKind::Kanun, hz, s, None, true, pool, r, created);
        add(VoiceKind::Kanun, snap(hz * 1.5, input.scale), s * 0.50, Some(0.06), true, pool, r, created);
    }
}

/// The bus of an onset line (3.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnsetBus {
    Dry,
    Bass,
    Kanun,
    Drums,
}

impl OnsetBus {
    pub fn name(self) -> &'static str {
        match self {
            OnsetBus::Dry => "dry",
            OnsetBus::Bass => "bass",
            OnsetBus::Kanun => "kanun",
            OnsetBus::Drums => "drums",
        }
    }

    pub fn of_slot(slot: Slot) -> OnsetBus {
        match slot {
            Slot::Bass => OnsetBus::Bass,
            Slot::Kanun => OnsetBus::Kanun,
            Slot::Drums => OnsetBus::Drums,
        }
    }
}

/// One line of the onset record (3.4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Onset {
    pub frame: u64,
    pub kind: VoiceKind,
    pub bus: OnsetBus,
    pub freq: f64,
}

impl Onset {
    /// The line, with its `\n`: `{"frame":"…","voice":"…","bus":"…","freq_hz":"…"}`.
    pub fn line(&self) -> String {
        format!(
            "{{\"frame\":\"{}\",\"voice\":\"{}\",\"bus\":\"{}\",\"freq_hz\":\"{:.6}\"}}\n",
            self.frame,
            self.kind.name(),
            self.bus.name(),
            self.freq
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(kind: VoiceKind, freq: f64, sus: f64, gain: f32, sr: f64, wave: Option<Wave>) -> Vec<f32> {
        let mut v = Voice::new(kind, freq, sus, gain, 0.0);
        let mut r = Lcg::new();
        let dt = 1.0 / sr;
        let mut out = Vec::new();
        while !v.done {
            out.push(v.sample(dt, wave, &mut r));
            assert!(out.len() < 10_000_000);
        }
        out
    }

    fn near(a: f32, b: f64) {
        assert!((a as f64 - b).abs() < 1e-4, "{a} vs {b}");
    }

    fn check(out: &[f32], pts: &[(usize, f64)]) {
        for &(i, w) in pts {
            assert!((out[i] as f64 - w).abs() < 1e-4, "out[{i}] = {} want {w}", out[i]);
        }
    }

    #[test]
    fn synthesis_t1_to_t3_generator() {
        let mut r = Lcg::new();
        assert_eq!(r.next_u64(), 0xC28F90157BF12006);
        assert_eq!(r.next_u64(), 0x5AD7617F2675B91B);
        assert_eq!(r.next_u64(), 0xF75572E9262F72DC);
        let mut r = Lcg::new();
        for w in [-0.239997, -0.645151, -0.033852, -0.617785, -0.354011] {
            assert!((r.rand_signed() as f64 - w).abs() < 1e-6);
        }
        let mut r = Lcg::new();
        for w in [0.380002, 0.177424, 0.483074, 0.191108, 0.322995] {
            assert!((r.rand_unit() as f64 - w).abs() < 1e-6);
        }
        let mut r = Lcg::new();
        let mut mx = 0.0f32;
        for _ in 0..1_000_000 {
            mx = mx.max(r.rand_unit());
        }
        assert_eq!(mx, 0.49999994);
    }

    #[test]
    fn synthesis_t4_kick_40() {
        let o = run(VoiceKind::Kick, 40.0, 0.0, 0.65, 48000.0, None);
        check(&o, &[(0, 0.009529), (1, 0.019052), (2, 0.028566), (3, 0.038070), (4, 0.047562), (48, 0.423480), (480, 0.294389), (4800, 0.303453), (9600, 0.042448), (24000, -0.001637)]);
        assert_eq!(o.len(), 26402);
    }

    #[test]
    fn synthesis_t5_kick_44100() {
        let o = run(VoiceKind::Kick, 40.0, 0.0, 0.65, 44100.0, None);
        check(&o, &[(0, 0.010372), (1, 0.020736), (2, 0.031090), (3, 0.041430), (4, 0.051755), (100, 0.639532)]);
        assert_eq!(o.len(), 24257);
    }

    #[test]
    fn synthesis_t6_turnaround_and_loop_warning_kicks() {
        let o = run(VoiceKind::Kick, 35.0, 0.0, 0.65, 48000.0, None);
        check(&o, &[(0, 0.008338), (48, 0.378270), (480, -0.203017), (4800, 0.283160)]);
        assert_eq!(o.len(), 26402);
        let o = run(VoiceKind::Kick, 60.0, 0.0, 0.65, 48000.0, None);
        check(&o, &[(0, 0.014293), (48, 0.567262), (4800, 0.311624)]);
    }

    #[test]
    fn synthesis_t7_kick_overrides() {
        let o = run(VoiceKind::Kick, 40.0, 0.0, 0.65, 48000.0, Some(Wave::Tri));
        check(&o, &[(0, -0.643933), (4800, -0.071471)]);
        let o = run(VoiceKind::Kick, 40.0, 0.0, 0.65, 48000.0, Some(Wave::Squ));
        check(&o, &[(0, 0.650000), (1, 0.649905), (4800, 0.322780)]);
        let o = run(VoiceKind::Kick, 40.0, 0.0, 0.65, 48000.0, Some(Wave::Saw));
        check(&o, &[(0, -0.646967), (4800, -0.197126)]);
        let a = run(VoiceKind::Kick, 40.0, 0.0, 0.65, 48000.0, Some(Wave::Sin));
        let b = run(VoiceKind::Kick, 40.0, 0.0, 0.65, 48000.0, None);
        for (x, y) in a.iter().zip(&b) {
            assert!((x - y).abs() < 1e-6);
        }
    }

    #[test]
    fn synthesis_t8_snare() {
        let mut v = Voice::new(VoiceKind::Snare, 0.0, 0.0, 0.28, 0.0);
        let mut r = Lcg::new();
        let mut o = Vec::new();
        while !v.done {
            o.push(v.sample(1.0 / 48000.0, None, &mut r));
        }
        check(&o, &[(0, -0.067199), (1, -0.180537), (2, -0.009468), (3, -0.172677), (4, -0.098892), (480, -0.186145), (4800, -0.005073)]);
        assert_eq!(o.len(), 6722);
        let mut r2 = Lcg::new();
        for _ in 0..6722 {
            r2.next_u64();
        }
        assert_eq!(r, r2, "one draw per sample");
    }

    #[test]
    fn synthesis_t9_crash() {
        let o = run(VoiceKind::Crash, 400.0, 0.0, 0.42, 48000.0, None);
        check(&o, &[(0, 0.0), (1, -0.000420), (2, 0.001209), (192, 0.036262), (480, -0.186068), (4800, -0.014921)]);
        assert_eq!(o.len(), 38402);
    }

    #[test]
    fn synthesis_t10_phrase_change_tom() {
        let o = run(VoiceKind::PhraseChange, 60.0, 0.0, 0.50, 48000.0, Some(Wave::Saw));
        check(&o, &[(0, 0.029435), (1, 0.058744), (2, 0.087825), (480, 0.434370), (4800, -0.111536)]);
        assert_eq!(o.len(), 12002);
    }

    #[test]
    fn synthesis_t11_kanun() {
        let o = run(VoiceKind::Kanun, 440.0, 1.25, 0.2, 48000.0, None);
        check(&o, &[(1, 0.000042), (720, -0.070621), (4800, 0.011810), (9600, 0.007666), (60000, 0.007666), (72000, 0.003833), (84000, 0.0)]);
        assert_eq!(o.len(), 86402);
    }

    #[test]
    fn synthesis_t12_kanun_envelope() {
        // amp alone: osc of a sin override is not used; evaluate the envelope through gain 1 and
        // a squ override at phase < 0.5 (osc = 1) at the requested times.
        let env = |t: f64, sus: f64| -> f64 {
            if t < 0.015 {
                t / 0.015
            } else if t < 0.20 {
                1.0 - ((t - 0.015) / 0.185) * 0.5
            } else if t < sus {
                0.5
            } else if t < sus + 0.5 {
                (0.5 * (1.0 - (t - sus) / 0.5)).max(0.0)
            } else {
                0.0
            }
        };
        near(env(0.0075, 1.25) as f32, 0.5);
        near(env(0.1, 1.25) as f32, 0.770270);
        near(env(0.2, 1.25) as f32, 0.5);
        near(env(1.0, 1.25) as f32, 0.5);
        near(env(1.5, 1.25) as f32, 0.25);
        near(env(1.75, 1.25) as f32, 0.0);
        near(env(3.0, 1.25) as f32, 0.0);
        // and the voice itself agrees: osc * amp * gain with a squ override at a low frequency
        let mut v = Voice::new(VoiceKind::Kanun, 0.01, 1.25, 1.0, 0.0);
        let mut r = Lcg::new();
        let mut o = Vec::new();
        while !v.done {
            o.push(v.sample(1.0 / 48000.0, Some(Wave::Squ), &mut r));
        }
        near(o[360], 0.5);
        near(o[4800], 0.770270);
        near(o[72000], 0.25);
    }

    #[test]
    fn synthesis_t13_kanun_overrides() {
        let o = run(VoiceKind::Kanun, 440.0, 1.25, 0.2, 48000.0, Some(Wave::Sin));
        check(&o, &[(1, 0.000032), (720, -0.126676), (9600, 0.005756)]);
        let o = run(VoiceKind::Kanun, 440.0, 1.25, 0.2, 48000.0, Some(Wave::Saw));
        check(&o, &[(720, 0.043667), (9600, -0.098167)]);
    }

    #[test]
    fn synthesis_t14_kanun_short_sustain() {
        let o = run(VoiceKind::Kanun, 440.0, 0.05, 0.2, 48000.0, None);
        check(&o, &[(720, -0.070621), (9600, 0.007666)]);
        assert_eq!(o.len(), 28802);
    }

    #[test]
    fn synthesis_t15_bass() {
        let o = run(VoiceKind::Bass, 146.8324, 1.0, 0.15, 48000.0, None);
        check(&o, &[(1, 0.0000012), (4800, -0.138145), (9600, 0.109642), (48000, -0.128891), (52800, -0.008791), (57600, 0.0)]);
        assert_eq!(o.len(), 60002);
        let o = run(VoiceKind::Bass, 110.0, 0.05, 0.5, 48000.0, None);
        check(&o, &[(2400, -0.003600), (4800, 0.007199), (9600, 0.001800)]);
        assert_eq!(o.len(), 14402);
    }

    #[test]
    fn synthesis_t16_pans() {
        let mut r = Lcg::new();
        for w in [-0.215997, -0.580636, -0.030467, -0.556006, -0.318610, -0.832596] {
            let p = (r.rand_unit() - 0.5) * 1.8;
            assert!((p as f64 - w).abs() < 1e-6);
        }
        let v = Voice::new(VoiceKind::Kick, 40.0, 0.0, 0.65, 0.0);
        assert_eq!(v.pl.to_bits(), 0x3F3504F3);
        assert_eq!(v.pr.to_bits(), 0x3F3504F3);
        let v = Voice::new(VoiceKind::Kick, 40.0, 0.0, 0.65, -0.9);
        near(v.pl, 0.996917);
        near(v.pr, 0.078459);
        let v = Voice::new(VoiceKind::Kick, 40.0, 0.0, 0.65, -0.215997);
        near(v.pl, 0.816338);
        near(v.pr, 0.577574);
    }

    const SCALE: [f64; 4] = [293.6648, 330.3729, 348.0, 391.5531];

    #[test]
    fn synthesis_t18_snap() {
        assert!((snap(36.7081, &SCALE) - 73.4162).abs() < 1e-9);
        assert!((snap(73.4162, &SCALE) - 73.4162).abs() < 1e-9);
        assert!((snap(495.55935, &SCALE) - 587.3296).abs() < 1e-9);
        assert_eq!(snap(123.4, &[]), 123.4);
    }

    fn spawned(input: &SpawnInput, r: &mut Lcg) -> Vec<Voice> {
        let mut pool = Pool::new();
        spawn(input, &mut pool, r, &mut |_| {});
        pool.voices().to_vec()
    }

    fn expect(v: &Voice, kind: VoiceKind, freq: f64, sus: Option<f64>, gain: f32, pan: f64) {
        assert_eq!(v.kind, kind);
        assert!((v.freq - freq).abs() < 1e-6 * freq.max(1.0), "{} vs {freq}", v.freq);
        if let Some(s) = sus {
            assert!((v.sus - s).abs() < 1e-12, "sus {} vs {s}", v.sus);
        }
        assert_eq!(v.gain, gain);
        assert!((v.pan as f64 - pan).abs() < 1e-6, "pan {} vs {pan}", v.pan);
    }

    #[test]
    fn synthesis_t19_t20_spawn_lists() {
        let mut r = Lcg::new();
        let input = SpawnInput {
            milestone: Some(Milestone::PhraseStart),
            event: Some((293.6648, true)),
            paused: false,
            sustain: 1.25,
            scale: &SCALE,
            root: 293.6648,
            sub: 0.25,
            ladder_p: 3.0,
        };
        // spawn_voices only (3.3 b): drop the phrase-start part by asking for it separately
        let mut only_b = input;
        only_b.milestone = Some(Milestone::PhraseStart);
        let mut pool = Pool::new();
        // emulate (b) alone: (a) draws nothing (no pans), so remove its voices afterwards
        spawn(&only_b, &mut pool, &mut r, &mut |_| {});
        let v: Vec<Voice> = pool.voices()[8..].to_vec();
        expect(&v[0], VoiceKind::Crash, 400.0, None, 0.42, 0.0);
        expect(&v[1], VoiceKind::Kick, 40.0, None, 0.65, 0.0);
        expect(&v[2], VoiceKind::Kanun, 293.6648, Some(1.25), 0.2, -0.215997);
        expect(&v[3], VoiceKind::Kanun, 73.4162, Some(1.0625), 0.1, -0.580636);
        expect(&v[4], VoiceKind::Kanun, 73.4162, Some(0.25), 0.1, -0.030467);
        expect(&v[5], VoiceKind::Bass, 146.8324, Some(0.2375), 0.15, 0.0);
        assert_eq!(v.len(), 6);
        let input2 = SpawnInput { milestone: Some(Milestone::Turnaround), event: Some((330.3729, false)), ..input };
        let v = spawned(&input2, &mut r);
        expect(&v[0], VoiceKind::Kick, 35.0, None, 0.65, 0.0);
        expect(&v[1], VoiceKind::Bass, 110.1243, Some(0.125), 0.45, 0.0);
        expect(&v[2], VoiceKind::Snare, 0.0, None, 0.28, -0.556006);
        expect(&v[3], VoiceKind::Kanun, 330.3729, Some(1.25), 0.2, -0.318610);
        expect(&v[4], VoiceKind::Kanun, 587.3296, Some(0.625), 0.06, -0.832596);
        assert_eq!(v.len(), 5);
    }

    #[test]
    fn synthesis_t21_ladder() {
        let mut r = Lcg::new();
        let input = SpawnInput {
            milestone: Some(Milestone::PhraseStart),
            event: None,
            paused: false,
            sustain: 1.25,
            scale: &SCALE,
            root: 293.6648,
            sub: 0.25,
            ladder_p: 3.0,
        };
        let v = spawned(&input, &mut r);
        let bass: Vec<&Voice> = v.iter().filter(|v| v.kind == VoiceKind::Bass).collect();
        let want = [(293.6648, 0.04), (146.8324, 0.10), (73.4162, 0.15), (36.7081, 0.11), (18.35405, 0.06), (9.177025, 0.02)];
        assert_eq!(bass.len(), 6);
        for (b, (f, g)) in bass.iter().zip(want) {
            expect(b, VoiceKind::Bass, f, Some(3.0), g, 0.0);
        }
        let v = spawned(&SpawnInput { root: 40.0, ..input }, &mut r);
        let bass: Vec<f64> = v.iter().filter(|v| v.kind == VoiceKind::Bass).map(|v| v.freq).collect();
        assert_eq!(bass, vec![40.0, 20.0, 10.0]);
        assert_eq!(r, Lcg::new(), "phrase-start voices and the ladder draw nothing");
    }

    #[test]
    fn synthesis_t33_pool_bound() {
        let mut pool = Pool::new();
        for _ in 0..POOL_CAPACITY {
            assert!(pool.push(Voice::new(VoiceKind::Bass, 50.0, 10.0, 0.5, 0.0)));
        }
        let mut r = Lcg::new();
        let input = SpawnInput {
            milestone: None,
            event: Some((330.0, false)),
            paused: false,
            sustain: 1.25,
            scale: &SCALE,
            root: 293.6648,
            sub: 0.25,
            ladder_p: 3.0,
        };
        let mut lines = 0;
        spawn(&input, &mut pool, &mut r, &mut |_| lines += 1);
        assert_eq!(pool.len(), POOL_CAPACITY);
        assert_eq!(lines, 0);
        let mut unbounded = Lcg::new();
        for _ in 0..3 {
            unbounded.rand_unit();
        }
        assert_eq!(r.next_u64(), unbounded.next_u64());
    }

    /// synthesis.md 30: melody evolution (core's `evolve`, drawn from `E`).
    #[test]
    fn synthesis_t30_evolution() {
        use maqam_core::phrase::{evolve, expand_into, waypoints, NoteEvent};
        let groups = [3u8, 3, 2];
        let mut w = waypoints(3, 3);
        assert_eq!(w, vec![0, 3, 1, 0]);
        let mut degrees = vec![0u16; 8];
        let mut events = vec![NoteEvent { hz: 0.0, kick: false }; 8];
        expand_into(&w, &groups, &SCALE, &mut degrees, &mut events);
        assert_eq!(degrees, vec![0, 1, 2, 3, 2, 2, 1, 1]);
        let mut e = Lcg::new();
        evolve(&mut w, &groups, &SCALE, &mut degrees, &mut events, &mut e);
        assert_eq!(w, vec![0, 3, 2, 0]);
        assert_eq!(degrees, vec![0, 1, 2, 3, 3, 2, 2, 1]);
        let mut four = Lcg::new();
        for _ in 0..4 {
            four.next_u64();
        }
        assert_eq!(e, four, "four draws");
        for _ in 0..5 {
            evolve(&mut w, &groups, &SCALE, &mut degrees, &mut events, &mut e);
        }
        assert_eq!(w, vec![0, 3, 2, 0]);
        assert_eq!(degrees, vec![0, 1, 2, 3, 3, 2, 2, 1]);
        assert_eq!(events[4].hz, SCALE[3]);
    }

    /// synthesis.md 31: zigzag and expand (core's `waypoints`, `expand_into`).
    #[test]
    fn synthesis_t31_zigzag_expand() {
        use maqam_core::phrase::{expand_into, waypoints, NoteEvent};
        assert_eq!(waypoints(4, 4), vec![0, 4, 2, 4, 0]);
        assert_eq!(waypoints(1, 3), vec![0, 0]);
        assert_eq!(waypoints(0, 2), vec![0]);
        assert_eq!(waypoints(5, 9), vec![0, 4, 2, 4, 2, 0]);
        let mut d = vec![0u16; 9];
        let mut ev = vec![NoteEvent { hz: 0.0, kick: false }; 9];
        expand_into(&[0, 4, 2, 0], &[4, 3, 2], &[100.0; 8], &mut d, &mut ev);
        assert_eq!(d, vec![0, 1, 2, 3, 4, 3, 3, 2, 1]);
    }

    #[test]
    fn paused_spawns_nothing() {
        let mut r = Lcg::new();
        let input = SpawnInput {
            milestone: Some(Milestone::PhraseStart),
            event: Some((330.0, true)),
            paused: true,
            sustain: 1.25,
            scale: &SCALE,
            root: 293.6648,
            sub: 0.25,
            ladder_p: 3.0,
        };
        assert!(spawned(&input, &mut r).is_empty());
    }

    #[test]
    fn onset_line_format() {
        let o = Onset { frame: 0, kind: VoiceKind::Kanun, bus: OnsetBus::Dry, freq: 293.6648 };
        assert_eq!(o.line(), "{\"frame\":\"0\",\"voice\":\"kanun\",\"bus\":\"dry\",\"freq_hz\":\"293.664800\"}\n");
        let o = Onset { frame: 12, kind: VoiceKind::Snare, bus: OnsetBus::Dry, freq: 0.0 };
        assert!(o.line().contains("\"freq_hz\":\"0.000000\""));
    }
}
