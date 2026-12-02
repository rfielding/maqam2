import LeanFM.Artifacts

open LeanFM

namespace Project.Implementation

/- Implementation mapping of impl/rust-a, the Rust implementation of maqam2 generated from the
   specification alone (spec/, book/, docs/, patches/). Five crates in one workspace:
   core (maqam-core: tuning, commands, timeline, sessions, globals, event log, the audio command
   channel, the frame-exact sequencer), nam (maqam-nam: the .nam format and inference), dsp
   (maqam-dsp: synthesis, signal chain, engine, ALSA device, --render, --bench, the recorder's
   mix), services (maqam-services: recording to MP4, LLM editing, MIDI clock, NAM cache,
   downloads, TONE3000) and app (maqam-live: the binary, the App, the TUI, command mode, the
   event-log wiring). Each crate's lib.rs has a Traceability section naming the modules and tests
   that realize every registry id cited here. Checked by `make mapping-check IMPL=rust-a`;
   review happens in git. -/

def r (id reason : String) : RequirementJustification := { requirementId := id, reason }

def implementation : ImplementationSpec :=
  { requirementId := "maqam.visible_behavior"
  , target := .rust
  , moduleName := "maqam-live"
  , outputDirectory := "impl/rust-a/"
  , actors := [
      { actor := "Performer"
      , typeName := "maqam_live::app::UiState"
      , sourceFile := "impl/rust-a/crates/app/src/keys.rs"
      , justifications := [
          r "actor:Performer" "The performer's keys are decoded by maqam_live::keys::decode (terminal.md 4.1) and edit maqam_live::app::UiState (input, cursor, history, overlays, scrolls) through App::key; a submitted line or a command-mode argument group (maqam_live::cli::split_commands, maqam_live::cmdmode) is one CommandLine per part.",
          r "resource:Performer" "One line at a time: App::enter submits the input (or the last history entry) and executes its parts in order before the next key is read.",
          r "task:live_edit" "UiState is the typing state of live_edit; Enter moves it to parsed.",
          r "grammar:live_edit" "Every part answers with Shown or Rejected (core's EventLog::log_part, tests eventlog_t2, terminal_t10)." ] }
    , { actor := "App"
      , typeName := "maqam_live::app::App"
      , sourceFile := "impl/rust-a/crates/app/src/app.rs"
      , justifications := [
          r "actor:App" "App owns maqam_core::app::AppCore (the authoritative timeline and dispatcher), maqam_services::services::Services (workers), maqam_live::app::AudioOut (the sender with its pending queue) and the event log; App::submit_line runs one interaction per part, App::tick polls the workers without blocking.",
          r "resource:App" "Outbound capacity 512: maqam_core::channel::audio_channel is a 512-command SPSC ring; AudioOut::send never blocks, overflow waits in the App's FIFO pending queue (allocated for 4096 + 64), retried by AudioOut::pump every tick and after each part (timeline.md 5.7).",
          r "property:A rejected command changes nothing" "AppCore validates every command before it mutates (globals written first) and AppCore::finish drops the audio, requests and UI effect of a rejected part; tests commands_*, eventlog_t2, eventlog_t6.",
          r "property:Timeline first, audio second" "AppCore changes its rows before PartOutcome::audio is returned; App::after_part logs and then issues those commands in order.",
          r "property:Entry ids are stable" "maqam_core::app::AppCore::take_id; insert, edit, x, up, down and rot keep ids (tests commands_t80_to_t86_insert, timeline_t5_to_t8_structure).",
          r "property:Every implementation logs the same protocol" "Every MaqamLive message the App takes part in is one line: core's EventLog::log_part for the part, App::after_part for Prompt/Ask, Render and Download, App::on_event for the worker lines in protocol order with their causes, App::quit_interaction for Ctrl-C/Ctrl-Q and the end of command mode (tests eventlog_t1 to eventlog_t7, record_branch_success_and_failure).",
          r "proof:The event log carries only declared fields" "maqam_core::eventlog::format_line writes exactly the fields of spec/Maqam.leanfm in declaration order; URLs are stripped of query and fragment; nothing is opened when MAQAM_EVENT_LOG is unset (tests eventlog_t1, eventlog_t7 with every key variable set).",
          r "proof:No input crashes the app" "Parsers never panic (core tests robustness, random_lines_never_panic_and_rejections_change_nothing); keys::decode accepts every byte sequence; screen::Frame::put clips every region; text::wrap handles any width (tests keys::tests, terminal_t2_layout_small_and_tiny).",
          r "performance:edit to audible change" "A part's audio commands enter the channel at once (or within ten 40 ms ticks for a 4096-row load) and take effect at the next audio block.",
          r "task:live_edit" "App::submit_line and App::after_part.",
          r "task:session_save_load" "save/load parts are Session interactions (AppCore::exec_save, exec_load, load_session_text); a successful load resets the input and overlays (Ui::ResetInput).",
          r "output:maqam.live.interaction" "The event log of any run (MAQAM_EVENT_LOG) is the interaction stream of protocol MaqamLive.",
          r "output:maqam.edit.state_machine" "PartOutcome::branch and Msg give the outcome of each part (Shown or Rejected)." ] }
    , { actor := "Audio"
      , typeName := "maqam_dsp::engine::Engine"
      , sourceFile := "impl/rust-a/crates/dsp/src/engine.rs"
      , justifications := [
          r "actor:Audio" "maqam_dsp::engine::Engine runs in the ALSA device thread (maqam_dsp::device) or offline (--render, --bench); it owns maqam_core::sequencer::Sequencer, the voice pool, the strings, the VCF bank, the effects and the NAM model, and publishes position and meters through atomics.",
          r "resource:Audio" "Inbound capacity 512 (the ring); the engine takes every waiting command with try_recv at the start of a block and hands replaced rows and models back through the retire ring.",
          r "task:timeline_playback" "Sequencer::tick once per frame before the frame is mixed (synthesis.md 9 step 1).",
          r "grammar:timeline_playback" "Controls, jumps and phrase starts are the sequencer's frame events (core tests timeline_t24_trace to timeline_t30_queue).",
          r "property:Jump passes" "maqam_core::sequencer::Sequencer::tick counts passes per jump row; times 0 never exhausts.",
          r "property:Controls take no time" "One frame per control step (timeline.md Gaps closed 1), tests timeline_t46_control_frames and core's timeline_t2x traces.",
          r "property:Just intonation" "maqam_core::tuning (lattice, snap, tuneto) and maqam_core::phrase::build_scale; tests tuning_t1 to tuning_t36.",
          r "property:Every block is on time" "maqam_dsp::bench releases blocks on the null-device clock and counts deadline misses (tests/bench.rs, make bench: deadline_misses 0).",
          r "property:The reverb tail follows its decay" "maqam_dsp::fx::Reverb, the reference network of markdown reverb (tests signal_chain_c14 to c17, c31 to c35).",
          r "property:The reverb is dense and wide" "maqam_dsp::fx::Reverb: separate lines, Householder feedback (tests signal_chain_c31 to c35).",
          r "proof:The audio callback never blocks" "Engine::process allocates, frees, locks and blocks nothing: preallocated pool and scratch, try_recv, the retire ring (dsp test no_alloc::the_engine_never_allocates_or_frees, core test the_receive_path_and_the_sequencer_never_allocate).",
          r "proof:Output is bounded" "maqam_dsp::math::soft_clip and the final clamp of every output sample.",
          r "proof:No missed audio deadline" "The bench with patches/bench-a2.nam, the strings and the reverb on: 0 deadline misses at 64 frames, 48 kHz (dsp tests/bench.rs).",
          r "proof:The reverb never distorts or rings" "Linear reverb, every feedback gain below 1, separate delay lines (fx tests).",
          r "proof:The reverb never muddies the low end" "Two one-pole 120 Hz high-passes on the reverb input.",
          r "proof:The reverb never produces denormals" "Reverb::flush zeroes state below 1e-15; flush-to-zero around every block (maqam_dsp::math::FtzGuard).",
          r "proof:The audio thread never waits on the kernel" "maqam_dsp::rt: SCHED_FIFO else RealtimeKit (after RLIMIT_RTTIME), mlockall, asked once before the audio loop. The device loop never runs without blocking or sleeping: at most MAX_CAPTURE_READS capture reads per period (device::drain_capture), a device that never blocks (ALSA null) paced by the wall clock (device::Pacer), and device::RunGuard sleeps the thread after 20 ms without a voluntary context switch, so RealtimeKit's RLIMIT_RTTIME is never reached (tests device::tests::capture_reads_are_bounded_per_period, a_device_that_never_blocks_is_paced_by_the_clock, a_blocking_device_is_never_slept_on, the_run_guard_sleeps_a_thread_that_never_blocks, tests/null_device.rs).",
          r "proof:A buffer skip is never silent" "An ALSA -EPIPE write is counted (EngineShared::count_underrun) and shown as xrun:<n> in the header (maqam_live::screen::meter_text, test terminal_t4_header_with_underruns).",
          r "proof:Live input never lags behind a backlog" "maqam_dsp::input::InputConsumer::trim before the commands of every block (test input::tests::signal_chain_c25_backlog).",
          r "output:maqam.signal_chain" "The mix loop of Engine::run_chunk and frame_pass2 (signal-chain.md 4): live input, NAM, cabinet, voices, strings, VCF, effects, volumes, clip.",
          r "output:maqam.playback.state_machine" "Sequencer::tick's milestones and applied controls." ] }
    , { actor := "Recorder"
      , typeName := "maqam_services::record::RecordEnv"
      , sourceFile := "impl/rust-a/crates/services/src/record/mod.rs"
      , justifications := [
          r "actor:Recorder" "maqam_services::record::record runs on a worker thread started by Services::start: the recorder's own 44.1 kHz mix (maqam_dsp::recorder), the carpet layers, the subtitles and the filter graph, then ffmpeg, staging and rename.",
          r "resource:Recorder" "One recording at a time: AppCore::record_busy rejects a second m with already rendering until the result is shown.",
          r "task:record_mp4" "Record, Render, then the worker's lines from ServiceEvent::Record (maqam_live::app::App::on_event).",
          r "grammar:record_mp4" "RecordFail::BeforeEncode, Encode and Rename name the failure branches; Ok(path) the success branch (test record_branch_success_and_failure).",
          r "property:A failed recording leaves no partial mp4" "Staged ./.maqam-<ts>.partial.mp4, removed on every failure; private temp dir removed except the ffmpeg log (services tests services_t36, services_t37, rename_failure_removes_the_partial).",
          r "property:Renders are deterministic" "--render (maqam_dsp::render) reseeds the generator before the first frame; the recorder has its own generator (tests services_t42_length_and_determinism, timeline_t44_db_cycles).",
          r "property:Renders are comparable" "Frame counts and the onset record are exact (tests terminal_t29_onsets, timeline_t44 to timeline_t48, services_t42); the samples follow the reference algorithms.",
          r "output:maqam.record.state_machine" "The Record branch of the event log." ] }
    , { actor := "Ffmpeg"
      , typeName := "maqam_services::record::Ffmpeg"
      , sourceFile := "impl/rust-a/crates/services/src/record/mod.rs"
      , justifications := [
          r "actor:Ffmpeg" "Ffmpeg::check (ffmpeg -version) before the worker starts; Ffmpeg::encode runs nice -n 10 ffmpeg with the arguments of services.md 1.10, a second attempt without subtitles.",
          r "reliability:Ffmpeg" "Both attempts failing is the EncodeFailed branch with the log kept for the message.",
          r "proof:Possibly an external tool is missing" "AppCore::exec_record calls Host::check_ffmpeg (Services) before anything starts: not found, failed and unstartable each reject the line with their exact message (tests services_t34, services_t48_record_in_command_mode)." ] }
    , { actor := "Llm"
      , typeName := "maqam_services::llm::LlmJob"
      , sourceFile := "impl/rust-a/crates/services/src/llm.rs"
      , justifications := [
          r "actor:Llm" "maqam_services::llm::run sends the request of services.md 3.8 to OpenAI or Anthropic through the net seam and turns the response into LlmResult (answer, commands, failure).",
          r "reliability:Llm" "Every transport, HTTP and body failure is an LlmResult::Failed answered with LlmFailed and AskFailed (eventlog_t7: offline requests).",
          r "task:llm_edit" "Prompt and Ask when the request starts (App::after_part), the rest from ServiceEvent::Llm.",
          r "grammar:llm_edit" "LlmLog::Explained, Applied, RolledBack, Failed name the branches.",
          r "property:LLM commands are checked before any is applied" "maqam_services::llm::apply_edit parses and allowlists every command, then applies them with their audio held; the held audio is issued (each an Apply line) only after Commands.",
          r "property:The LLM never saves, loads, records or plays" "maqam_core::command::Command::llm_class refuses save, load, m, q, z, pause, start, clock, help, ls, audition, clear, vol and tuneto (services tests services_t12_to_t14_refusals).",
          r "proof:Secrets stay out of files, scores and prompts" "Keys are read by the LLM worker only and go only into the request header; HttpRequest's Debug redacts them; no key reaches the log or the screen (test eventlog_t7).",
          r "output:maqam.llm.state_machine" "The Prompt branch of the event log." ] }
    , { actor := "Web"
      , typeName := "maqam_services::net::RealNet"
      , sourceFile := "impl/rust-a/crates/services/src/net.rs"
      , justifications := [
          r "actor:Web" "maqam_services::net::Net is the one network seam (RealNet over ureq with rustls; OfflineNet when MAQAM_OFFLINE is set): NAM downloads, searches, TONE3000.",
          r "reliability:Web" "Download failures are DownloadFailed then NamFailed; one fetch at a time.",
          r "task:nam_fetch" "Fetch and Phrase lines for the part, Download when the worker starts, the rest from ServiceEvent::Fetch.",
          r "grammar:nam_fetch" "FetchLog::Loaded, Cached, DownloadFailed, CacheFailed name the branches.",
          r "property:A download is cached before it is loaded" "maqam_services::nam::run_fetch builds the model, renames the .part into the cache, then returns it; App::on_event logs Cached before NamModel and issues SetNamModel only then.",
          r "proof:Tests do not reach out" "Every app test runs the binary with MAQAM_OFFLINE=1 (OfflineNet: no socket, no name lookup, no browser), a temporary home and cache, and an ALSA configuration without devices; in-process tests use Config::offline.",
          r "proof:Cache writes stay in the cache" "maqam_core::nam_cmd::sanitize on every name at the join; NamPaths::write_capture via .part and rename (services tests nam_c15 to nam_c17)." ] }
    , { actor := "Disk"
      , typeName := "maqam_core::session"
      , sourceFile := "impl/rust-a/crates/core/src/session.rs"
      , justifications := [
          r "actor:Disk" "The working directory through std::fs: sessions (maqam_core::session), the globals file (maqam_core::app::Globals), the NAM cache (maqam_services::nam::NamPaths), recordings (maqam_services::record).",
          r "resource:Disk" "One synchronous read or write per save or load, on the App thread.",
          r "property:Session round trip" "maqam_core::session::write_v3 and parse_session (core tests timeline_t23_patches_roundtrip, timeline_t14, timeline_t19).",
          r "task:session_save_load" "Session, ReadOrWrite, Done or Failed, then Resync lines and Loaded, SessionSaved or LoadFailed (core's EventLog::log_part, test eventlog_t3, eventlog_t4).",
          r "grammar:session_save_load" "SessionEnd::DiskFailed, Saved, ParseFailed, Loaded." ] }
    ]
  , messages := [
      { message := "CommandLine", wireType := "String (one trimmed part, maqam_core::app::split_line)"
      , transport := .custom "terminal" "raw-mode stdin decoded by maqam_live::keys::decode and submitted by maqam_live::app::App::enter, or a command-mode argument group from maqam_live::cli::split_commands"
      , justifications := [r "message:CommandLine" "Logged as Command{line}.", r "grammar:live_edit" "Each part is one interaction (eventlog.md 1)."] }
    , { message := "Rejected", wireType := "maqam_core::app::Msg::Set (text beginning with the error mark)"
      , transport := .custom "terminal" "the response box (maqam_live::screen) in ERR, or stderr after the command in command mode"
      , justifications := [r "message:Rejected" "Logged as Rejected with the Command as cause.", r "property:A rejected command changes nothing" "A rejected part sends no audio command."] }
    , { message := "Shown", wireType := "maqam_core::app::Msg (set, cleared or unchanged)"
      , transport := .custom "terminal" "the response box or status line (maqam_live::screen), or stderr in command mode"
      , justifications := [r "message:Shown" "Logged as Shown with the Command as cause."] }
    , { message := "AudioCmd", wireType := "maqam_core::audio::AudioCmd"
      , transport := .inProcessChannel "maqam_core::channel::audio_channel"
      , justifications := [
          r "message:AudioCmd" "Logged as Phrase, Resync, Apply or NamModel by the interaction that issues it, when it is issued.",
          r "proof:The audio callback never blocks" "Lock-free SPSC ring; the callback only try-receives.",
          r "property:Timeline first, audio second" "Issued after the App's own rows changed."] }
    , { message := "Position", wireType := "maqam_core::sequencer::Position with maqam_dsp::shared::Meters"
      , transport := .custom "atomics" "PlaybackShared and EngineShared relaxed atomics written by the engine, read every frame by maqam_live::app::App::view"
      , justifications := [r "message:Position" "cur, sub, passes, next, exit, jump counters, meters, underruns (terminal.md 3.10)."] }
    , { message := "PhraseStart", wireType := "maqam_core::sequencer::Milestone"
      , transport := .custom "function call" "maqam_core::sequencer::Sequencer::tick returns the frame's milestone to maqam_dsp::engine::Engine"
      , justifications := [r "message:PhraseStart" "The subdivision-0 event of a phrase row; never logged (eventlog.md 3).", r "task:timeline_playback" "One per phrase visit."] }
    , { message := "JumpTaken", wireType := "maqam_core::sequencer::Frame"
      , transport := .custom "function call" "a jump step inside Sequencer::tick"
      , justifications := [r "message:JumpTaken" "Counter incremented, playback moved to the target.", r "property:Jump passes" "N-1 taken passes."] }
    , { message := "JumpExhausted", wireType := "maqam_core::sequencer::Frame"
      , transport := .custom "function call" "a jump step inside Sequencer::tick"
      , justifications := [r "message:JumpExhausted" "Counter reset, playback moved on or to the failure target.", r "property:Jump passes" "One exhausted pass after N-1 taken."] }
    , { message := "ControlApplied", wireType := "maqam_core::sequencer::AppliedControl"
      , transport := .custom "function call" "Sequencer::tick applies bpm and sustain; the engine applies V/F/L/D/N/Y rows in the same frame"
      , justifications := [r "message:ControlApplied" "One frame per control step.", r "property:Controls take no time" "No PhraseStart in between."] }
    , { message := "SaveSession", wireType := "String (maqam_core::session::write_v3)"
      , transport := .custom "filesystem" "std::fs::write in maqam_core::app::AppCore::exec_save"
      , justifications := [r "message:SaveSession" "Logged as Session, ReadOrWrite.", r "property:Session round trip" "The V3 writer."] }
    , { message := "LoadSession", wireType := "path String"
      , transport := .custom "filesystem" "std::fs::read_to_string in AppCore::exec_load"
      , justifications := [r "message:LoadSession" "Logged as Session, ReadOrWrite."] }
    , { message := "SessionText", wireType := "String"
      , transport := .custom "filesystem" "the read's result"
      , justifications := [r "message:SessionText" "Logged as Done."] }
    , { message := "SessionError", wireType := "std::io::Error"
      , transport := .custom "filesystem" "the read's or write's error"
      , justifications := [r "message:SessionError" "Logged as Failed then LoadFailed."] }
    , { message := "Loaded", wireType := "maqam_core::app::Msg::Set (loaded session message)"
      , transport := .custom "terminal" "the response box; the input, history position and overlays reset"
      , justifications := [r "message:Loaded" "Logged as Loaded after one Resync per audio command."] }
    , { message := "LoadFailed", wireType := "maqam_core::app::Msg::Set (load failed: line N: …)"
      , transport := .custom "terminal" "the response box"
      , justifications := [r "message:LoadFailed" "Logged as LoadFailed; nothing changed."] }
    , { message := "Render", wireType := "maqam_core::app::Request::Record"
      , transport := .custom "worker thread" "maqam_services::services::Services::start spawns maqam_services::record::record"
      , justifications := [r "message:Render" "Logged as Render (cause Record) when the worker starts.", r "property:A failed recording leaves no partial mp4" "The worker stages and cleans up."] }
    , { message := "Encode", wireType := "ffmpeg argv (maqam_services::record::ffmpeg_args)"
      , transport := .custom "child process" "nice -n 10 ffmpeg … through std::process::Command, stdin from the null device"
      , justifications := [r "message:Encode" "Logged as Encode.", r "proof:Possibly an external tool is missing" "ffmpeg is checked before."] }
    , { message := "Encoded", wireType := "std::process::ExitStatus (success)"
      , transport := .custom "child process" "ffmpeg's exit status"
      , justifications := [r "message:Encoded" "Logged as Encoded."] }
    , { message := "EncodeFailed", wireType := "maqam_services::record::RecordFail::Encode"
      , transport := .custom "child process" "both attempts unsuccessful; maqam-ffmpeg.log kept"
      , justifications := [r "message:EncodeFailed" "Logged as EncodeFailed, RenderFailed, RecordFailed."] }
    , { message := "WriteMp4", wireType := "rename of ./.maqam-<ts>.partial.mp4 to ./maqam-<ts>.mp4"
      , transport := .custom "filesystem" "std::fs::rename in maqam_services::record::record"
      , justifications := [r "message:WriteMp4" "Logged as WriteMp4 then Written or WriteFailed."] }
    , { message := "RecordSaved", wireType := "Result<String, maqam_services::record::RecordFail> (Ok)"
      , transport := .inProcessChannel "maqam_services::services worker results (std::sync::mpsc)"
      , justifications := [r "message:RecordSaved" "Logged as Saved{path}, RecordDone; the message saved → path.", r "property:A failed recording leaves no partial mp4" "Reported only after the rename."] }
    , { message := "RecordFailed", wireType := "maqam_services::record::RecordFail"
      , transport := .inProcessChannel "maqam_services::services worker results (std::sync::mpsc)"
      , justifications := [r "message:RecordFailed" "Logged as RenderFailed, RecordFailed after the branch's own lines."] }
    , { message := "Ask", wireType := "maqam_services::llm::LlmJob (HTTP request of services.md 3.8)"
      , transport := .custom "https" "POST to api.openai.com/v1/chat/completions or api.anthropic.com/v1/messages through maqam_services::net::Net"
      , justifications := [r "message:Ask" "Logged as Prompt{provider,text}, Ask when the request starts.", r "proof:Secrets stay out of files, scores and prompts" "The key goes only into the header."] }
    , { message := "ToolCommands", wireType := "maqam_services::llm::LlmResult::Commands"
      , transport := .inProcessChannel "maqam_services::services worker results (std::sync::mpsc)"
      , justifications := [r "message:ToolCommands" "Logged as Commands{count}.", r "property:LLM commands are checked before any is applied" "apply_edit checks all, applies with audio held, rolls back on the first failure."] }
    , { message := "Answer", wireType := "maqam_services::llm::LlmResult::Answer"
      , transport := .inProcessChannel "maqam_services::services worker results (std::sync::mpsc)"
      , justifications := [r "message:Answer" "Logged as Answer, Explained; the answer becomes the message."] }
    , { message := "LlmError", wireType := "maqam_services::llm::LlmResult::Failed"
      , transport := .inProcessChannel "maqam_services::services worker results (std::sync::mpsc)"
      , justifications := [r "message:LlmError" "Logged as LlmFailed, AskFailed."] }
    , { message := "Applied", wireType := "maqam_services::llm::EditOutcome (applied)"
      , transport := .custom "terminal" "the response box: LLM applied N edit command(s)"
      , justifications := [r "message:Applied" "Logged after one Apply per held audio command."] }
    , { message := "RolledBack", wireType := "maqam_services::llm::EditOutcome (rolled back)"
      , transport := .custom "terminal" "the response box: the error and restored the previous phrases"
      , justifications := [r "message:RolledBack" "Logged with no Apply."] }
    , { message := "Download", wireType := "maqam_services::nam::FetchJob"
      , transport := .custom "https" "GET of the capture URL (or the TONE3000 API) through maqam_services::net::Net on the fetch worker"
      , justifications := [r "message:Download" "Logged as Download (cause Fetch) when the worker or the TONE3000 login starts.", r "proof:Tests do not reach out" "OfflineNet in every test."] }
    , { message := "ModelBytes", wireType := "maqam_services::nam::FetchEnd::Done"
      , transport := .inProcessChannel "maqam_services::services worker results (std::sync::mpsc)"
      , justifications := [r "message:ModelBytes" "Logged as Model.", r "property:A download is cached before it is loaded" "Built, then renamed into the cache, then returned."] }
    , { message := "DownloadFailed", wireType := "maqam_services::nam::FetchEnd::DownloadFailed"
      , transport := .inProcessChannel "maqam_services::services worker results (std::sync::mpsc)"
      , justifications := [r "message:DownloadFailed" "Logged as DownloadFailed, NamFailed; the row added stays."] }
    , { message := "CacheWrite", wireType := "rename of {cache dir}/{name}.nam.part"
      , transport := .custom "filesystem" "maqam_services::nam::NamPaths::write_capture (std::fs::rename)"
      , justifications := [r "message:CacheWrite" "Logged as CacheWrite then Cached or CacheFailed.", r "proof:Cache writes stay in the cache" "Sanitized names only."] }
    , { message := "NamLoaded", wireType := "maqam_core::app::Msg::Set (NAM input amp loaded message)"
      , transport := .custom "terminal" "the response box; the header's NAM status becomes on"
      , justifications := [r "message:NamLoaded" "Logged as NamLoaded after NamModel."] }
    ]
  , channels :=
      { sendFunction := "maqam_live::app::AudioOut::send (maqam_core::channel::AudioSender::send)"
      , receiveFunction := "maqam_core::channel::AudioReceiver::try_recv (the callback never waits for a command)"
      , tryReceiveFunction := "maqam_core::channel::AudioReceiver::try_recv"
      , closeFunction := "maqam_dsp::device::LiveAudio::stop (the protocol's Stop; dropping the sender disconnects)"
      , sendFull := .blockWithoutMutation
      , receiveEmpty := .blockWithoutMutation
      , tryReceiveEmpty := .returnNoneKeepRunnable
      , sendClosed := .rejectWithoutMutation
      , receiveClosed := .drainThenReturnClosed
      , closeSemantics := .idempotentWakeWaiters
      , justifications := [
          r "proof:The audio callback never blocks" "LeanFM's ChannelCodegen offers only blocking full sends; this App never blocks (timeline.md 5.7). Reconciled: the blocking is the command's, not the thread's. A full ring is not mutated (Producer::push returns the command); the command waits, in issue order, in the App's pending queue, and every later command waits behind it, until AudioOut::pump moves it in at the next tick or part. From the channel's side this is exactly a send that blocks without mutation until there is room; from the App's side the UI thread keeps drawing and taking keys.",
          r "resource:App" "The bound is the ring's 512 commands; the pending queue is allocated for 4096 + 64 (the largest burst of one part) and grows only past that, on the App side, never on the audio side.",
          r "resource:Audio" "Receive: the callback only try-receives (returnNoneKeepRunnable) at the start of each block and applies every waiting command in order; there is no blocking receive, so receiveEmpty never occurs. Close: LiveAudio::stop ends the audio thread after Stop; commands issued without a device are discarded (AudioSender::disconnected, timeline.md 5.7 item 8), the rejectWithoutMutation case.",
          r "property:Timeline first, audio second" "Order is kept end to end: nothing is sent around the pending queue, nothing is merged, dropped or reordered (core test timeline_t49_pending_keeps_order_without_blocking).",
          r "proof:Implementations stand alone" "impl/rust-a builds and tests with its own Makefile and Rust toolchain; it reads only the shared spec/, docs/ and patches/." ] }
  }

