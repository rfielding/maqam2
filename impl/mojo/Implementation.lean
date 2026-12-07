import LeanFM

/-! The Mojo implementation of maqam2 (impl/mojo): the whole registry of spec/Requirements.lean
bound to the source in impl/mojo/src. Written from spec/, book/, docs/ and patches/ alone.

Source files by concern (impl/mojo/src):

* Numbers, files, randomness: num.mojo (number grammars and formats), fileio.mojo (files through
  the C library, the float WAV writer), rng.mojo (E and R), sha256.mojo, base64.mojo,
  json_out.mojo.
* Tuning and the score: tuning.mojo (lattice, ajnas, phrases, bars, evolution), settings.mojo
  (VCF, FX, sym and NAM command values), timeline.mojo (rows, audio commands, session files V1,
  V2, V3, start settings, cycle length), score.mojo (display source, the score context, the status
  line, the registry overlay).
* The App: app.mojo (`App[S: Services]`: the authoritative timeline, every command, the event log
  of every interaction, the LLM check/apply/rollback, the NAM rows), command_parse.mojo,
  command_complete.mojo (Tab), command_reference.mojo (the language reference), command_llm.mojo
  (the LLM allowlist and minimizer), app_nam.mojo and app_fs.mojo (NAM cache reads and the file
  system), globals.mojo (the globals file), eventlog.mojo (the event log writer).
* The services seam: services_api.mojo (the `Services` trait, its requests and events, and the
  `NoServices` stub), services_live.mojo (`LiveServices`, the services on worker threads; the
  program's `LiveUi` in main.mojo), tui_services.mojo (`UiServices`: what the terminal reads of
  them), worker.mojo (`Worker[T]`), worker_spawn.mojo (posix_spawnp without a shell).
* Recording: record.mojo (the job: files, staging, rename, cleanup), record_expand.mojo (cycles,
  preconditions), record_mix.mojo (the 44.1 kHz mix, the 16-bit WAV), record_graph.mojo,
  hud_ass.mojo and carpet.mojo (the video layers), ffmpeg.mojo (the check and the two attempts).
* LLM: llm.mojo (requests, answers, the job), llm_prompt.mojo (prompt recognition, the system and
  edit prompts, research), llm_edit.mojo (extracting commands, the history), llm_reference.mojo.
* Network and NAM: http.mojo (the network seam: offline, fake, live; redirects; the loopback
  listener), http_types.mojo, http_text.mojo, curl.mojo (libcurl loaded at run time),
  http_nam_search.mojo, nam_cache.mojo, nam_fetch.mojo (the fetch job), tone3000.mojo,
  oauth.mojo (the PKCE login job), nam.mojo and nam_json.mojo (the .nam format and inference).
* MIDI clock: midi.mojo (clockin and clockout logic and jobs on raw MIDI device files).
* Synthesis and the signal chain: synth.mojo, dsp.mojo, engine.mojo (playback, spawning, the per
  frame order, the mix, audio commands applied in place).
* Live audio: audio.mojo (`LiveAudio`), audio_core.mojo (the callback body, device independent),
  audio_published.mojo (atomics and a seqlock), spsc.mojo (the 512-command ring and the input
  queue), alsa.mojo (Linux), coreaudio.mojo (macOS), rt.mojo and rt_rtkit.mojo (real-time
  scheduling, memory locking), audio_args.mojo (`--bufsize`).
* The terminal and the program: main.mojo (arguments, the --render and --bench hooks, the bench
  clock, dispatch), bench_setup.mojo (the --bench engine setup: the session's rows, strings and
  reverb on, live input, the capture; also used by test_hooks for signal-chain.md C37), live_main.mojo (the TUI and command mode with the audio device), live_app.mojo
  (`LiveLoop`: the App, the pending queue to the audio channel, the App tick), cmdmode.mojo,
  tui_state.mojo (the input line, history, scrolling), keys.mojo, term.mojo (raw mode, signals),
  screen.mojo, screen_width.mojo, screen_help_doc.mojo, draw.mojo, draw_layout.mojo,
  draw_timeline.mojo, draw_overlay.mojo, draw_wrap.mojo (the frame).

Performance substitutions (signal-chain.md 6.6; synthesis.md 11; comparable tier only, no
exact-tier result changes):

* M1 Sympathetic resonator coefficients at a control rate. Drift, pole radius and coefficient of
  every mode are recomputed every 32 frames counted from the engine's start (frame % 32 == 0),
  and at once after a retune or decay change; mphase still advances every processed sample
  (synthesis.md 9, G7).
