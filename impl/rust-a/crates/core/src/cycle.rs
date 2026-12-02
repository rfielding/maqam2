//! One cycle of a timeline and the frames of N cycles (`timeline.md` 6), used by `--render`
//! (`services.md` 2.3) and the recorder (`services.md` 1.2, 1.4).

use crate::settings::{FxSettings, VcfBank};
use crate::timeline::{start_settings, Control, Id, Row, RowKind, StartSettings};

/// The step cap of one cycle.
pub const MAX_STEPS: u64 = 10_000_000;
/// The render block size and duration cap (`services.md` 2.3).
pub const RENDER_BLOCK: u64 = 64;
pub const RENDER_MAX_SECONDS: u64 = 600;
/// The recorder's fixed rate and length cap (`services.md` 1.2, 1.5).
pub const RECORD_RATE: f64 = 44100.0;
pub const RECORD_MAX_SAMPLES: u64 = 26_460_000;

/// A visit of a phrase row in the walk (`timeline.md` 6.1, `services.md` 1.4 occurrence).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Visit {
    /// Row index in the timeline.
    pub row: usize,
    pub bpm: f64,
    pub sustain: f64,
    /// Generations: increase by one on every successful V / F apply in the walk.
    pub vcf_gen: u32,
    pub fx_gen: u32,
    /// The jump row that sent the walk here (`services.md` 1.4), if any.
    pub arrived: Option<Id>,
}

/// The walk's state when a visit is recorded.
pub struct WalkView<'a> {
    pub vcf: &'a VcfBank,
    pub fx: &'a FxSettings,
    counters: &'a [u32],
    rows: &'a [Row],
}

impl WalkView<'_> {
    /// The walk's counter of the jump row at `index` (0 for other rows).
    pub fn counter(&self, index: usize) -> u32 {
        self.counters.get(index).copied().unwrap_or(0)
    }

    /// Every jump row's `(id, counter, times)` now.
    pub fn jump_snapshot(&self) -> Vec<(Id, u32, u64)> {
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| match r.kind {
                RowKind::Jump { times, .. } => Some((r.id, self.counters[i], times)),
                _ => None,
            })
            .collect()
    }
}

/// The counts of one cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct CycleSummary {
    pub visits: u64,
    pub steps: u64,
    pub control_steps: u64,
    pub jump_steps: u64,
}

/// Walk one cycle (`timeline.md` 6.1), calling `on_visit` for each visit in order. Returns the
/// counts. `on_step` receives every step for frame accounting.
fn walk(rows: &[Row], mut on_visit: impl FnMut(&Visit, &WalkView), mut on_step: impl FnMut(Step)) -> CycleSummary {
    let n = rows.len();
    let mut sum = CycleSummary::default();
    if n == 0 {
        return sum;
    }
    let st: StartSettings = start_settings(rows);
    let (mut bpm, mut sustain, mut vcf, mut fx) = (st.bpm, st.sustain, st.vcf, st.fx);
    let (mut vcf_gen, mut fx_gen) = (0u32, 0u32);
    let mut arrived: Option<Id> = None;
    let mut counters = vec![0u32; n];
    let map: std::collections::HashMap<Id, usize> = rows.iter().enumerate().rev().map(|(i, r)| (r.id, i)).collect();
    let index = |id: Id| map.get(&id).copied();
    let cap_visits = 512 * n as u64 + 1;
    let mut p = 0usize;
    while p < n && sum.visits < cap_visits && sum.steps < MAX_STEPS {
        sum.steps += 1;
        match &rows[p].kind {
            RowKind::Jump { target, fail, times } => {
                sum.jump_steps += 1;
                on_step(Step::Jump);
                let id = rows[p].id;
                if *times == 0 {
                    p = index(*target).unwrap_or(0);
                    arrived = Some(id);
                } else {
                    let c = counters[p].saturating_add(1);
                    if (c as u64) < *times {
                        counters[p] = c;
                        p = index(*target).unwrap_or(0);
                        arrived = Some(id);
                    } else {
                        counters[p] = 0;
                        p = match fail.and_then(index) {
                            Some(i) => i,
                            None => p + 1,
                        };
                    }
                }
            }
            RowKind::Control(Control::Stop) => break,
            RowKind::Control(c) => {
                sum.control_steps += 1;
                on_step(Step::Control);
                match c {
                    Control::Bpm(v) => bpm = *v,
                    Control::Sustain(v) => sustain = *v,
                    Control::Vcf(ch) => {
                        if vcf.apply(ch).is_ok() {
                            vcf_gen += 1;
                        }
                    }
                    Control::Fx(ch) => {
                        if fx.apply(ch).is_ok() {
                            fx_gen += 1;
                        }
                    }
                    _ => {}
                }
                p += 1;
            }
            RowKind::Nam(_) => {
                sum.control_steps += 1;
                on_step(Step::Control);
                p += 1;
            }
            RowKind::Phrase(ph) => {
                sum.visits += 1;
                let v = Visit { row: p, bpm, sustain, vcf_gen, fx_gen, arrived };
                on_step(Step::Visit { subdivisions: ph.bar.subdivisions(), repeat: ph.repeat, bpm });
                on_visit(&v, &WalkView { vcf: &vcf, fx: &fx, counters: &counters, rows });
                arrived = None;
                p += 1;
            }
        }
    }
    sum
}

