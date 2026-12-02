//! `--bench` (`terminal.md` 1.2, 1.5; `signal-chain.md` 6.5, 6.6; registry markdown
//! `comparison`; protocol `AudioPeriod`): the live path against a null device that is the clock.
//! Block k is released at `t0 + k * frames / rate`; the timed thread (real-time scheduling and
//! locked memory where allowed) sleeps until each release, renders the block and hands it over;
//! each block is timed from its release to its hand-over. Input: the 82.4069 Hz sine at 0.5,
//! through the `--nam` capture when given; `sym on` and `reverb on` run once as typed commands
//! after the load. Prints one JSON line; with `--period-log` writes the AudioPeriod stream after
//! the run.

use std::fs::File;
use std::io::{BufWriter, Write};

use maqam_core::app::NullHost;
use maqam_core::eventlog::EventLog;
use maqam_core::os_error_text;
use maqam_core::sequencer::PlaybackShared;

use crate::engine::{Engine, InputSource, CHUNK};
use crate::hook::{decimal, get, load_session, load_session_text, parse_pairs, positive_int, rate, LoadedSession};
use crate::nam::build_capture;
use crate::rt::{lock_memory, now_ns, request_realtime, sleep_until, unlock_memory, Realtime};
use crate::shared::EngineShared;

/// The usage line (`terminal.md` 1.5), with `--frames 64 --rate 48000` written literally.
pub const BENCH_USAGE: &str =
    "usage: maqam-live --bench <session.mq> --seconds <s> --frames 64 --rate 48000 [--nam <capture.nam>] [--period-log <path>]";

/// Parsed `--bench` arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct BenchArgs {
    pub session: String,
    pub seconds: f64,
    pub frames: u32,
    pub rate: u32,
    pub nam: Option<String>,
    pub period_log: Option<String>,
}

/// Parse the arguments after `--bench`; `None` is a usage error.
pub fn parse_bench_args(args: &[String]) -> Option<BenchArgs> {
    let (session, pairs) = parse_pairs(args, &["--seconds", "--frames", "--rate", "--nam", "--period-log"])?;
    let seconds = decimal(get(&pairs, "--seconds")?)?;
    if !(seconds > 0.0 && seconds <= 600.0) {
        return None;
    }
    let frames = positive_int(get(&pairs, "--frames")?)?;
    // terminal.md 1.2: more than 1048576 frames per block is a usage error.
    if frames > 1 << 20 {
        return None;
    }
    let rate = rate(get(&pairs, "--rate")?)?;
    let opt = |f: &str| -> Option<Option<String>> {
        match get(&pairs, f) {
            Some("") => None,
            Some(p) => Some(Some(p.to_string())),
            None => Some(None),
        }
    };
    Some(BenchArgs { session, seconds, frames: frames as u32, rate, nam: opt("--nam")?, period_log: opt("--period-log")? })
}

/// The bench's JSON line (registry markdown `comparison`).
#[derive(Clone, Debug, PartialEq)]
pub struct BenchReport {
    pub frames: u32,
    pub rate: u32,
    pub callbacks: u64,
    pub deadline_misses: u64,
    pub callback_p50_us: f64,
    pub callback_p99_us: f64,
    pub callback_max_us: f64,
    pub release_late_max_us: f64,
    pub slack_min_us: f64,
    pub realtime: Realtime,
    pub memory_locked: bool,
}

impl BenchReport {
    /// One JSON object (no newline); times in microseconds with one decimal.
    // terminal.md 1.2: counts are JSON integers, times `{:.1}` microseconds, percentiles by
    // nearest rank.
    pub fn json(&self) -> String {
        format!(
            "{{\"frames\":{},\"rate\":{},\"callbacks\":{},\"deadline_misses\":{},\"callback_p50_us\":{:.1},\"callback_p99_us\":{:.1},\"callback_max_us\":{:.1},\"release_late_max_us\":{:.1},\"slack_min_us\":{:.1},\"realtime\":\"{}\",\"memory_locked\":{}}}",
            self.frames,
            self.rate,
            self.callbacks,
            self.deadline_misses,
            self.callback_p50_us,
            self.callback_p99_us,
            self.callback_max_us,
            self.release_late_max_us,
            self.slack_min_us,
            self.realtime.name(),
            self.memory_locked
        )
    }
}

/// The timestamps of one run: release, start and hand-over of every block (monotonic ns).
pub struct BenchRun {
    pub frames: u32,
    pub rate: u32,
    pub releases: Vec<u64>,
    pub starts: Vec<u64>,
    pub handovers: Vec<u64>,
    pub realtime: Realtime,
    pub memory_locked: bool,
}

/// One line of the AudioPeriod stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeriodEvent {
    pub ts: u64,
    pub block: u64,
    /// 0 Pull, 1 Block, 2 Played, 3 Skipped.
    pub kind: u8,
    pub cause: Option<u64>,
}

