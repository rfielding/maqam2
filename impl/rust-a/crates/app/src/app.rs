//! The App (`terminal.md` 2.1 step 4, 2.3, 4; `timeline.md` 5.7; `eventlog.md`): it owns the
//! authoritative timeline (core's [`AppCore`]), the services and their workers, the audio
//! command sender with its pending queue, the event log, and the state of the command line
//! (input, cursor, history, overlays, scrolls). The TUI and command mode drive it; it never
//! blocks.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use maqam_core::app::{globals_path, split_line, AppCore, Branch, Msg, PartOutcome, Ui};
use maqam_core::audio::AudioCmd;
use maqam_core::channel::AudioSender;
use maqam_core::complete::complete;
use maqam_core::eventlog::{EventLog, Field, Role, SessionId};
use maqam_core::num::fixed;
use maqam_core::sequencer::PlaybackShared;
use maqam_dsp::device::LiveAudio;
use maqam_dsp::shared::{EngineShared, NAM_STATUS_BYPASS, NAM_STATUS_ON};
use maqam_services::llm::LlmLog;
use maqam_services::record::RecordFail;
use maqam_services::services::{FetchLog, Origin, ServiceEvent, Services};

use crate::keys::Key;
use crate::screen::{Progress, View};

/// How long `nam latency` waits for the audio thread's answer (`nam.md` 1.3).
pub const LATENCY_TIMEOUT: Duration = Duration::from_secs(2);

/// The command line's state (`terminal.md` 4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UiState {
    /// The input line, as characters (positions count Unicode scalar values).
    pub input: Vec<char>,
    pub cursor: usize,
    /// Submitted lines, in memory only.
    pub history: Vec<String>,
    /// The history entry being browsed.
    pub browse: Option<usize>,
    /// The input saved when browsing started.
    pub saved: Vec<char>,
    pub msg_scroll: usize,
    pub help: bool,
    pub help_scroll: usize,
    pub jins: bool,
    pub jins_scroll: usize,
}

impl UiState {
    pub fn input_text(&self) -> String {
        self.input.iter().collect()
    }

    fn set_input(&mut self, s: &str) {
        self.input = s.chars().collect();
        self.cursor = self.input.len();
    }

    /// History push (`terminal.md` 4.4).
    fn push_history(&mut self, line: &str) {
        let t = line.trim();
        if !t.is_empty() && self.history.last().map(String::as_str) != Some(t) {
            self.history.push(t.to_string());
        }
        self.browse = None;
        self.saved.clear();
    }

    fn up(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let i = match self.browse {
            None => {
                self.saved = self.input.clone();
                self.history.len() - 1
            }
            Some(0) => 0,
            Some(i) => i - 1,
        };
        self.browse = Some(i);
        let e = self.history[i].clone();
        self.set_input(&e);
    }

    fn down(&mut self) {
        match self.browse {
            None => {}
            Some(i) if i + 1 >= self.history.len() => {
                self.browse = None;
                self.input = self.saved.clone();
                self.cursor = self.input.len();
            }
            Some(i) => {
                self.browse = Some(i + 1);
                let e = self.history[i + 1].clone();
                self.set_input(&e);
            }
        }
    }
}

/// The App side of the audio command channel (`timeline.md` 5.7) with the NAM model rule of
/// `nam.md` 7.1: a model is not sent while a model it replaced has not come back from the
/// callback; it waits, and every later command waits behind it so the order is kept.
pub struct AudioOut {
    tx: AudioSender,
    held: VecDeque<AudioCmd>,
    models_sent: u64,
}

impl AudioOut {
    pub fn new(tx: AudioSender) -> AudioOut {
        AudioOut { tx, held: VecDeque::new(), models_sent: 0 }
    }

    fn model_may_go(&self) -> bool {
        !self.tx.is_connected() || self.models_sent.saturating_sub(self.tx.models_returned()) <= 1
    }

    /// Issue a command: never blocks (into the ring, else the pending queue).
    pub fn send(&mut self, cmd: AudioCmd) {
        if self.held.is_empty() && (!matches!(cmd, AudioCmd::SetNamModel(_)) || self.model_may_go()) {
            self.forward(cmd);
        } else {
            self.held.push_back(cmd);
        }
    }

    fn forward(&mut self, cmd: AudioCmd) {
        if matches!(cmd, AudioCmd::SetNamModel(_)) {
            self.models_sent += 1;
        }
        self.tx.send(cmd);
    }

