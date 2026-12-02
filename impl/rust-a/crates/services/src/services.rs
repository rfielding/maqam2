//! [`Services`]: the one object the app holds. It is the dispatcher's [`Host`] for ffmpeg and NAM
//! (`nam.md` 1.3, 1.4, 2, 4), starts the worker of every [`Request`] (record, LLM, NAM fetch,
//! search, login, clock in/out), and [`Services::poll`] turns worker results into App changes and
//! [`ServiceEvent`]s carrying the message, the audio commands to send and what the event log needs.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use maqam_core::app::{AppCore, Host, NamSync, Request, SessionNam};
use maqam_core::audio::{AudioCmd, NamModelBox};
use maqam_core::nam_cmd::{is_url, name_from_url, sanitize, NamCommand};
use maqam_nam::{loaded_message, Model};

use crate::llm::{self, History, LlmJob, LlmLog, LlmResult};
use crate::midi::{self, ClockHandle};
use crate::nam::{self, FetchEnd, FetchJob, NamPaths, Resolved};
use crate::net::{offline_requested, Net, OfflineNet, RealNet};
use crate::record::{self, RecordEnv, RecordFail};
use crate::search;
use crate::tone3000::{self, Credentials, LoginTimes, TokenState};
use crate::util::{Env, ProcessEnv};

/// Run a worker body; a panic becomes the given failure, so every worker reports back and the
/// App's busy flags are always cleared: the "stopped unexpectedly" failures of `services.md`
/// 1.11 (record) and 3.9 (LLM), `nam.md` 2.4 (fetch), 3.4 (search) and 4.2 (login).
fn guarded<T>(f: impl FnOnce() -> T, on_panic: impl FnOnce() -> T) -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(_) => on_panic(),
    }
}

/// The default model wrapper: the dsp crate's capture type, which the engine runs.
pub fn wrap_capture(m: Model) -> NamModelBox {
    Box::new(maqam_dsp::nam::NamCapture { model: m })
}

/// What the services need from the world.
#[derive(Clone)]
pub struct Config {
    pub env: Arc<dyn Env>,
    pub net: Arc<dyn Net>,
    /// The working directory (`.` in the app).
    pub cwd: PathBuf,
    pub record: RecordEnv,
    /// Turns a built capture into the audio command's model (the dsp's type if it has one).
    pub wrap: fn(Model) -> NamModelBox,
    pub login_times: LoginTimes,
    /// The model download time limit (120 s).
    pub download_timeout: Duration,
}

impl Config {
    /// Production: the process environment, the real seam unless `MAQAM_OFFLINE` asks for the
    /// offline one, the working directory, `TMPDIR`.
    pub fn from_env() -> Config {
        let env: Arc<dyn Env> = Arc::new(ProcessEnv);
        let net: Arc<dyn Net> = if offline_requested(env.var("MAQAM_OFFLINE").as_deref()) {
            Arc::new(OfflineNet::new())
        } else {
            Arc::new(RealNet)
        };
        let tmp = env.var("TMPDIR");
        Config {
            env,
            net,
            cwd: PathBuf::from("."),
            record: RecordEnv::new(tmp.as_deref()),
            wrap: wrap_capture,
            login_times: LoginTimes::default(),
            download_timeout: Duration::from_secs(120),
        }
    }

    /// Tests and tools: the given environment, the offline seam, `cwd` for every relative path.
    pub fn offline(env: Arc<dyn Env>, cwd: PathBuf) -> Config {
        let tmp = env.var("TMPDIR");
        let mut record = RecordEnv::new(tmp.as_deref());
        record.out_dir = cwd.clone();
        Config {
            env,
            net: Arc::new(OfflineNet::new()),
            cwd,
            record,
            wrap: wrap_capture,
            login_times: LoginTimes::default(),
            download_timeout: Duration::from_secs(120),
        }
    }
}

/// Who started a request: the interaction (`session` of the event log) and whether a fetch it
/// starts is a Fetch-branch interaction of its own (typed `nam`), or belongs to another
/// interaction (a session load, an LLM edit) and logs no Fetch-branch lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    pub tag: u64,
    pub fetch_branch: bool,
}

impl Origin {
    pub fn new(tag: u64) -> Origin {
        Origin { tag, fetch_branch: true }
    }
}

/// How a fetch ended, as the Fetch branch logs it (`nam.md` 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchLog {
    /// `Model`, `CacheWrite`, `Cached`, `NamModel`, `NamLoaded`.
    Loaded,
    /// `Model`, `CacheWrite`, `Cached`, `NamCached`.
    Cached,
    /// `DownloadFailed`, `NamFailed`.
    DownloadFailed,
    /// `Model`, `CacheWrite`, `CacheFailed`, `NamFailed`.
    CacheFailed,
}

