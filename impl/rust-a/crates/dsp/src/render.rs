//! `--render` (`terminal.md` 1.1, 1.5; `services.md` 2; `signal-chain.md` 6.5; `synthesis.md`
//! 3.4, 9): the live chain offline at `--rate`, no input, the session loaded and every row sent
//! before the first frame, `R` and `E` at `s0`, 64-frame blocks until the frames of n cycles are
//! produced (at most 600 s), each frame written as the mono f32 `(L + R) * 0.5` in a 58-byte
//! IEEE-float WAV, and with `--onsets` the onset record.

use std::fs::File;
use std::io::{BufWriter, Write};

use maqam_core::cycle::{cycle_frames, render_frame_count, RENDER_BLOCK};
use maqam_core::eventlog::EventLog;
use maqam_core::os_error_text;
use maqam_core::sequencer::PlaybackShared;

use crate::engine::Engine;
use crate::hook::{get, load_session, load_session_text, parse_pairs, positive_int, rate, LoadedSession};
use crate::shared::EngineShared;
use crate::voice::Onset;

/// The usage line (`terminal.md` 1.5).
pub const RENDER_USAGE: &str = "usage: maqam-live --render <session.mq> --cycles <n> --rate <hz> --wav <out.wav> [--onsets <path>]";

/// Parsed `--render` arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderArgs {
    pub session: String,
    pub cycles: u64,
    pub rate: u32,
    pub wav: String,
    pub onsets: Option<String>,
}

/// Parse the arguments after `--render`; `None` is a usage error.
pub fn parse_render_args(args: &[String]) -> Option<RenderArgs> {
    let (session, pairs) = parse_pairs(args, &["--cycles", "--rate", "--wav", "--onsets"])?;
    let cycles = positive_int(get(&pairs, "--cycles")?)?;
    let rate = rate(get(&pairs, "--rate")?)?;
    let wav = get(&pairs, "--wav")?.to_string();
    if wav.is_empty() {
        return None;
    }
    let onsets = match get(&pairs, "--onsets") {
        Some("") => return None,
        Some(p) => Some(p.to_string()),
        None => None,
    };
    Some(RenderArgs { session, cycles, rate, wav, onsets })
}

/// The 58-byte header of the render's WAV (`services.md` 2.3 step 4).
pub fn wav_header(rate: u32, frames: u64) -> [u8; 58] {
    let d = (frames.saturating_mul(4)).min(u32::MAX as u64 - 50) as u32;
    let mut h = [0u8; 58];
    let mut w = 0;
    let mut put = |b: &[u8]| {
        h[w..w + b.len()].copy_from_slice(b);
        w += b.len();
    };
    put(b"RIFF");
    put(&(50 + d).to_le_bytes());
    put(b"WAVE");
    put(b"fmt ");
    put(&18u32.to_le_bytes());
    put(&3u16.to_le_bytes());
    put(&1u16.to_le_bytes());
    put(&rate.to_le_bytes());
    put(&(rate.wrapping_mul(4)).to_le_bytes());
    put(&4u16.to_le_bytes());
    put(&32u16.to_le_bytes());
    put(&0u16.to_le_bytes());
    put(b"fact");
    put(&4u32.to_le_bytes());
    put(&(frames.min(u32::MAX as u64) as u32).to_le_bytes());
    put(b"data");
    put(&d.to_le_bytes());
    h
}

/// The number of frames a render of `cycles` cycles writes for a loaded session.
pub fn frames_for(session: &LoadedSession, cycles: u64, rate: u32) -> u64 {
    let (lc, _) = cycle_frames(&session.app.timeline.rows, rate as f64);
    render_frame_count(cycles, lc, rate)
}