* M2 The 8-cent match (merging partials and matching modes on retune) compares the ratio q / f
  with 2^(-8/1200) and 2^(8/1200) in binary32 instead of computing 1200 |log2(q / f)|.
* M3 mphase advances as mphase + (n * TAU32 / sr32) * mrate (n the samples since it last ran),
  wrapped by subtracting whole turns, instead of fmod32(mphase + (TAU32 * mrate) / sr32, TAU32).
* M4 Silent partitions are skipped. A partition whose every resonator holds exactly 0 and whose
  drive (sus_x and strike) is exactly 0 outputs 0 without running its modes (steps 1-7 still
  run); the drift phase it skipped is advanced in one step when it next runs (M3).
* M5 Resonator values below 1e-30 in magnitude are stored as 0 (flush to zero, allowed by
  synthesis.md 11), which lets an idle partition become silent (M4) and avoids subnormals.
* M6 The cabinet convolution is one contiguous dot product over a doubled history ring with the
  impulse response reversed: the same products as signal-chain.md 3.6 summed newest-last instead
  of newest-first (another summation order).
* M7 Block-wise NAM. The engine runs the model over each block with process_block before the
  frame loop. This is exact for the hooks: there NAM gain, route and enable change only between
  blocks, since N rows have no NAM effect in --render and --bench (services.md 2.3). Live, the
  callback renders in chunks and applies commands only at the start of a block.
* M8 sin, cos, exp, pow, tanh and sqrt are Mojo's standard library functions (not correctly
  rounded); every reference value the tests print is met within the 1e-4 of synthesis.md 13 and
  signal-chain.md 11.
* NAM (src/nam.mojo, nam.md 11): S1 every conv and LSTM matrix product evaluated output-row-
  parallel with SIMD fused multiply-adds in the reference order; S2 grouped convs stored densely
  with zero weights outside the group (exact for finite x); S3 tanh and exp from Mojo's f32 SIMD
  library (measured tanh error 2.7e-7), LeakyReLU as max(x, 0) + slope * min(x, 0); S4 block-wise
  inference over chunks of up to 64 frames, bit-identical to frame-by-frame process(); S5 a
  SlimmableContainer validates every submodel but allocates and runs only the last. Measured:
  the bench capture against a binary64 reference has an RMS error 135 dB below the output RMS
  (criterion 60 dB).
* Live audio (signal-chain.md 6.4, 6.6, 7; nam.md 7.1):
  L1 rows and models move by swaps. The callback applies AddPhrase, InsertPhrase, ReplacePhrase
  and RemovePhrase with Engine.apply_live, which swaps the row between the command's ring slot
  and the engine's preallocated row table; SetNamModel swaps the model out of its ModelBox and the
  box carries the replaced model back through the same slot; spsc.CmdRing frees whatever a slot
  holds on the App's thread when it reuses or reaps that slot (`LiveAudio.poll`). A model is never
  sent while another is still in flight (live_app.LiveLoop.pump).
  L2 the allocation watcher: the claim that the callback never allocates or frees is tested, not
  only argued. tests/allocwatch.mojo is a preloaded malloc/free/realloc/calloc shim (Linux; `make
  check` sets LD_PRELOAD) that renames the calling thread "mqrt!" when it allocates while named
  "mqrt"; tests/test_audio_alloc.mojo names its thread around each AudioCore.callback only, first
  proves the watcher sees an allocation, and fails when the name changed (sessions with rows
  added, replaced and removed, and a NAM model swapped in).
  L3 published values are atomics; the position and the jump counters are one seqlock snapshot
  (the writer never waits, the reader retries).
  L4 each backend renders through AudioCore.callback, which makes no system call: ALSA's output
  thread asks for SCHED_FIFO 10 (RealtimeKit when refused, rt_rtkit.mojo) and blocks only in its
  own snd_pcm_writei; CoreAudio pulls through a C-ABI render callback (coreaudio.mojo, compiled
  for arm64-apple-macosx by `make check-macos`, not run on a Mac from this repository).