/// A worker result, already applied to the App (message, busy flags, history, the LLM edit).
pub enum ServiceEvent {
    /// A recording ended: `Ok(path)` (`Encode`, `Encoded`, `WriteMp4`, `Written`, `Saved{path}`,
    /// `RecordDone`) or the failure stage (`RecordFail`'s variants name their lines).
    Record { origin: Origin, result: Result<String, RecordFail>, message: String },
    /// An LLM request ended. `audio` holds the applied edit's commands to send (each logged
    /// `Apply`); `log` says which Prompt-branch lines follow `Ask`.
    Llm { origin: Origin, log: LlmLog, message: String, audio: Vec<AudioCmd> },
    /// A fetch ended. `model` is the capture to send as `SetNamModel` (logged `NamModel`).
    Fetch { origin: Origin, log: FetchLog, message: String, model: Option<NamModelBox> },
    /// A later result that logs nothing (search answers, login results, clock errors, …).
    Message { origin: Origin, text: String },
    /// clockin measured a tempo: send `SetBpm(bpm)` to the engine (not logged).
    ClockBpm(f64),
}

impl ServiceEvent {
    /// The message the event shows, if any.
    pub fn message(&self) -> Option<&str> {
        match self {
            ServiceEvent::Record { message, .. } | ServiceEvent::Llm { message, .. } | ServiceEvent::Fetch { message, .. } => {
                Some(message)
            }
            ServiceEvent::Message { text, .. } => Some(text),
            ServiceEvent::ClockBpm(_) => None,
        }
    }
}

/// The progress line of a running fetch (`nam.md` 7.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub load_after: bool,
    pub name: String,
}

enum Internal {
    Record { origin: Origin, result: Result<String, RecordFail> },
    Llm { origin: Origin, result: LlmResult },
    Fetch { origin: Origin, gen: u64, job: FetchJob, end: FetchEnd, no_load: Arc<AtomicBool> },
    Search { origin: Origin, result: Result<String, String> },
    Login { origin: Origin, gen: u64, result: Result<Credentials, String> },
    ClockBpm(f64),
    ClockError { origin: Origin, text: String },
}

struct RunningFetch {
    cancel: Arc<AtomicBool>,
}

/// A TONE3000 fetch waiting for a login.
struct Waiting {
    job: FetchJob,
    origin: Origin,
    no_load: Arc<AtomicBool>,
}

/// The services.
pub struct Services {
    cfg: Config,
    paths: NamPaths,
    tx: Sender<Internal>,
    rx: Receiver<Internal>,
    history: History,
    gen: u64,
    fetch: Option<RunningFetch>,
    login: bool,
    waiting: Option<Waiting>,
    /// A TONE3000 fetch whose login request the app is about to start.
    pending_wait: Option<FetchJob>,
    nam_error: bool,
    progress: Arc<Mutex<Option<FetchProgress>>>,
    record_progress: Arc<(AtomicU64, AtomicU64, AtomicBool)>,
    recording: bool,
    llm_pending: bool,
    clock_in: Option<ClockHandle>,
    clock_out: Option<ClockHandle>,
}

impl Services {
    pub fn new(cfg: Config) -> Services {
        let paths = NamPaths::from_env(cfg.env.as_ref(), &cfg.cwd);
        let (tx, rx) = channel();
        Services {
            cfg,
            paths,
            tx,
            rx,
            history: History::default(),
            gen: 0,
            fetch: None,
            login: false,
            waiting: None,
            pending_wait: None,
            nam_error: false,
            progress: Arc::new(Mutex::new(None)),
            record_progress: Arc::new((AtomicU64::new(0), AtomicU64::new(0), AtomicBool::new(false))),
            recording: false,
            llm_pending: false,
            clock_in: None,
            clock_out: None,
        }
    }

    /// Production services ([`Config::from_env`]).
    pub fn from_env() -> Services {
        Services::new(Config::from_env())
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    pub fn paths(&self) -> &NamPaths {
        &self.paths
    }

    /// The LLM history (`services.md` 3.6).
    pub fn history(&self) -> &History {
        &self.history
    }

    /// The history, for tools and tests that seed it.
    pub fn history_mut(&mut self) -> &mut History {
        &mut self.history
    }

    /// `login`, `downloading` or `error` for the header's `NAM:{word}` (`nam.md` 7.3); `None`
    /// leaves the word to the model state (`none`, `on`, `bypass`).
    pub fn nam_activity(&self) -> Option<&'static str> {
        if self.fetch.is_some() {
            Some("downloading")
        } else if self.login {
            Some("login")
        } else if self.nam_error {
            Some("error")
        } else {
            None
        }
    }