    /// Retry: move pending commands into the channel, free what the callback retired, release
    /// a waiting model once its predecessor is back. Called every tick and after each part.
    pub fn pump(&mut self) {
        self.tx.flush();
        while let Some(front) = self.held.front() {
            if matches!(front, AudioCmd::SetNamModel(_)) && !self.model_may_go() {
                break;
            }
            let c = self.held.pop_front().expect("front");
            self.forward(c);
        }
        self.tx.flush();
    }

    /// Commands issued but not yet in the channel.
    pub fn waiting(&self) -> usize {
        self.held.len() + self.tx.pending()
    }

    pub fn is_connected(&self) -> bool {
        self.tx.is_connected()
    }
}

/// The `ts` values a worker's later lines name as causes (`eventlog.md` 4): the interaction's
/// first line (`Record`, `Prompt`, `Fetch`) and the App's request (`Render`, `Ask`, `Download`).
#[derive(Clone, Copy, Debug, Default)]
struct Causes {
    first: Option<u64>,
    request: Option<u64>,
    /// Messages to Audio the interaction has logged so far (`eventlog.md` 1: `<s>.<k>`).
    audio: u64,
}

/// The App.
pub struct App {
    pub core: AppCore,
    pub services: Services,
    pub audio: AudioOut,
    pub log: Arc<EventLog>,
    pub ui: UiState,
    /// Where session paths are completed (`terminal.md` 4.5): the working directory.
    pub cwd: PathBuf,
    /// The last finished recording of this run.
    pub last_recording: Option<String>,
    /// A Quit interaction has been logged.
    pub quit_logged: bool,
    /// What the audio thread publishes (meters, NAM status, underruns, latency answers).
    pub engine: Arc<EngineShared>,
    /// The live device, when one is open.
    pub live: Option<LiveAudio>,
    causes: HashMap<u64, Causes>,
    latency_since: Option<Instant>,
}

impl App {
    /// Create the App (`terminal.md` 2.1 step 4): a fresh core, the globals loaded (a missing
    /// file is not an error; any other failure sets `✗ <error>`), then vol, the bus vols not at
    /// 1 and dry sent to the engine.
    pub fn new(services: Services, tx: AudioSender, playback: Arc<PlaybackShared>, engine: Arc<EngineShared>, log: Arc<EventLog>) -> App {
        let gpath = globals_path(&services);
        let core = AppCore::new(gpath, playback);
        let mut app = App {
            core,
            services,
            audio: AudioOut::new(tx),
            log,
            ui: UiState::default(),
            cwd: PathBuf::from("."),
            last_recording: None,
            quit_logged: false,
            engine,
            live: None,
            causes: HashMap::new(),
            latency_since: None,
        };
        for c in app.core.load_globals() {
            app.audio.send(c);
        }
        app.audio.pump();
        app.check_log_failure();
        app
    }

    /// The one-time `✗ event log: …` (`eventlog.md` 3).
    fn check_log_failure(&mut self) {
        if let Some(m) = self.log.take_failure() {
            self.core.message = Some(m);
        }
    }

    fn w(&mut self, s: impl Into<SessionId>, from: Role, to: Role, label: &str, cause: Option<u64>) -> Option<u64> {
        let ts = self.log.write(s, from, to, label, cause, None);
        self.check_log_failure();
        ts
    }

    fn wf(&mut self, s: impl Into<SessionId>, from: Role, to: Role, label: &str, cause: Option<u64>, fields: &[(&str, Field)]) -> Option<u64> {
        let ts = self.log.write(s, from, to, label, cause, Some(fields));
        self.check_log_failure();
        ts
    }

    /// Execute a submitted line part by part (`commands.md` 2): each processed part is one
    /// interaction; a parse error stops the line.
    pub fn submit_line(&mut self, line: &str) {
        for part in split_line(line) {
            let session = self.log.next_session();
            let o = self.core.execute_part(part, &mut self.services);
            let stop = o.stop_line;
            self.after_part(session, o);
            if stop {
                break;
            }
        }
    }

    /// Issue one audio command of an interaction (its log line is already written).
    fn issue(&mut self, cmd: AudioCmd) {
        match &cmd {
            AudioCmd::SetNamModel(_) | AudioCmd::SetNamEnabled(_) | AudioCmd::ResetSessionState | AudioCmd::ClearNamModel => {
                self.services.clear_nam_error()
            }
            AudioCmd::NamLatencyProbe(_) => self.latency_since = Some(Instant::now()),
            _ => {}
        }
        self.audio.send(cmd);
    }

