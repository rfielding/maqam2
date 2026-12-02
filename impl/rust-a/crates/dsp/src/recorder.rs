//! The recorder's own mix (`services.md` 1.4-1.5, `synthesis.md` 10): one or more cycles of the
//! timeline rendered offline at a fixed 44100 Hz with its own phrases, pool, generators, six
//! ladders and FX processor, no strings, NAM, mic, cabinet, volumes or dry mix, then
//! peak-normalized to 16-bit stereo PCM.
//!
//! API (for `maqam-services`):
//! - [`expand`]`(rows, cycles)`: the entries of the sequence with their start frames and bar
//!   lengths (no audio), for subtitles and the HUD.
//! - [`render`]`(rows, cycles)` / [`render_with`]`(rows, cycles, progress, yield_cpu)`: the
//!   whole recording ([`Recording`]: entries, frames, the normalized interleaved `i16` samples,
//!   peak and gain); `None` when one cycle has no musical occurrence.
//! - [`Recording::wav_bytes`] / [`Recording::write_wav`]: `maqam-live.wav` exactly as
//!   `services.md` 1.6 gives it.

use maqam_core::audio::PlayPhrase;
use maqam_core::cycle::walk_cycle;
use maqam_core::phrase::evolve;
use maqam_core::rng::Lcg;
use maqam_core::sequencer::Milestone;
use maqam_core::settings::{Bus, FxSettings, VcfBank, Wave};
use maqam_core::timeline::{Id, Row, RowKind};

use crate::fx::FxChain;
use crate::ladder::StereoFilter;
use crate::math::{clampf, soft_clip};
use crate::voice::{spawn_event, spawn_phrase_start, Pool, Slot, SpawnInput};

/// The recorder's fixed sample rate.
pub const RECORD_RATE: u32 = 44100;

/// One entry of the expanded sequence (`services.md` 1.4): one play of an occurrence.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordEntry {
    /// Index of the phrase row in `rows`.
    pub row: usize,
    pub row_id: Id,
    /// Play index 0 .. repeat-1 and the phrase's repeat count (at least 1).
    pub play: u32,
    pub repeat: u32,
    pub bpm: f64,
    pub sustain: f64,
    /// Subdivisions of the phrase (`total_subdivs`).
    pub subdivisions: usize,
    /// First frame of the entry, `S_i` (sum of the bar lengths before it).
    pub start_frame: u64,
    /// Bar length `bs = max(1, round(sub * total_subdivs))` frames.
    pub frames: u64,
    /// The jump row that sent the walk here (only on play 0).
    pub arrived: Option<Id>,
    /// VCF and FX generations of the occurrence.
    pub vcf_gen: u32,
    pub fx_gen: u32,
    /// Every jump row's `(id, counter, times)` when the occurrence was recorded.
    pub jumps: Vec<(Id, u32, u64)>,
    /// The occurrence's VCF bank and effect settings.
    pub vcf: VcfBank,
    pub fx: FxSettings,
}

/// A rendered recording.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub entries: Vec<RecordEntry>,
    /// Frames of all bars of all cycles (the tail starts here).
    pub bar_frames: u64,
    /// Tail frames `trunc(44100 * (S_last + 1.0))`.
    pub tail_frames: u64,
    /// Total frames (bars plus tail).
    pub frames: u64,
    /// Interleaved L, R 16-bit samples, `2 * frames` values, already normalized.
    pub pcm: Vec<i16>,
    /// Largest |sample| of both channels before normalization.
    pub peak: f32,
    /// Normalization gain: `0.9 / peak` when `peak > 0.001`, else 1.
    pub gain: f32,
}

impl Recording {
    /// `maqam-live.wav` (`services.md` 1.6): 44-byte header, then the interleaved samples.
    pub fn wav_bytes(&self) -> Vec<u8> {
        let d = 4 * self.frames as u32;
        let mut b = Vec::with_capacity(44 + d as usize);
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + d).to_le_bytes());
        b.extend_from_slice(b"WAVE");
        b.extend_from_slice(b"fmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&RECORD_RATE.to_le_bytes());
        b.extend_from_slice(&(RECORD_RATE * 4).to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&d.to_le_bytes());
        for s in &self.pcm {
            b.extend_from_slice(&s.to_le_bytes());
        }
        b
    }

    /// Write [`Recording::wav_bytes`] to `path`.
    pub fn write_wav(&self, path: &std::path::Path) -> std::io::Result<()> {
        std::fs::write(path, self.wav_bytes())
    }
}

