//! The event log (`eventlog.md` 1-4): JSON lines with members in order, `ts` strictly
//! increasing from one monotonic clock, sessions numbered by interaction (a message to Audio:
//! `<interaction>.<k>`, its position among the interaction's messages to Audio), whole-line writes
//! serialized across threads, URLs without query and fragment, and the one-time
//! `✗ event log: {reason}` failure behavior. Helpers write the lines a [`PartOutcome`] implies.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use crate::app::{Branch, PartOutcome, SessionEnd};
use crate::nam_cmd::strip_query;
use crate::num::json_escape;

/// The protocol's roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Performer,
    App,
    Audio,
    Recorder,
    Ffmpeg,
    Llm,
    Web,
    Disk,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Performer => "Performer",
            Role::App => "App",
            Role::Audio => "Audio",
            Role::Recorder => "Recorder",
            Role::Ffmpeg => "Ffmpeg",
            Role::Llm => "Llm",
            Role::Web => "Web",
            Role::Disk => "Disk",
        }
    }
}

/// A field value: `Nat` as a decimal string, `String` as a JSON string.
#[derive(Clone, Copy, Debug)]
pub enum Field<'a> {
    Nat(u64),
    Str(&'a str),
}

/// A line's `session` (`eventlog.md` 1): the interaction's number; for a message from App to
/// Audio (`Phrase`, `Resync`, `Apply`, `NamModel`, `Stop`, each in a `sessions { }` block of the
/// protocol) the number, `.` and the message's position among that interaction's messages to
/// Audio, counted from 1 in send order (`1.1`, `1.2`, `3.1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionId {
    pub interaction: u64,
    pub audio: Option<u64>,
}

impl SessionId {
    /// The `k`-th message to Audio (from 1) of interaction `interaction`.
    pub fn audio(interaction: u64, k: u64) -> SessionId {
        SessionId { interaction, audio: Some(k) }
    }
}

impl From<u64> for SessionId {
    fn from(interaction: u64) -> SessionId {
        SessionId { interaction, audio: None }
    }
}

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.audio {
            Some(k) => write!(f, "{}.{}", self.interaction, k),
            None => write!(f, "{}", self.interaction),
        }
    }
}

struct Inner {
    file: File,
    last_ts: u64,
}

/// The event log writer (thread-safe; share it behind an `Arc`).
pub struct EventLog {
    inner: Mutex<Option<Inner>>,
    session: AtomicU64,
    failure: Mutex<Option<String>>,
    failed: AtomicBool,
}

/// Nanoseconds of the machine's monotonic clock.
pub fn monotonic_ns() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: clock_gettime writes into the timespec we own.
    let r = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    if r != 0 {
        return 0;
    }
    (ts.tv_sec as u64).wrapping_mul(1_000_000_000).wrapping_add(ts.tv_nsec as u64)
}

/// One event-log line (`eventlog.md` 2), without the newline.
pub fn format_line(
    ts: u64,
    session: impl Into<SessionId>,
    from: Role,
    to: Role,
    label: &str,
    cause: Option<u64>,
    fields: Option<&[(&str, Field)]>,
) -> String {
    let mut s = String::with_capacity(160);
    s.push_str(&format!(
        "{{\"ts\":\"{}\",\"session\":\"{}\",\"from\":\"{}\",\"to\":\"{}\",\"label\":",
        ts,
        session.into(),
        from.name(),
        to.name()
    ));
    json_escape(label, &mut s);
    if let Some(c) = cause {
        s.push_str(&format!(",\"cause\":\"{}\"", c));
    }
    if let Some(fs) = fields {
        s.push_str(",\"fields\":{");
        for (i, (k, v)) in fs.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            json_escape(k, &mut s);
            s.push(':');
            match v {
                Field::Nat(n) => s.push_str(&format!("\"{}\"", n)),
                Field::Str(t) => json_escape(t, &mut s),
            }
        }
        s.push('}');
    }
    s.push('}');
    s
}

/// What [`EventLog::log_part`] wrote: the `ts` of the interaction's first line (the cause of
/// the lines a worker writes later) and how many messages to Audio it logged (a worker's later
/// `NamModel` continues their numbering).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Logged {
    pub first: Option<u64>,
    pub audio: u64,
}