    /// The model or the enable flag changed: the `error` status ends (`nam.md` 7.3).
    pub fn clear_nam_error(&mut self) {
        self.nam_error = false;
    }

    /// The running fetch's progress (`nam.md` 7.4).
    pub fn fetch_progress(&self) -> Option<FetchProgress> {
        self.progress.lock().ok().and_then(|p| p.clone())
    }

    /// `(frames done, total)` of a rendering recording (`services.md` 1.5).
    pub fn record_progress(&self) -> Option<(u64, u64)> {
        let p = &self.record_progress;
        if p.2.load(Ordering::SeqCst) {
            Some((p.0.load(Ordering::SeqCst), p.1.load(Ordering::SeqCst)))
        } else {
            None
        }
    }

    /// A recording worker has not reported yet.
    pub fn recording(&self) -> bool {
        self.recording
    }

    /// An LLM worker has not reported yet.
    pub fn llm_pending(&self) -> bool {
        self.llm_pending
    }

    /// A fetch is running.
    pub fn fetching(&self) -> bool {
        self.fetch.is_some()
    }

    /// Attempts counted by an offline seam.
    pub fn net_attempts(&self) -> u64 {
        self.cfg.net.attempts()
    }

    /// The App executed `bpm <value>`: tell a running clockout (`services.md` 4.3).
    pub fn clock_bpm(&self, bpm: f64) {
        if let Some(tx) = self.clock_out.as_ref().and_then(|h| h.updates.as_ref()) {
            let _ = tx.send(bpm);
        }
    }

