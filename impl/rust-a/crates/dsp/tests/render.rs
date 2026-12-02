//! `--render`: exact frame counts (`timeline.md` 6.2, `services.md` 2.3), determinism
//! (`synthesis.md` 13 test 35), the WAV header, onset records (3.4, test 36) for patches, and the
//! hook's argument handling and messages (`terminal.md` 1.1, 1.5).

use maqam_core::eventlog::EventLog;
use maqam_dsp::render::{parse_render_args, render_main, run_render, wav_header, RenderArgs};

fn patch(name: &str) -> String {
    format!("{}/../../../../patches/{}", env!("CARGO_MANIFEST_DIR"), name)
}

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("maqam-dsp-render-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

fn render(session: &str, cycles: u64, rate: u32, wav: &std::path::Path, onsets: Option<&std::path::Path>) -> u64 {
    let a = RenderArgs {
        session: session.to_string(),
        cycles,
        rate,
        wav: wav.to_string_lossy().into_owned(),
        onsets: onsets.map(|p| p.to_string_lossy().into_owned()),
    };
    run_render(&a, &EventLog::disabled()).unwrap()
}

fn check_onsets(text: &str, frames: u64) {
    let mut last = 0u64;
    for l in text.lines() {
        let f: u64 = l.strip_prefix("{\"frame\":\"").unwrap().split('"').next().unwrap().parse().unwrap();
        assert!(f >= last && f < frames, "{l}");
        last = f;
        let voice = l.split("\"voice\":\"").nth(1).unwrap().split('"').next().unwrap();
        assert!(["kanun", "bass", "kick", "snare", "crash", "phrase-change-tom"].contains(&voice), "{l}");
        let bus = l.split("\"bus\":\"").nth(1).unwrap().split('"').next().unwrap();
        assert!(["dry", "bass", "kanun", "drums"].contains(&bus), "{l}");
        if ["snare", "crash", "phrase-change-tom"].contains(&voice) {
            assert_eq!(bus, "dry", "{l}");
        }
        let freq = l.split("\"freq_hz\":\"").nth(1).unwrap().split('"').next().unwrap();
        let (_, dec) = freq.split_once('.').unwrap();
        assert_eq!(dec.len(), 6, "{l}");
        assert!(l.ends_with("\"}"));
    }
}

/// default.mq: 2 cycles at 8000 Hz are 4 096 128 frames (`timeline.md` T45); the render is
/// deterministic and its onset record well formed.
#[test]
fn default_frames_determinism_onsets() {
    let (w1, o1, w2, o2) = (tmp("d1.wav"), tmp("d1.jsonl"), tmp("d2.wav"), tmp("d2.jsonl"));
    let n = render(&patch("default.mq"), 2, 8000, &w1, Some(&o1));
    assert_eq!(n, 4_096_128);
    let a = std::fs::read(&w1).unwrap();
    assert_eq!(a.len() as u64, 58 + 4 * n);
    assert_eq!(&a[..58], &wav_header(8000, n));
    render(&patch("default.mq"), 2, 8000, &w2, Some(&o2));
    assert_eq!(a, std::fs::read(&w2).unwrap(), "two renders are byte-identical");
    let ot = std::fs::read_to_string(&o1).unwrap();
    assert_eq!(ot, std::fs::read_to_string(&o2).unwrap());
    check_onsets(&ot, n);
    // the first phrase starts after the 13 control rows (one frame each)
    let first = ot.lines().next().unwrap();
    assert!(first.starts_with("{\"frame\":\"13\",\"voice\":\"kanun\""), "{first}");
    // samples are finite and inside [-1, 1]
    for c in a[58..].chunks(4) {
        let v = f32::from_le_bytes(c.try_into().unwrap());
        assert!(v.is_finite() && (-1.0..=1.0).contains(&v));
    }
}

/// db.mq hits the 600 s cap: 4 800 000 frames at 8000 Hz (`timeline.md` T44).
#[test]
fn db_hits_the_cap() {
    let w = tmp("db.wav");
    let n = render(&patch("db.mq"), 1, 8000, &w, None);
    assert_eq!(n, 4_800_000);
    assert_eq!(std::fs::metadata(&w).unwrap().len(), 58 + 4 * 4_800_000);
}

/// A cap that is not a multiple of 64 truncates the last block (and its onsets).
#[test]
fn cap_truncates_last_block() {
    let w = tmp("cap.wav");
    let o = tmp("cap.jsonl");
    // 600 * 1001 = 600600 frames, not a multiple of 64
    let n = render(&patch("db.mq"), 1, 1001, &w, Some(&o));
    assert_eq!(n, 600_600);
    check_onsets(&std::fs::read_to_string(&o).unwrap(), n);
}

/// Onset records of a few more patches: well formed and identical on a second run.
#[test]
fn patch_onsets() {
    for p in ["bayati.mq", "rhythm.mq", "odd.mq", "synth.mq"] {
        let (w, o, o2) = (tmp(&format!("{p}.wav")), tmp(&format!("{p}.jsonl")), tmp(&format!("{p}.2.jsonl")));
        let n = render(&patch(p), 1, 8000, &w, Some(&o));
        render(&patch(p), 1, 8000, &w, Some(&o2));
        let t = std::fs::read_to_string(&o).unwrap();
        assert!(!t.is_empty(), "{p}");
        check_onsets(&t, n);
        assert_eq!(t, std::fs::read_to_string(&o2).unwrap(), "{p}");
    }
}

/// The 58-byte header, field by field.
#[test]
fn header_layout() {
    let h = wav_header(48000, 10);
    assert_eq!(&h[0..4], b"RIFF");
    assert_eq!(u32::from_le_bytes(h[4..8].try_into().unwrap()), 50 + 40);
    assert_eq!(&h[8..16], b"WAVEfmt ");
    assert_eq!(u32::from_le_bytes(h[16..20].try_into().unwrap()), 18);
    assert_eq!(u16::from_le_bytes(h[20..22].try_into().unwrap()), 3);
    assert_eq!(u16::from_le_bytes(h[22..24].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(h[24..28].try_into().unwrap()), 48000);
    assert_eq!(u32::from_le_bytes(h[28..32].try_into().unwrap()), 192000);
    assert_eq!(u16::from_le_bytes(h[32..34].try_into().unwrap()), 4);
    assert_eq!(u16::from_le_bytes(h[34..36].try_into().unwrap()), 32);
    assert_eq!(u16::from_le_bytes(h[36..38].try_into().unwrap()), 0);
    assert_eq!(&h[38..42], b"fact");
    assert_eq!(u32::from_le_bytes(h[42..46].try_into().unwrap()), 4);
    assert_eq!(u32::from_le_bytes(h[46..50].try_into().unwrap()), 10);
    assert_eq!(&h[50..54], b"data");
    assert_eq!(u32::from_le_bytes(h[54..58].try_into().unwrap()), 40);
}

/// Usage errors exit 2; read, load and write failures exit 1 with the messages of 1.5.
#[test]
fn hook_arguments_and_messages() {
    let log = EventLog::disabled();
    for bad in [
        vec![],
        vec!["s.mq"],
        vec!["s.mq", "--cycles", "1", "--rate", "8000"],
        vec!["s.mq", "--cycles", "0", "--rate", "8000", "--wav", "o.wav"],
        vec!["s.mq", "--cycles", "x", "--rate", "8000", "--wav", "o.wav"],
        vec!["s.mq", "--cycles", "1", "--rate", "-8000", "--wav", "o.wav"],
        vec!["s.mq", "--cycles", "1", "--rate", "8000", "--wav"],
        vec!["s.mq", "--cycles", "1", "--rate", "8000", "--wav", "o.wav", "--bogus", "1"],
        vec!["s.mq", "--cycles", "1", "--rate", "8000", "--wav", ""],
    ] {
        assert_eq!(parse_render_args(&args(&bad)), None, "{bad:?}");
        assert_eq!(render_main(&args(&bad), &log), 2, "{bad:?}");
    }
    let ok = parse_render_args(&args(&["s.mq", "--rate", "8000", "--wav", "o.wav", "--cycles", "3", "--cycles", "9"])).unwrap();
    assert_eq!(ok.cycles, 3, "the first occurrence wins");
    assert_eq!(ok.onsets, None);
    let a = |s: &str, wav: &str| RenderArgs { session: s.to_string(), cycles: 1, rate: 8000, wav: wav.to_string(), onsets: None };
    let e = run_render(&a("/nonexistent/x.mq", "o.wav"), &log).unwrap_err();
    assert_eq!(e, "maqam-live: could not read /nonexistent/x.mq: No such file or directory");
    let bad = tmp("bad.mq");
    std::fs::write(&bad, "MAQAM_SESSION_V3\nP|0|1|d bayati 4\nP|0|1|d bayati 4\n").unwrap();
    let e = run_render(&a(bad.to_str().unwrap(), "o.wav"), &log).unwrap_err();
    assert_eq!(e, format!("maqam-live: could not load {}: line 3: duplicate id 0", bad.display()));
    let e = run_render(&a(&patch("bayati.mq"), "/nonexistent-dir/o.wav"), &log).unwrap_err();
    assert_eq!(e, "maqam-live: could not write /nonexistent-dir/o.wav: No such file or directory");
    let mut b = a(&patch("bayati.mq"), tmp("ok.wav").to_str().unwrap());
    b.onsets = Some("/nonexistent-dir/o.jsonl".to_string());
    let e = run_render(&b, &log).unwrap_err();
    assert_eq!(e, "maqam-live: could not write /nonexistent-dir/o.jsonl: No such file or directory");
    // a session that is not valid UTF-8 is a load error with a fixed text (terminal.md 1.5)
    let bad = tmp("latin1.mq");
    std::fs::write(&bad, b"MAQAM_SESSION_V3\nP|0|1|d bayati 4 \xe9\n").unwrap();
    let e = run_render(&a(bad.to_str().unwrap(), "o.wav"), &log).unwrap_err();
    assert_eq!(e, format!("maqam-live: could not load {}: stream did not contain valid UTF-8", bad.display()));
}

/// The render logs its session load as session 1 of the Session branch.
#[test]
fn render_logs_session_load() {
    let p = tmp("events.log");
    let _ = std::fs::remove_file(&p);
    let log = EventLog::open(&p);
    let w = tmp("logged.wav");
    let a = RenderArgs { session: patch("bayati.mq"), cycles: 1, rate: 8000, wav: w.to_string_lossy().into_owned(), onsets: None };
    run_render(&a, &log).unwrap();
    let t = std::fs::read_to_string(&p).unwrap();
    let labels: Vec<&str> = t.lines().map(|l| l.split("\"label\":\"").nth(1).unwrap().split('"').next().unwrap()).collect();
    assert_eq!(labels[0], "Session");
    assert_eq!(labels[1], "ReadOrWrite");
    assert_eq!(labels[2], "Done");
    assert!(labels[3..labels.len() - 1].iter().all(|l| *l == "Resync"));
    assert_eq!(*labels.last().unwrap(), "Loaded");
    // session 1; each Resync its own session 1.k (eventlog.md 1)
    for (i, l) in t.lines().enumerate() {
        if (3..labels.len() - 1).contains(&i) {
            assert!(l.contains(&format!("\"session\":\"1.{}\"", i - 2)), "{l}");
        } else {
            assert!(l.contains("\"session\":\"1\""), "{l}");
        }
    }
}
