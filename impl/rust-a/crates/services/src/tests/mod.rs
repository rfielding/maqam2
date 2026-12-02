//! End-to-end tests of the services with the dispatcher: `AppCore` with [`Services`] as its host,
//! a scripted or offline network seam, temporary directories for every file (`services.md` 8,
//! `nam.md` 11). No test reaches the network, opens a browser or touches the home directory.

mod llm_requests;
mod nam_flows;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use maqam_core::app::{split_line, AppCore, PartOutcome};
use maqam_core::sequencer::PlaybackShared;

use crate::net::Net;
use crate::testkit::TempDir;
use crate::util::MapEnv;
use crate::{Config, Origin, ServiceEvent, Services};

/// A test world: a temp dir (cwd, cache, auth file, globals), an App and the services.
pub struct World {
    pub dir: TempDir,
    pub app: AppCore,
    pub svc: Services,
    pub tag: u64,
}

impl World {
    pub fn new(name: &str, net: Option<Arc<dyn Net>>, vars: &[(&str, &str)]) -> World {
        let dir = TempDir::new(name);
        let mut env = MapEnv::new()
            .with("MAQAM_NAM_CACHE_DIR", &dir.path().join("cache").display().to_string())
            .with("MAQAM_TONE3000_AUTH_FILE", &dir.path().join("auth.json").display().to_string())
            .with("MAQAM_GLOBALS_PATH", &dir.path().join("globals.ml").display().to_string())
            .with("TMPDIR", &dir.path().display().to_string());
        for (k, v) in vars {
            env = env.with(k, v);
        }
        let mut cfg = Config::offline(Arc::new(env), dir.path().to_path_buf());
        if let Some(n) = net {
            cfg.net = n;
        }
        let svc = Services::new(cfg);
        let app = AppCore::new(dir.path().join("globals.ml"), PlaybackShared::new());
        World { dir, app, svc, tag: 0 }
    }

    pub fn cache(&self) -> PathBuf {
        self.dir.path().join("cache")
    }

    pub fn cache_display(&self) -> String {
        self.cache().display().to_string()
    }

    /// Execute a typed line part by part, starting each part's requests before the next part.
    pub fn line(&mut self, line: &str) -> Vec<PartOutcome> {
        let mut outs = Vec::new();
        for part in split_line(line) {
            self.tag += 1;
            let mut o = self.app.execute_part(part, &mut self.svc);
            let reqs: Vec<_> = o.request.take().into_iter().chain(o.extra_requests.drain(..)).collect();
            for r in reqs {
                self.svc.start(r, Origin::new(self.tag), self.app.bpm);
            }
            let stop = o.stop_line;
            outs.push(o);
            if stop {
                break;
            }
        }
        outs
    }

    /// Load a session text as `load` does, starting its requests (no Fetch-branch lines).
    pub fn load(&mut self, path: &str, text: &str) -> PartOutcome {
        self.tag += 1;
        let mut o = self.app.load_session_text(path, text, &mut self.svc);
        let reqs: Vec<_> = o.request.take().into_iter().chain(o.extra_requests.drain(..)).collect();
        for r in reqs {
            self.svc.start(r, Origin { tag: self.tag, fetch_branch: false }, self.app.bpm);
        }
        o
    }

    /// Poll until `n` events arrived (or 10 s).
    pub fn events(&mut self, n: usize) -> Vec<ServiceEvent> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut v = Vec::new();
        while v.len() < n && Instant::now() < deadline {
            v.extend(self.svc.poll_wait(&mut self.app, Duration::from_millis(20)));
        }
        v
    }

    pub fn messages(&mut self, n: usize) -> Vec<String> {
        self.events(n).iter().filter_map(|e| e.message().map(str::to_string)).collect()
    }

    pub fn rows(&self) -> Vec<String> {
        self.app.timeline.rows.iter().map(|r| format!("{}: {}", r.id, r.source)).collect()
    }
}

#[test]
fn services_t33_preconditions_reject_without_workers() {
    let mut w = World::new("t33", None, &[]);
    let o = w.line("m");
    assert_eq!(o[0].message.text(), Some("✗ nothing to record; add a phrase first, then run m again"));
    assert!(o[0].request.is_none());
    w.line("bpm 90");
    let o = w.line("m");
    assert_eq!(o[0].message.text(), Some("✗ no musical phrases to render; add a non-control phrase first, then run m again"));
    assert!(!w.svc.recording());
    assert!(std::fs::read_dir(w.dir.path()).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().starts_with("maqam-live-")));
}

#[test]
fn services_t34_no_ffmpeg_on_path() {
    let mut w = World::new("t34", None, &[]);
    w.svc_ffmpeg_path(&w.dir.path().join("emptybin"));
    w.line("d rast 4");
    let o = w.line("m");
    assert_eq!(
        o[0].message.text(),
        Some("✗ video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again")
    );
    assert!(!w.app.record_busy);
}

#[test]
fn services_t35_too_long_is_rejected() {
    let mut w = World::new("t35", None, &[]);
    w.line("bpm 20; d rast 4444 r20");
    let o = w.line("m40");
    let m = o[0].message.text().unwrap();
    assert!(m.starts_with("✗ recording too long: ") && m.contains(" s exceeds the 600 s limit; record fewer cycles or shorter phrases, then run m again"), "{}", m);
    assert!(o[0].request.is_none());
}

