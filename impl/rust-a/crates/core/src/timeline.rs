//! The App's timeline: rows, ids, id references, start settings, display sources and the score
//! view (`timeline.md` 1-3, 5.1, 5.6; `commands.md` 6, 9.5).

use crate::command::{IdRef, RefTok};
use crate::nam_cmd::{NamCommand, NamRowEffect};
use crate::phrase::{display_source, Bar, Spec};
use crate::settings::{Bus, FxChange, FxSettings, SymCmd, VcfBank, VcfChange};

/// Row ids: 0..=4294967295 (`timeline.md` 1), held in 64 bits.
pub type Id = u64;
/// The largest id.
pub const MAX_ID: Id = u32::MAX as Id;
/// The id of the audition row on the audio side (never a timeline id).
pub const PREVIEW_ID: Id = u64::MAX;
/// At most 4096 rows (`timeline.md` 8).
pub const MAX_ROWS: usize = 4096;
/// The full-timeline rejection.
pub const TIMELINE_FULL: &str = "the timeline holds at most 4096 entries; delete some with x <id> first";

/// A phrase row: its parsed specs, resolved rhythms, repeat and the bar built for it.
#[derive(Clone, Debug, PartialEq)]
pub struct PhraseRow {
    pub repeat: u32,
    pub specs: Vec<Spec>,
    pub rhythms: Vec<Vec<u8>>,
    pub bar: Bar,
}

/// A control setting as the audio side applies it (plain data).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Bpm(f64),
    Sustain(f64),
    Vcf(VcfChange),
    Fx(FxChange),
    Vol(f32),
    BusVol(Bus, f32),
    Dry(f32),
    Nam(NamRowEffect),
    Sym(SymCmd),
    Stop,
}

impl Control {
    /// The session letter (`timeline.md` 1).
    pub fn letter(&self) -> char {
        match self {
            Control::Bpm(_) => 'B',
            Control::Sustain(_) => 'S',
            Control::Vcf(_) => 'V',
            Control::Fx(_) => 'F',
            Control::Vol(_) | Control::BusVol(..) => 'L',
            Control::Dry(_) => 'D',
            Control::Nam(_) => 'N',
            Control::Sym(_) => 'Y',
            Control::Stop => 'T',
        }
    }
}

/// The kind of a row.
#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    Phrase(PhraseRow),
    Jump { target: Id, fail: Option<Id>, times: u64 },
    /// Every control row except NAM rows.
    Control(Control),
    /// A NAM control row with its parsed command (needed by session loads).
    Nam(NamCommand),
}

/// One timeline row.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: Id,
    pub source: String,
    pub kind: RowKind,
}

impl Row {
    pub fn is_phrase(&self) -> bool {
        matches!(self.kind, RowKind::Phrase(_))
    }

    pub fn phrase(&self) -> Option<&PhraseRow> {
        match &self.kind {
            RowKind::Phrase(p) => Some(p),
            _ => None,
        }
    }

    /// Subdivisions per pass (0 for controls and jumps).
    pub fn subdivisions(&self) -> usize {
        self.phrase().map(|p| p.bar.subdivisions()).unwrap_or(0)
    }

    /// The control this row applies when reached, if it is a control row.
    pub fn control(&self) -> Option<Control> {
        match &self.kind {
            RowKind::Control(c) => Some(*c),
            RowKind::Nam(n) => Some(Control::Nam(n.row_effect())),
            _ => None,
        }
    }

    /// The session letter.
    pub fn letter(&self) -> char {
        match &self.kind {
            RowKind::Phrase(_) => 'P',
            RowKind::Jump { .. } => 'J',
            RowKind::Control(c) => c.letter(),
            RowKind::Nam(_) => 'N',
        }
    }

    /// DISPLAYSRC (`commands.md` 9.5).
    pub fn display_source(&self) -> String {
        match &self.kind {
            RowKind::Phrase(p) => display_source(&self.source, p.repeat),
            _ => self.source.clone(),
        }
    }
}

/// The source text of a jump row (`commands.md` 8.9).
pub fn jump_source(target: Id, fail: Option<Id>, times: u64) -> String {
    if times == 0 {
        format!("j {} always", target)
    } else if let Some(f) = fail {
        format!("j {} else {} {}", target, f, times)
    } else {
        format!("j {} {}", target, times)
    }
}

/// Failure of an id reference resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unresolved;

/// The App's authoritative timeline and its id counter.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Timeline {
    pub rows: Vec<Row>,
    pub next_id: Id,
}

impl Timeline {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Resolve an id reference (`commands.md` 6.3).
    pub fn resolve(&self, r: &RefTok) -> Result<i64, Unresolved> {
        match r.value {
            IdRef::Start => self.rows.first().map(|row| row.id as i64).ok_or(Unresolved),
            IdRef::Int(n) if n >= 0 => Ok(n),
            IdRef::Int(n) => {
                let k = n.unsigned_abs() as usize;
                if k > self.rows.len() {
                    Err(Unresolved)
                } else {
                    Ok(self.rows[self.rows.len() - k].id as i64)
                }
            }
        }
    }