* Services (services.md 1.2, 3.3, 4; nam.md 2.4, 4.2): every recording, LLM request, fetch, login,
  search and clock runs on its own `Worker[T]` POSIX thread; the App thread only starts it and
  collects its outcome at the App tick (`LiveServices.poll`). The App thread runs two bounded
  steps itself: `ffmpeg -version` (1.2 step 5, before the worker starts) and the replacement of a
  running clock worker (4.1, at most one 2 ms loop sleep). A worker still running at quit is
  detached (1.11). W1 a detached worker owns its job: Worker.start hands the thread its own
  reference to the job (a heap cell holding a copy of the ArcPointer), which the thread drops
  after the job returns, so a job outlives its Worker and the App (tests/test_worker.mojo: a
  detached job reads its own data after its Worker is gone and is destroyed once; an App dropped
  during a recording leaves the recorder to finish its mp4). W2 quit abandons workers: after the
  TUI or command mode has restored the terminal and stopped the device, live_main ends the
  process with _exit (exit_abandoning_workers), so no exit-time destructor runs beside a worker
  still running (terminal.md 2.4, services.md 1.11).
  The App's bpm is the one clockout uses: App passes self.bpm to Services.clock_out and sends
  SetBpm for every clockin tempo (EV_CLOCK_BPM, no log line; services.md 4). A tone3000 fetch
  while a login waits is answered by the App as a Command interaction
  (Services.fetch_login_waiting, nam.md 4.5 step 1); a session load's NAM detail is
  fetch_start's message.

Everything else follows the reference algorithms as written: the R generator (rng.mojo, no
substitution), the voices, the ladder, the flanger, chorus and ping-pong, and the reverb, which
is the reference feedback delay network of signal-chain.md 3.5 (C14-C17 pass with its printed
values). Its feedback loops, for C33: eight tank lines of D(29.7), D(37.1), D(41.1), D(43.7),
D(53.3), D(59.9), D(67.7), D(73.3) samples, each through its own damping state with gain
g_i = 10^(-3 D_i / (sr T60)) < 1 (0.440048 .. at decay 0, at most 0.949989 at decay 0.98), mixed
by the orthogonal Householder matrix I - (2/8) 11^T; four allpasses per channel with coefficient
0.6; every line and allpass is its own DelayLine buffer (no two share samples).

Test seams (no behavior change outside tests): Engine.inject adds fixed values to the dry and
bus sums of every frame (signal-chain.md C19, C23, C24 drive the chain from a known bus sum);
synth.kanun_amp is the kanun envelope of sample_voice, extracted so synthesis.md 12 checks it
directly; timeline.cycle_walk returns the steps, visits, controls and jumps of the cycle-length
walk that cycle_frames counts (timeline.md 44, 45). The strings tests (synthesis.md 24-27) check
the printed values on the reference path (coefficients every sample: SymBank.process at frame 0)
and the M1 path within 2 dB per 50 ms window (the comparable tier of synthesis.md 11).

The video layers (services.md 1.7-1.9, free tier) follow the reference construction
(record_graph.mojo, hud_ass.mojo, carpet.mojo; services.md tests 38, 39 and terminal.md 26, 27).
-/

namespace Project.Implementation
open LeanFM

def j (requirementId reason : String) : RequirementJustification := { requirementId, reason }

