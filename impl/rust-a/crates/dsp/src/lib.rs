//! # maqam-dsp (impl/rust-a)
//!
//! The sound of maqam2: synthesis (`spec/behavior/synthesis.md`), the signal chain
//! (`spec/behavior/signal-chain.md`), the real-time audio engine, the live ALSA device, the
//! `--render` and `--bench` hooks (`terminal.md` 1.1, 1.2, 1.5; `services.md` 2) and the
//! recorder's own mix (`services.md` 1.4-1.5, `synthesis.md` 10). Written from `spec/` alone
//! (clean room); every place the specification had to be interpreted is marked `// SPEC-GAP:`.
//!
//! ## Public API for the other crates
//!
//! **Live audio (crate `app`).**
//! - [`device::open`]`(bufsize)` → [`device::OpenDevice`] or the error text (`"no audio output
//!   device"` when there is none). It prints `Requested buffer size: Fixed(<n>)` and the input
//!   warnings of `signal-chain.md` 5.2 on stderr; a missing input is no error (no input).
//!   [`device::OpenDevice::sample_rate`], [`device::OpenDevice::has_input`].
//! - [`engine::Engine::new`]`(rate, Some(receiver), playback, shared)`: `receiver` is core's
//!   [`maqam_core::channel::AudioReceiver`] (the App keeps the
//!   [`maqam_core::channel::AudioSender`] and calls `flush()` every tick, which also frees what
//!   the engine retires: rows and NAM models), `playback` the
//!   [`maqam_core::sequencer::PlaybackShared`] the UI reads, `shared` an
//!   [`shared::EngineShared`] (meters, latency, NAM active/status, underruns, latency-probe
//!   answer).
//! - [`device::OpenDevice::start`]`(engine)` → [`device::LiveAudio`] (`underruns()`, `shared()`,
//!   `realtime()`, `memory_locked()`, `is_running()`, `stop()` → the `audio error: <text>` cause
//!   if the stream died, already written to stderr; `blocks_written()`; dropping it stops the
//!   thread). The audio thread asks for SCHED_FIFO, else RealtimeKit, and locks memory, once,
//!   before its loop; the loop never runs without blocking or sleeping (bounded capture reads,
//!   [`device::Pacer`] for a device that never blocks, [`device::RunGuard`]). Device error texts
//!   are OS error texts (`maqam_core::errno_text`).
//! - NAM: [`nam::build_capture`]`(bytes, engine::CHUNK)` (or wrap a `maqam_nam::Model` in
//!   [`nam::NamCapture`]) gives the `NamModelBox` that `AudioCmd::SetNamModel` carries. Build it
//!   off the audio thread; the engine calls it once per chunk and hands the old one back.
//! - Published values: [`shared::EngineShared::meters`] (input L/R and NAM levels as
//!   `floor(min(peak, 4) * 1e6)`, latency in us, every `10 * sr` frames), `nam_active`,
//!   `nam_status` (0 none, 1 on, 5 bypass), `underruns`, `take_latency_answer` (`nam latency`:
//!   `Ok(ms)` or the error text `audio device timestamps use incompatible clocks`).
//!
//! **Hooks (crate `app`'s `main`).** `--render`: [`render::render_main`]`(args_after_flag,
//! &event_log)` (or [`render::render_main_env`]); `--bench`: [`bench::bench_main`] (or
//! [`bench::bench_main_env`]). Each returns the exit status (0, 1, 2), writes the messages of
//! `terminal.md` 1.5 on stderr, opens no device and no terminal; the bench prints its JSON line
//! on stdout. The event log gets only the session load (session 1, Session branch).
//!
//! **Recording (crate `services`).** [`recorder::render_with`]`(rows, cycles, progress,
//! yield_cpu)` / [`recorder::render`] → [`recorder::Recording`] (entries with start frames and bar
//! lengths, bar and tail frames, normalized interleaved `i16`, peak, gain; `wav_bytes()` /
//! `write_wav()` = `maqam-live.wav` of `services.md` 1.6); [`recorder::expand`] gives the
//! entries alone (subtitles, HUD). `None` when a cycle has no musical occurrence.
//!
//! **Building blocks** (tests, tools): [`voice`] (kinds, one sample, pool, `snap`, spawning,
//! onset lines), [`sym`] (the strings), [`ladder`], [`fx`] (flanger, chorus, ping-pong, reverb,
//! cabinet, the chain), [`input`] (the 16384-frame queue and its backlog trim), [`math`] (soft
//! clip, tanh, FTZ guard), [`rt`] (scheduling, `mlockall`, the monotonic clock),
//! [`render::render_text`], [`bench::bench_text`].
//!
//! ## Realization (comparable tier) and performance
//!
//! The reference algorithms are followed stage by stage in binary32 (voices in binary64 as
//! written), with these comparable realizations, each still meeting every reference value of the
//! documents within 1e-4 (all reference-sample tests are kept, none replaced):
//! - voices keep their phase in [0, 1) and take the kanun's `sin 2p`, `sin 3p` from one
//!   `sin_cos` ([`voice`]);
//! - `tanh` is `(1 - e)/(1 + e)` with `e = exp(-2|x|)` in binary64 ([`math::tanh32`]);
//! - the strings ([`sym`]): structure-of-arrays modes in a lane-parallel loop (the sum reordered
//!   in 8 partial sums), `mphase` advanced every frame as written, the drift and coefficients at
//!   a control rate of 32 frames counted from the engine's start (evaluated mid-interval, `pow`
//!   and `cos` expanded in binary64 around the undrifted terms), states below 1e-15 flushed, a
//!   partition at rest with no drive skipped;
//! - the cabinet convolution in 8 partial sums over a doubled history ([`fx::Cabinet`]);
//! - NAM once per chunk of at most [`engine::CHUNK`] frames (two passes per chunk, `nam.md` 7.2);
//! - flush-to-zero/denormals-are-zero on the audio thread around every block
//!   ([`math::FtzGuard`]); the reverb flushes explicitly as required.
//!
//! Bench (`patches/default.mq`, 64 frames at 48 kHz, input sine, strings and reverb on, rtkit,
//! memory locked, development machine under load from other builds): roughly 110-220 us p50 and
//! 300-420 us p99 per block, with or without `patches/bench-a2.nam`, maximum under 1 ms (wake-up
//! delay included), 0 deadline misses (`tests/bench.rs`). The engine alone costs about 0.85 us
//! per frame for that session (strings with ~260 modes about half of it).
//!
//! ## Traceability
//!
//! Registry (`spec/Requirements.lean`) properties and proofs:
//! - *The reverb tail follows its decay*, *The reverb is dense and wide*, proofs *The reverb
//!   never distorts or rings*, *never muddies the low end*, *never produces denormals*:
//!   [`fx::Reverb`] (the reference network: `g_i < 1`, Householder feedback, separate lines, two
//!   120 Hz high-passes, `flush`) — tests `fx::tests::signal_chain_c14_*` … `c17_*`, `c31_*` …
//!   `c35_*`.
//! - *Every block is on time*, proof *No missed audio deadline* (protocol `AudioPeriod`):
//!   [`bench`](mod@bench) (null-device clock, release grid, `deadline_misses`, the period log), [`engine`]
//!   (allocation-free, per-chunk NAM), [`sym`] (control-rate coefficients) — tests
//!   `tests/bench.rs` (`bench_default_without_nam`, `bench_default_with_bench_a2_nam`,
//!   `signal_chain_c38_every_patch_briefly`, `bench_period_log`; `signal_chain_c38_full`, ignored, is C38 as written: 60 s per session).
//! - *The audio thread never waits on the kernel*: [`rt`] (`SCHED_FIFO`, RealtimeKit,
//!   `mlockall`), [`device`] and [`bench`](mod@bench) (asked once before the loop) — the bench JSON's
//!   `realtime`/`memory_locked`, test `device::live_tests::live_device_runs_silence` (ignored:
//!   real device); the loop never spins (so RealtimeKit's `RLIMIT_RTTIME` is never reached) and a
//!   capture that always has data cannot hold it — tests `device::tests::*` (capture bound, pacer,
//!   run guard) and `tests/null_device.rs` (ALSA's null device: paced, stops at once).
//! - *The audio callback never blocks* (dsp part): [`engine`] (preallocated pool, scratch,
//!   strings, effects; try-receive; retire ring), [`input`] (lock-free queue) — test
//!   `tests/no_alloc.rs` `the_engine_never_allocates_or_frees` (counting allocator over loads,
//!   edits, toggles, retunes, model swaps, resets), `input::tests::concurrent`.
//! - *Renders are deterministic*, *Renders are comparable* (frame count, onset record):
//!   [`render`], [`engine`] (block-size independent), [`voice::Onset`] — tests `tests/render.rs`
//!   (`default_frames_determinism_onsets`, `db_hits_the_cap`, `cap_truncates_last_block`,
//!   `patch_onsets`), `engine::tests::synthesis_t35_*`, `synthesis_t36_*`.
//! - *No input crashes the app* (dsp part): [`hook`] (argument checks, rate bound), [`sym`]
//!   (fold guard), clamps everywhere — tests `tests/render.rs` `hook_arguments_and_messages`,
//!   `tests/bench.rs` `bench_arguments`.
//! - *Live input never lags behind a backlog*: [`input::InputConsumer::trim`], [`engine`] (trim
//!   before the commands), [`device`] (synchronous capture before each block) — test
//!   `input::tests::signal_chain_c25_backlog`.
//! - Recorder (dsp part of task `record_mp4`): [`recorder`] — tests `recorder::tests::*`.
//!
//! Markdown sections: `reverb` ([`fx::Reverb`]); `live-input` ([`engine`] 4.2/4.4,
//! [`fx::Cabinet`], [`input`], [`device`]); `comparison` ([`render`], [`bench`](mod@bench),
//! [`voice::Onset`]); `bounds` ([`voice::POOL_CAPACITY`] 1024, [`input::INPUT_CAPACITY`] 16384,
//! [`sym::MAX_TARGETED`] 64, [`sym::MAX_MODES`] 256, 8 harmony intervals via core's `Harmony`,
//! the 600 s render cap via core's `render_frame_count`).
//!
//! `behavior-synthesis`: §1 [`voice::VoiceKind`]; §2 R (the [`engine`] owns one
//! `maqam_core::rng::Lcg`, reseeded by `Engine::reseed` before a render) — test
//! `voice::tests::synthesis_t1_to_t3_generator`; §3 [`voice::spawn`], [`voice::snap`],
//! [`engine`] pass 2 — `synthesis_t16_*`, `t18_*`, `t19_t20_*`, `t21_*`; §3.4 [`voice::Onset`],
//! [`engine::Engine::drain_onsets`] — `synthesis_t36_*`, `tests/render.rs`; §4 (core's
//! `evolve`, called by the sequencer and by [`recorder`]) — `synthesis_t30_*`, `t31_*`; §5 [`voice::Voice::sample`] —
//! `synthesis_t4_*` … `t15_*`; §6 [`voice::Pool`] — `synthesis_t33_*`; §7 [`sym`] —
//! `synthesis_t22_*` … `t29_*`, `engine::tests::synthesis_t32_*`; §8 [`math::soft_clip`] —
//! `synthesis_t17_*`; §9 [`engine::Engine`] (`run_chunk`, `frame_pass2`) —
//! `signal_chain_c36_*`, `synthesis_t35_*`; §10 [`recorder`] — `synthesis_t34_*`; §11
//! determinism and safety — `tests/render.rs`, the clamps of [`voice`] and [`sym`].
//!
//! `behavior-signal-chain`: §1.1-1.3 (core's `VcfBank` apply/tick) with [`ladder`] and
//! [`engine`] — `signal_chain_c2_*` … `c7_*`; §2, §2.1, §3.1-3.6 [`fx`] — `signal_chain_c8_*` …
//! `c17_*`, `c28_*`, `c29_*`, `c31_*` … `c35_*`; §4.1-4.7 [`engine`] — `c18_*` … `c24_*`,
//! `c26_*`, `c27_*`, `c36_*`; §5 [`input`], [`device`] — `c25_*`; §6.1-6.4 [`device`], [`rt`] —
//! `c30_*`; §6.5 [`render`], [`bench`](mod@bench) — `c37_*`, `tests/render.rs`, `tests/bench.rs`; §6.6
//! `tests/bench.rs` (C38 for every patch, briefly); §7 [`engine::Engine::apply`] —
//! `nam_status_and_reset`, `control_rows_apply_at_their_frames`, `tests/no_alloc.rs`; §8
//! [`shared`] — `meters_and_latency_probe`.
//!
//! `behavior-terminal` §1.1, §1.2, §1.5 ([`render`], [`bench`](mod@bench), [`hook`]); `behavior-services`
//! §1.4-1.6 (the WAV) and §2 ([`recorder`], [`render`]); `behavior-eventlog` §1 and §4 (Session
//! branch of the hooks, [`hook::load_session`]) — `tests/render.rs` `render_logs_session_load`;
//! `behavior-nam` §7.1-7.3, §7.5 (audio side: [`nam`], [`engine`]).

pub mod bench;
pub mod device;
pub mod engine;
pub mod fx;
pub mod hook;
pub mod input;
pub mod ladder;
pub mod math;
pub mod nam;
pub mod recorder;
pub mod render;
pub mod rt;
pub mod shared;
pub mod sym;
pub mod voice;
