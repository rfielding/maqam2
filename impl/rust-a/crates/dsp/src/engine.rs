//! The audio engine: one [`Engine`] per stream. At the start of each block it trims the live
//! input backlog and applies every waiting [`AudioCmd`] (`signal-chain.md` 4.1, 7); then, frame
//! by frame, it runs `synthesis.md` section 9 and `signal-chain.md` 4.2-4.7: the sequencer tick,
//! the control row, retuning, spawning, the VCF/FX tick, the live input through NAM and the
//! cabinet, the quiet-frame rule, the voices, the sympathetic strings and the mix.
//!
//! Real time: everything is allocated in [`Engine::new`]; processing never allocates, frees,
//! locks or blocks. Replaced rows and models leave through core's retire ring.
//!
//! NAM is called once per chunk of at most [`CHUNK`] frames: a first pass over the chunk runs
//! the sequencer ticks (which do not depend on the sound), applies NAM control rows at their
//! frames and gathers each frame's input, route and gain into one buffer; the model processes
//! that buffer in one call; a second pass does everything else frame by frame. The result is the
//! frame-by-frame order of section 9 (nam.md 7.2 allows block-wise inference).

use std::sync::Arc;

use maqam_core::audio::{AudioCmd, NamModelBox, Retired};
use maqam_core::channel::{AudioReceiver, RetireSink};
use maqam_core::nam_cmd::{NamRoute, NamRowEffect};
use maqam_core::rng::Lcg;
use maqam_core::sequencer::{Frame, Milestone, PlaybackShared, SeqApply, Sequencer};
use maqam_core::settings::{Bus, FxChange, FxSettings, VcfBank, VcfChange, Wave};
use maqam_core::timeline::Control;

use crate::fx::FxChain;
use crate::input::{InputConsumer, InputFrame};
use crate::ladder::StereoFilter;
use crate::math::{clampf, soft_clip, FtzGuard, TAU64};
use crate::shared::{EngineShared, NAM_STATUS_BYPASS, NAM_STATUS_NONE, NAM_STATUS_ON};
use crate::sym::{SymBank, BASS, DRUMS, KANUN};
use crate::voice::{spawn, Onset, OnsetBus, Pool, Slot, SpawnInput};

/// The largest number of frames processed in one pass (device blocks are split into chunks).
pub const CHUNK: usize = 256;
/// Capacity of the onset buffer between drains (more than one 64-frame block can spawn).
pub const ONSET_CAPACITY: usize = 16 * CHUNK;
/// The bench input frequency (`signal-chain.md` 6.5).
pub const BENCH_INPUT_HZ: f64 = 82.4069;

/// The output channel mapping (`signal-chain.md` 4.5): two or more channels get L, R and
/// zeros; one channel gets `(L + R) * 0.5`.
#[inline]
pub fn map_frame(out: &mut [f32], l: f32, r: f32) {
    match out.len() {
        0 => {}
        1 => out[0] = (l + r) * 0.5,
        _ => {
            out[0] = l;
            out[1] = r;
            for c in out[2..].iter_mut() {
                *c = 0.0;
            }
        }
    }
}

/// Where the live input comes from.
pub enum InputSource {
    /// No input device (`raw = 0`, quiet frames possible).
    None,
    /// A capture device through the queue of `signal-chain.md` 5.3.
    Queue(InputConsumer),
    /// The bench input (6.5): `0.5 * sin(2 pi * 82.4069 * n / sr)` on both channels, one frame
    /// per output frame, `n` from 0.
    Sine { n: u64 },
}

impl InputSource {
    pub fn is_device(&self) -> bool {
        !matches!(self, InputSource::None)
    }
}

/// Where the engine puts what it no longer holds.
enum Sink {
    /// The live path: core's retire ring back to the App.
    Receiver(AudioReceiver),
    /// Offline (render, bench setup, tests): freed at once.
    Offline,
}

impl RetireSink for Sink {
    fn retire(&mut self, item: Retired) {
        match self {
            Sink::Receiver(rx) => rx.retire(item),
            Sink::Offline => drop(item),
        }
    }
}

