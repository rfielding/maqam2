//! `--bench` (`signal-chain.md` 6.5, 6.6, C37, C38; registry markdown `comparison`; protocol
//! `AudioPeriod`): the setup, the period log, and timed runs of `patches/default.mq` (and briefly
//! every patch) at 64 frames / 48 kHz, with and without the shared bench capture
//! `patches/bench-a2.nam` (`nam.md` 6.12). Every run asserts `deadline_misses == 0` and prints its
//! JSON line (`cargo test --release -- --nocapture`).

use std::sync::Mutex;

use maqam_core::eventlog::EventLog;
use maqam_dsp::bench::{bench_engine, bench_text, callbacks_for, load_nam, parse_bench_args, run_bench, BenchArgs, BENCH_USAGE};
use maqam_dsp::hook::load_session_text;
use maqam_dsp::rt::Realtime;

/// Timed runs one at a time (they measure the machine).
static TIMED: Mutex<()> = Mutex::new(());

fn patch(name: &str) -> String {
    format!("{}/../../../../patches/{}", env!("CARGO_MANIFEST_DIR"), name)
}

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("maqam-dsp-bench-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

/// The bench capture shared by every implementation (`nam.md` 6.12): `patches/bench-a2.nam`.
fn capture_path() -> std::path::PathBuf {
    std::path::PathBuf::from(patch("bench-a2.nam"))
}

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

#[test]
fn bench_arguments() {
    assert!(BENCH_USAGE.contains("--frames 64 --rate 48000"));
    let ok = parse_bench_args(&args(&["s.mq", "--seconds", "2.5", "--frames", "64", "--rate", "48000"])).unwrap();
    assert_eq!((ok.seconds, ok.frames, ok.rate, ok.nam.clone(), ok.period_log.clone()), (2.5, 64, 48000, None, None));
    for bad in [
        vec!["s.mq", "--seconds", "0", "--frames", "64", "--rate", "48000"],
        vec!["s.mq", "--seconds", "600.5", "--frames", "64", "--rate", "48000"],
        vec!["s.mq", "--seconds", "1", "--frames", "0", "--rate", "48000"],
        vec!["s.mq", "--seconds", "1", "--rate", "48000"],
        vec!["s.mq", "--seconds", "1", "--frames", "64", "--rate", "48000", "--nam"],
        vec!["s.mq", "--seconds", "1", "--frames", "64", "--rate", "48000", "--wav", "x"],
        vec!["s.mq", "--seconds", "x", "--frames", "64", "--rate", "48000"],
    ] {
        assert!(parse_bench_args(&args(&bad)).is_none(), "{bad:?}");
        assert_eq!(maqam_dsp::bench::bench_main(&args(&bad), &EventLog::disabled()), 2);
    }
    assert!(parse_bench_args(&args(&["s.mq", "--seconds", "600", "--frames", "64", "--rate", "48000"])).is_some());
    assert_eq!(callbacks_for(60.0, 64, 48000), 45000);
    assert_eq!(callbacks_for(0.001, 64, 48000), 1);
    let e = load_nam("/nonexistent/x.nam").err().unwrap();
    assert_eq!(e, "maqam-live: could not read /nonexistent/x.nam: No such file or directory");
    let bad = tmp("bad.nam");
    std::fs::write(&bad, "{}").unwrap();
    let e = load_nam(bad.to_str().unwrap()).err().unwrap();
    assert!(e.starts_with(&format!("maqam-live: could not load {}: ", bad.display())), "{e}");
}

/// C37: the bench setup. The strings and the reverb are on at the first frame (their rows follow
/// the session's), NAM is on with `--nam`.
#[test]
fn signal_chain_c37_bench_setup() {
    let text = std::fs::read_to_string(patch("default.mq")).unwrap();
    let s = load_session_text("default.mq", &text, &EventLog::disabled()).unwrap();
    let n_rows = s.app.timeline.rows.len();
    let nam = load_nam(capture_path().to_str().unwrap()).unwrap();
    let e = bench_engine(s, 48000, Some(nam));
    assert!(e.sym().master);
    assert!(e.fx_settings().is_on(maqam_core::settings::Effect::Reverb));
    assert_eq!(e.shared().nam_status(), 1);
    assert!(e.shared().nam_active());
    assert_eq!(e.sequencer().rows().len(), n_rows + 2);
    assert!(e.has_input_device());
    // nam.md 6.12: on the bench sine the capture's output peaks near 0.1
    let mut m = load_nam(capture_path().to_str().unwrap()).unwrap();
    let x: Vec<f32> = (0..48000).map(|n| (0.5 * (2.0 * std::f64::consts::PI * 82.4069 * n as f64 / 48000.0).sin()) as f32).collect();
    let mut y = vec![0.0f32; x.len()];
    for (xi, yi) in x.chunks(64).zip(y.chunks_mut(64)) {
        m.process(xi, yi);
    }
    let peak = y.iter().fold(0.0f32, |a, v| a.max(v.abs()));
    assert!(peak > 0.03 && peak < 0.3, "peak {peak}");
}

fn timed(session: &str, seconds: f64, nam: bool) -> maqam_dsp::bench::BenchReport {
    let _g = TIMED.lock().unwrap_or_else(|e| e.into_inner());
    let text = std::fs::read_to_string(patch(session)).unwrap();
    let model = if nam { Some(load_nam(capture_path().to_str().unwrap()).unwrap()) } else { None };
    let (report, run) = bench_text(&text, seconds, 64, 48000, model).unwrap();
    println!("{} {} nam={}: {}", session, seconds, nam, report.json());
    assert_eq!(report.callbacks, callbacks_for(seconds, 64, 48000));
    assert_eq!(run.releases.len() as u64, report.callbacks);
    report
}

/// C38 for default.mq (a few seconds): no missed deadline without NAM.
#[test]
fn bench_default_without_nam() {
    let r = timed("default.mq", 4.0, false);
    assert_eq!(r.deadline_misses, 0, "{}", r.json());
    assert!(r.callback_max_us < 1333.3);
}

/// C38 for default.mq (a few seconds): no missed deadline with `patches/bench-a2.nam`.
#[test]
fn bench_default_with_bench_a2_nam() {
    let r = timed("default.mq", 4.0, true);
    assert_eq!(r.deadline_misses, 0, "{}", r.json());
    assert!(r.slack_min_us > 0.0);
    if r.realtime == Realtime::None {
        println!("note: no real-time scheduling on this machine");
    }
}

/// C38 briefly for every session in `patches/`, with `patches/bench-a2.nam`.
#[test]
fn signal_chain_c38_every_patch_briefly() {
    let mut names: Vec<String> = std::fs::read_dir(format!("{}/../../../../patches", env!("CARGO_MANIFEST_DIR")))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .filter(|n| n.ends_with(".mq"))
        .collect();
    names.sort();
    for n in names {
        let r = timed(&n, 1.0, true);
        assert_eq!(r.deadline_misses, 0, "{n}: {}", r.json());
    }
}

/// The hook end to end with `--period-log`: the AudioPeriod stream after the run.
#[test]
fn bench_period_log() {
    let _g = TIMED.lock().unwrap_or_else(|e| e.into_inner());
    let plog = tmp("period.log");
    let a = BenchArgs {
        session: patch("bayati.mq"),
        seconds: 0.5,
        frames: 64,
        rate: 48000,
        nam: Some(capture_path().to_string_lossy().into_owned()),
        period_log: Some(plog.to_string_lossy().into_owned()),
    };
    let r = run_bench(&a, &EventLog::disabled()).unwrap();
    assert_eq!(r.deadline_misses, 0, "{}", r.json());
    let t = std::fs::read_to_string(&plog).unwrap();
    let lines: Vec<&str> = t.lines().collect();
    assert_eq!(lines.len() as u64, 3 * r.callbacks);
    let mut last = 0u64;
    let mut played = 0;
    for (i, l) in lines.iter().enumerate() {
        let ts: u64 = l.strip_prefix("{\"ts\":\"").unwrap().split('"').next().unwrap().parse().unwrap();
        assert!(ts > last, "ts strictly increasing");
        last = ts;
        let k = i / 3;
        assert!(l.contains(&format!("\"session\":\"{}\"", k)), "{l}");
        match i % 3 {
            0 => assert!(l.ends_with("\"from\":\"Device\",\"to\":\"Audio\",\"label\":\"Pull\"}"), "{l}"),
            1 => assert!(l.contains("\"from\":\"Audio\",\"to\":\"Device\",\"label\":\"Block\",\"cause\":"), "{l}"),
            _ => {
                assert!(l.contains("\"label\":\"Played\"") || l.contains("\"label\":\"Skipped\""), "{l}");
                played += l.contains("Played") as u64;
            }
        }
    }
    assert_eq!(played, r.callbacks - r.deadline_misses);
    let bad = BenchArgs { period_log: Some("/nonexistent-dir/p.log".to_string()), seconds: 0.01, ..a };
    let e = run_bench(&bad, &EventLog::disabled()).unwrap_err();
    assert!(e.starts_with("maqam-live: cannot write /nonexistent-dir/p.log: "), "{e}");
}

/// C38 in full: every session for 60 s with the capture and the period log (about 20 minutes).
/// `cargo test -p maqam-dsp --release --test bench -- --ignored --nocapture`.
#[test]
#[ignore]
fn signal_chain_c38_full() {
    let mut names: Vec<String> = std::fs::read_dir(format!("{}/../../../../patches", env!("CARGO_MANIFEST_DIR")))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .filter(|n| n.ends_with(".mq"))
        .collect();
    names.sort();
    for n in names {
        let _g = TIMED.lock().unwrap_or_else(|e| e.into_inner());
        let plog = tmp(&format!("{n}.period.log"));
        let a = BenchArgs {
            session: patch(&n),
            seconds: 60.0,
            frames: 64,
            rate: 48000,
            nam: Some(capture_path().to_string_lossy().into_owned()),
            period_log: Some(plog.to_string_lossy().into_owned()),
        };
        let r = run_bench(&a, &EventLog::disabled()).unwrap();
        println!("{n}: {}", r.json());
        assert_eq!(r.deadline_misses, 0, "{n}");
        assert!(!std::fs::read_to_string(&plog).unwrap().contains("Skipped"));
    }
}

/// `terminal.md` 1.2 period log: lines in time order; a `ts` not greater than the previous one
/// takes the previous + 1, ties keep the earlier block's line first, and the verdict comes from
/// the `ts` as written.
#[test]
fn period_log_order_ties_and_verdict() {
    use maqam_dsp::bench::BenchRun;
    // 64 frames at 48 kHz: P = 1333333.3 ns. Block 0 is late and handed over at the same
    // nanosecond as block 1: block 0's line comes first and block 1's is bumped by 1 ns.
    let run = BenchRun {
        frames: 64,
        rate: 48000,
        releases: vec![1_000_000, 2_333_333],
        starts: vec![1_000_000, 2_333_333],
        handovers: vec![2_400_000, 2_400_000],
        realtime: Realtime::None,
        memory_locked: false,
    };
    let ev: Vec<(u64, u64, u8)> = run.period_events().iter().map(|e| (e.ts, e.block, e.kind)).collect();
    assert_eq!(
        ev,
        vec![
            (1_000_000, 0, 0),
            (2_333_333, 1, 0),
            (2_400_000, 0, 1),
            (2_400_001, 1, 1),
            (2_400_002, 0, 3), // 1400000 ns > P: Skipped
            (2_400_003, 1, 2), // 2400001 - 2333333 ns <= P: Played
        ]
    );
    // block 0's hand-over ties with block 1's release: block 0's Block comes first
    let run = BenchRun { releases: vec![1_000_000, 2_333_333], handovers: vec![2_333_333, 2_400_000], ..run };
    let ev: Vec<(u64, u64, u8)> = run.period_events().iter().map(|e| (e.ts, e.block, e.kind)).take(4).collect();
    assert_eq!(ev, vec![(1_000_000, 0, 0), (2_333_333, 0, 1), (2_333_334, 1, 0), (2_333_335, 0, 2)]);
}
