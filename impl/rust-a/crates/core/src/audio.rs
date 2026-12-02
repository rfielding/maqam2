//! The audio command type and the rows the audio side plays (`commands.md` 1.1, `nam.md` 7.5,
//! `timeline.md` 5.7). Everything heap-allocated in a command (a row, a NAM model) is built on
//! the App side; the callback stores the pointer and hands replaced items back through the
//! retire ring (see [`crate::channel`]) so it never allocates or frees.

use std::any::Any;
use std::fmt;

use crate::nam_cmd::NamRoute;
use crate::phrase::{Bar, NoteEvent};
use crate::settings::{Bus, FxChange, FxSettings, SymChange, VcfBank, VcfChange};
use crate::timeline::{Control, Id, Row, RowKind, PREVIEW_ID};

/// A built NAM model as the audio callback runs it. Implemented by the dsp crate over
/// maqam-nam; core only moves it around.
pub trait NamModel: Send + 'static {
    /// Process `input` into `output` (same length), one sample per frame.
    fn process(&mut self, input: &[f32], output: &mut [f32]);
    /// Clear the model's state.
    fn reset(&mut self);
    /// The model's expected sample rate, if the file states one.
    fn expected_sample_rate(&self) -> Option<f64>;
    /// For downcasting to the concrete model type.
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// A boxed model, as carried by `SetNamModel`.
pub type NamModelBox = Box<dyn NamModel>;

impl fmt::Debug for dyn NamModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NamModel")
    }
}

/// A phrase as the audio side plays it: the bar's playing copy, which evolves in place.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayPhrase {
    pub repeat: u32,
    pub scale: Vec<f64>,
    pub groups: Vec<u8>,
    pub waypoints: Vec<u16>,
    pub degrees: Vec<u16>,
    pub events: Vec<NoteEvent>,
    pub root_hz: f64,
    /// False only for the audition row, whose walk loops unchanged.
    pub evolves: bool,
}

impl PlayPhrase {
    pub fn from_bar(bar: &Bar, repeat: u32, evolves: bool) -> PlayPhrase {
        PlayPhrase {
            repeat: repeat.max(1),
            scale: bar.scale.clone(),
            groups: bar.groups.clone(),
            waypoints: bar.waypoints.clone(),
            degrees: bar.degrees.clone(),
            events: bar.events.clone(),
            root_hz: bar.root_hz,
            evolves,
        }
    }

    /// Subdivisions per pass `T`.
    pub fn subdivisions(&self) -> usize {
        self.events.len()
    }
}

/// The kind of a playing row.
#[derive(Clone, Debug, PartialEq)]
pub enum PlayKind {
    Phrase(PlayPhrase),
    Jump { target: Id, fail: Option<Id>, times: u64 },
    Control(Control),
}

/// A row of the audio side's playing copy. `counter` is the jump counter `C[id]`, kept with the
/// row so that it lives exactly as long as the id (`timeline.md` 4.1, 8).
#[derive(Clone, Debug, PartialEq)]
pub struct PlayRow {
    pub id: Id,
    pub counter: u32,
    pub kind: PlayKind,
}

impl PlayRow {
    /// Build the playing copy of a timeline row (App side; allocates).
    pub fn from_row(row: &Row) -> Box<PlayRow> {
        let kind = match &row.kind {
            RowKind::Phrase(p) => PlayKind::Phrase(PlayPhrase::from_bar(&p.bar, p.repeat, true)),
            RowKind::Jump { target, fail, times } => PlayKind::Jump { target: *target, fail: *fail, times: *times },
            RowKind::Control(c) => PlayKind::Control(*c),
            RowKind::Nam(n) => PlayKind::Control(Control::Nam(n.row_effect())),
        };
        Box::new(PlayRow { id: row.id, counter: 0, kind })
    }