#[test]
fn services_t36_record_through_the_app() {
    let mut w = World::new("t36app", None, &[]);
    let bin = crate::testkit::fake_ffmpeg(w.dir.path(), true);
    w.svc_ffmpeg_path_os(bin);
    w.line("d rast 22");
    let o = w.line("m");
    assert_eq!(o[0].message.text(), Some("◉ rendering 1×…"));
    assert!(w.app.record_busy);
    let ev = w.events(1);
    match &ev[0] {
        ServiceEvent::Record { result: Ok(p), message, .. } => {
            assert!(p.starts_with("./maqam-") && p.ends_with(".mp4"));
            assert_eq!(message, &format!("saved → {}", p));
            assert!(w.dir.path().join(p.trim_start_matches("./")).exists());
        }
        _ => panic!("unexpected event"),
    }
    assert!(!w.app.record_busy);
    let o = w.line("m");
    assert_eq!(o[0].message.text(), Some("◉ rendering 1×…"));
    let _ = w.events(1);
}

#[test]
fn services_t46_clock_devices() {
    let mut w = World::new("t46", None, &[]);
    for (l, m) in [("clockin ", "✗ usage: clockin <device>"), ("clockin", "✗ usage: clockin <device>"), ("clockout   ", "✗ usage: clockout <device>")] {
        let o = w.app.execute_part(l, &mut w.svc);
        assert_eq!(o.message.text(), Some(m), "{:?}", l);
    }
    let o = w.line("clockout /nonexistent");
    assert_eq!(o[0].message.text(), Some("clock → /nonexistent"));
    assert_eq!(w.messages(1), vec!["✗ clockout: cannot open /nonexistent: No such file or directory".to_string()]);
    let o = w.line("clockin /nonexistent");
    assert_eq!(o[0].message.text(), Some("clock ← /nonexistent"));
    assert_eq!(w.messages(1), vec!["✗ clockin: cannot open /nonexistent: No such file or directory".to_string()]);
}

#[test]
fn clockout_writes_start_then_clocks_and_stop_when_replaced() {
    let mut w = World::new("clk", None, &[]);
    let dev = w.dir.path().join("midi-out");
    std::fs::write(&dev, b"").unwrap();
    let d = dev.display().to_string();
    w.line(&format!("clockout {}", d));
    std::thread::sleep(Duration::from_millis(200));
    w.line(&format!("clockout {}", w.dir.path().join("midi-out2").display()));
    let bytes = std::fs::read(&dev).unwrap();
    assert_eq!(bytes[0], 0xFA);
    assert_eq!(*bytes.last().unwrap(), 0xFC);
    let clocks = bytes.iter().filter(|&&b| b == 0xF8).count();
    // 20.8 ms per clock at 120 bpm; generous bounds for a loaded machine.
    assert!((2..=12).contains(&clocks), "{}", clocks);
}

impl World {
    pub fn svc_ffmpeg_path(&mut self, p: &std::path::Path) {
        std::fs::create_dir_all(p).unwrap();
        self.svc_ffmpeg_path_os(p.as_os_str().to_owned());
    }

    pub fn svc_ffmpeg_path_os(&mut self, p: std::ffi::OsString) {
        let mut cfg = self.svc.config().clone();
        cfg.record.ffmpeg.path = Some(p);
        cfg.record.out_dir = self.dir.path().to_path_buf();
        self.svc = Services::new(cfg);
    }
}

#[test]
fn services_t32_record_parse() {
    use maqam_core::command::Command;
    let w = World::new("t32", None, &[]);
    for (l, n) in [("m", 1), ("m3", 3), ("M 4", 4), ("m0", 1), ("mx", 1), ("mute", 1), ("m 3", 3), ("M3", 3), ("m foo", 1)] {
        assert_eq!(w.app.parse(l), Ok(Command::Record(n)), "{}", l);
    }
    assert!(!matches!(w.app.parse("major"), Ok(Command::Record(_))));
}

/// services.md 4.1: on a reused device the replaced clockout's 0xFC precedes the new 0xFA.
#[test]
fn clockout_replaced_on_the_same_device_stops_first() {
    use std::io::Read;
    use std::os::unix::ffi::OsStrExt;
    let mut w = World::new("clk-fifo", None, &[]);
    let fifo = w.dir.path().join("midi-fifo");
    let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: mkfifo with a valid NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    // A reader that never sees end of file (opened read-write), so writers open at once.
    let mut reader = std::fs::OpenOptions::new().read(true).write(true).open(&fifo).unwrap();
    let got = Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
    let g2 = got.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 256];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            g2.lock().unwrap().extend_from_slice(&buf[..n]);
        }
    });
    let d = fifo.display().to_string();
    w.line(&format!("clockout {}", d));
    std::thread::sleep(Duration::from_millis(100));
    w.line(&format!("clockout {}", d));
    std::thread::sleep(Duration::from_millis(100));
    let bytes = got.lock().unwrap().clone();
    let starts: Vec<usize> = bytes.iter().enumerate().filter(|(_, &b)| b == 0xFA).map(|(i, _)| i).collect();
    let stop = bytes.iter().position(|&b| b == 0xFC).expect("the replaced worker wrote 0xFC");
    assert_eq!(starts.len(), 2, "{:02x?}", bytes);
    assert_eq!(starts[0], 0);
    assert!(stop < starts[1], "0xFC at {} before the new 0xFA at {}", stop, starts[1]);
}