    /// Start the worker of a request. `app_bpm` is the App's tempo (for clockout). Start each
    /// part's requests before executing the next part, so the one-fetch rule sees them.
    pub fn start(&mut self, req: Request, origin: Origin, app_bpm: f64) {
        match req {
            Request::Record { cycles, rows, .. } => {
                self.recording = true;
                let p = self.record_progress.clone();
                p.0.store(0, Ordering::SeqCst);
                p.1.store(0, Ordering::SeqCst);
                p.2.store(true, Ordering::SeqCst);
                let env = self.cfg.record.clone();
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let result = guarded(
                        || {
                            record::record(&rows, cycles, &env, &mut |done, total| {
                                p.0.store(done, Ordering::SeqCst);
                                p.1.store(total, Ordering::SeqCst);
                            })
                        },
                        || {
                            Err(RecordFail::BeforeEncode(
                                "could not record: the recorder stopped unexpectedly; check free disk space and the temp directory, then run m again"
                                    .to_string(),
                            ))
                        },
                    );
                    p.2.store(false, Ordering::SeqCst);
                    let _ = tx.send(Internal::Record { origin, result });
                });
            }
            Request::Llm { provider, prompt, edit, model, score } => {
                self.llm_pending = true;
                let job = LlmJob { provider, prompt, edit, model, score, history: self.history.messages().to_vec() };
                let (net, env, auth, tx) = (self.cfg.net.clone(), self.cfg.env.clone(), self.paths.auth.clone(), self.tx.clone());
                std::thread::spawn(move || {
                    let mut search = |q: &str| {
                        search::find_nam_captures(net.as_ref(), q, &mut || tone3000::token(net.as_ref(), env.as_ref(), &auth).ok())
                    };
                    let result = guarded(
                        || llm::run(net.as_ref(), env.as_ref(), &job, &mut search),
                        || LlmResult::Failed("LLM request failed: the request stopped unexpectedly; check your network connection and try again".to_string()),
                    );
                    let _ = tx.send(Internal::Llm { origin, result });
                });
            }
            Request::NamFetch { url, name, load_after, tone3000 } => {
                let job = FetchJob { url, name, load_after, tone3000 };
                self.start_fetch(job, origin, None, Arc::new(AtomicBool::new(false)));
            }
            Request::NamSearch(q) => {
                let (net, env, auth, tx) = (self.cfg.net.clone(), self.cfg.env.clone(), self.paths.auth.clone(), self.tx.clone());
                std::thread::spawn(move || {
                    let result = guarded(
                        || search::find_nam_captures(net.as_ref(), &q, &mut || tone3000::token(net.as_ref(), env.as_ref(), &auth).ok()),
                        || Err(format!("NAM search failed for `{}`: the search stopped unexpectedly; check your network connection, or paste a direct .nam URL and run `nam import URL as name`", q)),
                    );
                    let _ = tx.send(Internal::Search { origin, result });
                });
            }
            Request::NamLogin => {
                if let Some(job) = self.pending_wait.take() {
                    self.waiting = Some(Waiting { job, origin, no_load: Arc::new(AtomicBool::new(false)) });
                }
                if !self.login {
                    self.start_login(origin);
                }
            }
            Request::ClockIn(dev) => {
                if let Some(h) = self.clock_in.take() {
                    h.stop(false);
                }
                let stop = Arc::new(AtomicBool::new(false));
                let (s2, tx) = (stop.clone(), self.tx.clone());
                let (done_tx, done) = channel::<()>();
                std::thread::spawn(move || {
                    match std::fs::File::open(&dev) {
                        Err(e) => {
                            let text = format!("✗ clockin: cannot open {}: {}", dev, maqam_core::os_error_text(&e));
                            let _ = tx.send(Internal::ClockError { origin, text });
                        }
                        Ok(f) => {
                            let mut input = midi::FileMidiIn(f);
                            midi::run_clockin(&mut input, &s2, &mut |bpm| {
                                let _ = tx.send(Internal::ClockBpm(bpm));
                            });
                        }
                    }
                    let _ = done_tx.send(());
                });
                self.clock_in = Some(ClockHandle { stop, updates: None, done });
            }
            Request::ClockOut(dev) => {
                // services.md 4.1: the replaced clockout writes 0xFC and exits before the new worker
                // opens its device. The App waits a little (the old worker notices within 2 ms);
                // if the old worker is still busy (a blocked write), the new worker waits for it
                // before opening, so the App never blocks and 0xFC still precedes the new 0xFA.
                let previous = self.clock_out.take().and_then(|h| h.stop_and_wait(Duration::from_millis(200)));
                let stop = Arc::new(AtomicBool::new(false));
                let (utx, urx) = channel::<f64>();
                let (s2, tx) = (stop.clone(), self.tx.clone());
                let (done_tx, done) = channel::<()>();
                std::thread::spawn(move || {
                    if let Some(old) = previous {
                        let _ = old.recv();
                    }
                    match std::fs::OpenOptions::new().write(true).open(&dev) {
                        Err(e) => {
                            let text = format!("✗ clockout: cannot open {}: {}", dev, maqam_core::os_error_text(&e));
                            let _ = tx.send(Internal::ClockError { origin, text });
                        }
                        Ok(mut f) => {
                            let mut ticker = midi::RealTicker::new();
                            midi::run_clockout(&mut f, app_bpm, &urx, &s2, &mut ticker);
                        }
                    }
                    let _ = done_tx.send(());
                });
                self.clock_out = Some(ClockHandle { stop, updates: Some(utx), done });
            }
        }
    }

    fn start_fetch(&mut self, job: FetchJob, origin: Origin, token: Option<String>, no_load: Arc<AtomicBool>) {
        if self.fetch.is_some() {
            let _ = self.tx.send(Internal::Fetch {
                origin,
                gen: self.gen,
                job,
                end: FetchEnd::DownloadFailed("NAM download already running; wait for it to finish, then run the command again".to_string()),
                no_load,
            });
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.fetch = Some(RunningFetch { cancel: cancel.clone() });
        self.nam_error = false;
        if let Ok(mut p) = self.progress.lock() {
            *p = Some(FetchProgress { downloaded: 0, total: None, load_after: job.load_after, name: job.name.clone() });
        }
        let (net, env, paths, tx, progress, gen) =
            (self.cfg.net.clone(), self.cfg.env.clone(), self.paths.clone(), self.tx.clone(), self.progress.clone(), self.gen);
        let timeout = self.cfg.download_timeout;
        std::thread::spawn(move || {
            let mut tok = || match &token {
                Some(t) => Ok(t.clone()),
                None => tone3000::token(net.as_ref(), env.as_ref(), &paths.auth),
            };
            let mut prog = |d: u64, t: Option<u64>| {
                if let Ok(mut p) = progress.lock() {
                    if let Some(p) = p.as_mut() {
                        p.downloaded = d;
                        p.total = t;
                    }
                }
            };
            let end = guarded(
                || nam::run_fetch(net.as_ref(), &paths, &job, &mut tok, &mut prog, &cancel, timeout),
                // nam.md 2.4: a crash fails like a transport failure
                || {
                    FetchEnd::DownloadFailed(format!(
                        "NAM download failed from {}: the download stopped unexpectedly; check the URL, network connection, or download the .nam file manually and run `nam import FILENAME.nam as {}`",
                        job.url, job.name
                    ))
                },
            );
            let _ = tx.send(Internal::Fetch { origin, gen, job, end, no_load });
        });
    }

    fn start_login(&mut self, origin: Origin) {
        self.login = true;
        self.nam_error = false;
        let (net, env, auth, tx, gen, times) =
            (self.cfg.net.clone(), self.cfg.env.clone(), self.paths.auth.clone(), self.tx.clone(), self.gen, self.cfg.login_times);
        std::thread::spawn(move || {
            let result = guarded(|| tone3000::login(net.as_ref(), env.as_ref(), &auth, times), || Err("the login stopped unexpectedly".to_string()));
            let _ = tx.send(Internal::Login { origin, gen, result });
        });
    }

    /// Abandon fetches and logins in flight (a session load, `nam.md` 1.4).
    fn abandon(&mut self) {
        self.gen += 1;
        if let Some(f) = self.fetch.take() {
            f.cancel.store(true, Ordering::SeqCst);
        }
        if let Ok(mut p) = self.progress.lock() {
            *p = None;
        }
        self.login = false;
        self.waiting = None;
        self.pending_wait = None;
    }

    /// Wait up to `timeout` for worker results, then [`Services::poll`] them.
    pub fn poll_wait(&mut self, app: &mut AppCore, timeout: Duration) -> Vec<ServiceEvent> {
        match self.rx.recv_timeout(timeout) {
            Ok(m) => {
                let mut v = self.handle(m, app);
                v.extend(self.poll(app));
                v
            }
            Err(_) => Vec::new(),
        }
    }

    /// Apply every finished worker result to the App and return the events in order.
    pub fn poll(&mut self, app: &mut AppCore) -> Vec<ServiceEvent> {
        let mut out = Vec::new();
        while let Ok(m) = self.rx.try_recv() {
            out.extend(self.handle(m, app));
        }
        out
    }

    fn handle(&mut self, m: Internal, app: &mut AppCore) -> Vec<ServiceEvent> {
        let mut out = Vec::new();
        match m {
            Internal::Record { origin, result } => {
                self.recording = false;
                app.record_busy = false;
                let message = match &result {
                    Ok(p) => format!("saved → {}", p),
                    Err(e) => format!("✗ {}", e.text()),
                };
                app.message = Some(message.clone());
                out.push(ServiceEvent::Record { origin, result, message });
            }
            Internal::Llm { origin, result } => {
                self.llm_pending = false;
                app.llm_in_flight = false;
                match result {
                    LlmResult::Answer { sent, answer } => {
                        self.history.push(sent, answer.clone());
                        app.message = Some(answer.clone());
                        out.push(ServiceEvent::Llm { origin, log: LlmLog::Explained, message: answer, audio: Vec::new() });
                    }
                    LlmResult::Failed(e) => {
                        let message = format!("✗ {}", e);
                        app.message = Some(message.clone());
                        out.push(ServiceEvent::Llm { origin, log: LlmLog::Failed, message, audio: Vec::new() });
                    }
                    LlmResult::Commands { sent, commands } => {
                        let edit_origin = Origin { tag: origin.tag, fetch_branch: false };
                        let mut host = EditHost { s: self, origin: edit_origin, started: Vec::new() };
                        let o = llm::apply_edit(app, &mut host, &commands);
                        let started = std::mem::take(&mut host.started);
                        if !o.applied {
                            for f in started {
                                f.store(true, Ordering::SeqCst);
                            }
                        }
                        for b in &o.clock_bpm {
                            self.clock_bpm(*b);
                        }
                        // services.md 3.6: a refused or rolled-back edit (3.12) is not a failed request (3.9); it is remembered with its message.
                        self.history.push(sent, llm::edit_history_result(&commands, &o.message));
                        let count = commands.len();
                        let log = if o.applied { LlmLog::Applied { count } } else { LlmLog::RolledBack { count } };
                        out.push(ServiceEvent::Llm { origin, log, message: o.message, audio: o.audio });
                    }
                }
            }
            Internal::Fetch { origin, gen, job, end, no_load } => {
                if gen != self.gen {
                    return out;
                }
                let already = matches!(&end, FetchEnd::DownloadFailed(e) if e.starts_with("NAM download already running"));
                if !already {
                    self.fetch = None;
                    if let Ok(mut p) = self.progress.lock() {
                        *p = None;
                    }
                }
                match end {
                    FetchEnd::Done { model, message } => {
                        let suppressed = no_load.load(Ordering::SeqCst);
                        let (log, message, model) = match model {
                            Some(m) if !suppressed => {
                                app.set_nam_model_loaded(true);
                                (FetchLog::Loaded, message, Some((self.cfg.wrap)(m)))
                            }
                            // services.md 3.12, nam.md 2.4 step 5: a rolled-back edit's fetch installs nothing; it ends as a cache-only fetch.
                            _ => (FetchLog::Cached, format!("NAM capture downloaded: {}", job.name), None),
                        };
                        app.message = Some(message.clone());
                        out.push(ServiceEvent::Fetch { origin, log, message, model });
                    }
                    FetchEnd::DownloadFailed(e) | FetchEnd::CacheFailed(e) if already => {
                        let message = format!("✗ {}", e);
                        app.message = Some(message.clone());
                        out.push(ServiceEvent::Fetch { origin, log: FetchLog::DownloadFailed, message, model: None });
                    }
                    FetchEnd::DownloadFailed(e) => {
                        self.nam_error = true;
                        let message = format!("✗ {}", e);
                        app.message = Some(message.clone());
                        out.push(ServiceEvent::Fetch { origin, log: FetchLog::DownloadFailed, message, model: None });
                    }
                    FetchEnd::CacheFailed(e) => {
                        self.nam_error = true;
                        let message = format!("✗ {}", e);
                        app.message = Some(message.clone());
                        out.push(ServiceEvent::Fetch { origin, log: FetchLog::CacheFailed, message, model: None });
                    }
                    FetchEnd::NeedsLogin if self.login || self.waiting.is_some() => {
                        // nam.md 4.5 step 2: the token refresh failed on the worker while a login is
                        // already waiting: the fetch fails (every fetch is answered).
                        self.nam_error = true;
                        let message = "✗ TONE3000 login expired; run `nam login`".to_string();
                        app.message = Some(message.clone());
                        out.push(ServiceEvent::Fetch { origin, log: FetchLog::DownloadFailed, message, model: None });
                    }
                    FetchEnd::NeedsLogin => {
                        // nam.md 4.5 step 2: the fetch becomes the one waiting for login, and a login starts
                        self.waiting = Some(Waiting { job, origin, no_load });
                        self.start_login(origin);
                        let text = "TONE3000 login opened in your browser; maqam-live is still running".to_string();
                        app.message = Some(text.clone());
                        out.push(ServiceEvent::Message { origin, text });
                    }
                }
            }
            Internal::Search { origin, result } => {
                let text = match result {
                    Ok(t) => t,
                    Err(e) => format!("✗ {}", e),
                };
                app.message = Some(text.clone());
                out.push(ServiceEvent::Message { origin, text });
            }
            Internal::Login { origin, gen, result } => {
                if gen != self.gen {
                    return out;
                }
                self.login = false;
                let waiting = self.waiting.take();
                match result {
                    Ok(creds) => {
                        let text = match tone3000::save_credentials(&self.paths.auth, &creds) {
                            Ok(()) => "TONE3000 login complete".to_string(),
                            Err(e) => format!("✗ TONE3000 login succeeded but credentials could not be saved: {}", e),
                        };
                        app.message = Some(text.clone());
                        out.push(ServiceEvent::Message { origin, text });
                        if let Some(w) = waiting {
                            if let Some(id) = w.job.tone3000 {
                                let text = format!("downloading TONE3000 tone {} → {}", id, w.job.name);
                                app.message = Some(text.clone());
                                out.push(ServiceEvent::Message { origin: w.origin, text });
                            }
                            self.start_fetch(w.job, w.origin, Some(creds.access_token), w.no_load);
                        }
                    }
                    Err(e) => {
                        self.nam_error = true;
                        let message = format!("✗ TONE3000 login failed: {}", e);
                        app.message = Some(message.clone());
                        match waiting {
                            Some(w) => out.push(ServiceEvent::Fetch { origin: w.origin, log: FetchLog::DownloadFailed, message, model: None }),
                            None => out.push(ServiceEvent::Message { origin, text: message }),
                        }
                    }
                }
            }
            Internal::ClockBpm(b) => out.push(ServiceEvent::ClockBpm(b)),
            Internal::ClockError { origin, text } => {
                app.message = Some(text.clone());
                out.push(ServiceEvent::Message { origin, text });
            }
        }
        out
    }

    fn install(&self, m: Model, show: &str) -> NamSync {
        let message = loaded_message(show, m.sample_rate());
        NamSync::Install { model: (self.cfg.wrap)(m), message }
    }

    fn busy_fetch() -> NamSync {
        NamSync::Rejected("NAM download already running; wait for it to finish, then run the command again".to_string())
    }

    /// A pin-like load of `url` under the sanitized name `n` (`nam.md` 1.3 pin, load URL).
    fn pin(&mut self, url: &str, n: String) -> NamSync {
        if self.paths.cached(&n) {
            return match nam::build_cached(&self.paths, &n) {
                Ok((m, show)) => self.install(m, &show),
                Err(e) => NamSync::Rejected(e),
            };
        }
        if self.fetch.is_some() {
            return Self::busy_fetch();
        }
        NamSync::Fetch {
            url: url.to_string(),
            name: n.clone(),
            message: format!("downloading NAM capture → {}", n),
            request: Request::NamFetch { url: url.to_string(), name: n, load_after: true, tone3000: None },
        }
    }

    fn tone(&mut self, id: u64, n: String) -> NamSync {
        if self.paths.cached(&n) {
            return match nam::build_cached(&self.paths, &n) {
                Ok((m, show)) => self.install(m, &show),
                Err(e) => NamSync::Rejected(e),
            };
        }
        if self.fetch.is_some() {
            return Self::busy_fetch();
        }
        let url = format!("tone3000:{}", id);
        let job = FetchJob { url: url.clone(), name: n.clone(), load_after: true, tone3000: Some(id) };
        // nam.md 4.5 step 1: "no usable token" is decided from local state; a refresh that fails on the worker turns the fetch into a login wait (FetchEnd::NeedsLogin).
        if tone3000::token_state(self.cfg.env.as_ref(), &self.paths.auth) == TokenState::Missing {
            if self.login {
                // nam.md 4.2/4.5 step 1: while a login already waits, a tone3000 fetch without a token shows "TONE3000 login is already waiting in the browser" and nothing else happens (no fetch is remembered, so the waiting one is still answered); its row is added like any accepted load.
                return NamSync::Done { message: "TONE3000 login is already waiting in the browser".to_string(), request: None };
            }
            self.pending_wait = Some(job);
            let message = "TONE3000 login opened in your browser; maqam-live is still running".to_string();
            return NamSync::Fetch { url, name: n, message, request: Request::NamLogin };
        }
        NamSync::Fetch {
            url: url.clone(),
            name: n.clone(),
            message: format!("downloading TONE3000 tone {} → {}", id, n),
            request: Request::NamFetch { url, name: n, load_after: true, tone3000: Some(id) },
        }
    }

    fn nam_sync(&mut self, cmd: &NamCommand) -> NamSync {
        let rejected_or_done = |m: String| match m.strip_prefix("✗ ") {
            Some(e) => NamSync::Rejected(e.to_string()),
            None => NamSync::Done { message: m, request: None },
        };
        match cmd {
            NamCommand::Login => {
                if self.login {
                    NamSync::Done { message: "TONE3000 login is already waiting in the browser".to_string(), request: None }
                } else {
                    NamSync::Done {
                        message: "TONE3000 login opened in your browser; maqam-live is still running".to_string(),
                        request: Some(Request::NamLogin),
                    }
                }
            }
            NamCommand::Logout => {
                self.waiting = None;
                self.pending_wait = None;
                rejected_or_done(tone3000::logout(&self.paths.auth))
            }
            NamCommand::List => rejected_or_done(nam::list(&self.paths)),
            NamCommand::Search(q) => {
                NamSync::Done { message: format!("searching for NAM captures: {}…", q), request: Some(Request::NamSearch(q.clone())) }
            }
            NamCommand::Import { src, name } => {
                if is_url(src) {
                    let n = match name.as_deref().map(sanitize) {
                        Some(n) if !n.is_empty() => n,
                        _ => name_from_url(src),
                    };
                    if n.is_empty() {
                        return NamSync::Rejected("cannot infer a NAM cache name from that URL; run `nam import URL as name`".to_string());
                    }
                    if self.fetch.is_some() {
                        return Self::busy_fetch();
                    }
                    NamSync::Fetch {
                        url: src.clone(),
                        name: n.clone(),
                        message: format!("downloading NAM capture → {}", n),
                        request: Request::NamFetch { url: src.clone(), name: n, load_after: false, tone3000: None },
                    }
                } else {
                    match nam::import_local(&self.paths, src, name.as_deref()) {
                        Ok(m) => NamSync::Done { message: m, request: None },
                        Err(e) => NamSync::Rejected(e),
                    }
                }
            }
            NamCommand::Pin { url, name } => {
                let n = sanitize(name);
                if n.is_empty() {
                    return NamSync::Rejected("NAM pin name is empty".to_string());
                }
                self.pin(url, n)
            }
            NamCommand::Tone3000 { id, name } => {
                let n = sanitize(name);
                if n.is_empty() {
                    return NamSync::Rejected("NAM tone3000 name is empty".to_string());
                }
                self.tone(*id, n)
            }
            NamCommand::Load(v) => {
                if is_url(v) {
                    let n = name_from_url(v);
                    if n.is_empty() {
                        return NamSync::Rejected("cannot infer a NAM cache name from that URL; run `nam import URL as name`".to_string());
                    }
                    return self.pin(v, n);
                }
                match nam::resolve(&self.paths, v) {
                    Resolved::Model(m, show) => self.install(m, &show),
                    Resolved::NotFound(e) | Resolved::Failed(e) => NamSync::Rejected(e),
                }
            }
            // On, Off, Gain, Input and Latency are the dispatcher's own.
            _ => NamSync::Rejected("this NAM command is handled by the App".to_string()),
        }
    }

    fn session_nam(&mut self, last: Option<&NamCommand>) -> SessionNam {
        self.abandon();
        let mut sn = SessionNam::default();
        let Some(cmd) = last else { return sn };
        let from_cache = |s: &Self, n: &str, sn: &mut SessionNam| match nam::build_cached(&s.paths, n) {
            Ok((m, _)) => sn.model = Some((s.cfg.wrap)(m)),
            Err(e) => sn.detail = Some(format!("✗ {}", e)),
        };
        // nam.md 1.4: a session pin/tone3000 whose name sanitizes to empty, or a `nam <URL>` with no derivable cache name, fetches nothing and carries the typed command's rejection as a failure detail.
        let pin_like = |s: &mut Self, url: &str, n: String, sn: &mut SessionNam, empty: &str| {
            if n.is_empty() {
                sn.detail = Some(format!("✗ {}", empty));
            } else if s.paths.cached(&n) {
                from_cache(s, &n, sn);
            } else {
                sn.detail = Some(format!("downloading NAM capture → {}", n));
                sn.request = Some(Request::NamFetch { url: url.to_string(), name: n, load_after: true, tone3000: None });
            }
        };
        match cmd {
            NamCommand::Pin { url, name } => pin_like(self, url, sanitize(name), &mut sn, "NAM pin name is empty"),
            NamCommand::Load(v) if is_url(v) => pin_like(
                self,
                v,
                name_from_url(v),
                &mut sn,
                "cannot infer a NAM cache name from that URL; run `nam import URL as name`",
            ),
            NamCommand::Tone3000 { id, name } => {
                let n = sanitize(name);
                if n.is_empty() {
                    sn.detail = Some("✗ NAM tone3000 name is empty".to_string());
                } else if self.paths.cached(&n) {
                    from_cache(self, &n, &mut sn);
                } else {
                    let url = format!("tone3000:{}", id);
                    if tone3000::token_state(self.cfg.env.as_ref(), &self.paths.auth) == TokenState::Missing {
                        self.pending_wait = Some(FetchJob { url, name: n, load_after: true, tone3000: Some(*id) });
                        sn.detail = Some("TONE3000 login opened in your browser; maqam-live is still running".to_string());
                        sn.request = Some(Request::NamLogin);
                    } else {
                        sn.detail = Some(format!("downloading TONE3000 tone {} → {}", id, n));
                        sn.request = Some(Request::NamFetch { url, name: n, load_after: true, tone3000: Some(*id) });
                    }
                }
            }
            NamCommand::Load(v) => match nam::resolve(&self.paths, v) {
                Resolved::Model(m, _) => sn.model = Some((self.cfg.wrap)(m)),
                Resolved::NotFound(_) => {
                    sn.detail = Some(format!("This score needs a NAM model for “{}”. What amp or tone should it use?", v));
                }
                Resolved::Failed(e) => sn.detail = Some(format!("✗ {}", e)),
            },
            _ => {}
        }
        sn
    }
}