/// The stereo sums of one frame's voices (`signal-chain.md` 4.3) and the sympathetic drive sums.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Buses {
    pub dry: (f32, f32),
    /// bass, kanun, drums (by [`Slot`]).
    pub bus: [(f32, f32); 3],
    /// Sympathetic drive sums: kanun, bass, drums.
    pub sym_kanun: f32,
    pub sym_bass: f32,
    pub sym_drums: f32,
}

struct Scratch {
    frames: [Frame; CHUNK],
    cur: [u32; CHUNK],
    bpm: [f64; CHUNK],
    sus: [f64; CHUNK],
    input: [InputFrame; CHUNK],
    taken: [bool; CHUNK],
    raw: [f32; CHUNK],
    nam_in: [f32; CHUNK],
    nam_out: [f32; CHUNK],
    nam_on: [bool; CHUNK],
    live_pre: [f32; CHUNK],
    out_l: [f32; CHUNK],
    out_r: [f32; CHUNK],
}

const NO_ROW: u32 = u32::MAX;

/// The audio engine.
pub struct Engine {
    sr: u32,
    sr_f: f32,
    dt: f64,
    seq: Sequencer,
    sink: Sink,
    r: Lcg,
    pool: Pool,
    bank: VcfBank,
    filters: [StereoFilter; 6],
    fx: FxChain,
    sym: SymBank,
    vol: f32,
    bus_vol: [f32; 6],
    dd: f32,
    nam: Option<NamModelBox>,
    nam_enabled: bool,
    nam_gain: f32,
    nam_route: NamRoute,
    input: InputSource,
    shared: Arc<EngineShared>,
    frame: u64,
    peaks: [f32; 3],
    meter_count: u64,
    latency_ms: Option<f64>,
    probe: bool,
    playback_ns: Option<u64>,
    onsets: Option<Vec<Onset>>,
    scratch: Box<Scratch>,
}