/-- The comparable tier (spec/behavior/README.md): where the realization differs from the
    reference arithmetic. The reference-sample tests of synthesis.md, signal-chain.md and nam.md are
    all kept and still pass to 1e-4 (nam vectors to 1e-6); none is replaced by the comparison
    criteria. -/
def comparableRealizations : List RequirementJustification :=
  [ r "property:Renders are comparable" "Sympathetic strings (maqam_dsp::sym): structure-of-arrays modes, the drift and the mode coefficients updated at a control rate of every 32 frames counted from the engine's start (evaluated mid-interval, pow and cos expanded in binary64 around the undrifted terms); mphase still advances every frame; a partition at rest with no drive is skipped. Reference values met to 1e-4."
  , r "property:Renders are comparable" "tanh is (1 - e)/(1 + e) with e = exp(-2|x|) in binary64 (maqam_dsp::math::tanh32)."
  , r "property:Renders are comparable" "Voice phases are kept wrapped in [0, 1); the kanun's sin 2p and sin 3p come from one sin_cos (maqam_dsp::voice)."
  , r "property:Renders are comparable" "Reordered partial sums: the strings' mode sum and the cabinet convolution in 8 partial sums (maqam_dsp::sym, maqam_dsp::fx::Cabinet)."
  , r "proof:The reverb never produces denormals" "Flush-to-zero / denormals-are-zero on the audio thread around every block (maqam_dsp::math::FtzGuard); the reverb also flushes below 1e-15 as required."
  , r "proof:No missed audio deadline" "NAM runs once per chunk of at most 256 frames (nam.md 7.2 allows block-wise inference), with AVX2+FMA kernels selected at run time; about -135 dB RMS error against an f64 transcription of the reference (criterion -60 dB)."
  , r "property:Renders are deterministic" "All of the above are deterministic: the same session, cycles and rate give the same bytes on every run (tests services_t42_length_and_determinism, timeline_t44_db_cycles)."
  ]