    /// Everything after a part executed: log its lines, send its audio commands in order,
    /// apply its UI effect, start its requests (before the next part), retry the channel.
    fn after_part(&mut self, session: u64, mut o: PartOutcome) {
        use Role::*;
        let (first, audio_logged) = match &o.branch {
            Branch::Prompt { provider, text } => {
                let p = self.wf(session, Performer, App, "Prompt", None, &[("provider", Field::Str(provider)), ("text", Field::Str(text))]);
                let a = self.w(session, App, Llm, "Ask", p);
                self.causes.insert(session, Causes { first: p, request: a, audio: 0 });
                (p, 0)
            }
            _ => {
                let l = self.log.log_part(session, &o);
                self.check_log_failure();
                (l.first, l.audio)
            }
        };
        if matches!(o.branch, Branch::Quit) {
            self.quit_logged = true;
        }
        for c in std::mem::take(&mut o.audio) {
            self.issue(c);
        }
        if let Some(b) = o.clock_bpm {
            self.services.clock_bpm(b);
        }
        match o.ui {
            Some(Ui::Help) => {
                self.ui.help = true;
                self.ui.help_scroll = 0;
            }
            Some(Ui::ListJins) => {
                self.ui.jins = true;
                self.ui.jins_scroll = 0;
            }
            Some(Ui::ResetInput) => {
                let ui = &mut self.ui;
                ui.input.clear();
                ui.cursor = 0;
                ui.browse = None;
                ui.saved.clear();
                ui.msg_scroll = 0;
                ui.help = false;
                ui.help_scroll = 0;
                ui.jins = false;
                ui.jins_scroll = 0;
            }
            None => {}
        }
        let fetch_branch = matches!(o.branch, Branch::Fetch { .. });
        let started = o.request.is_some();
        if let Some(r) = o.request.take() {
            self.services.start(r, Origin { tag: session, fetch_branch }, self.core.bpm);
        }
        for r in std::mem::take(&mut o.extra_requests) {
            self.services.start(r, Origin { tag: session, fetch_branch: false }, self.core.bpm);
        }
        match o.branch {
            Branch::Record if started => {
                let r = self.w(session, App, Recorder, "Render", first);
                self.causes.insert(session, Causes { first, request: r, audio: audio_logged });
            }
            Branch::Fetch { .. } if started => {
                let d = self.w(session, App, Web, "Download", first);
                self.causes.insert(session, Causes { first, request: d, audio: audio_logged });
            }
            _ => {}
        }
        self.audio.pump();
    }

    /// One App tick (`terminal.md` 2.3): never blocks.
    pub fn tick(&mut self) {
        self.audio.pump();
        for e in self.services.poll(&mut self.core) {
            self.on_event(e);
        }
        if let Some(t0) = self.latency_since {
            match self.engine.take_latency_answer() {
                Some(Ok(ms)) => {
                    self.core.message = Some(format!("NAM input round-trip latency: {} ms", fixed(ms, 1)));
                    self.latency_since = None;
                }
                Some(Err(e)) => {
                    self.core.message = Some(format!("✗ latency test: {}", e));
                    self.latency_since = None;
                }
                None if t0.elapsed() >= LATENCY_TIMEOUT => {
                    self.core.message = Some("✗ latency test: no live input".to_string());
                    self.latency_since = None;
                }
                None => {}
            }
        }
        if self.live.as_ref().map(|l| !l.is_running()).unwrap_or(false) {
            if let Some(live) = self.live.take() {
                // terminal.md 2.4: a stream that dies shows `✗ audio error: <text>`.
                if let Some(e) = live.stop() {
                    self.core.message = Some(format!("✗ audio error: {}", e));
                }
            }
        }
        self.audio.pump();
        self.check_log_failure();
    }