enum Step {
    Jump,
    Control,
    Visit { subdivisions: usize, repeat: u32, bpm: f64 },
}

/// Walk one cycle calling `on_visit` for each visit (the recorder's expansion).
pub fn walk_cycle(rows: &[Row], on_visit: impl FnMut(&Visit, &WalkView)) -> CycleSummary {
    walk(rows, on_visit, |_| {})
}

/// The visits of one cycle.
pub fn cycle_visits(rows: &[Row]) -> Vec<Visit> {
    let mut v = Vec::new();
    walk_cycle(rows, |x, _| v.push(*x));
    v
}

/// Frames of one phrase pass (`timeline.md` 4.1): `max(round(D * T), 1)`.
pub fn pass_frames(sr: f64, bpm: f64, subdivisions: usize) -> u64 {
    let d = sr * 60.0 / (2.0 * bpm);
    ((d * subdivisions as f64).round() as u64).max(1)
}

/// The length of one cycle at rate `sr`, `Lc` (`timeline.md` 6.2), with the walk's counts.
pub fn cycle_frames(rows: &[Row], sr: f64) -> (u64, CycleSummary) {
    let n = rows.len() as u64;
    let mut frames: u64 = 0;
    let mut run: u64 = 0;
    let sum = walk(
        rows,
        |_, _| {},
        |s| match s {
            Step::Jump => run += 1,
            Step::Control => {
                frames += run / (n + 1) + 1;
                run = 0;
            }
            Step::Visit { subdivisions, repeat, bpm } => {
                frames += run / (n + 1) + repeat as u64 * pass_frames(sr, bpm, subdivisions);
                run = 0;
            }
        },
    );
    (frames, sum)
}

/// The frames `--render` writes for N cycles at rate `sr` (`services.md` 2.3): whole 64-frame
/// blocks until at least `F = N * Lc`, capped at 600 s.
pub fn render_frame_count(cycles: u64, lc: u64, sr: u32) -> u64 {
    let f = cycles.saturating_mul(lc);
    let blocks = f.div_ceil(RENDER_BLOCK);
    blocks.saturating_mul(RENDER_BLOCK).min(RENDER_MAX_SECONDS * sr as u64)
}

