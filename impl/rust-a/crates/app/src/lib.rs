//! # maqam-live (impl/rust-a)
//!
//! The binary of maqam2's first implementation: the command line, the App (owner of the
//! timeline, dispatcher of every part, holder of the workers and the event log), the live audio
//! device, the terminal UI and command mode. Written from `spec/` alone (clean room); every
//! place the specification had to be interpreted is marked `// SPEC-GAP:` in the source.
//!
//! ## Running impl/rust-a
//!
//! From `impl/rust-a` (Rust 1.85 per `rust-toolchain.toml`, ALSA development files installed):
//!
//! - `make build` builds `target/release/maqam-live`; `make check` builds and runs every
//!   workspace test (release).
//! - `make run` (or `target/release/maqam-live`) opens the TUI on the default ALSA device; type
//!   phrases such as `d bayati 4444`, `?` for help, `q` or Ctrl-C to quit. `--bufsize=<frames>`
//!   sets the buffer size (default 64).
//! - Command mode: `target/release/maqam-live "load ../../patches/default.mq" -- m` runs the
//!   commands without the TUI and prints the result (here the recording's path; `m` needs
//!   `ffmpeg` on `PATH`).
//! - `make render SESSION=../../patches/default.mq CYCLES=1` writes `render.wav` and
//!   `render.onsets.jsonl`; `make bench SESSION=../../patches/default.mq
//!   NAM=../../patches/bench-a2.nam SECONDS=5` prints the bench JSON line.
//! - `MAQAM_EVENT_LOG=<path>` appends the event log; `MAQAM_GLOBALS_PATH`,
//!   `MAQAM_NAM_CACHE_DIR`, `MAQAM_OFFLINE` and the LLM keys are read as `terminal.md` 1.4 says.
//!
//! ## Modules
//!
//! - [`cli`]: `--bufsize=` extraction, mode selection, the split of command-mode arguments.
//! - [`app`]: [`app::App`] — startup state and globals, one interaction per part (event-log
//!   lines in protocol order, audio commands through [`app::AudioOut`]: never blocking, the
//!   pending queue retried every tick and after each part, a NAM model held back until the one
//!   it replaces came home), worker results applied and logged with their causes, keys,
//!   history and Tab completion, the `nam latency` timeout, and the Quit interaction. Every OS
//!   error text it shows is built with `maqam_core::os_error_text` (`commands.md` 1.1).
//! - [`screen`]: every cell of the TUI into a [`screen::Frame`] (layout, boxes, header, rows,
//!   lanes, command box, response box or status line, progress line, overlays).
//! - [`text`]: cell widths, padding and word wrapping. [`keys`]: byte-to-key decoding.
//! - [`term`]: raw mode, alternate screen, frame output, restoration on every exit path.
//! - [`tui`]: startup order and the UI loop. [`cmdmode`]: command mode.
//!
//! ## Traceability
//!
//! Registry (`spec/Requirements.lean`):
//! - *Every implementation logs the same protocol*, *The event log carries only declared
//!   fields*: `app::App::after_part` (core's `EventLog::log_part`, the Prompt lines, `Render`,
//!   `Download`), `app::App::on_event` (worker lines with their causes), `App::quit_interaction`
//!   — tests `tests/eventlog.rs` `eventlog_t1` … `eventlog_t7` (`t7` also checks the Prompt
//!   branch's failure lines), `record_branch_success_and_failure`, `quit_from_q_is_logged_once`;
//!   the TUI's Quit in `tests/tui_pty.rs`.
//! - *A rejected command changes nothing*, *Timeline first, audio second*: core's dispatcher;
//!   here the order log → send (`after_part`) — `eventlog_t2`.
//! - *The audio callback never blocks* (App side): `app::AudioOut` (non-blocking send, pending
//!   queue, `pump` each tick and after each part; `timeline.md` 5.7).
//! - *A buffer skip is never silent*: the header's `xrun:<n>` (`screen::meter_text`) — test
//!   `terminal_t4_header_with_underruns`.
//! - *A failed recording leaves no partial mp4*, *Possibly an external tool is missing*:
//!   services' recorder; here the result handling — test `services_t48_*`.
//! - *Renders are deterministic*, *Renders are comparable*: dsp's `--render`; here the dispatch —
//!   tests `services_t40`…`t42`, `timeline_t44`…`t46`, `timeline_t48`, `terminal_t28`,
//!   `terminal_t29`.
//! - *No input crashes the app*: `keys::decode` (every byte sequence), `text::wrap`, the
//!   clipping of `screen::Frame::put` — tests `keys::tests`, `terminal_t*`.
//! - *Tests do not reach out*: the tests run the binary with a cleared environment,
//!   `MAQAM_OFFLINE=1`, a temporary home, globals path, NAM cache and credentials file, a `PATH`
//!   without `ffmpeg` or `busctl` (a fake `ffmpeg` where a test needs one), and an ALSA
//!   configuration with no device (or a null output for the TUI under a pseudo-terminal), so no
//!   test depends on, or plays through, a sound card.
//! - Task `live_edit` (`App::submit_line`), `session_save_load` (Session branch), `record_mp4`,
//!   `llm_edit`, `nam_fetch` (worker results).
//!
//! Markdown sections: `behavior-terminal` §1 (`cli`, `lib::run`), §1.3 and `behavior-services`
//! §5 (`cmdmode`), §1.4-1.5 (`lib::run`, `tui::run`), §2.1-2.4 (`tui`, `term`, `app`), §3
//! (`screen`, `text`), §4 (`keys`, `app::App::key`, `UiState`), §4.5 (core's `complete`);
//! `behavior-eventlog` §1-4 (`app`); `behavior-timeline` §5.7 (`app::AudioOut`);
//! `behavior-nam` §7.1 (model hand-over rule), §7.3-7.4 (`App::nam_word`, `screen` progress),
//! §8 (Fetch lines); `behavior-commands` §2 (`App::submit_line`), §14 (help overlay);
//! `comparison` (the hooks dispatched to dsp).

pub mod app;
pub mod cli;
pub mod cmdmode;
pub mod keys;
pub mod screen;
pub mod term;
pub mod text;
pub mod tui;

use maqam_core::eventlog::EventLog;

/// Run `maqam-live` with its arguments (without the program name); returns the exit status.
pub fn run(args: &[String]) -> i32 {
    let a = cli::parse(args);
    for e in &a.errors {
        eprintln!("{}", e);
    }
    match a.mode {
        cli::Mode::Render(r) => {
            let log = EventLog::from_env_value(std::env::var("MAQAM_EVENT_LOG").ok());
            maqam_dsp::render::render_main(&r, &log)
        }
        cli::Mode::Bench(b) => {
            let log = EventLog::from_env_value(std::env::var("MAQAM_EVENT_LOG").ok());
            maqam_dsp::bench::bench_main(&b, &log)
        }
        cli::Mode::Command(c) => cmdmode::run(&c, a.bufsize),
        cli::Mode::Tui => tui::run(a.bufsize),
    }
}