    /// The audition row (`timeline.md` 5.4): not a timeline row, id [`PREVIEW_ID`].
    // tuning.md 7/8, synthesis.md 4: the audition row never evolves (its walk loops unchanged).
    pub fn preview(bar: &Bar) -> Box<PlayRow> {
        Box::new(PlayRow { id: PREVIEW_ID, counter: 0, kind: PlayKind::Phrase(PlayPhrase::from_bar(bar, 1, false)) })
    }

    pub fn phrase(&self) -> Option<&PlayPhrase> {
        match &self.kind {
            PlayKind::Phrase(p) => Some(p),
            _ => None,
        }
    }
}

/// A command from the App to the audio callback. Names (`name()`) are exactly those of
/// `commands.md` 1.1 / `nam.md` 7.5 and are the event log's `kind`.
pub enum AudioCmd {
    AddPhrase(Box<PlayRow>),
    InsertPhrase(usize, Box<PlayRow>),
    ReplacePhrase(Box<PlayRow>),
    RemovePhrase(Id),
    Rotate,
    MovePhrase(Id, bool),
    SetBpm(f64),
    SetSustain(f64),
    SetVcf(VcfChange),
    SetVcfBank(VcfBank),
    SetFx(FxChange),
    SetFxSettings(FxSettings),
    SetVol(f32),
    SetBusVol(Bus, f32),
    SetDry(f32),
    SetPaused(bool),
    SetCurPhrase(usize),
    QueueNextPhrase(Id),
    SetSympathetics(bool),
    SetSympatheticDecay(f32),
    SetSympatheticGain(f32),
    SetSympathetic(SymChange),
    Clear,
    ResetSessionState,
    SetNamModel(NamModelBox),
    ClearNamModel,
    SetNamEnabled(bool),
    SetNamGain(f32),
    SetNamInput(NamRoute),
    NamLatencyProbe(NamRoute),
}

impl AudioCmd {
    /// The kind's name (`commands.md` 1.1).
    pub fn name(&self) -> &'static str {
        match self {
            AudioCmd::AddPhrase(_) => "AddPhrase",
            AudioCmd::InsertPhrase(..) => "InsertPhrase",
            AudioCmd::ReplacePhrase(_) => "ReplacePhrase",
            AudioCmd::RemovePhrase(_) => "RemovePhrase",
            AudioCmd::Rotate => "Rotate",
            AudioCmd::MovePhrase(..) => "MovePhrase",
            AudioCmd::SetBpm(_) => "SetBpm",
            AudioCmd::SetSustain(_) => "SetSustain",
            AudioCmd::SetVcf(_) => "SetVcf",
            AudioCmd::SetVcfBank(_) => "SetVcfBank",
            AudioCmd::SetFx(_) => "SetFx",
            AudioCmd::SetFxSettings(_) => "SetFxSettings",
            AudioCmd::SetVol(_) => "SetVol",
            AudioCmd::SetBusVol(..) => "SetBusVol",
            AudioCmd::SetDry(_) => "SetDry",
            AudioCmd::SetPaused(_) => "SetPaused",
            AudioCmd::SetCurPhrase(_) => "SetCurPhrase",
            AudioCmd::QueueNextPhrase(_) => "QueueNextPhrase",
            AudioCmd::SetSympathetics(_) => "SetSympathetics",
            AudioCmd::SetSympatheticDecay(_) => "SetSympatheticDecay",
            AudioCmd::SetSympatheticGain(_) => "SetSympatheticGain",
            AudioCmd::SetSympathetic(_) => "SetSympathetic",
            AudioCmd::Clear => "Clear",
            AudioCmd::ResetSessionState => "ResetSessionState",
            AudioCmd::SetNamModel(_) => "SetNamModel",
            AudioCmd::ClearNamModel => "ClearNamModel",
            AudioCmd::SetNamEnabled(_) => "SetNamEnabled",
            AudioCmd::SetNamGain(_) => "SetNamGain",
            AudioCmd::SetNamInput(_) => "SetNamInput",
            AudioCmd::NamLatencyProbe(_) => "NamLatencyProbe",
        }
    }

    /// The event log's `entry_id`: the id of the timeline row the command adds, changes or
    /// removes, else `None`.
    // eventlog.md 4: MovePhrase carries the moved id; QueueNextPhrase, SetCurPhrase, Rotate and the audition's AddPhrase none.
    pub fn entry_id(&self) -> Option<Id> {
        let id = match self {
            AudioCmd::AddPhrase(r) | AudioCmd::InsertPhrase(_, r) | AudioCmd::ReplacePhrase(r) => r.id,
            AudioCmd::RemovePhrase(id) | AudioCmd::MovePhrase(id, _) => *id,
            _ => return None,
        };
        if id == PREVIEW_ID {
            None
        } else {
            Some(id)
        }
    }

    /// Whether the sequencer handles this command (structure, tempo, sustain, pause, position).
    /// `Clear` is also the dsp engine's (it silences voices).
    pub fn is_sequencer(&self) -> bool {
        matches!(
            self,
            AudioCmd::AddPhrase(_)
                | AudioCmd::InsertPhrase(..)
                | AudioCmd::ReplacePhrase(_)
                | AudioCmd::RemovePhrase(_)
                | AudioCmd::Rotate
                | AudioCmd::MovePhrase(..)
                | AudioCmd::SetBpm(_)
                | AudioCmd::SetSustain(_)
                | AudioCmd::SetPaused(_)
                | AudioCmd::SetCurPhrase(_)
                | AudioCmd::QueueNextPhrase(_)
                | AudioCmd::Clear
        )
    }
}