/// The recorder's total length in samples at 44.1 kHz for N cycles (`services.md` 1.2 check 4,
/// 1.5, `synthesis.md` 10): every bar of every entry plus the tail. `None` without visits.
pub fn recording_samples(rows: &[Row], cycles: u64) -> Option<u64> {
    let mut per_cycle: u64 = 0;
    let mut last_sustain = None;
    walk_cycle(rows, |v, _| {
        if let RowKind::Phrase(p) = &rows[v.row].kind {
            per_cycle += p.repeat as u64 * pass_frames(RECORD_RATE, v.bpm, p.bar.subdivisions());
        }
        last_sustain = Some(v.sustain);
    });
    let s_last = last_sustain?;
    let tail = (RECORD_RATE * (s_last + 1.0)).trunc() as u64;
    Some(per_cycle.saturating_mul(cycles).saturating_add(tail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{parse_session, LoadContext};
    use crate::tuning::Tuning;

    fn rows_of(text: &str) -> Vec<Row> {
        let t = Tuning::default();
        let ctx = LoadContext { tuning: &t, bpm: 120.0, sustain: 1.25, vcf: VcfBank::default(), fx: FxSettings::default() };
        parse_session(text, &ctx).unwrap().rows
    }
    fn patch(name: &str) -> Vec<Row> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../patches").join(name);
        rows_of(&std::fs::read_to_string(p).unwrap())
    }

    #[test]
    fn timeline_t44_db_cycle() {
        let rows = patch("db.mq");
        let (lc8, s) = cycle_frames(&rows, 8000.0);
        assert_eq!(s.control_steps, 12);
        assert_eq!(s.visits, 9729);
        assert_eq!(s.jump_steps, 9728);
        assert_eq!(s.steps, 19469);
        assert_eq!(lc8, 12 + 9729 * 21333);
        assert_eq!(lc8, 207548769);
        let (lc48, _) = cycle_frames(&rows, 48000.0);
        assert_eq!(lc48, 1245312012);
        assert_eq!(render_frame_count(1, lc8, 8000), 4_800_000);
        assert_eq!(render_frame_count(3, lc8, 8000), 4_800_000);
        let visits = cycle_visits(&rows);
        assert!(visits.iter().all(|v| rows[v.row].id == 20 && v.bpm == 180.0));
    }

    #[test]
    fn timeline_t45_default_cycle() {
        let rows = patch("default.mq");
        let (lc8, s) = cycle_frames(&rows, 8000.0);
        assert_eq!(s.visits, 60);
        assert_eq!(s.control_steps, 84);
        let passes: u64 = cycle_visits(&rows).iter().map(|v| rows[v.row].phrase().unwrap().repeat as u64).sum();
        assert_eq!(passes, 96);
        assert_eq!(lc8, 96 * 21333 + 84);
        assert_eq!(render_frame_count(2, lc8, 8000), 4_096_128);
        let (lc48, _) = cycle_frames(&rows, 48000.0);
        assert_eq!(lc48, 12_288_084);
        assert_eq!(render_frame_count(1, lc48, 48000), 12_288_128);
    }

    #[test]
    fn timeline_t46_control_frames() {
        let rows = rows_of("MAQAM_SESSION_V3\nB|0|120\nP|1|2|d bayati 22\nJ|2|1|2\nP|4|1|g hijaz 22\nT|3|stop\n");
        let (lc, _) = cycle_frames(&rows, 48000.0);
        assert_eq!(lc, 240001);
        assert_eq!(render_frame_count(2, lc, 48000), 480_064);
        assert_eq!(cycle_visits(&rows).len(), 3);
    }

    #[test]
    fn timeline_t47_silent_frames() {
        let rows = rows_of("MAQAM_SESSION_V3\nJ|0|1|3\nJ|1|0|3\nP|2|1|d bayati 22\n");
        let (lc, s) = cycle_frames(&rows, 4.0);
        assert_eq!(s.jump_steps, 6);
        assert_eq!(lc, 5);
        // live playback agrees: frame 0 silent, frames 1..4 the phrase, frame 5 silent again
        let mut seq = crate::sequencer::tests::load_seq(&["J|0|1|3", "J|1|0|3", "P|2|1|d bayati 22"], 4.0);
        let tr = crate::sequencer::tests::trace(&mut seq, 7);
        assert_eq!(tr, vec!["0:silent", "1:2K/PS", "2:2S", "3:2K", "4:2S/CW", "5:silent", "6:2K/PS"]);
    }

    #[test]
    fn timeline_t48_only_jumps() {
        let rows = rows_of("MAQAM_SESSION_V3\nJ|1|2|0\nJ|2|1|0\n");
        let (lc, s) = cycle_frames(&rows, 48000.0);
        assert_eq!(s.steps, MAX_STEPS);
        assert_eq!(s.visits, 0);
        assert_eq!(lc, 0);
        assert_eq!(render_frame_count(4, lc, 48000), 0);
        assert_eq!(recording_samples(&rows, 1), None);
    }

    #[test]
    fn render_matches_live_frames_default() {
        // the frames of one cycle equal live playback's frames for the cycle's steps
        let rows = rows_of("MAQAM_SESSION_V3\nS|5|2\nT|6|stop\nP|0|2|d bayati 22\nS|7|1\n");
        let (lc, _) = cycle_frames(&rows, 4.0);
        assert_eq!(lc, 1); // the stop row ends the cycle after the first control
        let rows = rows_of("MAQAM_SESSION_V3\nS|5|2\nP|0|2|d bayati 22\nS|7|1\n");
        assert_eq!(cycle_frames(&rows, 4.0).0, 1 + 8 + 1);
    }
}
