//! The App's command dispatcher (`commands.md` 2, 6-8; `timeline.md` 2-3, 5, 7, 9): a pure,
//! synchronous [`AppCore`] that executes one part at a time and returns what to send, show,
//! log and start. Disk IO for sessions and the globals file happens here (synchronously);
//! anything needing the world (ffmpeg, NAM models and the cache, environment variables) goes
//! through the [`Host`] trait; anything needing a worker thread comes back as a [`Request`].

use std::path::PathBuf;
use std::sync::Arc;

use crate::audio::{AudioCmd, NamModelBox, PlayRow};
use crate::command::{parse_part, Command, JumpCmd, Provider, RefTok, VolCmd};
use crate::cycle::{cycle_visits, recording_samples, RECORD_MAX_SAMPLES, RECORD_RATE};
use crate::nam_cmd::NamCommand;
use crate::num::{fixed, short32, short64};
use crate::phrase::{append_peak_degree, audition_bar, ParsedPhrase, Spec, DEFAULT_RHYTHM};
use crate::sequencer::PlaybackShared;
use crate::session::{parse_session, read_session_file, write_v3, LoadContext, ReadError, NOT_UTF8};
use crate::settings::{Bus, FxChange, FxSettings, SymCmd, ValueChange, VcfBank, VcfChange};
use crate::timeline::{
    jump_source, phrase_row, score_view, start_settings, sym_source, Control, Id, Row, RowKind, StartSettings, Timeline,
    MAX_ID, MAX_ROWS, TIMELINE_FULL,
};
use crate::tuning::{Registry, Tuning};

/// What a part does to the message line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Unchanged,
    Cleared,
    Set(String),
}

impl Msg {
    pub fn text(&self) -> Option<&str> {
        match self {
            Msg::Set(s) => Some(s),
            _ => None,
        }
    }

    pub fn is_error(&self) -> bool {
        matches!(self, Msg::Set(s) if s.starts_with("✗ "))
    }
}

/// UI effects of a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ui {
    /// Open the help overlay (`?`, `help`).
    Help,
    /// Open the jins registry overlay (`ls`).
    ListJins,
    /// A load succeeded: reset the command line, its history position and any overlay.
    ResetInput,
}

/// How a Session interaction ended (`eventlog.md` 4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEnd {
    /// The file could not be read or written: `Failed`, `LoadFailed`.
    DiskFailed,
    /// Saved: `Done`, `SessionSaved`.
    Saved,
    /// Read but did not parse: `Done`, `LoadFailed`.
    ParseFailed,
    /// Loaded: `Done`, one `Resync` per audio command, `Loaded`.
    Loaded,
}

/// The event-log branch of an interaction (`eventlog.md` 4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Branch {
    /// `Command`, `Phrase`…, then `Shown` or `Rejected` by the message.
    Command,
    Session(SessionEnd),
    /// `Record`; the recorder's lines follow from the worker.
    Record,
    /// `Prompt`, `Ask`; the rest follows from the worker.
    Prompt { provider: &'static str, text: String },
    /// `Fetch`, `Phrase`…; the download's lines follow from the worker.
    Fetch { url: String, name: String },
    /// `Quit`, `Stop`.
    Quit,
}

/// A worker-thread request the app crate dispatches (data only).
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Record N cycles (`services.md` 1): a copy of the rows and their start settings.
    Record { cycles: u64, rows: Vec<Row>, start: StartSettings },
    /// An LLM question or edit request (`services.md` 3.3); the key is read by the worker.
    Llm { provider: Provider, prompt: String, edit: bool, model: String, score: String },
    /// Start a NAM fetch (`nam.md` 2.4, 4.5).
    NamFetch { url: String, name: String, load_after: bool, tone3000: Option<u64> },
    /// Search for captures (`nam.md` 3.4).
    NamSearch(String),
    /// Start a TONE3000 login (`nam.md` 4.2).
    NamLogin,
    /// MIDI clock in / out on a device (`services.md` 4).
    ClockIn(String),
    ClockOut(String),
}

/// The result of executing one part.
#[derive(Debug)]
pub struct PartOutcome {
    /// The part, trimmed (the `Command` line's `line`).
    pub part: String,
    pub branch: Branch,
    /// Audio commands in send order (`Phrase` lines, or `Resync` lines of a load).
    pub audio: Vec<AudioCmd>,
    pub message: Msg,
    /// A parse error: the rest of the line is not looked at.
    pub stop_line: bool,
    pub request: Option<Request>,
    pub ui: Option<Ui>,
    /// The new tempo for a running MIDI clock output (plain `bpm` only).
    pub clock_bpm: Option<f64>,
    /// Further requests (a session load may start a NAM fetch or login).
    pub extra_requests: Vec<Request>,
}

impl PartOutcome {
    fn new(part: &str) -> PartOutcome {
        PartOutcome {
            part: part.to_string(),
            branch: Branch::Command,
            audio: Vec::new(),
            message: Msg::Unchanged,
            stop_line: false,
            request: None,
            ui: None,
            clock_bpm: None,
            extra_requests: Vec::new(),
        }
    }

    /// Whether the Command interaction ends in `Rejected`.
    pub fn rejected(&self) -> bool {
        matches!(self.branch, Branch::Command) && self.message.is_error()
    }
}

/// The synchronous outcome of a `nam` command's checks, from the host (`nam.md` 1.2, 1.3).
pub enum NamSync {
    /// Rejected with this text (without `✗ `); nothing changes.
    Rejected(String),
    /// A model was resolved and built (cached or local load): installed with `SetNamModel`.
    Install { model: NamModelBox, message: String },
    /// A download must start: the row (if any) is added, the interaction is a Fetch.
    Fetch { url: String, name: String, message: String, request: Request },
    /// A utility that finished synchronously or started a worker.
    Done { message: String, request: Option<Request> },
}

/// What the host did with the last load-type NAM row of a loaded session (`nam.md` 1.4).
#[derive(Default)]
pub struct SessionNam {
    /// Installed from the cache: sent as `SetNamModel` in that row's place.
    pub model: Option<NamModelBox>,
    /// The NAM detail of the load message (a failure starts with `✗ `).
    pub detail: Option<String>,
    /// A fetch or login to start after the load.
    pub request: Option<Request>,
}

/// The outside world the dispatcher needs synchronously. The app crate implements it; tests
/// use a fake.
pub trait Host {
    /// An environment variable (credentials and models of `services.md` 3.3).
    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    /// The ffmpeg check of `services.md` 1.2 (check 5). The error is the rejection text.
    fn check_ffmpeg(&mut self) -> Result<(), String> {
        Ok(())
    }

    /// The synchronous part of a load-type or utility `nam` command (not on/off/gain/input/
    /// latency, which core handles).
    fn nam(&mut self, cmd: &NamCommand) -> NamSync {
        let _ = cmd;
        NamSync::Rejected("NAM is not available".to_string())
    }