impl fmt::Debug for AudioCmd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AudioCmd::AddPhrase(r) => write!(f, "AddPhrase({})", r.id),
            AudioCmd::InsertPhrase(p, r) => write!(f, "InsertPhrase({}, {})", p, r.id),
            AudioCmd::ReplacePhrase(r) => write!(f, "ReplacePhrase({})", r.id),
            AudioCmd::RemovePhrase(id) => write!(f, "RemovePhrase({})", id),
            AudioCmd::MovePhrase(id, d) => write!(f, "MovePhrase({}, {})", id, d),
            AudioCmd::SetBpm(v) => write!(f, "SetBpm({})", v),
            AudioCmd::SetSustain(v) => write!(f, "SetSustain({})", v),
            AudioCmd::SetVol(v) => write!(f, "SetVol({})", v),
            AudioCmd::SetBusVol(b, v) => write!(f, "SetBusVol({}, {})", b.name(), v),
            AudioCmd::SetDry(v) => write!(f, "SetDry({})", v),
            AudioCmd::SetPaused(b) => write!(f, "SetPaused({})", b),
            AudioCmd::SetCurPhrase(p) => write!(f, "SetCurPhrase({})", p),
            AudioCmd::QueueNextPhrase(id) => write!(f, "QueueNextPhrase({})", id),
            AudioCmd::SetSympathetics(b) => write!(f, "SetSympathetics({})", b),
            AudioCmd::SetSympatheticDecay(v) => write!(f, "SetSympatheticDecay({})", v),
            AudioCmd::SetSympatheticGain(v) => write!(f, "SetSympatheticGain({})", v),
            AudioCmd::SetNamEnabled(b) => write!(f, "SetNamEnabled({})", b),
            AudioCmd::SetNamGain(g) => write!(f, "SetNamGain({})", g),
            AudioCmd::SetNamInput(r) => write!(f, "SetNamInput({})", r.name()),
            AudioCmd::NamLatencyProbe(r) => write!(f, "NamLatencyProbe({})", r.name()),
            other => write!(f, "{}", other.name()),
        }
    }
}

/// Items the callback hands back to the App side to be freed.
pub enum Retired {
    Row(Box<PlayRow>),
    Model(NamModelBox),
    Cmd(AudioCmd),
}