impl PeriodEvent {
    pub fn line(&self) -> String {
        let (from, to, label) = match self.kind {
            0 => ("Device", "Audio", "Pull"),
            1 => ("Audio", "Device", "Block"),
            2 => ("Device", "Audio", "Played"),
            _ => ("Device", "Audio", "Skipped"),
        };
        match self.cause {
            Some(c) => format!(
                "{{\"ts\":\"{}\",\"session\":\"{}\",\"from\":\"{}\",\"to\":\"{}\",\"label\":\"{}\",\"cause\":\"{}\"}}\n",
                self.ts, self.block, from, to, label, c
            ),
            None => format!(
                "{{\"ts\":\"{}\",\"session\":\"{}\",\"from\":\"{}\",\"to\":\"{}\",\"label\":\"{}\"}}\n",
                self.ts, self.block, from, to, label
            ),
        }
    }
}

/// Whether a block handed over `dt_ns` after its release is on time:
/// `dt * rate <= frames * 10^9` in integers.
#[inline]
pub fn on_time(dt_ns: u64, frames: u32, rate: u32) -> bool {
    (dt_ns as u128) * (rate as u128) <= (frames as u128) * 1_000_000_000
}

impl BenchRun {
    /// The AudioPeriod stream: one session per block (named by its index from 0), Pull at the
    /// release, Block at the hand-over, Played or Skipped one nanosecond later; lines in time
    /// order with `ts` strictly increasing (sessions interleave only around a late block): a `ts`
    /// not greater than the previous line's takes the previous `ts` + 1, ties keep the earlier
    /// block's line first, and the verdict comes from the `ts` as written (`terminal.md` 1.2).
    pub fn period_events(&self) -> Vec<PeriodEvent> {
        let n = self.releases.len();
        let mut ev: Vec<(u64, u8, u64)> = Vec::with_capacity(3 * n);
        for k in 0..n {
            ev.push((self.releases[k], 0, k as u64));
            ev.push((self.handovers[k], 1, k as u64));
            ev.push((self.handovers[k] + 1, 2, k as u64));
        }
        ev.sort_by(|a, b| (a.0, a.2, a.1).cmp(&(b.0, b.2, b.1)));
        let mut last = 0u64;
        let mut pull = vec![0u64; n];
        let mut block = vec![0u64; n];
        let mut out = Vec::with_capacity(3 * n);
        for (ts, kind, k) in ev {
            let ts = if ts > last { ts } else { last + 1 };
            last = ts;
            let k_us = k as usize;
            match kind {
                0 => {
                    pull[k_us] = ts;
                    out.push(PeriodEvent { ts, block: k, kind: 0, cause: None });
                }
                1 => {
                    block[k_us] = ts;
                    out.push(PeriodEvent { ts, block: k, kind: 1, cause: Some(pull[k_us]) });
                }
                _ => {
                    let played = on_time(block[k_us].saturating_sub(pull[k_us]), self.frames, self.rate);
                    out.push(PeriodEvent { ts, block: k, kind: if played { 2 } else { 3 }, cause: Some(block[k_us]) });
                }
            }
        }
        out
    }

    /// The JSON report.
    pub fn report(&self) -> BenchReport {
        let n = self.releases.len();
        let period_us = self.frames as f64 * 1e6 / self.rate as f64;
        let mut times: Vec<u64> = (0..n).map(|k| self.handovers[k].saturating_sub(self.releases[k])).collect();
        let misses = times.iter().filter(|&&t| !on_time(t, self.frames, self.rate)).count() as u64;
        let late = (0..n).map(|k| self.starts[k].saturating_sub(self.releases[k])).max().unwrap_or(0);
        times.sort_unstable();
        let pct = |p: f64| -> f64 {
            if times.is_empty() {
                return 0.0;
            }
            let rank = ((p * n as f64).ceil() as usize).clamp(1, n);
            times[rank - 1] as f64 / 1000.0
        };
        let max = times.last().copied().unwrap_or(0) as f64 / 1000.0;
        BenchReport {
            frames: self.frames,
            rate: self.rate,
            callbacks: n as u64,
            deadline_misses: misses,
            callback_p50_us: pct(0.50),
            callback_p99_us: pct(0.99),
            callback_max_us: max,
            release_late_max_us: late as f64 / 1000.0,
            slack_min_us: period_us - max,
            realtime: self.realtime,
            memory_locked: self.memory_locked,
        }
    }
}

/// Number of blocks for `seconds` at `rate` with `frames` per block (`terminal.md` 1.2):
/// `max(1, ceil((seconds * rate) / frames))` in binary64.
pub fn callbacks_for(seconds: f64, frames: u32, rate: u32) -> u64 {
    ((seconds * rate as f64 / frames as f64).ceil() as u64).max(1)
}

