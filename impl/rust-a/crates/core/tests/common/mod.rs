//! Shared test harness: a fresh App in a temporary directory with a fake host.
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use maqam_core::app::{AppCore, Host, NamSync, PartOutcome, Request, SessionNam};
use maqam_core::audio::{AudioCmd, NamModel};
use maqam_core::nam_cmd::{is_url, name_from_url, sanitize, NamCommand};
use maqam_core::sequencer::PlaybackShared;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A unique temporary directory, removed on drop.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> TempDir {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("maqam-core-{}-{}-{}", tag, std::process::id(), n));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct DummyModel;
impl NamModel for DummyModel {
    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        output.copy_from_slice(input);
    }
    fn reset(&mut self) {}
    fn expected_sample_rate(&self) -> Option<f64> {
        Some(48000.0)
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// A fake host: env vars from a map; a NAM cache directory where `good.nam` builds and
/// anything else that exists does not; fetches always start.
pub struct FakeHost {
    pub vars: HashMap<String, String>,
    pub cache: PathBuf,
    pub fetch_running: bool,
}

impl FakeHost {
    pub fn new(cache: PathBuf) -> FakeHost {
        FakeHost { vars: HashMap::new(), cache, fetch_running: false }
    }

    fn not_found(v: &str) -> String {
        let stem = v.strip_suffix(".nam").unwrap_or(v);
        let n = sanitize(stem);
        format!(
            "NAM model `{}` not found as a file or cached capture in ./.nam; run `nam search <amp or tone>` to find one, then `nam import URL as {}` to download into ./.nam, or `nam import FILENAME.nam as {}` for a downloaded file",
            v, n, n
        )
    }

    fn build(&self, name: &str) -> Result<Box<dyn NamModel>, String> {
        let path = self.cache.join(format!("{}.nam", name));
        if name == "good" {
            Ok(Box::new(DummyModel))
        } else {
            Err(format!(
                "NAM could not load {}: weight count mismatch; use a supported A1/A2 .nam file",
                path.display()
            ))
        }
    }
}

impl Host for FakeHost {
    fn var(&self, name: &str) -> Option<String> {
        self.vars.get(name).cloned()
    }

    fn nam(&mut self, cmd: &NamCommand) -> NamSync {
        let fetch = |url: &str, name: String, tone: Option<u64>| {
            let msg = match tone {
                Some(id) => format!("downloading TONE3000 tone {} → {}", id, name),
                None => format!("downloading NAM capture → {}", name),
            };
            NamSync::Fetch {
                url: url.to_string(),
                name: name.clone(),
                message: msg,
                request: Request::NamFetch { url: url.to_string(), name, load_after: true, tone3000: tone },
            }
        };
        if self.fetch_running && matches!(cmd, NamCommand::Pin { .. } | NamCommand::Tone3000 { .. }) {
            return NamSync::Rejected("NAM download already running; wait for it to finish, then run the command again".into());
        }
        match cmd {
            NamCommand::Load(v) if is_url(v) => fetch(v, name_from_url(v), None),
            NamCommand::Load(v) => {
                let stem = v.strip_suffix(".nam").unwrap_or(v);
                let n = sanitize(stem);
                if n.is_empty() || !self.cache.join(format!("{}.nam", n)).is_file() {
                    return NamSync::Rejected(Self::not_found(v));
                }
                match self.build(&n) {
                    Ok(model) => NamSync::Install {
                        model,
                        message: format!(
                            "NAM input amp loaded ← {}/{}.nam (48000 Hz model; set your audio device to that rate if it sounds wrong)",
                            self.cache.display(),
                            n
                        ),
                    },
                    Err(e) => NamSync::Rejected(e),
                }
            }
            NamCommand::Pin { url, name } => fetch(url, sanitize(name), None),
            NamCommand::Tone3000 { id, name } => fetch(&format!("tone3000:{}", id), sanitize(name), Some(*id)),
            NamCommand::Search(q) => {
                NamSync::Done { message: format!("searching for NAM captures: {}…", q), request: Some(Request::NamSearch(q.clone())) }
            }
            _ => NamSync::Done { message: "ok".into(), request: None },
        }
    }

    fn nam_session(&mut self, last: Option<&NamCommand>) -> SessionNam {
        let mut s = SessionNam::default();
        match last {
            Some(NamCommand::Load(v)) if !is_url(v) => {
                let n = sanitize(v.strip_suffix(".nam").unwrap_or(v));
                if self.cache.join(format!("{}.nam", n)).is_file() {
                    match self.build(&n) {
                        Ok(m) => s.model = Some(m),
                        Err(e) => s.detail = Some(format!("✗ {}", e)),
                    }
                } else {
                    s.detail = Some(format!("This score needs a NAM model for “{}”. What amp or tone should it use?", v));
                }
            }
            Some(NamCommand::Tone3000 { id, name }) => {
                let n = sanitize(name);
                s.detail = Some(format!("downloading TONE3000 tone {} → {}", id, n));
                s.request = Some(Request::NamFetch { url: format!("tone3000:{}", id), name: n, load_after: true, tone3000: Some(*id) });
            }
            _ => {}
        }
        s
    }
}

/// A fresh App with its globals file and NAM cache in a temporary directory.
pub struct App {
    pub core: AppCore,
    pub host: FakeHost,
    pub dir: TempDir,
    pub last: Vec<PartOutcome>,
}

impl App {
    pub fn new() -> App {
        let dir = TempDir::new("app");
        let cache = dir.file("nam-cache");
        std::fs::create_dir_all(&cache).unwrap();
        let core = AppCore::new(dir.file("globals.ml"), PlaybackShared::new());
        App { core, host: FakeHost::new(cache), dir, last: Vec::new() }
    }

    pub fn with_globals_path(p: PathBuf) -> App {
        let mut a = App::new();
        a.core.globals_path = p;
        a
    }

    /// Run one line; keeps its outcomes in `last`.
    pub fn run(&mut self, line: &str) -> &mut App {
        self.last = self.core.execute_line(line, &mut self.host);
        self
    }

    /// Run several lines.
    pub fn runs(&mut self, lines: &[&str]) -> &mut App {
        for l in lines {
            self.run(l);
        }
        self
    }

    pub fn msg(&self) -> Option<String> {
        self.core.message.clone()
    }

    pub fn rows(&self) -> Vec<String> {
        self.core.timeline.rows.iter().map(|r| format!("{}:{}", r.id, r.source)).collect()
    }

    /// The audio commands of the last line, in Debug form.
    pub fn audio(&self) -> Vec<String> {
        self.last.iter().flat_map(|o| o.audio.iter().map(|c| format!("{:?}", c))).collect()
    }

    pub fn audio_names(&self) -> Vec<&'static str> {
        self.last.iter().flat_map(|o| o.audio.iter().map(AudioCmd::name)).collect()
    }

    pub fn rejected(&self, text: &str) {
        assert_eq!(self.msg().as_deref(), Some(format!("✗ {}", text).as_str()));
        assert!(self.audio().is_empty(), "rejected part sent {:?}", self.audio());
    }
}
