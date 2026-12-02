//! The audio side's playing copy of the timeline and the frame-exact sequencer
//! (`timeline.md` 3.5-3.6, 4, 5.3; `synthesis.md` 3.1, 9 step 1; `terminal.md` 3.10).
//!
//! The dsp engine owns one [`Sequencer`], hands it every sequencer command at the start of a
//! block ([`Sequencer::apply`]) and calls [`Sequencer::tick`] once per output frame, before it
//! mixes the frame. Nothing here allocates or frees after construction: rows arrive boxed and
//! leave through a [`RetireSink`]; the id index, the look-ahead and the published position are
//! fixed-size.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use crate::audio::{AudioCmd, PlayKind, PlayRow, Retired};
use crate::channel::RetireSink;
use crate::phrase::evolve;
use crate::rng::Lcg;
use crate::timeline::{Control, Id, MAX_ROWS};

/// Capacity of the playing copy (the timeline bound plus the audition row and slack).
pub const PLAY_CAPACITY: usize = MAX_ROWS + 64;
const NONE_USIZE: usize = usize::MAX;
const NONE_ID: u64 = u64::MAX;

/// The position the audio side publishes for the UI (`timeline.md` 4.6, `terminal.md` 3.10),
/// written with relaxed atomics, never blocking.
pub struct PlaybackShared {
    cur: AtomicUsize,
    cur_id: AtomicU64,
    sub: AtomicU32,
    passes: AtomicU32,
    next: AtomicUsize,
    exit: AtomicUsize,
    rows: AtomicUsize,
    /// Per row index: `id << 32 | counter` for jump rows, `u64::MAX` otherwise.
    counters: Box<[AtomicU64]>,
}

/// One read of the published position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    /// Index of the playing row.
    pub cur: usize,
    /// Id of the playing row (`None` with an empty timeline).
    pub cur_id: Option<Id>,
    pub sub: u32,
    /// Passes completed in this visit (`plays`).
    pub passes: u32,
    pub next: Option<usize>,
    pub exit: Option<usize>,
    pub rows: usize,
}

impl PlaybackShared {
    pub fn new() -> Arc<PlaybackShared> {
        Arc::new(PlaybackShared {
            cur: AtomicUsize::new(0),
            cur_id: AtomicU64::new(NONE_ID),
            sub: AtomicU32::new(0),
            passes: AtomicU32::new(0),
            next: AtomicUsize::new(NONE_USIZE),
            exit: AtomicUsize::new(NONE_USIZE),
            rows: AtomicUsize::new(0),
            counters: (0..PLAY_CAPACITY).map(|_| AtomicU64::new(u64::MAX)).collect(),
        })
    }

    /// Read the published position.
    pub fn position(&self) -> Position {
        let opt = |v: usize| if v == NONE_USIZE { None } else { Some(v) };
        let id = self.cur_id.load(Ordering::Relaxed);
        Position {
            cur: self.cur.load(Ordering::Relaxed),
            cur_id: if id == NONE_ID { None } else { Some(id) },
            sub: self.sub.load(Ordering::Relaxed),
            passes: self.passes.load(Ordering::Relaxed),
            next: opt(self.next.load(Ordering::Relaxed)),
            exit: opt(self.exit.load(Ordering::Relaxed)),
            rows: self.rows.load(Ordering::Relaxed),
        }
    }

    /// The live pass count of every jump row, by id (absent means 0).
    pub fn jump_counters(&self) -> Vec<(Id, u32)> {
        let n = self.rows.load(Ordering::Relaxed).min(self.counters.len());
        self.counters[..n]
            .iter()
            .filter_map(|a| {
                let v = a.load(Ordering::Relaxed);
                if v == u64::MAX {
                    None
                } else {
                    Some((v >> 32, (v & 0xFFFF_FFFF) as u32))
                }
            })
            .collect()
    }

    /// What the App shows at once after editing a phrase (`commands.md` 8.11): that row at
    /// subdivision 0, play count 0, no next or exit.
    pub fn show_position(&self, index: usize, id: Id) {
        self.cur.store(index, Ordering::Relaxed);
        self.cur_id.store(id, Ordering::Relaxed);
        self.sub.store(0, Ordering::Relaxed);
        self.passes.store(0, Ordering::Relaxed);
        self.next.store(NONE_USIZE, Ordering::Relaxed);
        self.exit.store(NONE_USIZE, Ordering::Relaxed);
    }
}

