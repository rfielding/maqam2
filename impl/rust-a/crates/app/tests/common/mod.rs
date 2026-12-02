//! Running the built `maqam-live` in a temporary directory, offline, with no audio device and
//! none of the user's files: the environment is cleared and rebuilt (`MAQAM_OFFLINE=1`, a
//! temporary home, globals path, NAM cache, credentials file and temp dir, a `PATH` without
//! `ffmpeg` or `busctl`, and an ALSA configuration that defines no device, or a null output).
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub use maqam_services::testkit::TempDir;

/// The binary under test.
pub fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_maqam-live")
}

/// The repository's shared `patches/` directory.
pub fn patches() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../patches"))
}

/// An ALSA configuration with no PCM at all: opening the default output fails, so no test
/// depends on a sound card being present or absent.
pub const ALSA_NONE: &str = "";

/// An ALSA configuration whose default output is the null plugin and which has no capture
/// device (the TUI then runs without hardware).
pub const ALSA_NULL_OUT: &str = "pcm.!default {\n  type asym\n  playback.pcm {\n    type null\n  }\n  capture.pcm {\n    type hw\n    card 99\n  }\n}\n";

/// A test directory with the files the environment names.
pub struct Sandbox {
    pub dir: TempDir,
}

impl Sandbox {
    pub fn new(tag: &str) -> Sandbox {
        let dir = TempDir::new(&format!("app-{}", tag));
        let p = dir.path();
        std::fs::create_dir_all(p.join("tmp")).unwrap();
        std::fs::create_dir_all(p.join("nobin")).unwrap();
        std::fs::write(p.join("alsa-none.conf"), ALSA_NONE).unwrap();
        std::fs::write(p.join("alsa-null.conf"), ALSA_NULL_OUT).unwrap();
        Sandbox { dir }
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.path().join(name)
    }

    pub fn write(&self, name: &str, text: &str) -> PathBuf {
        let p = self.file(name);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(&p, text).unwrap();
        p
    }

    /// A command for the binary with the sandbox environment (no audio device).
    pub fn cmd(&self) -> Command {
        let p = self.path();
        let mut c = Command::new(bin());
        c.current_dir(p)
            .env_clear()
            .env("PATH", p.join("nobin"))
            .env("HOME", p)
            .env("TMPDIR", p.join("tmp"))
            .env("LANG", "C.UTF-8")
            .env("MAQAM_GLOBALS_PATH", p.join(".globals.ml"))
            .env("MAQAM_NAM_CACHE_DIR", p.join(".nam"))
            .env("MAQAM_TONE3000_AUTH_FILE", p.join("tone3000-auth.json"))
            .env("MAQAM_OFFLINE", "1")
            .env("ALSA_CONFIG_PATH", p.join("alsa-none.conf"))
            .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent");
        c
    }

    /// Run with these arguments.
    pub fn run(&self, args: &[&str]) -> Run {
        Run::from(self.cmd().args(args).output().expect("run maqam-live"))
    }

    /// Run with these arguments and the event log at `events.log`.
    pub fn run_logged(&self, args: &[&str]) -> Run {
        Run::from(self.cmd().env("MAQAM_EVENT_LOG", self.file("events.log")).args(args).output().expect("run maqam-live"))
    }

    /// The event log's lines.
    pub fn log(&self) -> Vec<Line> {
        std::fs::read_to_string(self.file("events.log")).unwrap_or_default().lines().map(Line::parse).collect()
    }
}

/// The outcome of a run.
pub struct Run {
    pub code: i32,
    pub stdout: String,
    /// stderr without the ALSA library's own messages (`ALSA lib …`), which depend on the system.
    pub stderr: Vec<String>,
}

impl From<Output> for Run {
    fn from(o: Output) -> Run {
        let stderr = String::from_utf8_lossy(&o.stderr).lines().filter(|l| !l.starts_with("ALSA lib ")).map(|l| l.to_string()).collect();
        Run { code: o.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&o.stdout).into_owned(), stderr }
    }
}

impl Run {
    /// stderr without the two lines command mode writes when there is no audio device.
    pub fn stderr_cmd(&self) -> Vec<String> {
        self.stderr
            .iter()
            .filter(|l| {
                !l.starts_with("audio output unavailable (") && l.as_str() != "to hear live playback, run maqam-live in an environment with an audio device"
            })
            .cloned()
            .collect()
    }
}