/// The engine of a bench, set up before the first block: the session's load commands, the NAM
/// capture (enabled, gain 1, route both), then the lines `sym on` and `reverb on` as typed, and
/// the sine input.
pub fn bench_engine(mut session: LoadedSession, rate: u32, nam: Option<maqam_core::audio::NamModelBox>) -> Engine {
    let mut engine = Engine::new(rate, None, PlaybackShared::new(), EngineShared::new());
    for cmd in session.audio.drain(..) {
        engine.apply(cmd);
    }
    if let Some(m) = nam {
        engine.apply(maqam_core::audio::AudioCmd::SetNamModel(m));
    }
    for line in ["sym on", "reverb on"] {
        for out in session.app.execute_line(line, &mut NullHost) {
            for cmd in out.audio {
                engine.apply(cmd);
            }
        }
    }
    engine.set_input(InputSource::Sine { n: 0 });
    engine
}

/// Run the timed loop on its own thread: `callbacks` blocks of `frames` frames.
pub fn run_timed(engine: Engine, frames: u32, rate: u32, callbacks: u64, lock: bool) -> (BenchRun, Engine) {
    let n = callbacks as usize;
    let mut releases = vec![0u64; n];
    let mut starts = vec![0u64; n];
    let mut handovers = vec![0u64; n];
    let mut out = vec![0.0f32; frames as usize * 2];
    let h = std::thread::Builder::new()
        .name("maqam-bench".into())
        .spawn(move || {
            let mut engine = engine;
            let realtime = request_realtime();
            let locked = lock && lock_memory();
            // touch everything once more after locking (no page faults inside the loop)
            releases.iter_mut().for_each(|v| *v = 0);
            starts.iter_mut().for_each(|v| *v = 0);
            handovers.iter_mut().for_each(|v| *v = 0);
            out.iter_mut().for_each(|v| *v = 0.0);
            let t0 = now_ns() + 2_000_000;
            for k in 0..n {
                let release = t0 + ((k as u128 * frames as u128 * 1_000_000_000) / rate as u128) as u64;
                sleep_until(release);
                let start = now_ns();
                engine.process(&mut out, 2, None);
                let hand = now_ns();
                releases[k] = release;
                starts[k] = start;
                handovers[k] = hand;
            }
            std::hint::black_box(&out);
            if locked {
                unlock_memory();
            }
            (BenchRun { frames, rate, releases, starts, handovers, realtime, memory_locked: locked }, engine)
        })
        .expect("bench thread");
    h.join().expect("bench thread panicked")
}

/// The whole `--bench` hook: `args` are the arguments after `--bench`. Prints the JSON line on
/// stdout, messages on stderr; returns the exit status.
pub fn bench_main(args: &[String], log: &EventLog) -> i32 {
    let Some(a) = parse_bench_args(args) else {
        eprintln!("{}", BENCH_USAGE);
        return 2;
    };
    match run_bench(&a, log) {
        Ok(report) => {
            println!("{}", report.json());
            0
        }
        Err(msg) => {
            eprintln!("{}", msg);
            1
        }
    }
}

/// [`bench_main`] with the event log taken from `MAQAM_EVENT_LOG`.
pub fn bench_main_env(args: &[String]) -> i32 {
    let log = EventLog::from_env_value(std::env::var("MAQAM_EVENT_LOG").ok());
    bench_main(args, &log)
}

/// Load a `.nam` capture for the bench.
pub fn load_nam(path: &str) -> Result<maqam_core::audio::NamModelBox, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("maqam-live: could not read {}: {}", path, os_error_text(&e)))?;
    build_capture(&bytes, CHUNK).map_err(|e| format!("maqam-live: could not load {}: {}", path, e))
}

/// Run a parsed bench; the period log (if any) is written after the run.
pub fn run_bench(a: &BenchArgs, log: &EventLog) -> Result<BenchReport, String> {
    let session = load_session(&a.session, log)?;
    let nam = match &a.nam {
        Some(p) => Some(load_nam(p)?),
        None => None,
    };
    let mut plog = match &a.period_log {
        Some(p) => Some(BufWriter::new(File::create(p).map_err(|e| format!("maqam-live: cannot write {}: {}", p, os_error_text(&e)))?)),
        None => None,
    };
    let engine = bench_engine(session, a.rate, nam);
    let callbacks = callbacks_for(a.seconds, a.frames, a.rate);
    let (run, engine) = run_timed(engine, a.frames, a.rate, callbacks, true);
    drop(engine);
    if let (Some(w), Some(p)) = (plog.as_mut(), &a.period_log) {
        let werr = |e: std::io::Error| format!("maqam-live: cannot write {}: {}", p, os_error_text(&e));
        for e in run.period_events() {
            w.write_all(e.line().as_bytes()).map_err(werr)?;
        }
        w.flush().map_err(werr)?;
    }
    Ok(run.report())
}

/// A bench from a session text (tests): returns the report and the run.
pub fn bench_text(text: &str, seconds: f64, frames: u32, rate: u32, nam: Option<maqam_core::audio::NamModelBox>) -> Result<(BenchReport, BenchRun), String> {
    let session = load_session_text("session.mq", text, &EventLog::disabled())?;
    let engine = bench_engine(session, rate, nam);
    let (run, _engine) = run_timed(engine, frames, rate, callbacks_for(seconds, frames, rate), true);
    Ok((run.report(), run))
}