impl Engine {
    /// An engine at `sr` Hz. `receiver` is the callback end of core's audio channel (live and
    /// device use); `None` for offline use, where commands are given with [`Engine::apply`].
    pub fn new(sr: u32, receiver: Option<AudioReceiver>, playback: Arc<PlaybackShared>, shared: Arc<EngineShared>) -> Engine {
        let sr = sr.max(1);
        let sr_f = sr as f32;
        let scratch = Box::new(Scratch {
            frames: [Frame::default(); CHUNK],
            cur: [NO_ROW; CHUNK],
            bpm: [0.0; CHUNK],
            sus: [0.0; CHUNK],
            input: [InputFrame::default(); CHUNK],
            taken: [false; CHUNK],
            raw: [0.0; CHUNK],
            nam_in: [0.0; CHUNK],
            nam_out: [0.0; CHUNK],
            nam_on: [false; CHUNK],
            live_pre: [0.0; CHUNK],
            out_l: [0.0; CHUNK],
            out_r: [0.0; CHUNK],
        });
        let bank = VcfBank::default();
        let mut filters = [StereoFilter::new(sr_f); 6];
        for (f, p) in filters.iter_mut().zip(bank.parts.iter()) {
            f.set_from(p);
        }
        shared.publish_nam(false, NAM_STATUS_NONE);
        Engine {
            sr,
            sr_f,
            dt: 1.0 / sr as f64,
            seq: Sequencer::new(sr as f64, playback),
            sink: match receiver {
                Some(rx) => Sink::Receiver(rx),
                None => Sink::Offline,
            },
            r: Lcg::new(),
            pool: Pool::new(),
            bank,
            filters,
            fx: FxChain::new(sr),
            sym: SymBank::new(sr),
            vol: 1.0,
            bus_vol: [1.0; 6],
            dd: 0.0,
            nam: None,
            nam_enabled: false,
            nam_gain: 1.0,
            nam_route: NamRoute::Stereo,
            input: InputSource::None,
            shared,
            frame: 0,
            peaks: [0.0; 3],
            meter_count: 0,
            latency_ms: None,
            probe: false,
            playback_ns: None,
            onsets: None,
            scratch,
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sr
    }

    /// Set the live input source (before the device starts).
    pub fn set_input(&mut self, input: InputSource) {
        self.input = input;
    }

    /// Whether an input device is present (the quiet rule).
    pub fn has_input_device(&self) -> bool {
        self.input.is_device()
    }

    /// Keep an onset record ([`Engine::drain_onsets`] after every block of at most 64 frames).
    pub fn enable_onsets(&mut self) {
        self.onsets = Some(Vec::with_capacity(ONSET_CAPACITY));
    }

    /// Hand the onsets recorded so far to `f`, in spawn order, and forget them.
    pub fn drain_onsets(&mut self, f: &mut dyn FnMut(&Onset)) {
        if let Some(o) = self.onsets.as_mut() {
            for x in o.iter() {
                f(x);
            }
            o.clear();
        }
    }

    /// Set `R` and `E` to `s0` (the offline render, immediately before its first frame).
    pub fn reseed(&mut self) {
        self.r.reseed();
        self.seq.evolve_rng().reseed();
    }

    pub fn shared(&self) -> &Arc<EngineShared> {
        &self.shared
    }

    pub fn sequencer(&self) -> &Sequencer {
        &self.seq
    }

    pub fn pool(&self) -> &Pool {
        &self.pool
    }

    pub fn sym(&self) -> &SymBank {
        &self.sym
    }

    pub fn fx(&self) -> &FxChain {
        &self.fx
    }

    pub fn vcf(&self) -> &VcfBank {
        &self.bank
    }

    pub fn filters(&self) -> &[StereoFilter; 6] {
        &self.filters
    }

    /// Frames processed since the engine started.
    pub fn frames(&self) -> u64 {
        self.frame
    }

    /// NAM state: (model loaded, enabled, gain, route).
    pub fn nam_state(&self) -> (bool, bool, f32, NamRoute) {
        (self.nam.is_some(), self.nam_enabled, self.nam_gain, self.nam_route)
    }

    /// Volumes: (master, per bus, dry fraction).
    pub fn volumes(&self) -> (f32, [f32; 6], f32) {
        (self.vol, self.bus_vol, self.dd)
    }

    /// Apply one command now (offline use and tests; the live path drains its ring at the start
    /// of each block).
    pub fn apply(&mut self, cmd: AudioCmd) {
        match self.seq.apply(cmd, &mut self.sink) {
            SeqApply::Done => {}
            SeqApply::Cleared => self.pool.clear(),
            SeqApply::NotMine(cmd) => self.apply_own(cmd),
        }
    }

    fn publish_nam(&self) {
        let status = match (&self.nam, self.nam_enabled) {
            (None, _) => NAM_STATUS_NONE,
            (Some(_), true) => NAM_STATUS_ON,
            (Some(_), false) => NAM_STATUS_BYPASS,
        };
        self.shared.publish_nam(self.nam.is_some() && self.nam_enabled, status);
    }

    fn apply_vcf(&mut self, ch: &VcfChange) {
        if let Ok(t) = self.bank.apply(ch) {
            let i = t.index();
            let p = self.bank.parts[i];
            self.filters[i].set_from(&p);
        }
    }

    fn apply_fx_change(&mut self, ch: &FxChange) {
        let mut s = self.fx.settings;
        if s.apply(ch).is_ok() {
            self.fx.receive(&s);
        }
    }

    fn apply_own(&mut self, cmd: AudioCmd) {
        match cmd {
            AudioCmd::SetVcf(ch) => self.apply_vcf(&ch),
            AudioCmd::SetVcfBank(b) => self.set_vcf_bank(&b),
            AudioCmd::SetFx(ch) => self.apply_fx_change(&ch),
            AudioCmd::SetFxSettings(s) => self.fx.receive(&s),
            AudioCmd::SetVol(v) => self.vol = v,
            AudioCmd::SetBusVol(b, v) => self.bus_vol[b.index()] = v,
            AudioCmd::SetDry(p) => self.dd = clampf(p / 100.0, 0.0, 1.0),
            AudioCmd::SetSympathetics(b) => self.sym.set_master(b),
            AudioCmd::SetSympatheticDecay(x) => self.sym.set_decay_all(x),
            AudioCmd::SetSympatheticGain(x) => self.sym.set_gain_all(x),
            AudioCmd::SetSympathetic(c) => self.sym.apply_change(&c),
            AudioCmd::ResetSessionState => self.reset_session(),
            AudioCmd::SetNamModel(m) => {
                if let Some(old) = self.nam.replace(m) {
                    self.sink.retire(Retired::Model(old));
                }
                self.nam_enabled = true;
                self.publish_nam();
            }
            AudioCmd::ClearNamModel => {
                if let Some(old) = self.nam.take() {
                    self.sink.retire(Retired::Model(old));
                }
                self.nam_enabled = false;
                self.publish_nam();
            }
            AudioCmd::SetNamEnabled(b) => {
                self.nam_enabled = b;
                self.publish_nam();
            }
            AudioCmd::SetNamGain(g) => self.nam_gain = clampf(g, 0.0, 100.0),
            AudioCmd::SetNamInput(r) => self.nam_route = r,
            AudioCmd::NamLatencyProbe(_) => self.probe = true,
            // The sequencer takes every other kind; anything left holds no state of ours and is
            // handed back rather than freed here.
            other => self.sink.retire(Retired::Cmd(other)),
        }
    }

    fn set_vcf_bank(&mut self, b: &VcfBank) {
        self.bank = *b;
        for (f, p) in self.filters.iter_mut().zip(self.bank.parts.iter()) {
            f.set_from(p);
        }
    }

    /// ResetSessionState (`signal-chain.md` 7).
    fn reset_session(&mut self) {
        if let Some(old) = self.nam.take() {
            self.sink.retire(Retired::Model(old));
        }
        self.nam_enabled = false;
        self.nam_gain = 1.0;
        self.nam_route = NamRoute::Stereo;
        self.publish_nam();
        self.sym.reset();
        self.bank = VcfBank::default();
        for (f, p) in self.filters.iter_mut().zip(self.bank.parts.iter()) {
            *f = StereoFilter::new(self.sr_f);
            f.set_from(p);
        }
        self.fx.reset_session();
        self.dd = 0.0;
    }

    /// A control row's effect at its frame (V, F, L, D, Y; B and S are the sequencer's, N is
    /// applied in the first pass).
    fn apply_control(&mut self, c: &Control) {
        match c {
            Control::Vcf(ch) => self.apply_vcf(ch),
            Control::Fx(ch) => self.apply_fx_change(ch),
            Control::Vol(v) => self.vol = *v,
            Control::BusVol(b, v) => self.bus_vol[b.index()] = *v,
            Control::Dry(p) => self.dd = clampf(*p / 100.0, 0.0, 1.0),
            Control::Sym(s) => self.sym.apply_cmd(s),
            Control::Nam(_) | Control::Bpm(_) | Control::Sustain(_) | Control::Stop => {}
        }
    }

    fn apply_nam_row(&mut self, e: &NamRowEffect) {
        match e {
            NamRowEffect::Enable(b) => {
                self.nam_enabled = *b;
                // signal-chain.md 8: a NAM row reached in playback publishes the NAM status too.
                self.publish_nam();
            }
            NamRowEffect::Gain(g) => self.nam_gain = clampf(*g, 0.0, 100.0),
            NamRowEffect::Input(r) => self.nam_route = *r,
        }
    }

    /// Trim the backlog and drain the command ring (4.1 steps 1-2).
    fn begin_block(&mut self, frames: usize) {
        if let InputSource::Queue(q) = &mut self.input {
            q.trim(frames);
        }
        loop {
            let cmd = match &mut self.sink {
                Sink::Receiver(rx) => rx.try_recv(),
                Sink::Offline => None,
            };
            match cmd {
                Some(c) => self.apply(c),
                None => break,
            }
        }
    }

    /// Render one device block of `out.len() / channels` frames into the interleaved buffer
    /// (4.5 channel mapping). `playback_ns` is the device's playback time of this block on the
    /// capture clock, if the device knows it (latency, 8).
    pub fn process(&mut self, out: &mut [f32], channels: usize, playback_ns: Option<u64>) {
        let _ftz = FtzGuard::new();
        let ch = channels.max(1);
        let frames = out.len() / ch;
        self.playback_ns = playback_ns;
        self.begin_block(frames);
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(CHUNK);
            self.run_chunk(n);
            let sc = &self.scratch;
            for i in 0..n {
                let base = (done + i) * ch;
                map_frame(&mut out[base..base + ch], sc.out_l[i], sc.out_r[i]);
            }
            done += n;
        }
    }