def actorBindings : List ActorCodegen :=
  [ { actor := "Performer", typeName := "LiveLoop (keys, the input line, command mode arguments)", sourceFile := "impl/mojo/src/live_app.mojo"
    , justifications :=
        [ j "actor:Performer" "The performer types lines into the TUI (live_app.LiveLoop.ui_loop with keys.mojo and tui_state.Editor: editing, history, Tab, Enter, Esc; terminal.md 4) or passes them as command mode arguments (cmdmode.split_commands, LiveLoop.command_mode; services.md 5); the hooks take --render and --bench arguments (main.mojo run_render, run_bench; terminal.md 1.1, 1.2)."
        , j "task:live_edit" "Each submitted line goes to App.execute_line, which splits it on ';' and runs every part as one interaction (commands.md; eventlog.md 1); the answer is the message the frame draws (draw.mojo) or command mode prints. test_live_app, test_cmdmode, test_cross_cmdmode." ] }
  , { actor := "App", typeName := "App[S: Services]", sourceFile := "impl/mojo/src/app.mojo"
    , justifications :=
        [ j "actor:App" "App owns the authoritative timeline: rows, ids, the remembered rhythm, the jins registry, bpm, sustain, the VCF bank, the FX settings, the live settings of the globals file and its view of NAM; execute_line runs every command of commands.md, logs every interaction (eventlog.mojo) and records the audio commands it issues in order (App.sent, taken by LiveLoop.pump). The services are reached through the Services trait (services_api.mojo; LiveServices in services_live.mojo)."
        , j "property:Timeline first, audio second" "Every command changes App.rows (append_row, insert_row, replace_row, the resync) before it issues the audio commands for that change, and the Phrase lines are written after the change (App.flush_part_audio). test_commands_timeline, test_eventlog."
        , j "property:A rejected command changes nothing" "App.reject sets `✗ …` and the part's audio commands are discarded; every synchronous check of a command runs before its row changes (commands.md, nam.md 1.2). test_commands, test_cross_nam C21, C22."
        , j "property:Entry ids are stable" "Ids come from next_id and are never renumbered: insert, x, up, down and rot move rows, jumps store target ids (timeline.mojo, App.run_insert and the move and delete commands). test_commands_timeline."
        , j "property:Just intonation" "tuning.mojo: roots snapped to the D-based oud lattice (snap_lattice) times each jins ratio p/q. test_tuning, test_cross_misc (tuning.md 16, 19, 21-24)."
        , j "property:Session round trip" "timeline.mojo load_session_text (V1, V2, V3) and save_session_text; App.session_command saves and loads them with the event log's Session branch. test_timeline, test_commands_timeline, test_cross_misc (timeline.md 22, 39)."
        , j "property:LLM commands are checked before any is applied" "App.apply_llm_commands parses and allowlists every returned command (command_llm.llm_allowed) before running any; the edit's audio commands are held and sent only when all succeeded, else the snapshot is restored (services.md 3.12). test_eventlog, test_services_live 15-17."
        , j "property:The LLM never saves, loads, records or plays" "command_llm.llm_allowed admits only score edits, `nam pin` and `nam tone3000`; save, load, m, q, z, pause, start, help, ls, audition, clear, vol, dry, tuneto and prompts are refused, and clockin/clockout do not pass. test_llm, test_services_live 15."
        , j "proof:No input crashes the app" "Lines, session files and HTTP bodies are parsed with checked grammars (num.mojo, command_parse.mojo, nam_json.mojo, http_text.mojo); every failure is a message or a load error naming its line, and a one-note jins builds (tuning.md). test_commands, test_timeline, test_nam, test_http."
        , j "performance:edit to audible change" "An accepted line's audio commands are taken at the same App tick (LiveLoop.pump after execute_line) and pushed into the 512-command ring the callback drains at the start of its next block (one block, 1.33 ms at 64 frames and 48 kHz); a full ring keeps the rest in order in LiveLoop's pending queue (timeline.md 5.7). test_cross_channel (timeline.md 49)."
        , j "resource:App" "The App's state is bounded by MAX_ROWS (4096) rows, MAX_ID ids, 256 jins and 16 LLM exchanges; its outgoing channel is the 512-slot CmdRing (spsc.mojo) with the ordered pending queue in LiveLoop." ] }
  , { actor := "Audio", typeName := "AudioCore (Engine inside)", sourceFile := "impl/mojo/src/audio_core.mojo"
    , justifications :=
        [ j "actor:Audio" "AudioCore.callback is the output callback (signal-chain.md 4.1, 7): it trims the input backlog, drains the command ring (Engine.apply_live, swaps L1), hands a replaced model back, renders the block with Engine.process_block (engine.mojo: playback timeline.md 4, spawning synthesis.md 3, the per frame order synthesis.md 9, the mix signal-chain.md 4) and publishes (audio_published.mojo). The devices are alsa.mojo and coreaudio.mojo; the hooks drive the same Engine from --render and the bench clock (main.mojo). Its mix loop, for maqam.signal_chain, is Engine.frame_step."
        , j "task:timeline_playback" "Engine.tick implements timeline.md 4.2-4.5 (jumps, stop rows, one frame per control row, look-ahead, milestones, evolution with E). test_timeline; test_cross_nam C23 (an N row reached in playback)."
        , j "property:Jump passes" "Engine.tick: a jump with times N counts C[j] up to N-1 (JumpTaken) and resets it on the N-th arrival (JumpExhausted); times 0 never counts. test_timeline."
        , j "property:Controls take no time" "Engine.tick: a control row advances cur, applies its control (apply_control) and ends the frame without stepping a phrase; a stop row takes no frame. test_timeline."
        , j "property:Every implementation logs the same protocol" "The App writes every line of protocol MaqamLive it takes part in (eventlog.mojo, one write per line, ts strictly increasing), including the lines of the services' branch steps, which LiveServices writes on the App's thread (services_live.mojo); the hooks log their session load (main.mojo). test_eventlog, test_services_live, test_cross_nam, test_cross_cmdmode (eventlog.md 1-7), test_hooks."
        , j "property:Every block is on time" "Nothing in AudioCore.callback allocates, frees, locks or blocks (L1, L2); the bench releases blocks on the period grid and reports deadline_misses 0 at 64 frames and 48 kHz with the bench capture, the strings and the reverb (make bench NAM=../../patches/bench-a2.nam). test_audio_core runs the callback body against a fake device."
        , j "property:The reverb tail follows its decay" "dsp.mojo Reverb is the reference network of signal-chain.md 3.5; test_signal_chain C31 checks the tail at 0.5 and 1.5 T60 for decay 0, 0.65 and 0.98."
        , j "property:The reverb is dense and wide" "test_signal_chain C32: every wet sample 100..200 ms after an impulse is nonzero and |rho| < 0.3."
        , j "proof:The audio callback never blocks" "AudioCore.callback and Engine.process_block only read and write memory allocated by the constructor or moved in by swaps (L1): the 1024-voice pool, 256 modes per partition, the row table of MAX_ROWS rows, the effect buffers, the NAM arena; the rings are lock-free SPSC (spsc.mojo), the published values atomics and a seqlock (L3). No lock, channel wait, file or system call. Tested with the allocation watcher (L2, test_audio_alloc)."
        , j "proof:Output is bounded" "engine.mojo frame_step: every voice is clamped (synth.mojo sample_voice), the strings end in tanh, the soft clip and the final clamps of signal-chain.md 4.4 steps 8-10 bound every output sample to [-1, 1]; test_signal_chain C18."
        , j "proof:No missed audio deadline" "The engine's block takes about 87 us of the 1333 us period on the development machine (default.mq, sym and reverb on, input present); with the bench capture the bench reports deadline_misses 0. Substitutions M1-M7, S1-S5 and L1 keep it there."
        , j "proof:The audio thread never waits on the kernel" "rt.mojo lock_memory: mlockall(MCL_CURRENT | MCL_FUTURE) on Linux before the device starts; every buffer is written at construction and one silent block is rendered before the stream starts. request_realtime asks once, before the loop, for SCHED_FIFO 10, then RealtimeKit (rt_rtkit.mojo) on Linux, or the Mach time-constraint policy on macOS (CoreAudio's own I/O thread)."
        , j "proof:The reverb never distorts or rings" "No clamp inside the reverb (only the output clamp), eight line gains g_i < 1 with the orthogonal Householder matrix, separate DelayLine buffers; test_signal_chain C14 and C17."
        , j "proof:The reverb never muddies the low end" "Two 120 Hz high-pass stages per channel; test_signal_chain C34."
        , j "proof:The reverb never produces denormals" "dsp.mojo flushes every reverb state write below 1e-15; test_signal_chain C35."
        , j "proof:A buffer skip is never silent" "An ALSA write returning -EPIPE (alsa.mojo) or a CoreAudio sample-time gap (coreaudio.mojo) is counted (AudioCore.count_underrun) before the stream recovers, and the count is published and shown in the header (signal-chain.md 6.3, 8). test_audio_core C30, test_live_app 3.10."
        , j "proof:Live input never lags behind a backlog" "AudioCore.begin trims the input queue (spsc.FrameRing.trim) to max(3 output blocks, the last chunk + one block) before the block's first frame (signal-chain.md 5.3). test_audio_core C25."
        , j "resource:Audio" "The callback's memory is preallocated: 1024 voices, 4 x 256 modes, a row table of MAX_ROWS rows, effect buffers sized for 2 s of ping-pong at the stream rate, six stereo ladders, the NAM arena; its inbound channel is the 512-slot CmdRing and the 16384-frame input queue (spsc.mojo)." ] }
  , { actor := "Recorder", typeName := "RecordJob (on Worker[RecordJob])", sourceFile := "impl/mojo/src/record.mojo"
    , justifications :=
        [ j "actor:Recorder" "RecordJob renders N cycles with its own mixer from a copy of the rows (record_expand.mojo, record_mix.mojo; services.md 1.4, 1.5), writes the private directory's files, runs ffmpeg (ffmpeg.mojo), stages and renames the mp4 and cleans up (1.6-1.11), on a worker thread started by LiveServices.record_start; the App's check runs the preconditions first (record_expand.record_precheck, ffmpeg.ffmpeg_check). test_record, test_services_live (services.md 33, 34, commands.md 102), test_cross_cmdmode (services.md 48)."
        , j "property:A failed recording leaves no partial mp4" "./maqam-{ts}.mp4 appears only by renaming the finished ./.maqam-{ts}.partial.mp4 after ffmpeg succeeded; RecordJob._fail removes the staged file on every failure path and remove_tree_files removes the temp files (keeping only maqam-ffmpeg.log after an ffmpeg failure). test_record, test_services_live (no mp4 or partial after a failed encode)."
        , j "property:Renders are deterministic" "E and R start at s0 before the first frame, nothing depends on time or threads, and every step runs per frame, so the samples do not depend on the block size. test_hooks: two renders are identical and 64- and 4096-frame blocks give identical samples (synthesis.md 35)."
        , j "property:Renders are comparable" "The frame count (blocks of 64 up to F = cycles * Lc, at most 600 s) and the onset record are exact-tier and checked by test_hooks (timeline.md 44, 45, 48; synthesis.md 36); the samples follow the reference algorithms with substitutions M1-M8 above." ] }
  , { actor := "Ffmpeg", typeName := "ffmpeg child process (posix_spawnp)", sourceFile := "impl/mojo/src/ffmpeg.mojo"
    , justifications :=
        [ j "actor:Ffmpeg" "ffmpeg.run_ffmpeg runs `nice -n 10 ffmpeg …` without a shell (worker_spawn.spawn_wait) with -filter_complex_script, then once more with the plain graph inline, stderr to maqam-ffmpeg.log (services.md 1.10). test_record and test_services_live with a fake ffmpeg on a private PATH."
        , j "proof:Possibly an external tool is missing" "ffmpeg.ffmpeg_check runs `ffmpeg -version` before anything starts and names what to install when it is not found, did not run or could not start (services.md 1.2 step 5). test_record, test_services_live 34, test_cross_cmdmode 48." ] }
  , { actor := "Llm", typeName := "LlmJob (on Worker[LlmJob])", sourceFile := "impl/mojo/src/llm.mojo"
    , justifications :=
        [ j "actor:Llm" "LlmJob sends the exact OpenAI or Anthropic request (services.md 3.8) through the network seam, runs one round of find_nam_captures tool calls (3.10) and returns the cleaned answer or the edit's commands (3.9, 3.11); LiveServices.llm_start captures the history, the score context and the prompt and starts it on a worker; the App applies or rolls back what it returns. test_llm, test_services_live."
        , j "proof:Secrets stay out of files, scores and prompts" "The API key is read once (llm.LlmEnv.from_env) and used only in the request header (llm.request_headers); the TONE3000 token only in an Authorization header to https TONE3000 hosts (tone3000.t3k_host_gets_token). No message, history entry, session, score context or log field holds either. test_services_live (the key is in the header, not in the body or any log line), test_tone3000, test_cross_nam C16 (the token in no message or log line)." ] }
  , { actor := "Web", typeName := "Seam (offline, fake, live through libcurl)", sourceFile := "impl/mojo/src/http.mojo"
    , justifications :=
        [ j "actor:Web" "Every HTTP request, the OAuth loopback listener and the browser launch go through one Seam (nam.md 5): FetchJob downloads into the cache (nam_fetch.mojo, nam.md 2.4), LoginJob runs the PKCE login (oauth.mojo, 4.2), SearchJob and the LLM tool search use http_nam_search.mojo (3.4), the TONE3000 API tone3000.mojo (4.3-4.5); live requests use libcurl loaded at run time (curl.mojo)."
        , j "proof:Tests do not reach out" "Seam.from_env is offline when MAQAM_OFFLINE is set; every test constructs the offline or the fake seam (LiveServices.seam is replaced right after construction), and the fake seam counts attempts and logs requests without a socket, a name lookup or a browser. test_http, test_nam_cache, test_tone3000, test_llm, test_services_live, test_cross_nam C18."
        , j "proof:Cache writes stay in the cache" "nam_cache.sanitize reduces every name to [a-z0-9_-] (no `/`, no leading dots) before any path is formed; FetchJob writes only {cache dir}/{n}.nam.part and renames it to {cache dir}/{n}.nam after it built as a model, removing the .part on every failure. test_nam_cache C17, C19, test_cross_nam C16 (`../../evil` targets evil.nam in the cache)."
        , j "property:A download is cached before it is loaded" "LiveServices._fetch_done hands the model to the App (EV_NAM_MODEL, then SetNamModel and NamLoaded) only after the rename (Cached); a fetch abandoned by a load or rolled back with an LLM edit installs nothing. test_cross_nam (the Fetch branch lines, the rolled-back pin, the abandoned fetch)." ] }
  , { actor := "Disk", typeName := "fileio (C library)", sourceFile := "impl/mojo/src/fileio.mojo"
    , justifications :=
        [ j "actor:Disk" "Files go through the C library so failures carry the OS error text (commands.md 1.1): sessions and the globals file (fileio.mojo, globals.mojo), the NAM cache (nam_cache.mojo, app_nam.mojo), the recording's files and rename (record.mojo), the credentials file mode 0600 (tone3000.mojo), the WAV and onset logs of the hooks, and the event log."
        , j "proof:Implementations stand alone" "impl/mojo builds with mojo from PATH and -I src only (Makefile); it reads patches/ and nothing under another implementation's directory."
        , j "proof:The event log carries only declared fields" "eventlog.EventLog writes only the fields of each message's structure in spec/Maqam.leanfm, URLs without query and fragment, nothing when MAQAM_EVENT_LOG is unset, and LiveServices logs no field holding a key, token, code or verifier. test_eventlog, test_services_live (the API key in no line), test_cross_nam C16, test_cross_cmdmode (eventlog.md 1, 2, 5)." ] } ]