/// One event-log line, kept raw and parsed.
#[derive(Clone, Debug)]
pub struct Line {
    pub raw: String,
    pub json: serde_json::Value,
}

impl Line {
    pub fn parse(raw: &str) -> Line {
        let json: serde_json::Value = serde_json::from_str(raw).unwrap_or_else(|e| panic!("not JSON ({}): {}", e, raw));
        Line { raw: raw.to_string(), json }
    }

    pub fn get(&self, k: &str) -> Option<&str> {
        self.json.get(k).and_then(|v| v.as_str())
    }

    pub fn ts(&self) -> u64 {
        self.get("ts").unwrap().parse().unwrap()
    }

    pub fn session(&self) -> &str {
        self.get("session").unwrap()
    }

    /// The interaction the line belongs to: its `session` before a `.` (`eventlog.md` 1).
    pub fn interaction(&self) -> u64 {
        self.session().split('.').next().unwrap().parse().unwrap()
    }

    pub fn label(&self) -> &str {
        self.get("label").unwrap()
    }

    pub fn cause(&self) -> Option<u64> {
        self.get("cause").map(|c| c.parse().unwrap())
    }

    pub fn field(&self, k: &str) -> Option<&str> {
        self.json.get("fields").and_then(|f| f.get(k)).and_then(|v| v.as_str())
    }
}

/// `(session, label)` of every line.
pub fn labels(lines: &[Line]) -> Vec<(String, String)> {
    lines.iter().map(|l| (l.session().to_string(), l.label().to_string())).collect()
}

/// The line with this label in this session.
pub fn find<'a>(lines: &'a [Line], session: &str, label: &str) -> &'a Line {
    lines.iter().find(|l| l.session() == session && l.label() == label).unwrap_or_else(|| panic!("no {} in session {}", label, session))
}

/// The roles and fields of every label of protocol MaqamLive (`spec/Maqam.leanfm`):
/// `(label, from, to, declared fields in order, names a cause)`.
pub const PROTOCOL: &[(&str, &str, &str, &[&str], bool)] = &[
    ("Command", "Performer", "App", &["line"], false),
    ("Phrase", "App", "Audio", &["kind", "entry_id"], false),
    ("Shown", "App", "Performer", &[], true),
    ("Rejected", "App", "Performer", &[], true),
    ("Session", "Performer", "App", &[], false),
    ("ReadOrWrite", "App", "Disk", &[], true),
    ("Done", "Disk", "App", &[], true),
    ("Failed", "Disk", "App", &[], true),
    ("Resync", "App", "Audio", &[], false),
    ("Loaded", "App", "Performer", &[], true),
    ("SessionSaved", "App", "Performer", &[], true),
    ("LoadFailed", "App", "Performer", &[], true),
    ("Record", "Performer", "App", &[], false),
    ("Render", "App", "Recorder", &[], true),
    ("Encode", "Recorder", "Ffmpeg", &[], true),
    ("Encoded", "Ffmpeg", "Recorder", &[], true),
    ("EncodeFailed", "Ffmpeg", "Recorder", &[], true),
    ("WriteMp4", "Recorder", "Disk", &[], true),
    ("Written", "Disk", "Recorder", &[], true),
    ("WriteFailed", "Disk", "Recorder", &[], true),
    ("Saved", "Recorder", "App", &["path"], true),
    ("RenderFailed", "Recorder", "App", &[], true),
    ("RecordDone", "App", "Performer", &[], true),
    ("RecordFailed", "App", "Performer", &[], true),
    ("Prompt", "Performer", "App", &["provider", "text"], false),
    ("Ask", "App", "Llm", &[], true),
    ("Commands", "Llm", "App", &["count"], true),
    ("Apply", "App", "Audio", &[], false),
    ("Applied", "App", "Performer", &[], true),
    ("RolledBack", "App", "Performer", &[], true),
    ("Answer", "Llm", "App", &[], true),
    ("Explained", "App", "Performer", &[], true),
    ("LlmFailed", "Llm", "App", &[], true),
    ("AskFailed", "App", "Performer", &[], true),
    ("Fetch", "Performer", "App", &["url", "name"], false),
    ("Download", "App", "Web", &[], true),
    ("Model", "Web", "App", &[], true),
    ("CacheWrite", "App", "Disk", &[], true),
    ("Cached", "Disk", "App", &[], true),
    ("CacheFailed", "Disk", "App", &[], true),
    ("NamModel", "App", "Audio", &[], false),
    ("NamLoaded", "App", "Performer", &[], true),
    ("NamCached", "App", "Performer", &[], true),
    ("NamFailed", "App", "Performer", &[], true),
    ("DownloadFailed", "Web", "App", &[], true),
    ("Quit", "Performer", "App", &[], false),
    ("Stop", "App", "Audio", &[], false),
];