    /// Index of the row with id `id` (ids above the u32 range never match).
    pub fn index_of(&self, id: i64) -> Option<usize> {
        if id < 0 {
            return None;
        }
        self.rows.iter().position(|r| r.id == id as u64)
    }

    pub fn get(&self, id: Id) -> Option<&Row> {
        self.rows.iter().find(|r| r.id == id)
    }

    /// Sum of subdivision counts of every row.
    pub fn subdivision_sum(&self) -> usize {
        self.rows.iter().map(|r| r.subdivisions()).sum()
    }

    /// The last phrase row (completion).
    pub fn last_phrase(&self) -> Option<&Row> {
        self.rows.iter().rev().find(|r| r.is_phrase())
    }
}

/// Start settings (`timeline.md` 5.1, `commands.md` 6.4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StartSettings {
    pub bpm: f64,
    pub sustain: f64,
    pub vcf: VcfBank,
    pub fx: FxSettings,
}

impl Default for StartSettings {
    fn default() -> Self {
        StartSettings { bpm: 120.0, sustain: 1.25, vcf: VcfBank::default(), fx: FxSettings::default() }
    }
}

/// Scan from the first row while rows are controls or jumps.
pub fn start_settings<'a>(rows: impl IntoIterator<Item = &'a Row>) -> StartSettings {
    let mut s = StartSettings::default();
    for r in rows {
        match &r.kind {
            RowKind::Phrase(_) => break,
            RowKind::Control(c) => s.apply_control(c),
            _ => {}
        }
    }
    s
}

impl StartSettings {
    /// Apply a B, S, V or F control (an invalid change is ignored); others are ignored.
    pub fn apply_control(&mut self, c: &Control) {
        match c {
            Control::Bpm(v) => self.bpm = *v,
            Control::Sustain(v) => self.sustain = *v,
            Control::Vcf(ch) => {
                let _ = self.vcf.apply(ch);
            }
            Control::Fx(ch) => {
                let _ = self.fx.apply(ch);
            }
            _ => {}
        }
    }
}

/// The score view given to the LLM (`timeline.md` 5.6).
pub fn score_view(rows: &[Row]) -> String {
    if rows.is_empty() {
        return "score is empty; time steps are sounding phrase repeat passes, not timeline rows".to_string();
    }
    let mut step = 0u64;
    let mut lines = Vec::with_capacity(rows.len());
    for r in rows {
        match &r.kind {
            RowKind::Jump { target, times, .. } => lines.push(format!(
                "{}: {}  [jump row; restarts at id {} for {} passes; consumes no sounding time step]",
                r.id,
                r.display_source(),
                target,
                times
            )),
            RowKind::Phrase(p) => {
                let a = step;
                let b = step + p.repeat as u64 - 1;
                step += p.repeat as u64;
                lines.push(format!(
                    "{}: {}  [time steps {}..{}; {} repeat pass(es); rhythm groups {}; {} subdivisions per pass]",
                    r.id,
                    r.display_source(),
                    a,
                    b,
                    p.repeat,
                    p.bar.groups_display(),
                    p.bar.subdivisions()
                ));
            }
            _ => lines.push(format!("{}: {}  [control row; consumes no sounding time step]", r.id, r.source)),
        }
    }
    lines.join("\n")
}

/// Build a phrase row (`tuning.md` 5-6): resolve the rhythms against `remembered`, build the
/// bar with peak degree `peak`. Returns the row and the new remembered rhythm.
pub fn phrase_row(
    id: Id,
    source: String,
    parsed: &crate::phrase::ParsedPhrase,
    repeat: u32,
    remembered: &[u8],
    tuning: &crate::tuning::Tuning,
    peak: usize,
) -> (Row, Vec<u8>) {
    let rhythms = crate::phrase::resolve_rhythms(&parsed.specs, remembered);
    let bar = crate::phrase::build_bar(&parsed.specs, &rhythms, tuning, peak);
    let last = rhythms.last().cloned().unwrap_or_else(|| remembered.to_vec());
    let row = Row {
        id,
        source,
        kind: RowKind::Phrase(PhraseRow { repeat: repeat.max(1), specs: parsed.specs.clone(), rhythms, bar }),
    };
    (row, last)
}

/// The row source of a sym command (`commands.md` 8.21, 9.3); `drive_word` is `gain` (plain,
/// `edit`) or `drive` (`i`).
pub fn sym_source(cmd: &SymCmd, drive_word: &str) -> String {
    use crate::num::short32;
    match cmd {
        SymCmd::On(true) => "sym on".to_string(),
        SymCmd::On(false) => "sym off".to_string(),
        SymCmd::Decay(d) => format!("sym decay {}", short32(*d)),
        SymCmd::Drive(g) => format!("sym {} {}", drive_word, short32(*g)),
        SymCmd::Change(c) => c.src(),
    }
}