/// The sequence of N cycles without audio (`services.md` 1.4): each occurrence of the cycle
/// repeated N times, each occurrence `max(repeat, 1)` entries, with start frames and bar lengths
/// at 44100 Hz.
pub fn expand(rows: &[Row], cycles: u64) -> Vec<RecordEntry> {
    let mut occ: Vec<RecordEntry> = Vec::new();
    walk_cycle(rows, |v, view| {
        if let RowKind::Phrase(p) = &rows[v.row].kind {
            occ.push(RecordEntry {
                row: v.row,
                row_id: rows[v.row].id,
                play: 0,
                repeat: p.repeat.max(1),
                bpm: v.bpm,
                sustain: v.sustain,
                subdivisions: p.bar.subdivisions(),
                start_frame: 0,
                frames: 0,
                arrived: v.arrived,
                vcf_gen: v.vcf_gen,
                fx_gen: v.fx_gen,
                jumps: view.jump_snapshot(),
                vcf: *view.vcf,
                fx: *view.fx,
            });
        }
    });
    let mut out = Vec::new();
    let mut start = 0u64;
    for _ in 0..cycles {
        for o in &occ {
            let sub = RECORD_RATE as f64 * 60.0 / (o.bpm * 2.0);
            let bs = ((sub * o.subdivisions as f64).round() as u64).max(1);
            for play in 0..o.repeat {
                let mut e = o.clone();
                e.play = play;
                if play > 0 {
                    e.arrived = None;
                }
                e.start_frame = start;
                e.frames = bs;
                start += bs;
                out.push(e);
            }
        }
    }
    out
}

/// Render N cycles (`services.md` 1.5); `None` when a cycle has no musical occurrence.
pub fn render(rows: &[Row], cycles: u64) -> Option<Recording> {
    render_with(rows, cycles, &mut |_, _| {}, false)
}

/// The recorder's mixer state (`services.md` 1.5 "State").
struct Mixer {
    pool: Pool,
    r: Lcg,
    filters: [StereoFilter; 6],
    fx: FxChain,
    bank: VcfBank,
    dt: f64,
}

impl Mixer {
    fn set_bank(&mut self, b: &VcfBank) {
        self.bank = *b;
        for (f, p) in self.filters.iter_mut().zip(self.bank.parts.iter()) {
            f.set_from(p);
        }
    }

    fn tick(&mut self) {
        self.bank.tick();
        for (f, p) in self.filters.iter_mut().zip(self.bank.parts.iter()) {
            f.update_from(p);
        }
        self.fx.tick();
    }