/// The milestones of a frame (`synthesis.md` 3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Milestone {
    PhraseStart,
    Turnaround,
    /// `LoopWarning` in `synthesis.md`.
    CrossPhraseWarning,
    PhraseChange,
}

/// The event a frame fires.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameEvent {
    pub hz: f64,
    pub kick: bool,
    /// The phrase row stepped.
    pub row_id: Id,
    /// Subdivision `k` and passes completed.
    pub sub: u32,
    pub pass: u32,
    /// Subdivisions per pass and the repeat of the phrase stepped.
    pub subdivisions: u32,
    pub repeat: u32,
    pub root_hz: f64,
}

/// A control applied in a frame (the frame is spent on it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppliedControl {
    pub row_id: Id,
    pub control: Control,
}

/// The outcome of one frame.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Frame {
    pub event: Option<FrameEvent>,
    pub milestone: Option<Milestone>,
    /// The control row applied in this frame (bpm and sustain are already applied by the
    /// sequencer; the dsp applies the others).
    pub control: Option<AppliedControl>,
    /// Whether a phrase was stepped (false on control and silent frames).
    pub stepped: bool,
}

/// What [`Sequencer::apply`] did with a command.
pub enum SeqApply {
    Done,
    /// The timeline was cleared: the dsp also silences every voice.
    Cleared,
    /// Not a sequencer command: the dsp applies it.
    NotMine(AudioCmd),
}

/// A fixed-size id → index table, rebuilt lazily (generation-stamped, no clearing).
struct IdIndex {
    keys: Box<[u64]>,
    vals: Box<[u32]>,
    gens: Box<[u32]>,
    gen: u32,
    dirty: bool,
}

const INDEX_BITS: u32 = 14;
const INDEX_SIZE: usize = 1 << INDEX_BITS;

impl IdIndex {
    fn new() -> IdIndex {
        IdIndex {
            keys: vec![0u64; INDEX_SIZE].into_boxed_slice(),
            vals: vec![0u32; INDEX_SIZE].into_boxed_slice(),
            gens: vec![0u32; INDEX_SIZE].into_boxed_slice(),
            gen: 1,
            dirty: true,
        }
    }

    #[inline]
    fn slot(id: u64) -> usize {
        (id.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - INDEX_BITS)) as usize
    }

    fn rebuild(&mut self, rows: &[Box<PlayRow>]) {
        self.gen = self.gen.wrapping_add(1);
        if self.gen == 0 {
            self.gens.iter_mut().for_each(|g| *g = 0);
            self.gen = 1;
        }
        for (i, r) in rows.iter().enumerate() {
            let mut s = Self::slot(r.id);
            loop {
                if self.gens[s] != self.gen {
                    self.gens[s] = self.gen;
                    self.keys[s] = r.id;
                    self.vals[s] = i as u32;
                    break;
                }
                if self.keys[s] == r.id {
                    break; // duplicate id: the first row wins
                }
                s = (s + 1) & (INDEX_SIZE - 1);
            }
        }
        self.dirty = false;
    }

    #[inline]
    fn get(&self, id: u64) -> Option<usize> {
        let mut s = Self::slot(id);
        loop {
            if self.gens[s] != self.gen {
                return None;
            }
            if self.keys[s] == id {
                return Some(self.vals[s] as usize);
            }
            s = (s + 1) & (INDEX_SIZE - 1);
        }
    }
}

/// The frame-exact sequencer.
pub struct Sequencer {
    rows: Vec<Box<PlayRow>>,
    cur: usize,
    pos: u64,
    passes: u32,
    last: Option<u32>,
    queued: Option<Id>,
    bpm: f64,
    sustain: f64,
    paused: bool,
    sr: f64,
    d: f64,
    evolve_rng: Lcg,
    index: IdIndex,
    look: Option<usize>,
    look_dirty: bool,
    stuck: bool,
    counters_dirty: bool,
    shared: Arc<PlaybackShared>,
}

impl Sequencer {
    /// A sequencer at sample rate `sr` (bpm 120, sustain 1.25, not paused, E at its seed).
    pub fn new(sr: f64, shared: Arc<PlaybackShared>) -> Sequencer {
        let mut s = Sequencer {
            rows: Vec::with_capacity(PLAY_CAPACITY),
            cur: 0,
            pos: 0,
            passes: 0,
            last: None,
            queued: None,
            bpm: 120.0,
            sustain: 1.25,
            paused: false,
            sr,
            d: 0.0,
            evolve_rng: Lcg::new(),
            index: IdIndex::new(),
            look: None,
            look_dirty: true,
            stuck: false,
            counters_dirty: true,
            shared,
        };
        s.recompute_d();
        s
    }