    /// A session loaded: abandon fetches and logins in flight, then resolve the last
    /// load-type NAM row (`None` when the session has none).
    fn nam_session(&mut self, last_load: Option<&NamCommand>) -> SessionNam {
        let _ = last_load;
        SessionNam::default()
    }
}

/// A host with nothing attached (NAM unavailable, ffmpeg assumed present).
pub struct NullHost;
impl Host for NullHost {}

/// The live values kept in the globals file (`timeline.md` 9).
#[derive(Clone, Debug, PartialEq)]
pub struct Globals {
    pub vol: f32,
    pub bus: [f32; 6],
    pub dry: f32,
    pub tuneto: String,
}

impl Globals {
    /// The file text.
    pub fn render(&self) -> String {
        let mut s = format!("vol {}\n", short32(self.vol));
        for b in Bus::ALL {
            let v = self.bus[b.index()];
            if v != 1.0 {
                s.push_str(&format!("vol {} {}\n", b.name(), short32(v)));
            }
        }
        if self.dry != 0.0 {
            s.push_str(&format!("dry {}\n", short32(self.dry)));
        }
        s.push_str(&format!("tuneto {}\n", self.tuneto));
        s
    }
}

/// The globals path: `MAQAM_GLOBALS_PATH`, else `.globals.ml` in the working directory.
pub fn globals_path(host: &dyn Host) -> PathBuf {
    match host.var("MAQAM_GLOBALS_PATH") {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(".globals.ml"),
    }
}

/// A snapshot of the score state for an LLM edit (`timeline.md` 5.6, `services.md` 3.12).
#[derive(Clone, Debug)]
pub struct Snapshot {
    timeline: Timeline,
    last_rhythm: Vec<u8>,
    bpm: f64,
    sustain: f64,
    vcf: VcfBank,
    fx: FxSettings,
    paused: bool,
    registry: Registry,
    audition: bool,
    nam_model_loaded: bool,
}

/// The App's state and command dispatcher.
pub struct AppCore {
    pub timeline: Timeline,
    pub registry: Registry,
    pub tuning: Tuning,
    pub last_rhythm: Vec<u8>,
    pub bpm: f64,
    pub sustain: f64,
    pub vcf: VcfBank,
    pub fx: FxSettings,
    pub vol: f32,
    pub bus_vol: [f32; 6],
    pub dry: f32,
    pub paused: bool,
    /// An audition is playing.
    pub audition: bool,
    pub session_path: Option<String>,
    /// The message line (`None` = cleared).
    pub message: Option<String>,
    pub quit: bool,
    /// The App believes a NAM model is installed (for `nam on`'s message).
    pub nam_model_loaded: bool,
    /// A recording is rendering or its result is not collected yet (set by `m`; the app
    /// clears it when it shows the result).
    pub record_busy: bool,
    /// An LLM request is in flight (set by a prompt; the app clears it).
    pub llm_in_flight: bool,
    pub globals_path: PathBuf,
    playback: Arc<PlaybackShared>,
}

fn err<T>(s: impl Into<String>) -> Result<T, String> {
    Err(s.into())
}

fn resolve_text(t: &Timeline, r: &RefTok) -> Result<i64, String> {
    t.resolve(r).map_err(|_| format!("no phrase id {}", r.text))
}

/// Edit request or question (`services.md` 3.2).
pub fn is_edit_request(prompt: &str) -> bool {
    let p = prompt.trim_start().to_ascii_lowercase();
    let finds = ["find ", "search ", "look up ", "lookup ", "browse "];
    let heres = [
        "set it here", "use it here", "load it here", "apply it here", "set that here", "use that here", "load that here",
        "apply that here",
    ];
    if finds.iter().any(|f| p.starts_with(f)) && heres.iter().any(|h| p.contains(h)) {
        return true;
    }
    let starts = [
        "let's ", "lets ", "i need ", "we need ", "i want ", "we want ", "please ", "can you ", "make ", "add ", "do ", "put ",
        "use ", "enable ", "turn on ", "set ", "create ", "change ", "replace ", "insert ", "delete ",
    ];
    if starts.iter().any(|s| p.starts_with(s)) {
        return true;
    }
    let howto = [
        "how do i get ", "how do i add ", "how do i use ", "how do i enable ", "how do i turn on ", "how can i get ",
        "how can i add ", "how can i use ", "how can i enable ", "how can i turn on ",
    ];
    !p.starts_with("what ")
        && !p.starts_with("why ")
        && !p.contains("valid value")
        && !p.contains("explain")
        && howto.iter().any(|h| p.starts_with(h))
}

/// Split a line into its parts (`commands.md` 2): split on every `;`, trim, skip empty.
pub fn split_line(line: &str) -> Vec<&str> {
    line.split(';').map(str::trim).filter(|p| !p.is_empty()).collect()
}

impl AppCore {
    /// A fresh App (`commands.md` 6.1) before the globals file is read.
    pub fn new(globals_path: PathBuf, playback: Arc<PlaybackShared>) -> AppCore {
        AppCore {
            timeline: Timeline::default(),
            registry: Registry::builtins(),
            tuning: Tuning::default(),
            last_rhythm: DEFAULT_RHYTHM.to_vec(),
            bpm: 120.0,
            sustain: 1.25,
            vcf: VcfBank::default(),
            fx: FxSettings::default(),
            vol: 1.0,
            bus_vol: [1.0; 6],
            dry: 0.0,
            paused: false,
            audition: false,
            session_path: None,
            message: Some("? for help".to_string()),
            quit: false,
            nam_model_loaded: false,
            record_busy: false,
            llm_in_flight: false,
            globals_path,
            playback,
        }
    }

    pub fn playback(&self) -> &Arc<PlaybackShared> {
        &self.playback
    }

    /// The globals as they are now.
    pub fn globals(&self) -> Globals {
        Globals { vol: self.vol, bus: self.bus_vol, dry: self.dry, tuneto: self.tuning.tuneto.clone() }
    }

    fn write_globals(&self, g: &Globals) -> Result<(), String> {
        std::fs::write(&self.globals_path, g.render()).map_err(|e| {
            format!(
                "could not write {}; check directory permissions, then try the command again: {}",
                self.globals_path.display(),
                crate::os_error_text(&e)
            )
        })
    }

    /// Read the globals file at startup (`timeline.md` 9). Returns the audio commands to send
    /// (`SetVol`, `SetBusVol` for buses not at 1, `SetDry`) and sets the message on error.
    pub fn load_globals(&mut self) -> Vec<AudioCmd> {
        let path = self.globals_path.display().to_string();
        let error = match std::fs::read_to_string(&self.globals_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => Some(format!(
                "could not read {}; check file permissions or remove the file, then restart maqam-live: {}",
                path,
                crate::os_error_text(&e)
            )),
            Ok(text) => self.apply_globals_text(&text, &path),
        };
        if let Some(e) = error {
            self.message = Some(format!("✗ {}", e));
        }
        let mut out = vec![AudioCmd::SetVol(self.vol)];
        for b in Bus::ALL {
            if self.bus_vol[b.index()] != 1.0 {
                out.push(AudioCmd::SetBusVol(b, self.bus_vol[b.index()]));
            }
        }
        out.push(AudioCmd::SetDry(self.dry));
        out
    }