    /// Render one block into separate left and right buffers (same length).
    pub fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        let _ftz = FtzGuard::new();
        let frames = left.len().min(right.len());
        self.playback_ns = None;
        self.begin_block(frames);
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(CHUNK);
            self.run_chunk(n);
            left[done..done + n].copy_from_slice(&self.scratch.out_l[..n]);
            right[done..done + n].copy_from_slice(&self.scratch.out_r[..n]);
            done += n;
        }
    }

    /// Render one block as mono `(L + R) * 0.5` (the offline render).
    pub fn process_mono(&mut self, out: &mut [f32]) {
        let _ftz = FtzGuard::new();
        let frames = out.len();
        self.playback_ns = None;
        self.begin_block(frames);
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(CHUNK);
            self.run_chunk(n);
            for i in 0..n {
                out[done + i] = (self.scratch.out_l[i] + self.scratch.out_r[i]) * 0.5;
            }
            done += n;
        }
    }

    #[inline]
    fn next_input(&mut self) -> Option<InputFrame> {
        match &mut self.input {
            InputSource::None => None,
            InputSource::Queue(q) => q.pop(),
            InputSource::Sine { n } => {
                let v = (0.5 * (TAU64 * BENCH_INPUT_HZ * *n as f64 / self.sr as f64).sin()) as f32;
                *n += 1;
                Some(InputFrame { l: v, r: v, t_ns: 0 })
            }
        }
    }

    /// The routing of each slot this frame: `vcf all` off and the slot's VCF on.
    #[inline]
    fn routing(&self) -> ([bool; 3], [Option<Wave>; 3]) {
        let all = self.bank.parts[Bus::All.index()].enabled;
        let mut routed = [false; 3];
        let mut waves = [None; 3];
        for s in Slot::ALL {
            let p = &self.bank.parts[s.bus_index()];
            if !all && p.enabled {
                routed[s as usize] = true;
                if p.wave != Wave::Mic {
                    waves[s as usize] = Some(p.wave);
                }
            }
        }
        (routed, waves)
    }

    fn run_chunk(&mut self, n: usize) {
        // Pass 1: ticks, NAM rows, input frames and the NAM input buffer.
        for i in 0..n {
            let fr = self.seq.tick();
            if let Some(ac) = &fr.control {
                if let Control::Nam(e) = &ac.control {
                    let e = *e;
                    self.apply_nam_row(&e);
                }
            }
            let rows = self.seq.rows().len();
            let cur = if rows == 0 { NO_ROW } else { (self.seq.cur() % rows) as u32 };
            let input = self.next_input();
            let sc = &mut self.scratch;
            sc.frames[i] = fr;
            sc.cur[i] = cur;
            sc.bpm[i] = self.seq.bpm();
            sc.sus[i] = self.seq.sustain();
            let f = input.unwrap_or_default();
            sc.input[i] = f;
            sc.taken[i] = input.is_some();
            let raw = match self.nam_route {
                NamRoute::Left => f.l,
                NamRoute::Right => f.r,
                NamRoute::Stereo => (f.l + f.r) * 0.5,
            };
            sc.raw[i] = raw;
            sc.nam_in[i] = raw * self.nam_gain;
            sc.nam_on[i] = self.nam_enabled && self.nam.is_some();
        }
        {
            let sc = &mut *self.scratch;
            if let Some(m) = self.nam.as_mut() {
                m.process(&sc.nam_in[..n], &mut sc.nam_out[..n]);
                for i in 0..n {
                    let y = sc.nam_out[i];
                    let modeled = if y.is_nan() { 0.0 } else { clampf(y, -1.0, 1.0) };
                    sc.live_pre[i] = if sc.nam_on[i] { modeled } else { sc.raw[i] };
                }
            } else {
                sc.live_pre[..n].copy_from_slice(&sc.raw[..n]);
            }
        }
        // Pass 2: every other step, frame by frame.
        for i in 0..n {
            self.frame_pass2(i);
        }
    }

    fn frame_pass2(&mut self, i: usize) {
        let fr = self.scratch.frames[i];
        // 2. the control
        if let Some(ac) = &fr.control {
            self.apply_control(&ac.control);
        }
        // 3. retune when the current entry changed
        let cur = self.scratch.cur[i];
        if cur != NO_ROW {
            let row = &self.seq.rows()[cur as usize];
            if self.sym.tuned_id != Some(row.id) {
                let id = row.id;
                match row.phrase() {
                    Some(p) => self.sym.set_targets(&p.scale),
                    None => self.sym.set_targets(&[]),
                }
                self.sym.tuned_id = Some(id);
            }
        }
        // 4, 5. spawning, then the VCF and FX tick
        let paused = self.seq.paused();
        let phrase_start = fr.milestone == Some(Milestone::PhraseStart);
        if !paused && (fr.event.is_some() || phrase_start) {
            let (routed, _) = self.routing();
            let (scale, root, subdivisions, repeat): (&[f64], f64, usize, u32) = if cur != NO_ROW {
                match self.seq.rows()[cur as usize].phrase() {
                    Some(p) => (&p.scale, p.root_hz, p.subdivisions(), p.repeat.max(1)),
                    None => (&[], 0.0, 0, 1),
                }
            } else {
                (&[], 0.0, 0, 1)
            };
            let sub = 60.0 / (self.scratch.bpm[i] * 2.0);
            // synthesis.md 3.3.2: P uses the counts of the entry current after the tick (the one
            // that also gives root and scale).
            let ladder_p = (subdivisions as f64 * sub * repeat as f64).min(3.0);
            let input = SpawnInput {
                milestone: fr.milestone,
                event: fr.event.map(|e| (e.hz, e.kick)),
                paused,
                sustain: self.scratch.sus[i],
                scale,
                root,
                sub,
                ladder_p,
            };
            let frame = self.frame;
            let onsets = &mut self.onsets;
            spawn(&input, &mut self.pool, &mut self.r, &mut |v| {
                if let Some(o) = onsets.as_mut() {
                    if o.len() < o.capacity() {
                        let bus = match v.kind.slot() {
                            Some(s) if routed[s as usize] => OnsetBus::of_slot(s),
                            _ => OnsetBus::Dry,
                        };
                        o.push(Onset { frame, kind: v.kind, bus, freq: v.freq });
                    }
                }
            });
            if fr.event.is_some() {
                self.bank.tick();
                for (f, p) in self.filters.iter_mut().zip(self.bank.parts.iter()) {
                    f.update_from(p);
                }
                self.fx.tick();
            }
        }
        // 6. the live input after NAM and the cabinet (4.2 steps 7-8), meters, latency
        let live = clampf(self.fx.cabinet(self.scratch.live_pre[i]), -1.0, 1.0);
        let f = self.scratch.input[i];
        self.peaks[0] = self.peaks[0].max(f.l.abs());
        self.peaks[1] = self.peaks[1].max(f.r.abs());
        self.peaks[2] = self.peaks[2].max(live.abs());
        if self.scratch.taken[i] {
            let measured = match self.playback_ns {
                Some(pb) if f.t_ns != 0 && pb >= f.t_ns => Some((pb - f.t_ns) as f64 / 1e6),
                _ => None,
            };
            if let Some(ms) = measured {
                self.latency_ms = Some(match self.latency_ms {
                    None => ms,
                    Some(prev) => 0.9 * prev + 0.1 * ms,
                });
            }
            if self.probe {
                self.probe = false;
                self.shared.answer_latency(measured);
            }
        }
        // 8. the quiet-frame rule (4.6)
        let quiet = !self.input.is_device()
            && self.pool.is_empty()
            && !self.fx.active()
            && !self.sym.master
            && !self.sym.has_energy()
            && !self.bank.parts[Bus::All.index()].enabled
            && !self.bank.parts[Bus::Mic.index()].enabled
            && !self.scratch.nam_on[i];
        let (l, r) = if quiet {
            for f in self.filters.iter_mut() {
                f.reset();
            }
            (0.0, 0.0)
        } else {
            // 9. voices
            let (routed, waves) = self.routing();
            let mut b = Buses::default();
            let dt = self.dt;
            for v in self.pool.voices_mut() {
                let (wave, slot) = match v.kind.slot() {
                    Some(s) => (waves[s as usize], if routed[s as usize] { Some(s) } else { None }),
                    None => (None, None),
                };
                let out = v.sample(dt, wave, &mut self.r);
                let l = out * v.pl;
                let r = out * v.pr;
                let mono = (l + r) * 0.5;
                match v.kind.sym_partition() {
                    Some(KANUN) => b.sym_kanun += mono,
                    Some(BASS) => b.sym_bass += mono,
                    Some(DRUMS) => b.sym_drums += mono,
                    _ => {}
                }
                match slot {
                    Some(s) => {
                        let p = &mut b.bus[s as usize];
                        p.0 += l;
                        p.1 += r;
                    }
                    None => {
                        b.dry.0 += l;
                        b.dry.1 += r;
                    }
                }
            }
            // 10. the strings
            let sym = self.sym.process([live, b.sym_kanun, b.sym_bass, b.sym_drums]);
            // 11. the mix
            self.mix(&b, sym, live, self.scratch.raw[i])
        };
        self.scratch.out_l[i] = l;
        self.scratch.out_r[i] = r;
        // 12. end of frame
        self.pool.remove_done();
        self.frame += 1;
        self.meter_count += 1;
        if self.meter_count >= 10 * self.sr as u64 {
            self.shared.publish_meters(self.peaks[0], self.peaks[1], self.peaks[2], self.latency_ms);
            self.peaks = [0.0; 3];
            self.meter_count = 0;
        }
    }

    /// The mix of one frame (`signal-chain.md` 4.4) from the voices' sums, the strings' output,
    /// the live input after the cabinet and the raw input.
    pub fn mix(&mut self, b: &Buses, sym: f32, live: f32, raw: f32) -> (f32, f32) {
        let all = self.bank.parts[Bus::All.index()].enabled;
        let (mut dl, mut dr) = b.dry;
        let (mut mic_l, mut mic_r) = (0.0f32, 0.0f32);
        if !all {
            mic_l = live;
            mic_r = live;
        } else {
            dl += live;
            dr += live;
        }
        let mut sym_bus = (0.0f32, 0.0f32);
        if all {
            dl += sym;
            dr += sym;
        } else if self.bank.parts[Bus::Sym.index()].enabled {
            sym_bus = (sym, sym);
        } else {
            dl += sym;
            dr += sym;
        }
        let (mut l, mut r) = (dl, dr);
        let mut post_mic = (mic_l, mic_r);
        if !all {
            if self.bank.parts[Bus::Mic.index()].enabled {
                post_mic = self.filters[Bus::Mic.index()].process(mic_l, mic_r);
            }
            let pairs = [(Bus::Bass, b.bus[0]), (Bus::Kanun, b.bus[1]), (Bus::Drums, b.bus[2]), (Bus::Sym, sym_bus)];
            for (bus, pair) in pairs {
                let k = bus.index();
                if self.bank.parts[k].enabled {
                    let (fl, fr) = self.filters[k].process(pair.0, pair.1);
                    l += fl * self.bus_vol[k];
                    r += fr * self.bus_vol[k];
                }
            }
        }
        if self.fx.active() {
            (l, r) = self.fx.process(l, r);
        }
        l = soft_clip(l * self.vol);
        r = soft_clip(r * self.vol);
        if all {
            let (fl, fr) = self.filters[Bus::All.index()].process(l, r);
            let va = self.bus_vol[Bus::All.index()];
            l = clampf(fl * va, -1.0, 1.0);
            r = clampf(fr * va, -1.0, 1.0);
        } else {
            l = clampf(l, -1.0, 1.0);
            r = clampf(r, -1.0, 1.0);
        }
        if !all {
            let gm = self.vol * self.bus_vol[Bus::Mic.index()];
            l = clampf(l + clampf(post_mic.0, -1.0, 1.0) * gm, -1.0, 1.0);
            r = clampf(r + clampf(post_mic.1, -1.0, 1.0) * gm, -1.0, 1.0);
        }
        let dd = self.dd;
        l = clampf(l * (1.0 - dd) + raw * dd, -1.0, 1.0);
        r = clampf(r * (1.0 - dd) + raw * dd, -1.0, 1.0);
        (l, r)
    }

    /// The effect settings now (tests and the bench check).
    pub fn fx_settings(&self) -> FxSettings {
        self.fx.settings
    }
}

#[cfg(test)]
mod tests;
