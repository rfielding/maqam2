//! What `--render` and `--bench` share (`terminal.md` 1.1, 1.2, 1.5): the `<flag> <value>`
//! pairing rule, number checks, and the session load before the first frame (`services.md` 2.3)
//! with its event-log lines (session 1 of the Session branch, `eventlog.md`).

use std::path::PathBuf;

use maqam_core::app::{AppCore, Branch, Msg, NullHost, PartOutcome, SessionEnd};
use maqam_core::audio::AudioCmd;
use maqam_core::eventlog::EventLog;
use maqam_core::sequencer::PlaybackShared;
use maqam_core::session::{read_session_file, ReadError, NOT_UTF8};

/// The largest `--rate` accepted: binary32 represents every integer rate up to here exactly
/// (`signal-chain.md` 0.1 item 8).
pub const MAX_RATE: u64 = 16_777_216;

/// Parse `<session> (<flag> <value>)*`. Every flag must be in `allowed`; the first occurrence
/// of a repeated flag wins. `None` for a usage error (no session, unknown flag, flag without
/// value).
pub(crate) fn parse_pairs(args: &[String], allowed: &[&str]) -> Option<(String, Vec<(String, String)>)> {
    let session = args.first()?.clone();
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        let flag = &args[i];
        if !allowed.contains(&flag.as_str()) {
            return None;
        }
        let value = args.get(i + 1)?;
        if !pairs.iter().any(|(f, _)| f == flag) {
            pairs.push((flag.clone(), value.clone()));
        }
        i += 2;
    }
    Some((session, pairs))
}

pub(crate) fn get<'a>(pairs: &'a [(String, String)], flag: &str) -> Option<&'a str> {
    pairs.iter().find(|(f, _)| f == flag).map(|(_, v)| v.as_str())
}

/// A positive decimal integer (ASCII digits, value at least 1; values beyond `u64` saturate).
pub(crate) fn positive_int(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut v: u64 = 0;
    for b in s.bytes() {
        v = v.saturating_mul(10).saturating_add((b - b'0') as u64);
    }
    if v == 0 {
        None
    } else {
        Some(v)
    }
}

/// A rate: a positive integer no larger than [`MAX_RATE`].
// terminal.md 1.1/1.2: a rate above 16777216 Hz (where binary32 sr_f stops being exact,
// signal-chain.md 0.1 item 8) is a usage error.
pub(crate) fn rate(s: &str) -> Option<u32> {
    positive_int(s).filter(|&v| v <= MAX_RATE).map(|v| v as u32)
}

/// A decimal number `digits[.digits]` or `.digits`.
pub(crate) fn decimal(s: &str) -> Option<f64> {
    let (int, frac) = match s.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (s, None),
    };
    let ok_int = int.bytes().all(|b| b.is_ascii_digit());
    let ok_frac = frac.map(|f| f.bytes().all(|b| b.is_ascii_digit())).unwrap_or(true);
    let has_digits = !int.is_empty() || frac.map(|f| !f.is_empty()).unwrap_or(false);
    if !ok_int || !ok_frac || !has_digits {
        return None;
    }
    s.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn session_outcome(path: &str, end: SessionEnd) -> PartOutcome {
    PartOutcome {
        part: format!("load {}", path),
        branch: Branch::Session(end),
        audio: Vec::new(),
        message: Msg::Unchanged,
        stop_line: false,
        request: None,
        ui: None,
        clock_bpm: None,
        extra_requests: Vec::new(),
    }
}

/// The session as the hooks load it: the App (its timeline) and the audio commands of the load
/// in order (Clear, ResetSessionState, start settings, volumes, NAM scan, rows, SetCurPhrase).
pub struct LoadedSession {
    pub app: AppCore,
    pub audio: Vec<AudioCmd>,
}

/// Read and load the session at `path` as `load` does (no globals file, NAM rows without NAM
/// effect), logging session 1 of the Session branch. The error is the full stderr line.
pub fn load_session(path: &str, log: &EventLog) -> Result<LoadedSession, String> {
    match read_session_file(path) {
        Ok(text) => load_session_text(path, &text, log),
        Err(ReadError::Os(reason)) => {
            let s = log.next_session();
            log.log_part(s, &session_outcome(path, SessionEnd::DiskFailed));
            Err(format!("maqam-live: could not read {}: {}", path, reason))
        }
        // read, but it does not load (`terminal.md` 1.5, `timeline.md` 7.3): `Done`, `LoadFailed`
        Err(ReadError::NotUtf8) => {
            let s = log.next_session();
            log.log_part(s, &session_outcome(path, SessionEnd::ParseFailed));
            Err(format!("maqam-live: could not load {}: {}", path, NOT_UTF8))
        }
    }
}

/// [`load_session`] from the text.
pub fn load_session_text(path: &str, text: &str, log: &EventLog) -> Result<LoadedSession, String> {
    let mut app = AppCore::new(PathBuf::new(), PlaybackShared::new());
    let mut out = app.load_session_text(path, text, &mut NullHost);
    let s = log.next_session();
    log.log_part(s, &out);
    if out.message.is_error() {
        let m = out.message.text().unwrap_or("");
        let m = m.strip_prefix("✗ ").unwrap_or(m);
        let m = m.strip_prefix("load failed: ").unwrap_or(m);
        return Err(format!("maqam-live: could not load {}: {}", path, m));
    }
    let audio = std::mem::take(&mut out.audio);
    Ok(LoadedSession { app, audio })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn pairs() {
        let (s, p) = parse_pairs(&v(&["a.mq", "--cycles", "2", "--rate", "8000", "--cycles", "9"]), &["--cycles", "--rate"]).unwrap();
        assert_eq!(s, "a.mq");
        assert_eq!(get(&p, "--cycles"), Some("2"));
        assert!(parse_pairs(&v(&["a.mq", "--bogus", "1"]), &["--cycles"]).is_none());
        assert!(parse_pairs(&v(&["a.mq", "--cycles"]), &["--cycles"]).is_none());
        assert!(parse_pairs(&v(&[]), &["--cycles"]).is_none());
    }

    #[test]
    fn numbers() {
        assert_eq!(positive_int("12"), Some(12));
        assert_eq!(positive_int("0"), None);
        assert_eq!(positive_int("+3"), None);
        assert_eq!(positive_int("-3"), None);
        assert_eq!(positive_int("1.5"), None);
        assert_eq!(positive_int(""), None);
        assert_eq!(rate("48000"), Some(48000));
        assert_eq!(rate("16777217"), None);
        assert_eq!(decimal("2.5"), Some(2.5));
        assert_eq!(decimal(".5"), Some(0.5));
        assert_eq!(decimal("5."), Some(5.0));
        assert_eq!(decimal("."), None);
        assert_eq!(decimal("1e3"), None);
        assert_eq!(decimal("inf"), None);
        assert_eq!(decimal("-1"), None);
    }
}