    /// A worker result, already applied to the core by the services: log its lines in protocol
    /// order with their causes, send its audio commands.
    fn on_event(&mut self, e: ServiceEvent) {
        use Role::*;
        match e {
            ServiceEvent::Record { origin, result, .. } => {
                let s = origin.tag;
                let c = self.causes.remove(&s).unwrap_or_default();
                let (m, r) = (c.first, c.request);
                match &result {
                    Ok(path) => {
                        let e = self.w(s, Recorder, Ffmpeg, "Encode", r);
                        self.w(s, Ffmpeg, Recorder, "Encoded", e);
                        let mp = self.w(s, Recorder, Disk, "WriteMp4", r);
                        self.w(s, Disk, Recorder, "Written", mp);
                        self.wf(s, Recorder, App, "Saved", r, &[("path", Field::Str(path))]);
                        self.w(s, App, Performer, "RecordDone", m);
                        self.last_recording = Some(path.clone());
                    }
                    Err(RecordFail::BeforeEncode(_)) => {
                        self.w(s, Recorder, App, "RenderFailed", r);
                        self.w(s, App, Performer, "RecordFailed", m);
                    }
                    Err(RecordFail::Encode(_)) => {
                        let e = self.w(s, Recorder, Ffmpeg, "Encode", r);
                        self.w(s, Ffmpeg, Recorder, "EncodeFailed", e);
                        self.w(s, Recorder, App, "RenderFailed", r);
                        self.w(s, App, Performer, "RecordFailed", m);
                    }
                    Err(RecordFail::Rename(_)) => {
                        let e = self.w(s, Recorder, Ffmpeg, "Encode", r);
                        self.w(s, Ffmpeg, Recorder, "Encoded", e);
                        let mp = self.w(s, Recorder, Disk, "WriteMp4", r);
                        self.w(s, Disk, Recorder, "WriteFailed", mp);
                        self.w(s, Recorder, App, "RenderFailed", r);
                        self.w(s, App, Performer, "RecordFailed", m);
                    }
                }
            }
            ServiceEvent::Llm { origin, log, audio, .. } => {
                let s = origin.tag;
                let c = self.causes.remove(&s).unwrap_or_default();
                let (p, q) = (c.first, c.request);
                match log {
                    LlmLog::Explained => {
                        self.w(s, Llm, App, "Answer", q);
                        self.w(s, App, Performer, "Explained", p);
                    }
                    LlmLog::Applied { count } => {
                        self.wf(s, Llm, App, "Commands", q, &[("count", Field::Nat(count as u64))]);
                        let mut k = c.audio;
                        for cmd in audio {
                            k += 1;
                            self.w(SessionId::audio(s, k), App, Audio, "Apply", None);
                            self.issue(cmd);
                        }
                        self.w(s, App, Performer, "Applied", p);
                    }
                    LlmLog::RolledBack { count } => {
                        self.wf(s, Llm, App, "Commands", q, &[("count", Field::Nat(count as u64))]);
                        self.w(s, App, Performer, "RolledBack", p);
                    }
                    LlmLog::Failed => {
                        self.w(s, Llm, App, "LlmFailed", q);
                        self.w(s, App, Performer, "AskFailed", p);
                    }
                }
            }
            ServiceEvent::Fetch { origin, log, model, .. } => {
                let s = origin.tag;
                let c = if origin.fetch_branch { self.causes.remove(&s) } else { None };
                let Some(c) = c else {
                    // A fetch of a session load or an LLM edit: no lines of its own (nam.md 8).
                    if let Some(m) = model {
                        self.issue(AudioCmd::SetNamModel(m));
                    }
                    return;
                };
                let (n, g) = (c.first, c.request);
                match log {
                    FetchLog::Loaded | FetchLog::Cached => {
                        self.w(s, Web, App, "Model", g);
                        let k = self.w(s, App, Disk, "CacheWrite", n);
                        self.w(s, Disk, App, "Cached", k);
                        if let Some(m) = model {
                            self.w(SessionId::audio(s, c.audio + 1), App, Audio, "NamModel", None);
                            self.issue(AudioCmd::SetNamModel(m));
                        }
                        if log == FetchLog::Loaded {
                            self.w(s, App, Performer, "NamLoaded", n);
                        } else {
                            self.w(s, App, Performer, "NamCached", n);
                        }
                    }
                    FetchLog::DownloadFailed => {
                        self.w(s, Web, App, "DownloadFailed", g);
                        self.w(s, App, Performer, "NamFailed", n);
                    }
                    FetchLog::CacheFailed => {
                        self.w(s, Web, App, "Model", g);
                        let k = self.w(s, App, Disk, "CacheWrite", n);
                        self.w(s, Disk, App, "CacheFailed", k);
                        self.w(s, App, Performer, "NamFailed", n);
                    }
                }
            }
            ServiceEvent::Message { .. } => {}
            ServiceEvent::ClockBpm(b) => self.audio.send(AudioCmd::SetBpm(b)),
        }
    }

    /// A Quit interaction that no typed part started (Ctrl-C, Ctrl-Q, the end of command
    /// mode): `Quit`, then `Stop` (`eventlog.md` 4).
    pub fn quit_interaction(&mut self) {
        let s = self.log.next_session();
        self.w(s, Role::Performer, Role::App, "Quit", None);
        self.w(SessionId::audio(s, 1), Role::App, Role::Audio, "Stop", None);
        self.quit_logged = true;
        self.core.quit = true;
    }