def msg (name transport reason : String) (ref_ : String := "message:" ++ name) : MessageCodegen :=
  { message := name, wireType := name, transport := .inProcessChannel transport
  , justifications := [j ref_ reason] }

def messageBindings : List MessageCodegen :=
  [ msg "CommandLine" "LiveLoop -> App.execute_line" "The TUI's Enter (tui_state.Editor, live_app.LiveLoop) or each command mode argument (LiveLoop.command_mode) calls App.execute_line on the App's thread; logged Command (eventlog.md 4)."
  , msg "Rejected" "App.message" "App.reject sets `✗ <reason>`, discards the part's audio commands and logs Rejected; the frame or command mode shows it."
  , msg "Shown" "App.message" "The part's final message, logged Shown; draw.mojo shows it in the message box (terminal.md 3.5), command mode prints it."
  , msg "AudioCmd" "App.sent -> LiveLoop pending queue -> spsc.CmdRing (512) -> AudioCore.drain" "App issues AudioCmd values (timeline.mojo) into App.sent; LiveLoop.pump takes them at every App tick, keeps them in order in its pending queue and pushes what fits into the 512-slot ring (LiveAudio.send), never a second SetNamModel while one is in flight; AudioCore.drain applies them at the start of the next block. The hooks apply them directly (Engine.apply). test_cross_channel (timeline.md 49), test_live_app."
  , msg "Position" "audio_published (atomics, seqlock)" "AudioCore publishes the playback position, jump counters, meters, latency, underruns and NAM status (audio_published.mojo); LiveLoop.sync_audio reads them at every App tick into App.set_position and the header (terminal.md 3.10)."
  , msg "PhraseStart" "Engine milestone" "Engine.tick sets M_PHRASE_START when subdivision 0 of pass 0 fires (timeline.md 4.2 step 4.2); spawning reads it."
  , msg "JumpTaken" "Engine counters" "Engine.tick counts the jump (C[j] = c, cur = target) and publishes the counter."
  , msg "JumpExhausted" "Engine counters" "Engine.tick resets the counter and moves to the failure target or the next row."
  , msg "ControlApplied" "Engine.apply_control" "Engine.apply_control applies a control row's effect at its frame (timeline.md 4.4), N rows only live (Engine.nam_rows)."
  , msg "SaveSession" "fileio write" "App.session_command `save`: save_session_text written through the C library; logged in the Session branch."
  , msg "LoadSession" "fileio.read_file_bytes" "App.session_command `load` and the hooks' load_or_exit read the session with read_file_bytes."
  , msg "SessionText" "fileio.read_file_bytes" "The bytes read; load_session_text parses them (V1, V2, V3)."
  , msg "SessionError" "fileio.read_file_bytes" "A read failure: `✗ load failed: {reason}` in the App, `maqam-live: could not read <path>: <reason>` and exit 1 in the hooks."
  , msg "Loaded" "App.message" "A loaded session resyncs the audio side (timeline.md 5.5, nam.md 1.4) and shows `loaded session ← {path}` with its NAM detail; logged Loaded."
  , msg "LoadFailed" "App.message" "`✗ load failed: line {n}: {reason}`, nothing changed; the hooks exit 1 with `maqam-live: could not load …`."
  , msg "Render" "LiveServices.record_start -> Worker[RecordJob]" "The App shows `◉ rendering {N}×…` and logs Record; LiveServices.record_start logs Render and starts RecordJob on its worker with a copy of the rows."
  , msg "Encode" "RecordJob -> worker_spawn.spawn_wait" "RecordJob runs ffmpeg (ffmpeg.run_ffmpeg); logged Encode at the App tick that collects the result (LiveServices._record_done)."
  , msg "Encoded" "worker_spawn.spawn_wait exit status" "ffmpeg exited successfully on one of its two attempts; logged Encoded."
  , msg "EncodeFailed" "worker_spawn.spawn_wait exit status" "Both attempts failed or ffmpeg could not start: `✗ ffmpeg failed to create MP4; read {D}/maqam-ffmpeg.log, …`; logged EncodeFailed, RenderFailed, RecordFailed."
  , msg "WriteMp4" "nam_cache.rename_file" "RecordJob renames ./.maqam-{ts}.partial.mp4 to ./maqam-{ts}.mp4; logged WriteMp4, then Written or WriteFailed."
  , msg "RecordSaved" "Worker[RecordJob] done -> LiveServices.poll" "`saved → ./maqam-{ts}.mp4`; logged Saved (path) and RecordDone; the path is command mode's stdout line (UiServices.progress().last_recording)."
  , msg "RecordFailed" "Worker[RecordJob] done -> LiveServices.poll" "`✗ could not record: …` or the ffmpeg message; logged RenderFailed and RecordFailed; a worker that ends without a result gets the `stopped unexpectedly` message (services.md 1.11)."
  , msg "Ask" "LiveServices.llm_start -> Worker[LlmJob]" "After App.ask_llm logs Prompt, LiveServices.llm_start captures the history, the score context (score.score_view) and the sent prompt, logs Ask and starts LlmJob; one request in flight."
  , msg "ToolCommands" "Worker[LlmJob] done -> EV_LLM_COMMANDS" "An edit's commands after splitting (llm_edit.extract_commands); logged Commands (count) and handed to App.apply_llm_commands, which reports its result back through llm_applied for the history."
  , msg "Answer" "Worker[LlmJob] done -> EV_MESSAGE" "A question's cleaned answer, shown as the message and remembered; logged Answer, Explained."
  , msg "LlmError" "Worker[LlmJob] done -> EV_MESSAGE" "`✗ {e}` (HTTP, transport, parse, missing tool call); logged LlmFailed, AskFailed; the history and score unchanged."
  , msg "Applied" "App.apply_llm_commands" "All commands succeeded: the held audio commands are sent, each logged Apply, then `LLM applied {k} edit command(s)` and Applied."
  , msg "RolledBack" "App.apply_llm_commands" "A refused command or a failing one: the snapshot (rows, next id, rhythm, bpm, sustain, bank, fx, paused, registry) is restored, the held commands discarded, logged RolledBack; a pin it started installs nothing (LiveServices.llm_applied)."
  , msg "Download" "LiveServices.fetch_start -> Worker[FetchJob]" "After the App logs Fetch (and the row's Phrase lines), LiveServices logs Download and starts FetchJob (or, for a tone3000 without a usable token, the login first, nam.md 4.5); one fetch at a time (fetch_busy)."
  , msg "ModelBytes" "Worker[FetchJob] done -> LiveServices.poll" "The body streamed into {n}.nam.part built as a model; logged Model."
  , msg "DownloadFailed" "Worker[FetchJob] done -> LiveServices.poll" "`✗ NAM download failed from {url}: …` and the other texts of nam.md 2.4; logged DownloadFailed, NamFailed; NAM status error."
  , msg "CacheWrite" "nam_cache.rename_file" "The rename into {cache dir}/{n}.nam; logged CacheWrite, then Cached, or CacheFailed and NamFailed."
  , msg "NamLoaded" "EV_NAM_MODEL -> SetNamModel" "A fetched model reaches the App as EV_NAM_MODEL and goes to the audio side as SetNamModel (logged NamModel, NamLoaded); a model from the cache or a local file is installed at once by App.install_model; the bench's --nam capture by Engine.set_nam_model." ]