impl EventLog {
    /// A log that writes nothing (`MAQAM_EVENT_LOG` unset): no file is opened.
    pub fn disabled() -> EventLog {
        EventLog { inner: Mutex::new(None), session: AtomicU64::new(0), failure: Mutex::new(None), failed: AtomicBool::new(false) }
    }

    /// Open (append, create) the log at `path`. A failure is reported once by
    /// [`take_failure`](Self::take_failure) and logging stays off.
    pub fn open(path: &Path) -> EventLog {
        let log = EventLog::disabled();
        match OpenOptions::new().create(true).append(true).open(path) {
            Ok(file) => *log.inner.lock().unwrap() = Some(Inner { file, last_ts: 0 }),
            Err(e) => log.fail(crate::os_error_text(&e)),
        }
        log
    }

    /// From the value of `MAQAM_EVENT_LOG` (unset: disabled).
    pub fn from_env_value(v: Option<String>) -> EventLog {
        match v {
            Some(p) if !p.is_empty() => EventLog::open(Path::new(&p)),
            _ => EventLog::disabled(),
        }
    }

    fn fail(&self, reason: String) {
        if !self.failed.swap(true, Ordering::SeqCst) {
            *self.failure.lock().unwrap() = Some(format!("✗ event log: {}", reason));
        }
    }

    /// The failure message, once (the App shows it in the response area).
    pub fn take_failure(&self) -> Option<String> {
        self.failure.lock().unwrap().take()
    }