    /// "Mix one frame".
    fn frame(&mut self) -> (f32, f32) {
        self.pool.remove_done();
        let all = self.bank.parts[Bus::All.index()].enabled;
        let (l, r) = if self.pool.is_empty() {
            for f in self.filters.iter_mut() {
                f.reset();
            }
            if self.fx.active() {
                let (mut l, mut r) = self.fx.process(0.0, 0.0);
                l = soft_clip(l);
                r = soft_clip(r);
                if all {
                    (l, r) = self.filters[Bus::All.index()].process(l, r);
                }
                (clampf(l, -1.0, 1.0), clampf(r, -1.0, 1.0))
            } else {
                (0.0, 0.0)
            }
        } else {
            let mut routed = [false; 3];
            let mut waves: [Option<Wave>; 3] = [None; 3];
            for s in Slot::ALL {
                let p = &self.bank.parts[s.bus_index()];
                if !all && p.enabled {
                    routed[s as usize] = true;
                    if p.wave != Wave::Mic {
                        waves[s as usize] = Some(p.wave);
                    }
                }
            }
            let mut dry = (0.0f32, 0.0f32);
            let mut bus = [(0.0f32, 0.0f32); 3];
            let dt = self.dt;
            for v in self.pool.voices_mut() {
                let (wave, slot) = match v.kind.slot() {
                    Some(s) if routed[s as usize] => (waves[s as usize], Some(s)),
                    _ => (None, None),
                };
                let s = v.sample(dt, wave, &mut self.r);
                let l = s * v.pl;
                let r = s * v.pr;
                match slot {
                    Some(s) => {
                        bus[s as usize].0 += l;
                        bus[s as usize].1 += r;
                    }
                    None => {
                        dry.0 += l;
                        dry.1 += r;
                    }
                }
            }
            let (mut l, mut r) = dry;
            if !all {
                let pairs = [(Bus::Mic, (0.0, 0.0)), (Bus::Bass, bus[0]), (Bus::Kanun, bus[1]), (Bus::Drums, bus[2]), (Bus::Sym, (0.0, 0.0))];
                for (b, pair) in pairs {
                    let k = b.index();
                    if self.bank.parts[k].enabled {
                        let (fl, fr) = self.filters[k].process(pair.0, pair.1);
                        l += fl;
                        r += fr;
                    }
                }
            }
            if self.fx.active() {
                (l, r) = self.fx.process(l, r);
            }
            l = soft_clip(l);
            r = soft_clip(r);
            if all {
                (l, r) = self.filters[Bus::All.index()].process(l, r);
            }
            (clampf(l, -1.0, 1.0), clampf(r, -1.0, 1.0))
        };
        self.pool.remove_done();
        (l, r)
    }
}