    fn apply_globals_text(&mut self, text: &str, path: &str) -> Option<String> {
        for (i, raw) in text.split('\n').enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            match parse_part(line, &self.registry) {
                Err(m) => return Some(format!("{} line {}: {}", path, i + 1, m)),
                Ok(Command::Vol(VolCmd::Master(v))) => self.vol = v,
                Ok(Command::Vol(VolCmd::Bus(b, v))) => self.bus_vol[b.index()] = v,
                Ok(Command::Dry(p)) => self.dry = p,
                Ok(Command::Tuneto(p)) => self.tuning.tune_to(&p),
                Ok(_) => return Some(format!("{} line {}: globals only support vol, dry, and tuneto", path, i + 1)),
            }
        }
        None
    }

    /// Start settings of the current timeline.
    pub fn start_settings(&self) -> StartSettings {
        start_settings(&self.timeline.rows)
    }

    /// The score view (`timeline.md` 5.6).
    pub fn score_view(&self) -> String {
        score_view(&self.timeline.rows)
    }

    /// Snapshot of the score state for an LLM edit.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            timeline: self.timeline.clone(),
            last_rhythm: self.last_rhythm.clone(),
            bpm: self.bpm,
            sustain: self.sustain,
            vcf: self.vcf,
            fx: self.fx,
            paused: self.paused,
            registry: self.registry.clone(),
            audition: self.audition,
            nam_model_loaded: self.nam_model_loaded,
        }
    }

    /// Restore a snapshot (an LLM rollback): nothing is sent to the audio side.
    pub fn restore(&mut self, s: Snapshot) {
        self.timeline = s.timeline;
        self.last_rhythm = s.last_rhythm;
        self.bpm = s.bpm;
        self.sustain = s.sustain;
        self.vcf = s.vcf;
        self.fx = s.fx;
        self.paused = s.paused;
        self.registry = s.registry;
        self.audition = s.audition;
        self.nam_model_loaded = s.nam_model_loaded;
    }

    /// The audio commands of a resync (`timeline.md` 5.2).
    pub fn resync_commands(&self) -> Vec<AudioCmd> {
        let st = self.start_settings();
        let mut v = vec![
            AudioCmd::Clear,
            AudioCmd::SetBpm(st.bpm),
            AudioCmd::SetSustain(st.sustain),
            AudioCmd::SetVcfBank(st.vcf),
            AudioCmd::SetFxSettings(st.fx),
            AudioCmd::SetVol(self.vol),
        ];
        for b in Bus::ALL {
            v.push(AudioCmd::SetBusVol(b, self.bus_vol[b.index()]));
        }
        v.push(AudioCmd::SetDry(self.dry));
        v.push(AudioCmd::SetPaused(self.paused));
        for r in &self.timeline.rows {
            v.push(AudioCmd::AddPhrase(PlayRow::from_row(r)));
        }
        if !self.timeline.is_empty() {
            v.push(AudioCmd::SetCurPhrase(0));
        }
        v
    }

    fn leave_audition(&mut self, out: &mut PartOutcome) {
        if self.audition {
            out.audio.extend(self.resync_commands());
            self.audition = false;
        }
    }

    /// Execute every part of a line in order (`commands.md` 2), stopping after a parse error.
    pub fn execute_line(&mut self, line: &str, host: &mut dyn Host) -> Vec<PartOutcome> {
        let mut outs = Vec::new();
        for part in split_line(line) {
            let o = self.execute_part(part, host);
            let stop = o.stop_line;
            outs.push(o);
            if stop {
                break;
            }
        }
        outs
    }

    /// Execute one part (trimmed, non-empty). The App's message is updated; the caller sends
    /// the audio commands in order, logs, starts the request and stops the line on
    /// `stop_line`.
    pub fn execute_part(&mut self, part: &str, host: &mut dyn Host) -> PartOutcome {
        let part = part.trim();
        let mut out = PartOutcome::new(part);
        let result = self.dispatch(part, &mut out, host);
        self.finish(out, result)
    }

    fn finish(&mut self, mut out: PartOutcome, result: Result<(), String>) -> PartOutcome {
        if let Err(e) = result {
            out.audio.clear();
            out.request = None;
            out.extra_requests.clear();
            out.ui = None;
            out.clock_bpm = None;
            if !matches!(out.branch, Branch::Session(_)) {
                out.branch = Branch::Command;
            }
            out.message = Msg::Set(format!("✗ {}", e));
        }
        match &out.message {
            Msg::Unchanged => {}
            Msg::Cleared => self.message = None,
            Msg::Set(s) => self.message = Some(s.clone()),
        }
        out
    }

    /// Execute an already parsed command as if `part` had been typed (no clock pre-step):
    /// for the commands of an LLM edit, which were parsed and checked first.
    pub fn execute_parsed(&mut self, part: &str, cmd: Command, host: &mut dyn Host) -> PartOutcome {
        let mut out = PartOutcome::new(part.trim());
        let result = self.exec(cmd, &mut out, host);
        self.finish(out, result)
    }

    /// Parse a part against the live registry (for LLM checks).
    pub fn parse(&self, part: &str) -> Result<Command, String> {
        parse_part(part, &self.registry)
    }

    fn dispatch(&mut self, part: &str, out: &mut PartOutcome, host: &mut dyn Host) -> Result<(), String> {
        if part == "clockin" || part == "clockout" {
            out.stop_line = true;
            return err(format!("usage: {} <device>", part));
        }
        for (word, arrow, inbound) in [("clockin ", "←", true), ("clockout ", "→", false)] {
            if let Some(dev) = part.strip_prefix(word) {
                let dev = dev.trim().to_string();
                out.message = Msg::Set(format!("clock {} {}", arrow, dev));
                out.request = Some(if inbound { Request::ClockIn(dev) } else { Request::ClockOut(dev) });
                return Ok(());
            }
        }
        let cmd = match parse_part(part, &self.registry) {
            Ok(c) => c,
            Err(e) => {
                out.stop_line = true;
                return Err(e);
            }
        };
        self.exec(cmd, out, host)
    }

    fn check_add(&self) -> Result<(), String> {
        if self.timeline.len() >= MAX_ROWS {
            return err(TIMELINE_FULL);
        }
        if self.timeline.next_id > MAX_ID {
            return err("out of ids; clear the timeline or load a session");
        }
        Ok(())
    }

    fn take_id(&mut self) -> Id {
        let id = self.timeline.next_id;
        self.timeline.next_id += 1;
        id
    }

    fn append(&mut self, out: &mut PartOutcome, source: String, kind: RowKind) -> Id {
        let id = self.take_id();
        let row = Row { id, source, kind };
        out.audio.push(AudioCmd::AddPhrase(PlayRow::from_row(&row)));
        self.timeline.rows.push(row);
        id
    }

    fn exec(&mut self, cmd: Command, out: &mut PartOutcome, host: &mut dyn Host) -> Result<(), String> {
        match cmd {
            Command::Quit => {
                self.quit = true;
                out.branch = Branch::Quit;
            }
            Command::Help => out.ui = Some(Ui::Help),
            Command::ListJins => out.ui = Some(Ui::ListJins),
            Command::Clear => {
                self.leave_audition(out);
                self.timeline.rows.clear();
                self.timeline.next_id = 0;
                out.audio.push(AudioCmd::Clear);
                out.message = Msg::Set("cleared".into());
            }
            Command::Rotate => {
                // commands.md 2.1, timeline.md 5.4: an accepted no-op part (rot with < 2 rows, up at the top) still leaves an audition.
                self.leave_audition(out);
                if self.timeline.len() < 2 {
                    out.message = Msg::Set("nothing to rotate".into());
                } else {
                    self.timeline.rows.rotate_left(1);
                    out.audio.push(AudioCmd::Rotate);
                    out.message = Msg::Cleared;
                }
            }
            Command::Stop => {
                self.check_add()?;
                self.leave_audition(out);
                self.append(out, "stop".into(), RowKind::Control(Control::Stop));
                out.message = Msg::Set("stop line added".into());
            }
            Command::TogglePause => {
                self.leave_audition(out);
                self.paused = !self.paused;
                if !self.paused {
                    out.audio.push(AudioCmd::SetCurPhrase(0));
                }
                out.audio.push(AudioCmd::SetPaused(self.paused));
                out.message = Msg::Set(if self.paused { "⏸ paused" } else { "▶ playing" }.into());
            }
            Command::Queue(r) => {
                let id = resolve_text(&self.timeline, &r)?;
                if self.timeline.index_of(id).is_none() {
                    return err(format!("no phrase id {}", id));
                }
                self.leave_audition(out);
                out.audio.push(AudioCmd::QueueNextPhrase(id as Id));
                out.message = Msg::Set(format!("next → phrase {}", id));
            }
            Command::Record(n) => self.exec_record(n, out, host)?,
            Command::Sym(s) => {
                self.check_add()?;
                self.leave_audition(out);
                self.append(out, sym_source(&s, "gain"), RowKind::Control(Control::Sym(s)));
                let (cmd, msg) = match s {
                    SymCmd::On(b) => (
                        AudioCmd::SetSympathetics(b),
                        if b { "sympathetic strings on".to_string() } else { "sympathetic strings off".to_string() },
                    ),
                    SymCmd::Decay(d) => (AudioCmd::SetSympatheticDecay(d), format!("sym decay {}", fixed(d as f64, 5))),
                    SymCmd::Drive(g) => (AudioCmd::SetSympatheticGain(g), format!("sym gain {}", fixed(g as f64, 2))),
                    SymCmd::Change(c) => (AudioCmd::SetSympathetic(c), c.src()),
                };
                out.audio.push(cmd);
                out.message = Msg::Set(msg);
            }
            Command::Jump(j) => {
                if j.times == 1 {
                    return err("jump ×1 is a no-op; use j <id> 2 or omit the jump");
                }
                let (to, fail) = self.resolve_jump(&j)?;
                self.check_add()?;
                self.leave_audition(out);
                self.append(out, jump_source(to, fail, j.times), RowKind::Jump { target: to, fail, times: j.times });
                out.message = Msg::Cleared;
            }
            Command::Bpm(vc) => {
                let v = self.bpm_value(&vc)?;
                self.check_add()?;
                self.leave_audition(out);
                self.append(out, format!("bpm {}", short64(v)), RowKind::Control(Control::Bpm(v)));
                self.bpm = v;
                out.audio.push(AudioCmd::SetBpm(v));
                out.clock_bpm = Some(v);
                out.message = Msg::Set(format!("BPM line → {}", fixed(v, 2)));
            }
            Command::Sustain(vc) => {
                let v = self.sustain_value(&vc)?;
                self.check_add()?;
                self.leave_audition(out);
                self.append(out, format!("s {}", short64(v)), RowKind::Control(Control::Sustain(v)));
                self.sustain = v;
                out.audio.push(AudioCmd::SetSustain(v));
                out.message = Msg::Set(format!("s line → {}s", fixed(v, 2)));
            }
            Command::Tuneto(p) => {
                let mut g = self.globals();
                g.tuneto = p.token();
                self.write_globals(&g)?;
                self.leave_audition(out);
                self.tuning.tune_to(&p);
                out.message = Msg::Set(format!("tuneto {} → standard MIDI {}", p.token(), p.token()));
            }
            Command::Vcf(c) => {
                let mut bank = self.vcf;
                let target = bank.apply(&c)?;
                self.check_add()?;
                self.leave_audition(out);
                self.append(out, c.src(), RowKind::Control(Control::Vcf(c)));
                self.vcf = bank;
                out.audio.push(AudioCmd::SetVcf(c));
                out.message = Msg::Set(format!("VCF line → {}", bank.describe(target)));
            }
            Command::Fx(c) => {
                let mut fx = self.fx;
                fx.apply(&c)?;
                self.check_add()?;
                self.leave_audition(out);
                self.append(out, c.src(), RowKind::Control(Control::Fx(c)));
                self.fx = fx;
                out.audio.push(AudioCmd::SetFx(c));
                out.message = Msg::Set(format!("FX line → {}", fx.describe()));
            }
            Command::Nam(n) => self.exec_nam(n, out, host)?,
            Command::Vol(v) => {
                let mut g = self.globals();
                match v {
                    VolCmd::Master(x) => g.vol = x,
                    VolCmd::Bus(b, x) => g.bus[b.index()] = x,
                }
                self.write_globals(&g)?;
                self.leave_audition(out);
                match v {
                    VolCmd::Master(x) => {
                        self.vol = x;
                        out.audio.push(AudioCmd::SetVol(x));
                        out.message = Msg::Set(format!("vol → {}", fixed(x as f64, 2)));
                    }
                    VolCmd::Bus(b, x) => {
                        self.bus_vol[b.index()] = x;
                        out.audio.push(AudioCmd::SetBusVol(b, x));
                        out.message = Msg::Set(format!("vol {} → {}", b.name(), fixed(x as f64, 2)));
                    }
                }
            }
            Command::Dry(p) => {
                let mut g = self.globals();
                g.dry = p;
                self.write_globals(&g)?;
                self.leave_audition(out);
                self.dry = p;
                out.audio.push(AudioCmd::SetDry(p));
                out.message =
                    Msg::Set(format!("dry → {}%  processed → {}%", fixed(p as f64, 0), fixed(100.0 - p as f64, 0)));
            }
            Command::DeleteRows(refs) => {
                let mut work: Vec<Id> = self.timeline.rows.iter().map(|r| r.id).collect();
                let mut deleted: Vec<Id> = Vec::new();
                let mut missing: Vec<String> = Vec::new();
                for r in &refs {
                    let resolved = match r.value {
                        crate::command::IdRef::Start => work.first().map(|&id| id as i64),
                        crate::command::IdRef::Int(n) if n >= 0 => Some(n),
                        crate::command::IdRef::Int(n) => {
                            let k = n.unsigned_abs() as usize;
                            if k > work.len() {
                                None
                            } else {
                                Some(work[work.len() - k] as i64)
                            }
                        }
                    };
                    match resolved {
                        Some(id) if id >= 0 && work.contains(&(id as Id)) => {
                            work.retain(|&x| x != id as Id);
                            deleted.push(id as Id);
                        }
                        // commands.md 8.12: a non-negative id an earlier reference already deleted is skipped, not collected.
                        Some(id) if id >= 0 && deleted.contains(&(id as Id)) => {}
                        _ => missing.push(r.text.clone()),
                    }
                }
                if !missing.is_empty() {
                    return err(format!("no id {}", missing.join(" ")));
                }
                self.leave_audition(out);
                for id in deleted {
                    self.timeline.rows.retain(|r| r.id != id);
                    out.audio.push(AudioCmd::RemovePhrase(id));
                }
                out.message = Msg::Cleared;
            }
            Command::Move { id, down } => {
                let rid = resolve_text(&self.timeline, &id)?;
                let idx = self.timeline.index_of(rid).ok_or_else(|| format!("no phrase id {}", rid))?;
                self.leave_audition(out);
                if !down && idx == 0 {
                    out.message = Msg::Set(format!("id {} is already at top", rid));
                } else if down && idx + 1 >= self.timeline.len() {
                    out.message = Msg::Set(format!("id {} is already at bottom", rid));
                } else {
                    let j = if down { idx + 1 } else { idx - 1 };
                    self.timeline.rows.swap(idx, j);
                    out.audio.push(AudioCmd::MovePhrase(rid as Id, down));
                    out.message = Msg::Set(format!("moved {} {}", rid, if down { "down" } else { "up" }));
                }
            }
            Command::Audition { specs, label } => self.exec_audition(&specs, &label, out),
            Command::Create { name, ratios } => {
                let m = self.registry.create(&name, &ratios)?;
                out.message = Msg::Set(m);
            }
            Command::DeleteJins(name) => {
                if self.registry.get(&name).is_none() {
                    return err(format!("no jins '{}'", name));
                }
                self.leave_audition(out);
                let m = self.registry.delete(&name)?;
                out.message = Msg::Set(m);
            }
            Command::Save(p) => self.exec_save(p, out)?,
            Command::Load(p) => self.exec_load(&p, out, host)?,
            Command::Phrase(p) => {
                let peak = if self.timeline.is_empty() {
                    4
                } else {
                    append_peak_degree(self.timeline.len(), self.timeline.subdivision_sum())
                };
                self.check_add()?;
                self.leave_audition(out);
                let id = self.take_id();
                let (row, last) = phrase_row(id, p.source.clone(), &p, p.repeat, &self.last_rhythm, &self.tuning, peak);
                self.last_rhythm = last;
                out.audio.push(AudioCmd::AddPhrase(PlayRow::from_row(&row)));
                self.timeline.rows.push(row);
                out.message = Msg::Cleared;
            }
            Command::AskLlm { provider, prompt } => self.exec_llm(provider, prompt, out, host)?,
            Command::Insert { at, inner } => self.exec_insert(&at, *inner, out, host)?,
            Command::Edit { id, inner } => self.exec_edit(&id, *inner, out, host)?,
        }
        Ok(())
    }

    fn bpm_value(&self, vc: &ValueChange) -> Result<f64, String> {
        let v = vc.apply(self.bpm)?;
        if !(20.0..=400.0).contains(&v) {
            return err(format!("bpm {} out of range", short64(v)));
        }
        Ok(v)
    }

    fn sustain_value(&self, vc: &ValueChange) -> Result<f64, String> {
        let v = vc.apply(self.sustain)?;
        if !(0.05..=10.0).contains(&v) {
            return err(format!("sustain {}s out of range", short64(v)));
        }
        Ok(v)
    }

    /// Resolve a jump's target and failure address against existing rows.
    fn resolve_jump(&self, j: &JumpCmd) -> Result<(Id, Option<Id>), String> {
        let to = resolve_text(&self.timeline, &j.to)?;
        if self.timeline.index_of(to).is_none() {
            return err(format!("no phrase id {}", to));
        }
        let fail = match &j.fail {
            None => None,
            Some(f) => match self.timeline.resolve(f) {
                Ok(id) if self.timeline.index_of(id).is_some() => Some(id as Id),
                _ => return err(format!("no failure phrase id {}", f.text)),
            },
        };
        Ok((to as Id, fail))
    }

    fn exec_record(&mut self, n: u64, out: &mut PartOutcome, host: &mut dyn Host) -> Result<(), String> {
        if self.record_busy {
            return err("already rendering");
        }
        // commands.md 8.7 / services.md 1.2: the preconditions in their order.
        if self.timeline.is_empty() {
            return err("nothing to record; add a phrase first, then run m again");
        }
        if cycle_visits(&self.timeline.rows).is_empty() {
            return err("no musical phrases to render; add a non-control phrase first, then run m again");
        }
        let l = recording_samples(&self.timeline.rows, n).unwrap_or(0);
        if l > RECORD_MAX_SAMPLES {
            return err(format!(
                "recording too long: {} s exceeds the 600 s limit; record fewer cycles or shorter phrases, then run m again",
                fixed(l as f64 / RECORD_RATE, 1)
            ));
        }
        host.check_ffmpeg()?;
        self.record_busy = true;
        out.branch = Branch::Record;
        out.request = Some(Request::Record { cycles: n, rows: self.timeline.rows.clone(), start: self.start_settings() });
        out.message = Msg::Set(format!("◉ rendering {}×…", n));
        Ok(())
    }

    fn exec_llm(&mut self, provider: Provider, prompt: String, out: &mut PartOutcome, host: &mut dyn Host) -> Result<(), String> {
        let edit = is_edit_request(&prompt);
        if self.llm_in_flight {
            return err(if edit { "already asking LLM; wait for the current answer, then try again" } else { "already asking LLM" });
        }
        let nonempty = |k: &str| host.var(k).filter(|v| !v.is_empty());
        let has_key = match provider {
            Provider::ChatGpt => nonempty("OPENAI_API_KEY").is_some(),
            Provider::Claude => nonempty("ANTHROPIC_API_KEY").is_some() || nonempty("CLAUDE_API_KEY").is_some(),
        };
        if !has_key {
            return err(match (provider, edit) {
                (Provider::ChatGpt, false) => "environment variable OPENAI_API_KEY needs to be set to talk to chatgpt",
                (Provider::Claude, false) => {
                    "environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to talk to claude"
                }
                (Provider::ChatGpt, true) => "environment variable OPENAI_API_KEY needs to be set to ask chatgpt to edit",
                (Provider::Claude, true) => {
                    "environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to ask claude to edit"
                }
            });
        }
        let model = match provider {
            Provider::ChatGpt => nonempty("OPENAI_MODEL").unwrap_or_else(|| "gpt-4o-mini".to_string()),
            Provider::Claude => nonempty("ANTHROPIC_MODEL").unwrap_or_else(|| "claude-haiku-5-5".to_string()),
        };
        self.llm_in_flight = true;
        out.branch = Branch::Prompt { provider: provider.log_name(), text: prompt.clone() };
        out.message = Msg::Set(if edit {
            format!("asking {} for edits...", provider.name())
        } else {
            format!("asking {}...", provider.name())
        });
        out.request = Some(Request::Llm { provider, prompt, edit, model, score: self.score_view() });
        Ok(())
    }

    fn exec_audition(&mut self, specs: &[Spec], label: &str, out: &mut PartOutcome) {
        let bar = audition_bar(specs, &self.tuning);
        self.paused = false;
        self.audition = true;
        out.audio.extend([
            AudioCmd::Clear,
            AudioCmd::SetBpm(self.bpm),
            AudioCmd::SetSustain(self.sustain),
            AudioCmd::SetVcfBank(self.vcf),
            AudioCmd::SetFxSettings(self.fx),
            AudioCmd::SetVol(self.vol),
            AudioCmd::SetDry(self.dry),
            AudioCmd::SetPaused(false),
            AudioCmd::AddPhrase(PlayRow::preview(&bar)),
            AudioCmd::SetCurPhrase(0),
        ]);
        out.message = Msg::Set(format!("auditioning {}", label));
    }

    /// The state commands of `nam` (on/off/gain/input): their audio command and message.
    fn nam_state(&self, n: &NamCommand) -> Option<(AudioCmd, String)> {
        Some(match n {
            NamCommand::Off => (AudioCmd::SetNamEnabled(false), "NAM input amp off".to_string()),
            NamCommand::On => (
                AudioCmd::SetNamEnabled(true),
                if self.nam_model_loaded {
                    "NAM input amp on".to_string()
                } else {
                    "NAM input amp on (no model loaded; run `nam <name>`)".to_string()
                },
            ),
            NamCommand::Gain(g) => (AudioCmd::SetNamGain(*g), format!("NAM input gain {}", fixed(*g as f64, 2))),
            NamCommand::Input(r) => (AudioCmd::SetNamInput(*r), format!("NAM input → {}", r.name())),
            _ => return None,
        })
    }

    /// The synchronous effect of a schedulable nam command: (audio commands after the row,
    /// message, fetch branch, request). Rejections come back as `Err`.
    fn nam_effect(&mut self, n: &NamCommand, host: &mut dyn Host) -> Result<NamEffect, String> {
        if let Some((cmd, msg)) = self.nam_state(n) {
            return Ok(NamEffect { audio: vec![cmd], message: msg, fetch: None, request: None, installs: false });
        }
        match host.nam(n) {
            NamSync::Rejected(e) => Err(e),
            NamSync::Install { model, message } => Ok(NamEffect {
                audio: vec![AudioCmd::SetNamModel(model)],
                message,
                fetch: None,
                request: None,
                installs: true,
            }),
            NamSync::Fetch { url, name, message, request } => {
                Ok(NamEffect { audio: vec![], message, fetch: Some((url, name)), request: Some(request), installs: false })
            }
            NamSync::Done { message, request } => {
                Ok(NamEffect { audio: vec![], message, fetch: None, request, installs: false })
            }
        }
    }

    fn apply_nam_effect(&mut self, e: NamEffect, out: &mut PartOutcome) {
        out.audio.extend(e.audio);
        if e.installs {
            self.nam_model_loaded = true;
        }
        out.message = Msg::Set(e.message);
        if let Some((url, name)) = e.fetch {
            out.branch = Branch::Fetch { url, name };
        }
        out.request = e.request;
    }

    fn exec_nam(&mut self, n: NamCommand, out: &mut PartOutcome, host: &mut dyn Host) -> Result<(), String> {
        if let NamCommand::Latency(r) = n {
            self.leave_audition(out);
            out.audio.push(AudioCmd::NamLatencyProbe(r));
            out.message = Msg::Set(format!("measuring capture-to-playback device timestamps for {} input…", r.name()));
            return Ok(());
        }
        if !n.schedulable() {
            let e = self.nam_effect(&n, host)?;
            self.leave_audition(out);
            self.apply_nam_effect(e, out);
            return Ok(());
        }
        let e = self.nam_effect(&n, host)?;
        self.check_add()?;
        self.leave_audition(out);
        let source = n.row_source().unwrap_or_default();
        self.append(out, source, RowKind::Nam(n));
        self.apply_nam_effect(e, out);
        Ok(())
    }

    fn exec_save(&mut self, p: Option<String>, out: &mut PartOutcome) -> Result<(), String> {
        let path = match p.or_else(|| self.session_path.clone()) {
            Some(p) => p,
            // eventlog.md 4: a `save` without any path is a Command interaction ending in Rejected (no disk access).
            None => return err("usage: save <path>"),
        };
        let text = write_v3(&self.timeline.rows, &self.registry);
        match std::fs::write(&path, text) {
            Ok(()) => {
                out.branch = Branch::Session(SessionEnd::Saved);
                out.message = Msg::Set(format!("saved session → {}", path));
                self.session_path = Some(path);
                Ok(())
            }
            Err(e) => {
                out.branch = Branch::Session(SessionEnd::DiskFailed);
                err(format!("save failed: {}", crate::os_error_text(&e)))
            }
        }
    }

    fn exec_load(&mut self, path: &str, out: &mut PartOutcome, host: &mut dyn Host) -> Result<(), String> {
        let text = match read_session_file(path) {
            Ok(t) => t,
            Err(ReadError::Os(e)) => {
                out.branch = Branch::Session(SessionEnd::DiskFailed);
                return err(format!("load failed: {}", e));
            }
            // read (Done), but it does not load: `Done`, `LoadFailed` (`timeline.md` 7.3)
            Err(ReadError::NotUtf8) => {
                out.branch = Branch::Session(SessionEnd::ParseFailed);
                return err(format!("load failed: {}", NOT_UTF8));
            }
        };
        self.apply_session_text(path, &text, out, host)
    }

    /// Load a session from its text as `load <path>` does after reading the file (the path is
    /// only shown): for `--render` and `--bench`, which load before their first frame
    /// (`services.md` 2.3; use a host whose `nam_session` installs nothing, e.g. [`NullHost`]).
    pub fn load_session_text(&mut self, path: &str, text: &str, host: &mut dyn Host) -> PartOutcome {
        let mut out = PartOutcome::new(&format!("load {}", path));
        let result = self.apply_session_text(path, text, &mut out, host);
        self.finish(out, result)
    }

    fn apply_session_text(&mut self, path: &str, text: &str, out: &mut PartOutcome, host: &mut dyn Host) -> Result<(), String> {
        let ctx = LoadContext { tuning: &self.tuning, bpm: self.bpm, sustain: self.sustain, vcf: self.vcf, fx: self.fx };
        let loaded = match parse_session(text, &ctx) {
            Ok(s) => s,
            Err(e) => {
                out.branch = Branch::Session(SessionEnd::ParseFailed);
                return err(format!("load failed: {}", e));
            }
        };
        self.timeline = Timeline { rows: loaded.rows, next_id: loaded.next_id };
        self.registry = loaded.registry;
        self.last_rhythm = loaded.last_rhythm;
        self.bpm = loaded.bpm;
        self.sustain = loaded.sustain;
        self.vcf = loaded.vcf;
        self.fx = loaded.fx;
        self.paused = false;
        self.audition = false;
        self.session_path = Some(path.to_string());
        self.nam_model_loaded = false;
        let st = self.start_settings();
        out.audio.extend([
            AudioCmd::Clear,
            AudioCmd::ResetSessionState,
            AudioCmd::SetBpm(st.bpm),
            AudioCmd::SetSustain(st.sustain),
            AudioCmd::SetVcfBank(st.vcf),
            AudioCmd::SetFxSettings(st.fx),
            AudioCmd::SetVol(self.vol),
        ]);
        for b in Bus::ALL {
            out.audio.push(AudioCmd::SetBusVol(b, self.bus_vol[b.index()]));
        }
        out.audio.push(AudioCmd::SetDry(self.dry));
        out.audio.push(AudioCmd::SetPaused(false));
        let nam_rows: Vec<(usize, NamCommand)> = self
            .timeline
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| match &r.kind {
                RowKind::Nam(n) => Some((i, n.clone())),
                _ => None,
            })
            .collect();
        let last_load = nam_rows.iter().rev().find(|(_, n)| n.is_load()).map(|(i, _)| *i);
        let last_cmd = last_load.and_then(|i| nam_rows.iter().find(|(j, _)| *j == i).map(|(_, n)| n.clone()));
        let mut sn = host.nam_session(last_cmd.as_ref());
        for (i, n) in &nam_rows {
            let cmd = match n {
                NamCommand::Gain(g) => AudioCmd::SetNamGain(*g),
                NamCommand::Input(r) => AudioCmd::SetNamInput(*r),
                NamCommand::Off => AudioCmd::SetNamEnabled(false),
                _ if Some(*i) == last_load && sn.model.is_some() => {
                    self.nam_model_loaded = true;
                    AudioCmd::SetNamModel(sn.model.take().unwrap())
                }
                _ => AudioCmd::SetNamEnabled(true),
            };
            out.audio.push(cmd);
        }
        for r in &self.timeline.rows {
            out.audio.push(AudioCmd::AddPhrase(PlayRow::from_row(r)));
        }
        out.audio.push(AudioCmd::SetCurPhrase(0));
        let mut msg = format!("loaded session ← {}", path);
        let mut failed = false;
        if let Some(d) = &sn.detail {
            let (f, text) = match d.strip_prefix("✗ ") {
                Some(t) => (true, t),
                None => (false, d.as_str()),
            };
            failed |= f;
            msg.push_str("; ");
            msg.push_str(text);
        }
        if failed {
            msg = format!("✗ {}", msg);
        }
        out.branch = Branch::Session(SessionEnd::Loaded);
        out.message = Msg::Set(msg);
        out.ui = Some(Ui::ResetInput);
        if let Some(r) = sn.request.take() {
            out.extra_requests.push(r);
        }
        Ok(())
    }

    /// Build a row for an inner command of `i`/`edit` (values validated against the App's
    /// live copies, which do not change). Returns `(source, kind, message-builder)`.
    fn inner_row(&mut self, inner: &Command, insert: bool) -> Result<InnerRow, String> {
        Ok(match inner {
            Command::Bpm(vc) => {
                let v = self.bpm_value(vc)?;
                InnerRow::plain(format!("bpm {}", short64(v)), RowKind::Control(Control::Bpm(v)), InnerMsg::Bpm(v))
            }
            Command::Sustain(vc) => {
                let v = self.sustain_value(vc)?;
                InnerRow::plain(format!("s {}", short64(v)), RowKind::Control(Control::Sustain(v)), InnerMsg::Sustain(v))
            }
            Command::Vcf(c) => {
                let mut bank = self.vcf;
                let target = bank.apply(c)?;
                InnerRow::plain(c.src(), RowKind::Control(Control::Vcf(*c)), InnerMsg::Vcf(bank.describe(target)))
            }
            Command::Fx(c) => {
                let mut fx = self.fx;
                fx.apply(c)?;
                InnerRow::plain(c.src(), RowKind::Control(Control::Fx(*c)), InnerMsg::Fx(fx.describe()))
            }
            Command::Vol(VolCmd::Master(v)) => {
                InnerRow::plain(format!("vol {}", short32(*v)), RowKind::Control(Control::Vol(*v)), InnerMsg::Control)
            }
            Command::Vol(VolCmd::Bus(b, v)) => InnerRow::plain(
                format!("vol {} {}", b.name(), short32(*v)),
                RowKind::Control(Control::BusVol(*b, *v)),
                InnerMsg::Control,
            ),
            Command::Dry(p) => {
                InnerRow::plain(format!("dry {}", short32(*p)), RowKind::Control(Control::Dry(*p)), InnerMsg::Control)
            }
            Command::Sym(s) => InnerRow::plain(
                sym_source(s, if insert { "drive" } else { "gain" }),
                RowKind::Control(Control::Sym(*s)),
                InnerMsg::Control,
            ),
            _ => unreachable!("inner_row of {:?}", inner),
        })
    }

    fn exec_insert(&mut self, at: &RefTok, inner: Command, out: &mut PartOutcome, host: &mut dyn Host) -> Result<(), String> {
        let position = |s: &AppCore| -> Result<usize, String> {
            let id = resolve_text(&s.timeline, at)?;
            Ok(s.timeline.index_of(id).unwrap_or(s.timeline.len()))
        };
        match inner {
            Command::Phrase(p) => {
                let pos = position(self)?;
                self.check_add()?;
                self.leave_audition(out);
                let id = self.take_id();
                let row = self.build_phrase(id, &p);
                out.audio.push(AudioCmd::InsertPhrase(pos, PlayRow::from_row(&row)));
                self.timeline.rows.insert(pos, row);
                out.message = Msg::Set(format!("inserted at {}", pos));
            }
            Command::Jump(j) => {
                if j.times == 1 {
                    return err("jump ×1 is a no-op; insert a phrase/control line or use j <id> 2");
                }
                let (to, fail) = self.resolve_jump(&j)?;
                let pos = position(self)?;
                self.check_add()?;
                self.leave_audition(out);
                let id = self.take_id();
                let row = Row { id, source: jump_source(to, fail, j.times), kind: RowKind::Jump { target: to, fail, times: j.times } };
                out.audio.push(AudioCmd::InsertPhrase(pos, PlayRow::from_row(&row)));
                self.timeline.rows.insert(pos, row);
                out.message = Msg::Cleared;
            }
            Command::Nam(n) => {
                if !n.schedulable() {
                    return err("this NAM utility command cannot be scheduled");
                }
                let pos = position(self)?;
                let e = self.nam_effect(&n, host)?;
                self.check_add()?;
                self.leave_audition(out);
                let id = self.take_id();
                let row = Row { id, source: n.row_source().unwrap_or_default(), kind: RowKind::Nam(n) };
                out.audio.push(AudioCmd::InsertPhrase(pos, PlayRow::from_row(&row)));
                self.timeline.rows.insert(pos, row);
                self.apply_nam_effect(e, out);
            }
            other => {
                let ir = self.inner_row(&other, true)?;
                let pos = position(self)?;
                self.check_add()?;
                self.leave_audition(out);
                let id = self.take_id();
                let row = Row { id, source: ir.source, kind: ir.kind };
                out.audio.push(AudioCmd::InsertPhrase(pos, PlayRow::from_row(&row)));
                self.timeline.rows.insert(pos, row);
                out.message = Msg::Set(match ir.msg {
                    InnerMsg::Bpm(_) => format!("inserted bpm at {}", pos),
                    InnerMsg::Sustain(_) => format!("inserted sustain at {}", pos),
                    InnerMsg::Vcf(_) => format!("inserted vcf at {}", pos),
                    InnerMsg::Fx(d) => format!("inserted {}", d),
                    InnerMsg::Control => format!("inserted control at {}", pos),
                });
            }
        }
        Ok(())
    }

    fn build_phrase(&mut self, id: Id, p: &ParsedPhrase) -> Row {
        let (row, last) = phrase_row(id, p.source.clone(), p, p.repeat, &self.last_rhythm, &self.tuning, 4);
        self.last_rhythm = last;
        row
    }

    fn exec_edit(&mut self, idr: &RefTok, inner: Command, out: &mut PartOutcome, host: &mut dyn Host) -> Result<(), String> {
        let find = |s: &AppCore| -> Result<(Id, usize), String> {
            let id = resolve_text(&s.timeline, idr)?;
            let idx = s.timeline.index_of(id).ok_or_else(|| format!("no phrase id {}", id))?;
            Ok((id as Id, idx))
        };
        match inner {
            Command::Phrase(p) => {
                let (id, idx) = find(self)?;
                self.leave_audition(out);
                let row = self.build_phrase(id, &p);
                out.audio.push(AudioCmd::ReplacePhrase(PlayRow::from_row(&row)));
                self.timeline.rows[idx] = row;
                self.playback.show_position(idx, id);
                out.audio.push(AudioCmd::SetCurPhrase(idx));
                out.message = Msg::Set(format!("edited {}", id));
            }
            Command::Jump(j) => {
                if j.times == 1 {
                    return err("jump ×1 is a no-op; edit the row to a phrase/control line or use j <id> 2");
                }
                let id = resolve_text(&self.timeline, idr)?;
                let (to, fail) = self.resolve_jump(&j)?;
                let idx = self.timeline.index_of(id).ok_or_else(|| format!("no phrase id {}", id))?;
                self.leave_audition(out);
                let row = Row {
                    id: id as Id,
                    source: jump_source(to, fail, j.times),
                    kind: RowKind::Jump { target: to, fail, times: j.times },
                };
                out.audio.push(AudioCmd::ReplacePhrase(PlayRow::from_row(&row)));
                self.timeline.rows[idx] = row;
                out.message = Msg::Set(format!("edited {} → jump to {} ×{}", id, to, j.times));
            }
            Command::Nam(n) => {
                if !n.schedulable() {
                    return err("this NAM utility command cannot be scheduled");
                }
                let (id, idx) = find(self)?;
                let e = self.nam_effect(&n, host)?;
                self.leave_audition(out);
                let row = Row { id, source: n.row_source().unwrap_or_default(), kind: RowKind::Nam(n) };
                out.audio.push(AudioCmd::ReplacePhrase(PlayRow::from_row(&row)));
                self.timeline.rows[idx] = row;
                self.apply_nam_effect(e, out);
            }
            other => {
                let (id, idx) = find(self)?;
                let ir = self.inner_row(&other, false)?;
                self.leave_audition(out);
                let row = Row { id, source: ir.source, kind: ir.kind };
                out.audio.push(AudioCmd::ReplacePhrase(PlayRow::from_row(&row)));
                self.timeline.rows[idx] = row;
                out.message = Msg::Set(match ir.msg {
                    InnerMsg::Bpm(v) => format!("edited {} → bpm {}", id, fixed(v, 2)),
                    InnerMsg::Sustain(v) => format!("edited {} → s {}s", id, fixed(v, 2)),
                    InnerMsg::Vcf(d) | InnerMsg::Fx(d) => format!("edited {} → {}", id, d),
                    InnerMsg::Control => format!("edited {} → control", id),
                });
            }
        }
        Ok(())
    }

    /// Notification from the app: a fetch installed a model (or a session reset removed it).
    pub fn set_nam_model_loaded(&mut self, loaded: bool) {
        self.nam_model_loaded = loaded;
    }

    /// The row of a resolved id, for completion and the UI.
    pub fn row(&self, id: Id) -> Option<&Row> {
        self.timeline.get(id)
    }

    /// Current VCF change result helper for UI hints (unused by commands).
    pub fn describe_vcf(&self, change: &VcfChange) -> Option<String> {
        let mut b = self.vcf;
        b.apply(change).ok().map(|t| b.describe(t))
    }

    /// Current FX description after a change (UI hints).
    pub fn describe_fx(&self, change: &FxChange) -> Option<String> {
        let mut f = self.fx;
        f.apply(change).ok().map(|_| f.describe())
    }
}

struct NamEffect {
    audio: Vec<AudioCmd>,
    message: String,
    fetch: Option<(String, String)>,
    request: Option<Request>,
    installs: bool,
}

enum InnerMsg {
    Bpm(f64),
    Sustain(f64),
    Vcf(String),
    Fx(String),
    Control,
}

struct InnerRow {
    source: String,
    kind: RowKind,
    msg: InnerMsg,
}

impl InnerRow {
    fn plain(source: String, kind: RowKind, msg: InnerMsg) -> InnerRow {
        InnerRow { source, kind, msg }
    }
}