    /// Stop the live audio (the protocol's `Stop`), waiting for the audio thread.
    pub fn stop_audio(&mut self) {
        if let Some(l) = self.live.take() {
            let _ = l.stop();
        }
    }

    /// Handle one key (`terminal.md` 4.2, 4.3).
    pub fn key(&mut self, k: Key) {
        if self.ui.help || self.ui.jins {
            let (open, scroll) = if self.ui.help {
                (&mut self.ui.help, &mut self.ui.help_scroll)
            } else {
                (&mut self.ui.jins, &mut self.ui.jins_scroll)
            };
            match k {
                Key::Up => *scroll = scroll.saturating_sub(1),
                Key::Down => *scroll += 1,
                Key::Home => *scroll = 0,
                _ => {
                    *open = false;
                    *scroll = 0;
                }
            }
            return;
        }
        let ui = &mut self.ui;
        match k {
            Key::Char(c) => {
                ui.input.insert(ui.cursor.min(ui.input.len()), c);
                ui.cursor += 1;
                ui.browse = None;
            }
            Key::Backspace => {
                if ui.cursor > 0 {
                    ui.input.remove(ui.cursor - 1);
                    ui.cursor -= 1;
                }
                ui.browse = None;
            }
            Key::Delete => {
                if ui.cursor < ui.input.len() {
                    ui.input.remove(ui.cursor);
                }
                ui.browse = None;
            }
            Key::Left => ui.cursor = ui.cursor.saturating_sub(1),
            Key::Right => ui.cursor = (ui.cursor + 1).min(ui.input.len()),
            Key::Home => ui.cursor = 0,
            Key::End => ui.cursor = ui.input.len(),
            Key::Up => ui.up(),
            Key::Down => ui.down(),
            Key::PageUp => ui.msg_scroll = ui.msg_scroll.saturating_sub(1),
            Key::PageDown => ui.msg_scroll += 1,
            Key::Tab => self.tab(),
            Key::Enter => self.enter(),
            Key::Esc => {
                ui.input.clear();
                ui.cursor = 0;
                ui.browse = None;
                self.core.message = None;
            }
            Key::CtrlC | Key::CtrlQ => self.quit_interaction(),
            Key::ShiftTab | Key::Unbound => {}
        }
    }

    /// Enter (`terminal.md` 4.4).
    pub fn enter(&mut self) {
        let typed = self.ui.input_text();
        let line = if typed.trim().is_empty() { self.ui.history.last().cloned().unwrap_or_default() } else { typed };
        self.ui.push_history(&line);
        self.ui.input.clear();
        self.ui.cursor = 0;
        self.ui.msg_scroll = 0;
        self.submit_line(&line);
    }

    /// Tab (`terminal.md` 4.5 through core's completers).
    pub fn tab(&mut self) {
        let c = complete(&self.core, &self.ui.input_text(), &self.cwd);
        if let Some(n) = c.input {
            self.ui.set_input(&n);
        }
        match c.message {
            Msg::Set(m) => self.core.message = Some(m),
            Msg::Cleared => self.core.message = None,
            Msg::Unchanged => {}
        }
    }

    /// The NAM status word (`terminal.md` 3.10, `nam.md` 7.3).
    pub fn nam_word(&self) -> &'static str {
        if let Some(w) = self.services.nam_activity() {
            return w;
        }
        match self.engine.nam_status() {
            NAM_STATUS_ON => "on",
            NAM_STATUS_BYPASS => "bypass",
            _ => "none",
        }
    }

    /// The progress line's case (`terminal.md` 3.7).
    pub fn progress(&self) -> Progress {
        if let Some((done, total)) = self.services.record_progress() {
            return Progress::Rendering { done, total };
        }
        if let Some(p) = self.services.fetch_progress() {
            return Progress::Download { downloaded: p.downloaded, total: p.total, load_after: p.load_after, name: p.name };
        }
        match &self.last_recording {
            Some(p) => Progress::Finished(p.clone()),
            None => Progress::Idle,
        }
    }

    /// What the screen shows now (`terminal.md` 3.10).
    pub fn view(&self) -> View<'_> {
        let pb = self.core.playback();
        View {
            core: &self.core,
            ui: &self.ui,
            pos: pb.position(),
            counters: pb.jump_counters(),
            underruns: self.engine.underruns(),
            meters: self.engine.meters(),
            nam: self.nam_word(),
            progress: self.progress(),
        }
    }
}