/-- Event log and terminal decisions the specification now states (eventlog.md 1 and 4,
    terminal.md, commands.md 1.1), first found as gaps by this implementation. -/
def interpretedDecisions : List RequirementJustification :=
  [ r "property:Every implementation logs the same protocol" "A message from App to Audio (Phrase, Resync, Apply, NamModel, Stop) is session <interaction>.<k>, k its position among the interaction's messages to Audio from 1 in send order; every other line the plain number (eventlog.md 1): maqam_core::eventlog::SessionId, EventLog::log_part (Logged::audio continues the numbering for a fetch's NamModel), App::on_event (Apply, NamModel), App::quit_interaction (Stop). A real command-mode log (phrase, rejected command, save, load of patches/default.mq, q) conforms to spec/Maqam.leanfm under LeanFM session_conform (tests eventlog_t2, eventlog_t4_t5_load_and_ts, check_format in crates/app/tests/common)."
  , r "task:live_edit" "Command mode logs the end of command mode as Quit, Stop only when no q or quit part already did (eventlog.md 4, test 2); a TUI ended by a signal or the end of input logs no Quit (test tui_ended_by_a_signal_exits_128_plus_its_number)."
  , r "output:maqam.live.interaction" "Worker lines are written by the App in protocol order when it polls the result (App::on_event), with the causes kept per interaction (first line and request line)."
  , r "proof:A buffer skip is never silent" "While the TUI is active stderr points at /dev/null (restored on every way out); an audio stream that dies is shown as an audio error message instead."
  , r "task:live_edit" "Every OS error text in every message is C's strerror text with nothing added (commands.md 1.1), built by the one helper maqam_core::os_error_text / errno_text (strerror_r) in core (save, load, globals, event log), dsp (--render, --bench, ALSA device errors), services and app; a session that is not valid UTF-8 fails with the fixed text stream did not contain valid UTF-8 (maqam_core::session::read_session_file; tests oserr::tests, commands_t136_globals_write_first, timeline_t40_globals_failure, timeline_t16_load_failed_messages, terminal_t28_render_load_failure, messages_end_with_the_os_error_text, eventlog_failure_is_shown_once_with_the_os_text, tui_without_a_terminal_exits_1_with_the_os_text)."
  , r "proof:No input crashes the app" "C1 control characters are drawn as spaces like C0 controls; the terminal is restored on panic, SIGSEGV, SIGBUS, SIGILL, SIGFPE, SIGABRT (async-signal-safe restore, then the default action) and on SIGTERM, SIGHUP, SIGINT, SIGQUIT (status 128 + signal)."
  ]

