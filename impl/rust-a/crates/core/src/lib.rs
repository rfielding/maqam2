//! # maqam-core (impl/rust-a)
//!
//! The behavior of maqam2 that is neither sound nor I/O: tuning and phrases, the command
//! language, the App's timeline and its dispatcher, session and globals files, the audio
//! command type and channel, the frame-exact sequencer the audio engine advances, cycles of a
//! timeline, and the event log. Written from `spec/` alone (clean room); every place the
//! specification had to be interpreted is marked `// SPEC-GAP:` in the source.
//!
//! ## Public API for the other crates
//!
//! **App side (crate `app`, `services`).**
//! - [`app::AppCore`]: the App's state (timeline, next id, jins registry, tuning, remembered
//!   rhythm, bpm/sustain/VCF/effects copies, vol/bus vol/dry, paused, audition, session path,
//!   message, quit flag, `record_busy`, `llm_in_flight`, `nam_model_loaded`).
//!   `AppCore::new(globals_path, PlaybackShared::new())`, then `load_globals()` once at startup
//!   (returns the startup `SetVol`/`SetBusVol`/`SetDry`). Per typed line:
//!   [`app::split_line`] then `execute_part(part, &mut host)` for each part, stopping when
//!   `outcome.stop_line`; or `execute_line`. A [`app::PartOutcome`] holds, in order, the
//!   [`audio::AudioCmd`]s to send (`audio`), the message change (`message`, also applied to
//!   `AppCore::message`), the event-log [`app::Branch`], an optional [`app::Request`] for a
//!   worker (record, LLM, NAM fetch/search/login, clock in/out) plus `extra_requests` (a
//!   session load's NAM fetch), a [`app::Ui`] effect (help, `ls`, reset input after load) and
//!   `clock_bpm` (tempo for a running MIDI clock output). A rejected part has no audio, no
//!   request and changed nothing. LLM edits: `parse()` each command, check
//!   [`command::Command::llm_class`], `snapshot()`, `execute_parsed()` each while holding the
//!   audio, `restore()` on the first `✗` (`services.md` 3.12); `consumes_id()` serves 3.13.
//!   Workers report back by clearing `record_busy` / `llm_in_flight` and
//!   `set_nam_model_loaded`.
//! - [`app::Host`]: what the dispatcher needs from the world synchronously: `var` (env),
//!   `check_ffmpeg` (`services.md` 1.2 check 5), `nam` (resolve/build a cached or local
//!   model, start a fetch, run a NAM utility: returns [`app::NamSync`]) and `nam_session`
//!   (the last load-type NAM row of a loaded session: [`app::SessionNam`]).
//!   [`app::NullHost`] for tools and tests.
//! - [`channel::audio_channel`] → ([`channel::AudioSender`], [`channel::AudioReceiver`]): the
//!   512-command lock-free SPSC ring, the App's ordered pending queue (`send` never blocks;
//!   call `flush` at every App tick and after each part) and the retire ring by which the
//!   callback hands replaced rows and models back to be freed on the App side.
//!   `AudioSender::disconnected()` for command mode without a device.
//! - [`eventlog::EventLog`]: `from_env_value(std::env::var("MAQAM_EVENT_LOG").ok())`,
//!   `next_session()` per interaction, `log_part(session, &outcome)` for the lines a part
//!   implies up to where a worker takes over (returns the cause `ts` and how many messages to
//!   Audio it logged), `write(...)` for the worker's later lines (a message to Audio with
//!   [`eventlog::SessionId::audio`]`(interaction, k)`, session `<n>.<k>`, `eventlog.md` 1),
//!   `take_failure()` for the one-time `✗ event log: …`.
//! - [`complete::complete`]: Tab completion (`commands.md` 12) given the input and the
//!   working directory.
//! - [`reference::LANGUAGE_REFERENCE`]: `commands.md` Appendix A, for the help overlay and the
//!   LLM system prompt. [`timeline::score_view`] / `AppCore::score_view` for the LLM.
//! - [`os_error_text`] / [`errno_text`]: the OS error text of `commands.md` 1.1 (C's
//!   `strerror` text, nothing added) that ends every failure message naming an OS error, in
//!   every crate.
//! - Display helpers: [`timeline::Row::display_source`], [`tuning::jins_color`],
//!   [`tuning::Registry::entries`] (the `ls` overlay), [`phrase::Bar`] (`rhythm_display`,
//!   `groups_display`, `boundaries`), [`sequencer::PlaybackShared::position`] and
//!   `jump_counters` (`terminal.md` 3.10: `cur`, `sub`, `plays`, `next`, `exit`, jump passes).
//!
//! **Audio side (crate `dsp`).**
//! - [`sequencer::Sequencer`]: `Sequencer::new(sample_rate, shared)`. At the start of each
//!   block apply every received command: `apply(cmd, &mut receiver)` returns
//!   [`sequencer::SeqApply`]`::NotMine(cmd)` for the dsp's own commands (VCF, FX, volumes,
//!   dry, sym, NAM, `ResetSessionState`) and `Cleared` after `Clear` (silence every voice).
//!   Per frame, first `tick()` (`synthesis.md` 9 step 1): a [`sequencer::Frame`] with the
//!   event (`hz`, kick/snare, row, subdivision, pass, `T`, repeat), the milestone
//!   ([`sequencer::Milestone`]) and the control row applied in that frame (bpm and sustain
//!   already applied; apply V/F/L/D/N/Y yourself, invalid V/F ignored). Then
//!   `current_row()`/`current_scale()` (retune the strings when the row id changes),
//!   `bpm()`, `sustain()`, `paused()`. `evolve_rng().reseed()` before a `--render`.
//!   Allocation-free after construction (test `audio_side`).
//! - [`settings::VcfBank`] / [`settings::FxSettings`]: `apply(&change)` (same rules as the
//!   App), `tick()` (per-tick automation), accessors; [`settings::SymChange`] /
//!   [`settings::SymCmd`] (sym commands as data), [`nam_cmd::NamRoute`],
//!   [`timeline::Control`] (a control row's effect), [`audio::NamModel`] (implement it over
//!   maqam-nam; `SetNamModel` carries a `Box<dyn NamModel>`).
//! - [`rng::Lcg`]: the generator of `synthesis.md` 2 for `R` (and the sequencer's `E`).
//! - [`cycle`]: `cycle_frames(rows, sr)` (`Lc`), `render_frame_count(cycles, lc, sr)` (what
//!   `--render` writes), `walk_cycle`/`cycle_visits` (the recorder's expansion with the walk's
//!   VCF/FX and jump counters at each visit), `recording_samples` (`services.md` 1.2 check 4).
//! - For `--render`: `session::parse_session` + [`timeline::start_settings`] +
//!   [`audio::PlayRow::from_row`] give the load sequence of `timeline.md` 5.5 without an App;
//!   or run an `AppCore` with a host whose `nam_session` installs nothing.
//!
//! ## Traceability
//!
//! Registry (`spec/Requirements.lean`) properties and proofs:
//! - *A rejected command changes nothing*: `app` (`AppCore::finish` drops the audio of a
//!   rejected part; every command validates before it mutates, globals written first) —
//!   tests `commands_*`, `commands_t136_globals_write_first`, `timeline_t17_*`,
//!   `random_lines_never_panic_and_rejections_change_nothing`.
//! - *Timeline first, audio second*: `app` (rows changed before the outcome's audio is
//!   returned) — tests `commands_t80_*`, `timeline_t41_*`.
//! - *Entry ids are stable*: `timeline`, `app` (`take_id`, insert/edit/x/up/down/rot keep ids)
//!   — tests `commands_t80_to_t86_insert`, `timeline_t5_to_t8_structure`.
//! - *Jump passes*, *Controls take no time* (one frame each, `timeline.md` Gaps closed 1):
//!   `sequencer::Sequencer::tick` — tests `timeline_t24_trace` … `timeline_t30_queue`.
//! - *Just intonation*: `tuning` (lattice, snap, tuneto), `phrase::build_scale` — tests
//!   `tuning_t1` … `tuning_t36`.
//! - *Session round trip*: `session::write_v3`, `session::parse_session` — tests
//!   `timeline_t23_patches_roundtrip`, `timeline_t14_*`, `timeline_t19_*`.
//! - *Every implementation logs the same protocol*, *The event log carries only declared
//!   fields*: `eventlog` (`SessionId`: messages to Audio are sessions `<n>.<k>`) — tests
//!   `eventlog_t1` … `eventlog_t7`, `timeline_t41_*`, `timeline_t42_*`.
//! - *The audio callback never blocks* (proof): `channel` (SPSC rings, pending queue),
//!   `sequencer` (fixed-capacity rows, id index, look-ahead cache) — tests
//!   `timeline_t49_*`, `the_receive_path_and_the_sequencer_never_allocate`, `concurrent_spsc`.
//! - *No input crashes the app* (proof): `command`, `phrase`, `session` (bounds, no panics on
//!   one- and two-note scales) — tests `robustness`, `tuning_t24_to_t28`.
//! - *Renders are deterministic* / *comparable* (frame count): `cycle`, `rng` — tests
//!   `timeline_t44` … `timeline_t48`, `tuning_t35_*`.
//! - *LLM commands are checked before any is applied*, *The LLM never saves, loads, records or
//!   plays*: `command::Command::llm_class`, `AppCore::snapshot`/`restore` — test
//!   `timeline_t50_llm_rollback`.
//! - *Secrets stay out of files, scores and prompts*: `app` (requests carry no key),
//!   `eventlog` (URLs stripped) — test `eventlog_t7_declared_fields_only`.
//! - *Cache writes stay in the cache* (names only): `nam_cmd::sanitize` — test
//!   `sanitize_rules`.
//! - Tasks `live_edit`, `timeline_playback`, `session_save_load`: `app`, `sequencer`, `session`.
//!
//! Markdown sections: `grammar` (`command`), `ranges` (`settings`, `command`, `app`), `timing`
//! (`phrase`, `tuning`, `sequencer`), `session` (`session`, `app::Globals`), `bounds`
//! (`timeline::MAX_ROWS`, `phrase::MAX_*`, `tuning::MAX_*`, `channel`), `behavior-tuning`
//! (all: `tuning`, `phrase`, `rng`, `complete`), `behavior-commands` (all: `command`,
//! `settings`, `nam_cmd`, `app`, `complete`, `reference`), `behavior-timeline` (all:
//! `timeline`, `session`, `sequencer`, `cycle`, `channel`, `app`), `behavior-eventlog` §1-4
//! (`eventlog`, `app::Branch`), `behavior-synthesis` §2 (`rng`), §3.1 (`sequencer::Milestone`),
//! §4 (`phrase::evolve`), §9 step 1 (`sequencer::tick`), `behavior-nam` §1.1-1.2, §2.2, §7.5
//! (`nam_cmd`, `audio::AudioCmd`), `behavior-services` §1.1-1.4 (`app` record preconditions
//! 1-4, `cycle`), §2.3 (`cycle::render_frame_count`), §3.1-3.3 (`app::is_edit_request`,
//! LLM request start), §3.12-3.13 (`Command::llm_class`, `consumes_id`), §4.1 (clock
//! commands), `behavior-terminal` §3.10 (`sequencer::PlaybackShared`).
//!
//! Conformance tests covered here are named after the document and number
//! (`tuning_tN`, `commands_tN`, `timeline_tN`, `eventlog_tN`); those needing the binary
//! (command mode, `--render`, the TUI) are the app crate's.

pub mod app;
pub mod audio;
pub mod channel;
pub mod command;
pub mod complete;
pub mod cycle;
pub mod eventlog;
pub mod nam_cmd;
pub mod num;
pub mod oserr;
pub mod phrase;
pub mod reference;
pub mod rng;
pub mod sequencer;
pub mod session;
pub mod settings;
pub mod timeline;
pub mod tuning;

pub use oserr::{errno_text, os_error_text};