/// Check every line's format (`eventlog.md` 2): members in order, decimal strings, roles and
/// fields as the protocol declares them (an absent `Option` omitted), a cause exactly where the
/// protocol names one and pointing at an earlier line of the same session, `ts` strictly
/// increasing over the file.
pub fn check_format(lines: &[Line]) {
    let mut last = 0u64;
    let mut to_audio: std::collections::HashMap<u64, u64> = std::collections::HashMap::new();
    for (i, l) in lines.iter().enumerate() {
        let obj = l.json.as_object().expect("object");
        let mut order = vec!["ts", "session", "from", "to", "label"];
        let (label, from, to, fields, caused) =
            PROTOCOL.iter().find(|p| p.0 == l.label()).unwrap_or_else(|| panic!("label not in the protocol: {}", l.raw));
        assert_eq!(l.get("from"), Some(*from), "{}", l.raw);
        assert_eq!(l.get("to"), Some(*to), "{}", l.raw);
        if *caused {
            order.push("cause");
            let c = l.cause().unwrap_or_else(|| panic!("no cause: {}", l.raw));
            assert!(lines[..i].iter().any(|p| p.ts() == c && p.session() == l.session()), "cause not an earlier line of the session: {}", l.raw);
        } else {
            assert!(obj.get("cause").is_none(), "unexpected cause: {}", l.raw);
        }
        if let Some(f) = obj.get("fields") {
            order.push("fields");
            let f = f.as_object().unwrap();
            for k in f.keys() {
                assert!(fields.contains(&k.as_str()), "{} declares no field {}: {}", label, k, l.raw);
            }
            for v in f.values() {
                assert!(v.is_string(), "{}", l.raw);
            }
            let required: Vec<&&str> = fields.iter().filter(|k| **k != "entry_id").collect();
            for k in required {
                assert!(f.contains_key(*k), "{} misses {}: {}", label, k, l.raw);
            }
            let mut pos = 0;
            for k in fields.iter() {
                if let Some(p) = l.raw.find(&format!("\"{}\":", k)) {
                    assert!(p >= pos, "field order: {}", l.raw);
                    pos = p;
                }
            }
        } else {
            assert!(fields.is_empty(), "{} without fields: {}", label, l.raw);
        }
        assert_eq!(obj.len(), order.len(), "members: {}", l.raw);
        let mut pos = 0;
        for k in &order {
            let p = l.raw.find(&format!("\"{}\":", k)).unwrap();
            assert!(p >= pos, "member order: {}", l.raw);
            pos = p;
        }
        let decimal = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
        assert!(decimal(l.get("ts").unwrap()), "ts not decimal: {}", l.raw);
        // eventlog.md 1: a message from App to Audio is session `<interaction>.<k>`, k its
        // position among the interaction's messages to Audio from 1; every other line the number
        if *from == "App" && *to == "Audio" {
            let (n, k) = l.session().split_once('.').unwrap_or_else(|| panic!("a message to Audio without `.k`: {}", l.raw));
            assert!(decimal(n) && decimal(k), "session not n.k: {}", l.raw);
            let next = to_audio.entry(n.parse().unwrap()).or_insert(0);
            *next += 1;
            assert_eq!(k.parse::<u64>().unwrap(), *next, "k out of order: {}", l.raw);
        } else {
            assert!(decimal(l.session()), "session not decimal: {}", l.raw);
        }
        if let Some(n) = l.field("count") {
            assert!(n.bytes().all(|b| b.is_ascii_digit()));
        }
        if let Some(n) = l.field("entry_id") {
            assert!(n.bytes().all(|b| b.is_ascii_digit()));
        }
        assert!(l.ts() > last, "ts not strictly increasing: {}", l.raw);
        last = l.ts();
    }
}