/-- Conformance tests of the documents this crate owns, by name (crates/app/tests). -/
def appTests : List RequirementJustification :=
  [ r "property:Every implementation logs the same protocol" "tests/eventlog.rs: eventlog_t1_unset_creates_no_file … eventlog_t7_declared_fields_only_and_no_secrets, record_branch_success_and_failure, quit_from_q_is_logged_once."
  , r "property:Renders are comparable" "tests/cli.rs: services_t40, services_t41, services_t42, timeline_t44, timeline_t45, timeline_t46, timeline_t48, terminal_t28, terminal_t29, render_logs_only_its_session_load."
  , r "task:live_edit" "tests/terminal_screen.rs: terminal_t1 … terminal_t20, terminal_t25 … terminal_t27; tests/cli.rs: terminal_t22, terminal_t23, terminal_t24, services_t47, services_t48; src/cli.rs and src/keys.rs unit tests."
  , r "proof:Tests do not reach out" "tests/tui_pty.rs runs the TUI under a pseudo-terminal on an ALSA null output (no sound card used or needed), checks every way out (q, quit, Ctrl-C, Ctrl-Q: exit 0; SIGTERM, SIGHUP, SIGINT, SIGQUIT: 128 + the signal; alternate screen left, cursor shown, original termios), and exit 1 before the terminal without a device."
  ]

-- Every reference above names a registry id.
#guard (comparableRealizations ++ interpretedDecisions ++ appTests).all fun j =>
  (requirementReferenceIds Project.Requirements.requirements).contains j.requirementId

end Project.Implementation