def implementation : ImplementationSpec :=
  { requirementId := Project.Requirements.requirements.id
  , target := .mojo
  , moduleName := "maqam-live"
  , outputDirectory := "impl/mojo"
  , actors := actorBindings
  , messages := messageBindings
  , channels :=
      { sendFunction := "LiveAudio.send (spsc.CmdRing.try_push), called by LiveLoop.pump"
      , receiveFunction := "AudioCore.drain (CmdRing.peek, pop_done) at the start of each block"
      , tryReceiveFunction := "CmdRing.peek (non-blocking; empty: the block renders with no command)"
      , closeFunction := "LiveAudio.stop (the device stops; the ring is dropped with it)"
      , sendFull := .blockWithoutMutation
      , receiveEmpty := .blockWithoutMutation
      , tryReceiveEmpty := .returnNoneKeepRunnable
      , sendClosed := .rejectWithoutMutation
      , receiveClosed := .drainThenReturnClosed
      , closeSemantics := .idempotentWakeWaiters
      , justifications :=
          [ j "resource:App" "The App-to-audio channel is the 512-slot SPSC CmdRing (spsc.mojo, the Requirements bounds); a push into a full ring returns False without changing it and LiveLoop keeps that command and every later one in order in its pending queue (timeline.md 5.7), so each command waits unchanged, in order, until the ring has room (blockWithoutMutation, the only full-channel semantics LeanFM names) while the App's thread itself never blocks; the callback only ever try-receives (CmdRing.peek), so an empty ring never makes it wait. test_cross_channel (timeline.md 49), test_audio_core, test_live_app." ] } }

end Project.Implementation