/// [`render`] with a progress callback `(frames done, total frames)` called after each entry
/// (and once at the end), and, with `yield_cpu`, a short sleep (about 250 us) every 4096 frames
/// so a live audio thread is not starved (`services.md` 1.5 "Progress").
pub fn render_with(rows: &[Row], cycles: u64, progress: &mut dyn FnMut(u64, u64), yield_cpu: bool) -> Option<Recording> {
    let entries = expand(rows, cycles.max(1));
    let first = entries.first()?.clone();
    let last = entries.last()?.clone();
    let bar_frames = last.start_frame + last.frames;
    let tail_frames = (RECORD_RATE as f64 * (last.sustain + 1.0)).trunc() as u64;
    let total = bar_frames + tail_frames;
    // The recorder's own copies of the phrases, evolving per row.
    let mut phrases: Vec<Option<PlayPhrase>> = rows
        .iter()
        .map(|r| match &r.kind {
            RowKind::Phrase(p) => Some(PlayPhrase::from_bar(&p.bar, p.repeat, true)),
            _ => None,
        })
        .collect();
    let mut e = Lcg::new();
    let mut m = Mixer {
        pool: Pool::new(),
        r: Lcg::new(),
        filters: [StereoFilter::new(RECORD_RATE as f32); 6],
        fx: FxChain::new(RECORD_RATE),
        bank: first.vcf,
        dt: 1.0 / RECORD_RATE as f64,
    };
    m.set_bank(&first.vcf);
    m.fx.receive(&first.fx);
    let (mut vcf_gen, mut fx_gen) = (first.vcf_gen, first.fx_gen);
    let mut buf: Vec<f32> = Vec::with_capacity(2 * total as usize);
    let mut since_yield = 0u64;
    let emit = |buf: &mut Vec<f32>, l: f32, r: f32, since_yield: &mut u64| {
        buf.push(l);
        buf.push(r);
        *since_yield += 1;
        if yield_cpu && *since_yield >= 4096 {
            *since_yield = 0;
            std::thread::sleep(std::time::Duration::from_micros(250));
        }
    };
    for (idx, ent) in entries.iter().enumerate() {
        if ent.vcf_gen != vcf_gen {
            vcf_gen = ent.vcf_gen;
            m.set_bank(&ent.vcf);
        }
        if ent.fx_gen != fx_gen {
            fx_gen = ent.fx_gen;
            m.fx.receive(&ent.fx);
        }
        let Some(ph) = phrases[ent.row].as_mut() else { continue };
        let total_subdivs = ph.events.len();
        let sub_s = 60.0 / (ent.bpm * 2.0);
        if ent.play == 0 {
            // services.md 1.5 / synthesis.md 10: the ladder's P is
            // min(total_subdivs * (60 / (bpm * 2)) * repeat, 3.0), not computed from sub/SR.
            let p = (total_subdivs as f64 * sub_s * ent.repeat as f64).min(3.0);
            let input = SpawnInput {
                milestone: Some(Milestone::PhraseStart),
                event: None,
                paused: false,
                sustain: ent.sustain,
                scale: &ph.scale,
                root: ph.root_hz,
                sub: 0.25,
                ladder_p: p,
            };
            spawn_phrase_start(&input, &mut m.pool, &mut m.r, &mut |_| {});
        }
        let sub = RECORD_RATE as f64 * 60.0 / (ent.bpm * 2.0);
        let last_play = ent.play + 1 >= ent.repeat;
        let next_differs = entries.get(idx + 1).map(|n| n.row != ent.row).unwrap_or(false);
        let mut prev: Option<usize> = None;
        for pos in 0..ent.frames {
            if total_subdivs > 0 {
                let curr = ((pos as f64 / sub).floor() as usize).min(total_subdivs - 1);
                if prev != Some(curr) {
                    prev = Some(curr);
                    let milestone = if ent.play == 0 && curr == 0 {
                        Some(Milestone::PhraseStart)
                    } else if last_play && curr + 1 >= total_subdivs {
                        Some(if next_differs { Milestone::Turnaround } else { Milestone::CrossPhraseWarning })
                    } else {
                        None
                    };
                    let ev = ph.events[curr];
                    let input = SpawnInput {
                        milestone,
                        event: Some((ev.hz, ev.kick)),
                        paused: false,
                        sustain: ent.sustain,
                        scale: &ph.scale,
                        root: ph.root_hz,
                        sub: 0.25,
                        ladder_p: 0.0,
                    };
                    // spawn_voices only (3.3 b): the phrase-start voices came before the bar
                    spawn_event(&input, &mut m.pool, &mut m.r, &mut |_| {});
                    m.tick();
                }
            }
            let (l, r) = m.frame();
            emit(&mut buf, l, r, &mut since_yield);
        }
        if ph.evolves {
            evolve(&mut ph.waypoints, &ph.groups, &ph.scale, &mut ph.degrees, &mut ph.events, &mut e);
        }
        progress(ent.start_frame + ent.frames, total);
    }
    // Tail.
    m.set_bank(&m.bank.clone());
    let cur_fx = m.fx.settings;
    m.fx.receive(&cur_fx);
    if let Some(ph0) = phrases[first.row].as_ref() {
        let s1 = first.sustain;
        let input = SpawnInput {
            milestone: Some(Milestone::PhraseStart),
            event: None,
            paused: false,
            sustain: s1,
            scale: &ph0.scale,
            root: ph0.root_hz,
            sub: 0.25,
            ladder_p: s1.min(2.0),
        };
        spawn_phrase_start(&input, &mut m.pool, &mut m.r, &mut |_| {});
    }
    for _ in 0..tail_frames {
        let (l, r) = m.frame();
        emit(&mut buf, l, r, &mut since_yield);
    }
    progress(total, total);
    let (pcm, peak, gain) = normalize(&buf);
    Some(Recording { entries, bar_frames, tail_frames, frames: total, pcm, peak, gain })
}

/// Peak normalization (`services.md` 1.5, `synthesis.md` 10 step 4): `gain = 0.9 / peak` when
/// `peak > 0.001`, else 1; each sample `trunc(clamp(x * gain * 32767, -32768, 32767))`.
/// Returns (samples, peak, gain).
pub fn normalize(buf: &[f32]) -> (Vec<i16>, f32, f32) {
    let peak = buf.iter().fold(0.0f32, |p, v| p.max(v.abs()));
    let gain = if peak > 0.001 { 0.9 / peak } else { 1.0 };
    let pcm = buf.iter().map(|&x| clampf(x * gain * 32767.0, -32768.0, 32767.0).trunc() as i16).collect();
    (pcm, peak, gain)
}