/// Run the render of a loaded session, handing each block's samples and onset lines to the
/// sinks. Returns the frames written.
pub fn render_loaded(
    session: LoadedSession,
    cycles: u64,
    rate: u32,
    with_onsets: bool,
    samples: &mut dyn FnMut(&[f32]) -> Result<(), String>,
    onsets: &mut dyn FnMut(&Onset) -> Result<(), String>,
) -> Result<u64, String> {
    let frames = frames_for(&session, cycles, rate);
    let mut engine = Engine::new(rate, None, PlaybackShared::new(), EngineShared::new());
    if with_onsets {
        engine.enable_onsets();
    }
    for cmd in session.audio {
        engine.apply(cmd);
    }
    engine.reseed();
    let block = RENDER_BLOCK as usize;
    let mut buf = vec![0.0f32; block];
    let mut written = 0u64;
    let mut err: Option<String> = None;
    while written < frames {
        let start = written;
        engine.process_mono(&mut buf);
        let n = ((frames - written) as usize).min(block);
        samples(&buf[..n])?;
        written += n as u64;
        engine.drain_onsets(&mut |o| {
            if err.is_none() && o.frame >= start && o.frame < start + n as u64 {
                if let Err(e) = onsets(o) {
                    err = Some(e);
                }
            }
        });
        if let Some(e) = err.take() {
            return Err(e);
        }
    }
    Ok(frames)
}

/// Render a session text into memory: (mono samples, onset lines). For tests and tools.
pub fn render_text(text: &str, cycles: u64, rate: u32) -> Result<(Vec<f32>, Vec<String>), String> {
    let s = load_session_text("session.mq", text, &EventLog::disabled())?;
    let mut out = Vec::new();
    let mut lines = Vec::new();
    render_loaded(
        s,
        cycles,
        rate,
        true,
        &mut |b| {
            out.extend_from_slice(b);
            Ok(())
        },
        &mut |o| {
            lines.push(o.line());
            Ok(())
        },
    )?;
    Ok((out, lines))
}

/// The whole `--render` hook: `args` are the arguments after `--render`. Writes the messages of
/// `terminal.md` 1.5 to stderr and returns the exit status (0, 1 or 2).
pub fn render_main(args: &[String], log: &EventLog) -> i32 {
    let Some(a) = parse_render_args(args) else {
        eprintln!("{}", RENDER_USAGE);
        return 2;
    };
    match run_render(&a, log) {
        Ok(_) => 0,
        Err(msg) => {
            eprintln!("{}", msg);
            1
        }
    }
}

/// [`render_main`] with the event log taken from `MAQAM_EVENT_LOG`.
pub fn render_main_env(args: &[String]) -> i32 {
    let log = EventLog::from_env_value(std::env::var("MAQAM_EVENT_LOG").ok());
    render_main(args, &log)
}

/// Run a parsed render: load, create the files, render, write. Returns the frames written.
pub fn run_render(a: &RenderArgs, log: &EventLog) -> Result<u64, String> {
    let session = load_session(&a.session, log)?;
    let frames = frames_for(&session, a.cycles, a.rate);
    let werr = |p: &str, e: std::io::Error| format!("maqam-live: could not write {}: {}", p, os_error_text(&e));
    let wav = File::create(&a.wav).map_err(|e| werr(&a.wav, e))?;
    let mut wav = BufWriter::with_capacity(1 << 16, wav);
    let mut ons = match &a.onsets {
        Some(p) => Some(BufWriter::new(File::create(p).map_err(|e| werr(p, e))?)),
        None => None,
    };
    wav.write_all(&wav_header(a.rate, frames)).map_err(|e| werr(&a.wav, e))?;
    let wav_path = a.wav.clone();
    let ons_path = a.onsets.clone().unwrap_or_default();
    let mut bytes = Vec::with_capacity(4 * RENDER_BLOCK as usize);
    render_loaded(
        session,
        a.cycles,
        a.rate,
        ons.is_some(),
        &mut |b| {
            bytes.clear();
            for s in b {
                bytes.extend_from_slice(&s.to_le_bytes());
            }
            wav.write_all(&bytes).map_err(|e| werr(&wav_path, e))
        },
        &mut |o| match ons.as_mut() {
            Some(w) => w.write_all(o.line().as_bytes()).map_err(|e| werr(&ons_path, e)),
            None => Ok(()),
        },
    )?;
    wav.flush().map_err(|e| werr(&a.wav, e))?;
    if let Some(mut w) = ons {
        w.flush().map_err(|e| werr(&ons_path, e))?;
    }
    Ok(frames)
}