impl Host for Services {
    fn var(&self, name: &str) -> Option<String> {
        self.cfg.env.var(name)
    }

    fn check_ffmpeg(&mut self) -> Result<(), String> {
        self.cfg.record.ffmpeg.check()
    }

    fn nam(&mut self, cmd: &NamCommand) -> NamSync {
        self.nam_sync(cmd)
    }

    fn nam_session(&mut self, last_load: Option<&NamCommand>) -> SessionNam {
        self.session_nam(last_load)
    }
}

/// The host of an LLM edit: NAM fetches and logins its commands produce start at once (so the
/// one-fetch rule holds within the edit) and belong to the Prompt interaction; on rollback their
/// captures are not loaded (`services.md` 3.12).
struct EditHost<'a> {
    s: &'a mut Services,
    origin: Origin,
    started: Vec<Arc<AtomicBool>>,
}

impl Host for EditHost<'_> {
    fn var(&self, name: &str) -> Option<String> {
        self.s.var(name)
    }

    fn check_ffmpeg(&mut self) -> Result<(), String> {
        self.s.check_ffmpeg()
    }

    fn nam(&mut self, cmd: &NamCommand) -> NamSync {
        let r = self.s.nam_sync(cmd);
        if let NamSync::Fetch { request, .. } = &r {
            let no_load = Arc::new(AtomicBool::new(false));
            match request.clone() {
                Request::NamFetch { url, name, load_after, tone3000 } => {
                    self.s.start_fetch(FetchJob { url, name, load_after, tone3000 }, self.origin, None, no_load.clone());
                }
                Request::NamLogin => {
                    if let Some(job) = self.s.pending_wait.take() {
                        self.s.waiting = Some(Waiting { job, origin: self.origin, no_load: no_load.clone() });
                    }
                    if !self.s.login {
                        self.s.start_login(self.origin);
                    }
                }
                _ => {}
            }
            self.started.push(no_load);
        }
        r
    }

    fn nam_session(&mut self, last_load: Option<&NamCommand>) -> SessionNam {
        self.s.nam_session(last_load)
    }
}