    /// Whether lines are being written.
    pub fn enabled(&self) -> bool {
        self.inner.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    /// Number the next interaction (1, 2, 3, …).
    pub fn next_session(&self) -> u64 {
        self.session.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Write one line; returns its `ts` (`None` when logging is off).
    pub fn write(
        &self,
        session: impl Into<SessionId>,
        from: Role,
        to: Role,
        label: &str,
        cause: Option<u64>,
        fields: Option<&[(&str, Field)]>,
    ) -> Option<u64> {
        let mut g = self.inner.lock().ok()?;
        let inner = g.as_mut()?;
        let now = monotonic_ns();
        let ts = if now > inner.last_ts { now } else { inner.last_ts + 1 };
        inner.last_ts = ts;
        let mut line = format_line(ts, session, from, to, label, cause, fields);
        line.push('\n');
        if let Err(e) = inner.file.write_all(line.as_bytes()) {
            *g = None;
            drop(g);
            self.fail(crate::os_error_text(&e));
            return None;
        }
        Some(ts)
    }

    /// Log the lines a part implies up to where a worker takes over (`eventlog.md` 4).
    pub fn log_part(&self, session: u64, o: &PartOutcome) -> Logged {
        use Role::*;
        // one line per audio command, each its own session `<interaction>.<k>` (`eventlog.md` 1)
        let phrases = |label: &str| -> u64 {
            for (i, c) in o.audio.iter().enumerate() {
                let sid = SessionId::audio(session, i as u64 + 1);
                let kind = c.name();
                match c.entry_id() {
                    Some(id) if label == "Phrase" => {
                        self.write(sid, App, Audio, label, None, Some(&[("kind", Field::Str(kind)), ("entry_id", Field::Nat(id))]))
                    }
                    _ if label == "Phrase" => self.write(sid, App, Audio, label, None, Some(&[("kind", Field::Str(kind))])),
                    _ => self.write(sid, App, Audio, label, None, None),
                };
            }
            o.audio.len() as u64
        };
        match &o.branch {
            Branch::Command => {
                let c = self.write(session, Performer, App, "Command", None, Some(&[("line", Field::Str(&o.part))]));
                let mut audio = 0;
                if o.message.is_error() {
                    self.write(session, App, Performer, "Rejected", c, None);
                } else {
                    audio = phrases("Phrase");
                    self.write(session, App, Performer, "Shown", c, None);
                }
                Logged { first: c, audio }
            }
            Branch::Session(end) => {
                let s = self.write(session, Performer, App, "Session", None, None);
                let w = self.write(session, App, Disk, "ReadOrWrite", s, None);
                let mut audio = 0;
                match end {
                    SessionEnd::DiskFailed => {
                        self.write(session, Disk, App, "Failed", w, None);
                        self.write(session, App, Performer, "LoadFailed", s, None);
                    }
                    SessionEnd::Saved => {
                        self.write(session, Disk, App, "Done", w, None);
                        self.write(session, App, Performer, "SessionSaved", s, None);
                    }
                    SessionEnd::ParseFailed => {
                        self.write(session, Disk, App, "Done", w, None);
                        self.write(session, App, Performer, "LoadFailed", s, None);
                    }
                    SessionEnd::Loaded => {
                        self.write(session, Disk, App, "Done", w, None);
                        audio = phrases("Resync");
                        self.write(session, App, Performer, "Loaded", s, None);
                    }
                }
                Logged { first: s, audio }
            }
            Branch::Record => Logged { first: self.write(session, Performer, App, "Record", None, None), audio: 0 },
            Branch::Prompt { provider, text } => {
                let p = self.write(
                    session,
                    Performer,
                    App,
                    "Prompt",
                    None,
                    Some(&[("provider", Field::Str(provider)), ("text", Field::Str(text))]),
                );
                self.write(session, App, Llm, "Ask", p, None);
                Logged { first: p, audio: 0 }
            }
            Branch::Fetch { url, name } => {
                let n = self.write(
                    session,
                    Performer,
                    App,
                    "Fetch",
                    None,
                    Some(&[("url", Field::Str(strip_query(url))), ("name", Field::Str(name))]),
                );
                let audio = phrases("Phrase");
                Logged { first: n, audio }
            }
            Branch::Quit => {
                let q = self.write(session, Performer, App, "Quit", None, None);
                self.write(SessionId::audio(session, 1), App, Audio, "Stop", None, None);
                Logged { first: q, audio: 1 }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_format_member_order() {
        let l = format_line(81234567890, 3, Role::Performer, Role::App, "Command", None, Some(&[("line", Field::Str("bpm 140"))]));
        assert_eq!(
            l,
            "{\"ts\":\"81234567890\",\"session\":\"3\",\"from\":\"Performer\",\"to\":\"App\",\"label\":\"Command\",\"fields\":{\"line\":\"bpm 140\"}}"
        );
        let l = format_line(5, 1, Role::App, Role::Performer, "Shown", Some(4), None);
        assert_eq!(l, "{\"ts\":\"5\",\"session\":\"1\",\"from\":\"App\",\"to\":\"Performer\",\"label\":\"Shown\",\"cause\":\"4\"}");
        let l = format_line(6, SessionId::audio(3, 1), Role::App, Role::Audio, "Stop", None, None);
        assert_eq!(l, "{\"ts\":\"6\",\"session\":\"3.1\",\"from\":\"App\",\"to\":\"Audio\",\"label\":\"Stop\"}");
    }

    #[test]
    fn eventlog_t5_strictly_increasing_and_failure_once() {
        let dir = std::env::temp_dir().join(format!("maqam-core-el-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("events.log");
        let _ = std::fs::remove_file(&p);
        let log = std::sync::Arc::new(EventLog::open(&p));
        let mut hs = Vec::new();
        for t in 0..4 {
            let log = log.clone();
            hs.push(std::thread::spawn(move || {
                for _ in 0..250 {
                    let s = log.next_session();
                    log.write(s, Role::App, Role::Audio, "Phrase", None, Some(&[("kind", Field::Str("SetBpm"))]));
                }
                t
            }));
        }
        for h in hs {
            h.join().unwrap();
        }
        let text = std::fs::read_to_string(&p).unwrap();
        let ts: Vec<u64> = text
            .lines()
            .map(|l| {
                let a = l.find("\"ts\":\"").unwrap() + 6;
                let b = l[a..].find('"').unwrap() + a;
                l[a..b].parse().unwrap()
            })
            .collect();
        assert_eq!(ts.len(), 1000);
        assert!(ts.windows(2).all(|w| w[0] < w[1]));
        let bad = EventLog::open(Path::new("/nonexistent-dir/x/events.log"));
        let f = bad.take_failure().unwrap();
        assert!(f.starts_with("✗ event log: "));
        assert_eq!(bad.take_failure(), None);
        assert_eq!(bad.write(1, Role::App, Role::Audio, "Phrase", None, None), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn eventlog_t1_unset_writes_nothing() {
        let log = EventLog::from_env_value(None);
        assert!(!log.enabled());
        assert_eq!(log.write(1, Role::App, Role::Audio, "Phrase", None, None), None);
    }
}