    fn recompute_d(&mut self) {
        self.d = self.sr * 60.0 / (2.0 * self.bpm);
    }

    pub fn shared(&self) -> &Arc<PlaybackShared> {
        &self.shared
    }

    pub fn sample_rate(&self) -> f64 {
        self.sr
    }

    pub fn set_sample_rate(&mut self, sr: f64) {
        self.sr = sr;
        self.recompute_d();
    }

    pub fn bpm(&self) -> f64 {
        self.bpm
    }

    pub fn sustain(&self) -> f64 {
        self.sustain
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Subdivision length `D` in frames.
    pub fn subdivision_frames(&self) -> f64 {
        self.d
    }

    pub fn rows(&self) -> &[Box<PlayRow>] {
        &self.rows
    }

    pub fn cur(&self) -> usize {
        self.cur
    }

    pub fn passes(&self) -> u32 {
        self.passes
    }

    pub fn queued(&self) -> Option<Id> {
        self.queued
    }

    /// The row at the current position (`cur mod n`), if any.
    pub fn current_row(&self) -> Option<&PlayRow> {
        if self.rows.is_empty() {
            None
        } else {
            Some(&self.rows[self.cur % self.rows.len()])
        }
    }

    /// The scale and root of the current row (empty and 0 for controls, jumps or nothing).
    pub fn current_scale(&self) -> (&[f64], f64) {
        match self.current_row().and_then(|r| r.phrase()) {
            Some(p) => (&p.scale, p.root_hz),
            None => (&[], 0.0),
        }
    }

    /// The evolution generator `E` (exact tier).
    pub fn evolve_rng(&mut self) -> &mut Lcg {
        &mut self.evolve_rng
    }

    /// Jump counter of a row id (0 when absent).
    pub fn counter(&self, id: Id) -> u32 {
        self.rows.iter().find(|r| r.id == id).map(|r| r.counter).unwrap_or(0)
    }

    fn structure_changed(&mut self) {
        self.index.dirty = true;
        self.look_dirty = true;
        self.stuck = false;
        self.counters_dirty = true;
    }

    fn reset_position(&mut self) {
        self.pos = 0;
        self.passes = 0;
        self.last = None;
    }

    fn publish_cur(&self) {
        let sh = &*self.shared;
        sh.cur.store(self.cur, Ordering::Relaxed);
        let id = self.current_row().map(|r| r.id).unwrap_or(NONE_ID);
        sh.cur_id.store(id, Ordering::Relaxed);
    }

    fn set_cur(&mut self, new: usize) {
        if new != self.cur {
            self.cur = new;
            self.reset_position();
            self.look_dirty = true;
        }
    }

    /// Apply a command at the start of a block. Rows replaced or removed go to `sink`.
    pub fn apply(&mut self, cmd: AudioCmd, sink: &mut dyn RetireSink) -> SeqApply {
        match cmd {
            AudioCmd::AddPhrase(row) => {
                if self.rows.len() < PLAY_CAPACITY {
                    self.rows.push(row);
                } else {
                    sink.retire(Retired::Row(row));
                }
                self.structure_changed();
            }
            AudioCmd::InsertPhrase(pos, row) => {
                if self.rows.len() < PLAY_CAPACITY {
                    let pos = pos.min(self.rows.len());
                    if !self.rows.is_empty() && pos <= self.cur {
                        self.cur += 1;
                    }
                    self.rows.insert(pos, row);
                } else {
                    sink.retire(Retired::Row(row));
                }
                self.structure_changed();
            }
            AudioCmd::ReplacePhrase(mut row) => {
                match self.rows.iter().position(|r| r.id == row.id) {
                    Some(i) => {
                        row.counter = self.rows[i].counter;
                        let old = std::mem::replace(&mut self.rows[i], row);
                        sink.retire(Retired::Row(old));
                        if i == self.cur {
                            self.pos = 0;
                            self.last = None;
                        }
                    }
                    None => sink.retire(Retired::Row(row)),
                }
                self.structure_changed();
            }
            AudioCmd::RemovePhrase(id) => {
                if let Some(i) = self.rows.iter().position(|r| r.id == id) {
                    let old = self.rows.remove(i);
                    sink.retire(Retired::Row(old));
                    if i < self.cur {
                        self.cur -= 1;
                    } else if i == self.cur {
                        self.cur = 0;
                        self.reset_position();
                    }
                    if self.rows.is_empty() {
                        self.cur = 0;
                        self.reset_position();
                    }
                }
                self.structure_changed();
            }
            AudioCmd::Rotate => {
                let n = self.rows.len();
                if n >= 2 {
                    self.rows.rotate_left(1);
                    self.cur = if self.cur == 0 { n - 1 } else { self.cur - 1 };
                }
                self.structure_changed();
            }
            AudioCmd::MovePhrase(id, down) => {
                if let Some(i) = self.rows.iter().position(|r| r.id == id) {
                    let j = if down { i + 1 } else { i.wrapping_sub(1) };
                    if j < self.rows.len() {
                        self.rows.swap(i, j);
                        if self.cur == i {
                            self.cur = j;
                        } else if self.cur == j {
                            self.cur = i;
                        }
                    }
                }
                self.structure_changed();
            }
            AudioCmd::SetBpm(v) => {
                self.bpm = v;
                self.recompute_d();
                self.pos = 0;
                self.last = None;
                self.stuck = false;
            }
            AudioCmd::SetSustain(v) => self.sustain = v,
            AudioCmd::SetPaused(b) => self.paused = b,
            AudioCmd::SetCurPhrase(p) => {
                self.cur = p;
                self.reset_position();
                self.queued = None;
                self.look_dirty = true;
                self.stuck = false;
                self.publish_cur();
                let sh = &*self.shared;
                sh.sub.store(0, Ordering::Relaxed);
                sh.passes.store(0, Ordering::Relaxed);
                sh.next.store(NONE_USIZE, Ordering::Relaxed);
                sh.exit.store(NONE_USIZE, Ordering::Relaxed);
            }
            AudioCmd::QueueNextPhrase(id) => {
                self.queued = Some(id);
                self.look_dirty = true;
                self.stuck = false;
            }
            AudioCmd::Clear => {
                while let Some(r) = self.rows.pop() {
                    sink.retire(Retired::Row(r));
                }
                self.cur = 0;
                self.queued = None;
                self.reset_position();
                self.structure_changed();
                self.publish_cur();
                return SeqApply::Cleared;
            }
            other => return SeqApply::NotMine(other),
        }
        SeqApply::Done
    }

    fn idx(&self, id: Id) -> Option<usize> {
        self.index.get(id)
    }

    fn publish_counters(&mut self) {
        let n = self.rows.len();
        for (i, r) in self.rows.iter().enumerate() {
            let v = match r.kind {
                PlayKind::Jump { .. } => (r.id << 32) | r.counter as u64,
                _ => u64::MAX,
            };
            self.shared.counters[i].store(v, Ordering::Relaxed);
        }
        self.shared.rows.store(n, Ordering::Relaxed);
        self.counters_dirty = false;
    }

    /// `computed` of the look-ahead (`timeline.md` 4.5), cached until something changes.
    fn computed(&mut self) -> Option<usize> {
        if !self.look_dirty {
            return self.look;
        }
        let n = self.rows.len();
        let res = if let Some(q) = self.queued {
            self.idx(q)
        } else {
            let mut p = (self.cur + 1) % n;
            let mut found = None;
            for _ in 0..n {
                match &self.rows[p].kind {
                    PlayKind::Jump { target, fail, times } => {
                        let c = self.rows[p].counter as u64;
                        if *times == 0 || c + 1 < *times {
                            p = self.idx(*target).unwrap_or(0);
                        } else if let Some(f) = fail {
                            p = self.idx(*f).unwrap_or((p + 1) % n);
                        } else {
                            p = (p + 1) % n;
                        }
                    }
                    PlayKind::Control(_) => p = (p + 1) % n,
                    PlayKind::Phrase(_) => {
                        found = Some(p);
                        break;
                    }
                }
            }
            match found {
                Some(p) if self.rows[p].id != self.rows[self.cur].id => Some(p),
                _ => None,
            }
        };
        self.look = res;
        self.look_dirty = false;
        res
    }

    /// One output frame (`timeline.md` 4.2).
    pub fn tick(&mut self) -> Frame {
        let mut out = Frame::default();
        if self.counters_dirty {
            self.publish_counters();
        }
        let n = self.rows.len();
        if n == 0 {
            return out;
        }
        if self.index.dirty {
            self.index.rebuild(&self.rows);
        }
        if self.stuck {
            return out;
        }
        let start_cur = self.cur;
        let mut reached = false;
        let mut touched = false;
        for _ in 0..=n {
            if self.cur >= n {
                self.set_cur(0);
            }
            let cur = self.cur;
            match self.rows[cur].kind {
                PlayKind::Jump { target, fail, times } => {
                    if times == 0 {
                        let t = self.idx(target).unwrap_or(0);
                        self.set_cur(t);
                    } else {
                        touched = true;
                        let c = self.rows[cur].counter.saturating_add(1);
                        let next = if (c as u64) < times {
                            self.rows[cur].counter = c;
                            self.idx(target).unwrap_or(0)
                        } else {
                            self.rows[cur].counter = 0;
                            match fail.and_then(|f| self.idx(f)) {
                                Some(i) => i,
                                None => (cur + 1) % n,
                            }
                        };
                        let r = &self.rows[cur];
                        self.shared.counters[cur].store((r.id << 32) | r.counter as u64, Ordering::Relaxed);
                        self.look_dirty = true;
                        self.set_cur(next);
                    }
                }
                PlayKind::Control(Control::Stop) => self.set_cur((cur + 1) % n),
                PlayKind::Control(c) => {
                    let id = self.rows[cur].id;
                    self.set_cur((cur + 1) % n);
                    match c {
                        Control::Bpm(v) => {
                            self.bpm = v;
                            self.recompute_d();
                            self.pos = 0;
                            self.last = None;
                        }
                        Control::Sustain(v) => self.sustain = v,
                        _ => {}
                    }
                    out.control = Some(AppliedControl { row_id: id, control: c });
                    self.publish_cur();
                    return out;
                }
                PlayKind::Phrase(_) => {
                    reached = true;
                    break;
                }
            }
        }
        if self.cur != start_cur {
            self.publish_cur();
        }
        if !reached {
            if !touched {
                self.stuck = true;
            }
            return out;
        }
        // 3. look ahead
        let cur = self.cur;
        let computed = self.computed();
        let exit = computed.unwrap_or(cur);
        let (t, r) = match &self.rows[cur].kind {
            PlayKind::Phrase(p) => (p.events.len(), p.repeat.max(1)),
            _ => unreachable!(),
        };
        let last_pass = self.passes + 1 >= r;
        let next = if last_pass { exit } else { cur };
        let sh = &*self.shared;
        sh.next.store(next, Ordering::Relaxed);
        sh.exit.store(exit, Ordering::Relaxed);
        out.stepped = true;
        // 4. step the phrase
        let t = t.max(1);
        let k = ((self.pos as f64 / self.d).floor() as u64).min(t as u64 - 1) as u32;
        if self.last != Some(k) {
            self.last = Some(k);
            let row = &self.rows[cur];
            if let PlayKind::Phrase(p) = &row.kind {
                let e = p.events[k as usize];
                out.event = Some(FrameEvent {
                    hz: e.hz,
                    kick: e.kick,
                    row_id: row.id,
                    sub: k,
                    pass: self.passes,
                    subdivisions: t as u32,
                    repeat: r,
                    root_hz: p.root_hz,
                });
            }
            sh.sub.store(k, Ordering::Relaxed);
            sh.passes.store(self.passes, Ordering::Relaxed);
            if self.passes == 0 && k == 0 {
                out.milestone = Some(Milestone::PhraseStart);
            } else if last_pass && k as usize + 1 >= t {
                out.milestone = Some(if next != cur { Milestone::Turnaround } else { Milestone::CrossPhraseWarning });
            }
        }
        self.pos += 1;
        let l = ((self.d * t as f64).round() as u64).max(1);
        if self.pos >= l {
            self.pos = 0;
            self.last = None;
            self.passes += 1;
            let rng = &mut self.evolve_rng;
            if let PlayKind::Phrase(p) = &mut self.rows[cur].kind {
                if p.evolves {
                    evolve(&mut p.waypoints, &p.groups, &p.scale, &mut p.degrees, &mut p.events, rng);
                }
            }
            if self.passes >= r {
                self.passes = 0;
                self.shared.passes.store(0, Ordering::Relaxed);
                let new = match self.queued.and_then(|q| self.idx(q)) {
                    Some(i) => {
                        self.queued = None;
                        i
                    }
                    // timeline.md 4.2 step 3: a queued id that no longer exists stays queued.
                    None => (cur + 1) % n,
                };
                self.look_dirty = true;
                if new != cur {
                    self.set_cur(new);
                    self.publish_cur();
                    if out.milestone.is_none() {
                        out.milestone = Some(Milestone::PhraseChange);
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::channel::DropRetired;

    /// Trace notation of `timeline.md` conformance tests (4 Hz, 120 bpm: D = 1).
    pub(crate) fn trace(seq: &mut Sequencer, frames: usize) -> Vec<String> {
        (0..frames)
            .map(|f| {
                let fr = seq.tick();
                let mut s = format!("{}:", f);
                if let Some(c) = fr.control {
                    let _ = c;
                    s.push('C');
                } else if let Some(e) = fr.event {
                    s.push_str(&format!("{}{}", e.row_id, if e.kick { 'K' } else { 'S' }));
                } else if fr.stepped {
                    s.push('-');
                } else {
                    s.push_str("silent");
                }
                match fr.milestone {
                    Some(Milestone::PhraseStart) => s.push_str("/PS"),
                    Some(Milestone::Turnaround) => s.push_str("/TA"),
                    Some(Milestone::CrossPhraseWarning) => s.push_str("/CW"),
                    Some(Milestone::PhraseChange) => s.push_str("/PC"),
                    None => {}
                }
                s
            })
            .collect()
    }

    use crate::audio::PlayRow;
    use crate::session::{parse_session, LoadContext};
    use crate::settings::{FxSettings, VcfBank};
    use crate::timeline::start_settings;
    use crate::tuning::Tuning;

    pub(crate) fn load_seq(lines: &[&str], sr: f64) -> Sequencer {
        let text = format!("MAQAM_SESSION_V3\n{}\n", lines.join("\n"));
        let t = Tuning::default();
        let ctx = LoadContext { tuning: &t, bpm: 120.0, sustain: 1.25, vcf: VcfBank::default(), fx: FxSettings::default() };
        let s = parse_session(&text, &ctx).unwrap();
        let st = start_settings(&s.rows);
        let mut seq = Sequencer::new(sr, PlaybackShared::new());
        let sink = &mut DropRetired;
        let _ = seq.apply(AudioCmd::Clear, sink);
        let _ = seq.apply(AudioCmd::SetBpm(st.bpm), sink);
        let _ = seq.apply(AudioCmd::SetSustain(st.sustain), sink);
        let _ = seq.apply(AudioCmd::SetPaused(false), sink);
        for r in &s.rows {
            let _ = seq.apply(AudioCmd::AddPhrase(PlayRow::from_row(r)), sink);
        }
        let _ = seq.apply(AudioCmd::SetCurPhrase(0), sink);
        seq
    }

    fn has(tr: &[String], want: &[&str]) {
        for w in want {
            let f: usize = w.split(':').next().unwrap().parse().unwrap();
            assert_eq!(tr[f], *w, "frame {}", f);
        }
    }

    #[test]
    fn timeline_t24_trace() {
        let mut s = load_seq(&["P|0|2|d bayati 22", "J|1|0|3", "S|5|2", "P|2|1|g hijaz 22", "J|4|2|0"], 4.0);
        let mut tr = Vec::new();
        let mut counters = Vec::new();
        let mut hz = Vec::new();
        for f in 0..30 {
            let fr = s.tick();
            hz.push(fr.event.map(|e| format!("{:.4}", e.hz)));
            let mut t = trace_one(f, &fr);
            if f == 24 {
                assert_eq!(fr.control.unwrap().row_id, 5);
                t = format!("{}:C", f);
            }
            tr.push(t);
            counters.push(s.counter(1));
        }
        has(&tr, &["0:0K/PS", "1:0S", "2:0K", "3:0S", "4:0K", "5:0S", "6:0K", "7:0S/CW", "8:0K/PS", "15:0S/CW", "16:0K/PS", "23:0S/TA", "24:C", "25:2K/PS", "26:2S", "27:2K", "28:2S/CW", "29:2K/PS"]);
        // the counter is written by the resolution at the start of the next frame
        assert_eq!(counters[7], 0);
        assert_eq!(counters[8], 1);
        assert_eq!(counters[16], 2);
        assert_eq!(counters[24], 0);
        assert_eq!(hz[0].as_deref(), Some("293.6648"));
        assert_eq!(hz[25].as_deref(), Some("391.5531"));
        assert_eq!(s.sustain(), 2.0);
    }

    fn trace_one(f: usize, fr: &Frame) -> String {
        let mut s = format!("{}:", f);
        if fr.control.is_some() {
            s.push('C');
        } else if let Some(e) = fr.event {
            s.push_str(&format!("{}{}", e.row_id, if e.kick { 'K' } else { 'S' }));
        } else if fr.stepped {
            s.push('-');
        } else {
            s.push_str("silent");
        }
        match fr.milestone {
            Some(Milestone::PhraseStart) => s.push_str("/PS"),
            Some(Milestone::Turnaround) => s.push_str("/TA"),
            Some(Milestone::CrossPhraseWarning) => s.push_str("/CW"),
            Some(Milestone::PhraseChange) => s.push_str("/PC"),
            None => {}
        }
        s
    }

    fn ms(tr: &[String], tag: &str) -> Vec<usize> {
        tr.iter().enumerate().filter(|(_, t)| t.ends_with(tag)).map(|(i, _)| i).collect()
    }

    #[test]
    fn timeline_t25_failure_target() {
        let mut s = load_seq(&["P|0|1|d bayati 22", "J|1|0|3|2", "P|2|1|g hijaz 22", "P|3|1|c rast 22"], 4.0);
        let tr = trace(&mut s, 24);
        has(&tr, &["0:0K/PS", "3:0S/CW", "4:0K/PS", "7:0S/TA", "8:3K/PS", "11:3S/TA", "12:0K/PS", "15:0S/CW", "16:0K/PS", "19:0S/TA", "20:3K/PS"]);
        assert!(!tr.iter().any(|t| t.contains(":2")));
    }

    #[test]
    fn timeline_t26_times_one_and_dangling() {
        let mut s = load_seq(&["P|0|1|d bayati 22", "J|1|99|1", "J|2|99|0"], 4.0);
        let tr = trace(&mut s, 16);
        assert_eq!(ms(&tr, "/PS"), vec![0, 4, 8, 12]);
        assert_eq!(ms(&tr, "/CW"), vec![3, 7, 11, 15]);
        assert!(!tr.iter().any(|t| t.ends_with(":C")));
    }

    #[test]
    fn timeline_t27_nested_loops() {
        let mut s = load_seq(&["P|0|1|d bayati 22", "J|1|0|2", "P|2|1|g hijaz 22", "J|3|0|2"], 4.0);
        let tr = trace(&mut s, 24);
        assert_eq!(ms(&tr, "/PS"), vec![0, 4, 8, 12, 16, 20]);
        assert_eq!(ms(&tr, "/TA"), vec![7, 11, 19, 23]);
        assert_eq!(ms(&tr, "/CW"), vec![3, 15]);
        let order: Vec<&str> = tr.iter().filter(|t| t.ends_with("/PS")).map(|t| &t[t.find(':').unwrap() + 1..t.find(':').unwrap() + 2]).collect();
        assert_eq!(order, vec!["0", "0", "2", "0", "0", "2"]);
    }

    #[test]
    fn timeline_t28_controls_and_stop() {
        let mut s = load_seq(&["S|5|2", "T|6|stop", "P|0|2|d bayati 22", "S|7|1", "S|8|1.5"], 4.0);
        let mut applied = Vec::new();
        let mut tr = Vec::new();
        for f in 0..13 {
            let fr = s.tick();
            if let Some(c) = fr.control {
                applied.push((f, c.row_id));
            }
            tr.push(trace_one(f, &fr));
        }
        has(&tr, &["0:C", "1:0K/PS", "8:0S/CW", "9:C", "10:C", "11:C", "12:0K/PS"]);
        assert_eq!(applied, vec![(0, 5), (9, 7), (10, 8), (11, 5)]);
    }

    #[test]
    fn timeline_t29_only_jumps() {
        let mut s = load_seq(&["J|1|2|0", "J|2|1|0"], 4.0);
        for _ in 0..10 {
            let fr = s.tick();
            assert_eq!(fr, Frame::default());
        }
    }

    #[test]
    fn timeline_t30_queue() {
        let mut s = load_seq(&["P|0|1|d bayati 22", "P|1|1|g hijaz 22", "P|2|1|c rast 22"], 4.0);
        let mut tr = trace(&mut s, 2);
        let _ = s.apply(AudioCmd::QueueNextPhrase(2), &mut DropRetired);
        for f in 2..9 {
            let fr = s.tick();
            tr.push(trace_one(f, &fr));
        }
        has(&tr, &["3:0S/TA", "4:2K/PS", "8:0K/PS"]);
    }

    #[test]
    fn timeline_t32_t33_insert_and_delete_current() {
        let mut s = load_seq(&["P|0|1|d bayati 22", "P|1|1|g hijaz 22", "P|5|2|c rast 22"], 4.0);
        // play into row 5 (index 2): frames 0..3 row 0, 4..7 row 1, 8.. row 5
        let _ = trace(&mut s, 10);
        assert_eq!(s.cur(), 2);
        let pos = s.shared().position();
        assert_eq!(pos.sub, 1);
        let bpm_row = crate::timeline::Row { id: 9, source: "bpm 90".into(), kind: crate::timeline::RowKind::Control(Control::Bpm(90.0)) };
        let _ = s.apply(AudioCmd::InsertPhrase(0, PlayRow::from_row(&bpm_row)), &mut DropRetired);
        assert_eq!(s.cur(), 3);
        let fr = s.tick();
        assert_eq!(fr.event.unwrap().row_id, 5);
        assert_eq!(fr.event.unwrap().sub, 2);
        let _ = s.apply(AudioCmd::RemovePhrase(5), &mut DropRetired);
        assert_eq!(s.cur(), 0);
        assert_eq!(s.passes(), 0);
    }

    #[test]
    fn timeline_t34_edit_moves_playback() {
        let mut s = load_seq(&["P|0|1|d bayati 22", "P|1|1|g hijaz 22", "P|2|1|c rast 22", "P|3|1|d hijaz 22"], 4.0);
        let _ = trace(&mut s, 2);
        let t = Tuning::default();
        let reg = crate::tuning::Registry::builtins();
        let p = crate::phrase::parse_phrase("d rast 22", &reg).unwrap();
        let (row, _) = crate::timeline::phrase_row(3, "d rast 22".into(), &p, 1, &[3, 3, 2], &t, 4);
        let _ = s.apply(AudioCmd::ReplacePhrase(PlayRow::from_row(&row)), &mut DropRetired);
        let _ = s.apply(AudioCmd::SetCurPhrase(3), &mut DropRetired);
        let pos = s.shared().position();
        assert_eq!((pos.cur, pos.sub, pos.passes, pos.next, pos.exit), (3, 0, 0, None, None));
        let fr = s.tick();
        assert_eq!(fr.event.unwrap().row_id, 3);
        assert_eq!(fr.event.unwrap().sub, 0);
        assert_eq!(fr.milestone, Some(Milestone::PhraseStart));
    }

    #[test]
    fn timeline_t35_bpm_restarts_bar() {
        let mut s = load_seq(&["P|0|2|d bayati 22"], 4.0);
        let _ = trace(&mut s, 6); // pass 1, subdivision 1 played at frame 5
        assert_eq!(s.passes(), 1);
        let _ = s.apply(AudioCmd::SetBpm(140.0), &mut DropRetired);
        let fr = s.tick();
        let e = fr.event.unwrap();
        assert_eq!((e.sub, e.pass), (0, 1));
    }

    #[test]
    fn timeline_t36_start_settings() {
        let text = "MAQAM_SESSION_V3\nB|0|180\nJ|1|3|2\nS|2|2\nP|3|1|d bayati 22\nB|4|90\n";
        let t = Tuning::default();
        let ctx = LoadContext { tuning: &t, bpm: 120.0, sustain: 1.25, vcf: VcfBank::default(), fx: FxSettings::default() };
        let s = parse_session(text, &ctx).unwrap();
        let st = start_settings(&s.rows);
        assert_eq!((st.bpm, st.sustain), (180.0, 2.0));
    }

    #[test]
    fn evolution_on_playing_copy() {
        // tuning.md 7.2 example: d bayati 4444 r4 from process start
        let mut s = load_seq(&["P|0|4|d bayati 4444"], 4.0);
        let mut ws = Vec::new();
        for _ in 0..4 {
            ws.push(match &s.rows()[0].kind {
                PlayKind::Phrase(p) => p.waypoints.clone(),
                _ => unreachable!(),
            });
            let _ = trace(&mut s, 16);
        }
        assert_eq!(ws, vec![vec![0, 2, 1, 2, 0], vec![0, 2, 1, 2, 0], vec![0, 2, 1, 2, 0], vec![0, 3, 1, 2, 0]]);
    }

    #[test]
    fn empty_is_silent() {
        let mut s = Sequencer::new(4.0, PlaybackShared::new());
        assert_eq!(s.tick(), Frame::default());
        let _ = s.apply(AudioCmd::Clear, &mut DropRetired);
    }
}
