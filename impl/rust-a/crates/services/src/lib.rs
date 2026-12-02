//! # maqam-services (impl/rust-a)
//!
//! Everything maqam-live does with the world outside the audio callback: recording to MP4
//! (`services.md` 1, with the carpet of `terminal.md` 5 and the HUD of `services.md` 1.8), LLM
//! editing and questions (`services.md` 3), MIDI clock in and out (`services.md` 4), and the NAM
//! capture cache, downloads, search and TONE3000 (`nam.md` 1.3-1.4, 2-5, 8). Written from `spec/`
//! alone (clean room); every interpretation is marked `// SPEC-GAP:` in the source.
//!
//! ## Public API (for the app crate)
//!
//! - [`Services`]: create once with [`Services::from_env`] (production: process environment,
//!   the real network seam unless `MAQAM_OFFLINE` is set non-empty and not `0`, `TMPDIR`, the
//!   working directory) or [`Services::new`]`(`[`Config`]`)` (tests: [`Config::offline`], or any
//!   [`net::Net`] such as [`testkit::FakeNet`]).
//! - `Services` **is the dispatcher's host**: it implements [`maqam_core::app::Host`] (`var` from
//!   its environment, `check_ffmpeg` = `services.md` 1.2 check 5, `nam` = the synchronous part of
//!   every load-type and utility `nam` command, `nam_session` = a session load's NAM resolution,
//!   which first abandons any fetch or login in flight). Pass `&mut services` to
//!   `AppCore::execute_part` / `load_session_text`.
//! - After each part, start its `outcome.request` and `outcome.extra_requests` **before executing
//!   the next part** with [`Services::start`]`(request, `[`Origin`]`, app.bpm)`. `Origin.tag` is
//!   the interaction's event-log session; `fetch_branch` is `true` for a typed `nam` part (its
//!   fetch logs the Fetch branch) and `false` for a session load's requests.
//! - Every App tick call [`Services::poll`]`(&mut app)` (or [`Services::poll_wait`] in command
//!   mode). It applies each finished worker to the App (message, `record_busy`, `llm_in_flight`,
//!   `nam_model_loaded`, the LLM history, an LLM edit checked and applied on the App with its
//!   audio held back) and returns [`ServiceEvent`]s in order:
//!   - `Record { origin, result, message }`: `Ok(path)` → log `Encode`, `Encoded`, `WriteMp4`,
//!     `Written`, `Saved{path}`, `RecordDone`; `Err(`[`record::RecordFail`]`)` names its lines
//!     (`BeforeEncode` → `RenderFailed`, `RecordFailed`; `Encode` → `Encode`, `EncodeFailed`,
//!     `RenderFailed`, `RecordFailed`; `Rename` → `Encode`, `Encoded`, `WriteMp4`,
//!     `WriteFailed`, `RenderFailed`, `RecordFailed`). The app logs `Record`, `Render` when it
//!     starts the request.
//!   - `Llm { origin, log, message, audio }`: send `audio` in order, each logged `Apply`;
//!     [`llm::LlmLog`] says `Answer`+`Explained`, `Commands{count}`+`Apply`…+`Applied`,
//!     `Commands{count}`+`RolledBack`, or `LlmFailed`+`AskFailed`.
//!   - `Fetch { origin, log, message, model }`: send `model` as `SetNamModel` (logged
//!     `NamModel`); [`FetchLog`] names the Fetch-branch lines after `Download` (which the app
//!     logs when it starts the request: for a TONE3000 fetch without a token that request is
//!     `NamLogin`). Only for `origin.fetch_branch`.
//!   - `Message { origin, text }`: a later result that logs nothing (search answers, login
//!     results, clock errors).
//!   - `ClockBpm(bpm)`: clockin measured a tempo; send `AudioCmd::SetBpm(bpm)`.
//! - Status for the UI: [`Services::nam_activity`] (`login` / `downloading` / `error`, else the
//!   model state decides `none`/`on`/`bypass`), [`Services::clear_nam_error`] on a model or
//!   enable change, [`Services::fetch_progress`] (the `↓ NAM` line), [`Services::record_progress`]
//!   (frames done, total), [`Services::recording`], [`Services::llm_pending`] (command mode waits
//!   on them), [`Services::clock_bpm`] (call with `outcome.clock_bpm`).
//! - Building blocks, usable on their own: [`record::record`] (the worker), [`record::Ffmpeg`],
//!   [`llm::run`] / [`llm::apply_edit`] / [`llm::minimize`] / [`llm::system_prompt`],
//!   [`search::find_nam_captures`], [`tone3000`], [`nam::NamPaths`] / [`nam::run_fetch`],
//!   [`midi::ClockIn`] / [`midi::run_clockout`], [`net::open`] (redirect rules) and the seam
//!   [`net::Net`] with [`net::OfflineNet`] / [`net::RealNet`].
//! - [`testkit`]: `TempDir`, `FakeNet` (scripted HTTP, loopback and browser that never touch the
//!   network), `Gate`, `fake_ffmpeg`, and the C1 / C13 capture files.
//!
//! Captures are wrapped for `SetNamModel` with `maqam_dsp::nam::NamCapture` ([`Config::wrap`]).
//! API keys are read only from the environment by the LLM worker and go only into the request
//! header; TONE3000 tokens only into `Authorization` headers to TONE3000 hosts and the 0600
//! credentials file; `HttpRequest`'s `Debug` redacts both; transport errors never carry URLs.
//!
//! ## Traceability
//!
//! Registry (`spec/Requirements.lean`) properties:
//! - *A failed recording leaves no partial mp4*: `record::record` (staged
//!   `./.maqam-{ts}.partial.mp4`, removed on every failure; temp dir removed, except the ffmpeg
//!   log after two failed attempts) — tests `services_t36_success_renames_and_cleans_up`,
//!   `services_t37_ffmpeg_failure_keeps_only_the_log`, `services_t34_ffmpeg_missing`,
//!   `rename_failure_removes_the_partial`, `real_ffmpeg_if_available`.
//! - *Possibly an external tool is missing* (ffmpeg): `record::Ffmpeg::check` — tests
//!   `services_t34_*`, `ffmpeg_check_failure_status`.
//! - *LLM commands are checked before any is applied*, *The LLM never saves, loads, records or
//!   plays*: `llm::apply_edit` (minimize, parse and allowlist every command, then apply with audio
//!   held, roll back on the first `✗`) — tests `services_t1_to_t11_allowed`,
//!   `services_t12_to_t14_refusals`, `services_t15_check_all_before_apply`,
//!   `services_t16_rollback`, `services_t17_success`, `edit_rollback_is_remembered_and_sends_nothing`.
//! - *Secrets stay out of files, scores and prompts*, *The event log carries only declared
//!   fields* (secrets): `llm::http_request` (key in the header only), `tone3000` (0600 file,
//!   redacted `Debug`), `net` (redacted `Debug`, URL-free transport reasons), `nam::run_fetch`
//!   (signed `model_url` shown without query) — tests `nam_c16_session_escape_counterexample`,
//!   `login_success_saves_credentials_and_starts_the_waiting_fetch`, `nam_c24_tone3000_fetch_paths`,
//!   `llm_transport_and_size_failures`.
//! - *Cache writes stay in the cache*: `nam::NamPaths::file`/`part` (sanitized names only),
//!   `NamPaths::write_capture` (`.part` + rename) — tests `nam_c15_*`, `nam_c16_*`, `nam_c17_*`,
//!   `cache_writes_go_through_part_and_stay_inside`.
//! - *A download is cached before it is loaded*: `nam::run_fetch` (build, rename, then the model
//!   is returned) and `Services::poll` (`SetNamModel` only from `FetchEnd::Done`) — tests
//!   `nam_c19_fetch_with_a_fake_transport`, `nam_c21_one_fetch_at_a_time`.
//! - *Tests do not reach out*: `net::Net` (one seam), `net::OfflineNet`, `Config::offline`,
//!   `testkit::FakeNet` — tests `nam_c18_tests_do_not_reach_out`, `offline_counts_and_fails`,
//!   `offline_seam_counts_every_operation`, `services_t28_t29_rejections_send_nothing`.
//! - *Every recording is answered*, *Every prompt is answered*, *Every NAM fetch is answered*,
//!   *A recording is reported done only after its mp4 is written*, *Returned LLM commands are
//!   applied or rolled back*, *A rolled-back LLM edit applies nothing* (protocol `MaqamLive`):
//!   `Services::poll` / `ServiceEvent` (one terminal event per started request, workers guarded
//!   against panics, each crash reported as its ordinary failure: `services.md` 1.11, 3.9, `nam.md`
//!   2.4, 3.4, 4.2) — tests `services_t36_record_through_the_app`, `services_t27_*`,
//!   `services_t30_*`, `llm_edit_nam_pin_rollback_does_not_load`, `nam_c19_*`,
//!   `fetch_worker_crash_fails_like_a_transport_failure`, `tone3000_refresh_failure_on_the_worker`.
//! - Tasks `record_mp4`, `llm_edit`, `nam_fetch`: `record`, `llm`, `nam`/`tone3000`/`services`.
//!
//! Markdown sections:
//! - `behavior-services` §1.5-1.11 (`record`: `DspRenderer` over `maqam_dsp::recorder`,
//!   `private_dir`, `tmp_base`, `ffmpeg_args`, `Ffmpeg::encode`, `record`), §1.7 and
//!   `behavior-terminal` §5 (`record::geometry`, `record::carpet`), §1.8 (`record::ass`), §1.9
//!   (`record::graph`), §1.12 (`RecordFail`); §3.3-3.13 (`llm`: `system_prompt`, `edit_prompt`,
//!   `needs_research`, `request_body`, `http_request`, `run`, `extract_commands`,
//!   `split_command_string`, `minimize`, `apply_edit`, `History`), §3.10 and `behavior-nam`
//!   §3.3-3.5 (`search`); §4 (`midi`, `Services::start` clock requests; 4.1 replacement order: `ClockHandle::stop_and_wait`,
//!   test `clockout_replaced_on_the_same_device_stops_first`); §3.13 (`minimize`, repeat bound:
//!   tests `services_t19_minimizer`, `services_t20_minimizer`). Not here: §1.1-1.4 and
//!   §3.1-3.2 (core), §2 (dsp, app), §5 (app).
//! - `behavior-nam` §1.3 (`Services` as `Host::nam`, `nam::list`, `nam::import_local`,
//!   `nam::resolve`), §1.4 (`Host::nam_session`), §2 (`nam`), §3.1-3.2 (`net`, `util`), §4
//!   (`tone3000`), §5 (`net::Net`, `OfflineNet`), §7.3-7.4 status and progress
//!   (`Services::nam_activity`, `fetch_progress`), §8 (`FetchLog`, `Origin`).
//! - `behavior-eventlog` §4 Record, Prompt and Fetch branches: the outcomes of `ServiceEvent`.
//! - `bounds`: 600 s recording (core check, `record`), 16 LLM exchanges (`llm::History`), 4 MiB
//!   bodies (`net::BODY_LIMIT`), 64 MiB captures and 1 GiB cache (`nam::CAPTURE_LIMIT`,
//!   `CACHE_LIMIT`), one fetch at a time (`Services`).
//!
//! Conformance tests: `services.md` 8 tests 1-39 and 43-46 (`services_t*`; 40-42 render and 47-48
//! command mode are the app's and dsp's), `nam.md` 11 C15-C19, C21, C24-C26 (`nam_c*`) and the
//! host side of C13, C22, C23, C27.

pub mod llm;
pub mod midi;
pub mod nam;
pub mod net;
pub mod record;
pub mod search;
pub mod services;
pub mod testkit;
pub mod tone3000;
pub mod util;

pub use services::{Config, FetchLog, FetchProgress, Origin, ServiceEvent, Services};

#[cfg(test)]
mod tests;