#[cfg(test)]
mod tests {
    use super::*;
    use maqam_core::session::{parse_session, LoadContext};
    use maqam_core::tuning::Tuning;

    fn rows(lines: &[&str]) -> Vec<Row> {
        let text = format!("MAQAM_SESSION_V3\n{}\n", lines.join("\n"));
        let t = Tuning::default();
        let ctx = LoadContext { tuning: &t, bpm: 120.0, sustain: 1.25, vcf: VcfBank::default(), fx: FxSettings::default() };
        parse_session(&text, &ctx).unwrap().rows
    }

    /// synthesis.md 34: the tail of a one-phrase session with sustain 1.25, and the gain.
    #[test]
    fn synthesis_t34_recorder_tail_and_gain() {
        let r = rows(&["P|1|1|d bayati 4444"]);
        let rec = render(&r, 1).unwrap();
        assert_eq!(rec.tail_frames, 99225);
        assert_eq!(rec.tail_frames, (44100.0f64 * 2.25).trunc() as u64);
        // 16 subdivisions at 120 bpm: 16 * 11025 frames
        assert_eq!(rec.bar_frames, 16 * 11025);
        assert_eq!(rec.frames, 16 * 11025 + 99225);
        assert_eq!(rec.pcm.len() as u64, 2 * rec.frames);
        assert_eq!(cycle_recording_samples(&r, 1), Some(rec.frames));
        let peak = rec.pcm.iter().map(|v| (*v as i32).abs()).max().unwrap();
        assert!((29000..=29491).contains(&peak), "normalized to 0.9: {peak}");
        let (pcm, p, g) = normalize(&[0.45, -0.2, 0.1, -0.45]);
        assert_eq!(p, 0.45);
        assert_eq!(g, 2.0);
        assert_eq!(pcm, vec![29490, -13106, 6553, -29490]);
        let (_, _, g) = normalize(&[0.0005, 0.0]);
        assert_eq!(g, 1.0);
    }

    fn cycle_recording_samples(r: &[Row], n: u64) -> Option<u64> {
        maqam_core::cycle::recording_samples(r, n)
    }

    #[test]
    fn expand_entries_and_wav() {
        let r = rows(&["B|9|120", "P|1|2|d bayati 44", "J|2|1|2", "P|3|1|c rast 4"]);
        let e = expand(&r, 2);
        let ids: Vec<(u64, u32)> = e.iter().map(|x| (x.row_id, x.play)).collect();
        assert_eq!(ids, vec![(1, 0), (1, 1), (1, 0), (1, 1), (3, 0), (1, 0), (1, 1), (1, 0), (1, 1), (3, 0)]);
        assert_eq!(e[0].start_frame, 0);
        for w in e.windows(2) {
            assert_eq!(w[1].start_frame, w[0].start_frame + w[0].frames);
        }
        assert_eq!(e[2].arrived, Some(2));
        assert_eq!(e[3].arrived, None);
        let rec = render(&r, 1).unwrap();
        let w = rec.wav_bytes();
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[4..8].try_into().unwrap()), 36 + 4 * rec.frames as u32);
        assert_eq!(&w[36..40], b"data");
        assert_eq!(w.len() as u64, 44 + 4 * rec.frames);
        assert_eq!(render(&r, 1).unwrap().pcm, rec.pcm, "deterministic");
    }

    #[test]
    fn no_musical_rows_no_recording() {
        assert!(render(&rows(&["B|1|120"]), 1).is_none());
        assert!(render(&[], 1).is_none());
    }

    #[test]
    fn effects_vcf_and_progress() {
        let r = rows(&["V|5|vcf kanun 900 wave saw", "F|6|reverb on", "P|1|1|d bayati 4"]);
        let mut calls = Vec::new();
        let rec = render_with(&r, 1, &mut |d, t| calls.push((d, t)), false).unwrap();
        assert_eq!(calls.last(), Some(&(rec.frames, rec.frames)));
        assert!(rec.pcm.iter().any(|v| *v != 0));
        assert!(rec.pcm.iter().all(|v| *v >= -32768));
    }
}

