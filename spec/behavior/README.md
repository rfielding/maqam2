# Behavioral specification

These documents are the detailed, normative half of the maqam2 specification. `spec/Requirements.lean`
is the registry: actors, messages, tasks, properties and proof obligations, and it includes each
document here as a markdown section. An implementation in `impl/<name>/` is written from these
documents, the registry, the protocols (`spec/*.leanfm`), `docs/`, `book/` and the session files
in `patches/`, and from nothing else.

maqam2 exists to compare languages, so the specification fixes what must be the same and leaves
each implementation free to use what its language does best: its own data structures, numeric
types, threading, SIMD, DSP algorithms and terminal drawing. Every statement belongs to one of
three tiers.

## The three tiers

**Exact.** Agreement byte for byte, frame for frame, or to the stated decimals; conformance
tests compare exactly.
- The command language: syntax, aliases, ranges, defaults, every message text, row sources,
  ids, rejections (`commands.md`).
- Pitch: every note frequency of a phrase (`tuning.md`), to 1e-9 relative.
- Time: the timeline's playback order, repeat and jump counting, and the frame at which every
  phrase, note and drum hit starts at a given sample rate (`timeline.md`, `tuning.md`). Renders
  of one session from different implementations have the same number of frames.
- Files and formats: session (`MAQAM_SESSION_V3`, V1, V2) and globals files, the NAM model file
  format, the WAV header, MP4 file naming, the cache layout (`timeline.md`, `nam.md`, `services.md`).
- Wire protocols: HTTP requests to the LLM providers, TONE3000 and download hosts, ffmpeg
  arguments, MIDI clock bytes (`services.md`, `nam.md`).
- Hooks: command line arguments, exit codes, the event log (`eventlog.md`), the bench JSON and
  the AudioPeriod stream (`terminal.md`, `signal-chain.md`).
- Bounds and the protocols `MaqamLive` and `AudioPeriod`.

**Comparable.** The sound. `synthesis.md` and `signal-chain.md` (and the recorder's mix in
`services.md`) give a **reference algorithm** for every voice, filter and effect, with its
parameters, ranges, defaults and the order of the stages. An implementation follows the order of
stages, the parameters and their meaning, and may realize each stage with any algorithm and
numeric precision whose output is comparable to the reference by the criteria of the registry's
markdown section `comparison` (level per 50 ms, band energies per second, the reverb's measured
properties, NAM error below -60 dB). Constants given as part of a stage's character (a cutoff, a
decay time, a gain, a curve) are normative; the arithmetic that realizes them is not. Within one
implementation renders are deterministic: the same samples on every run. The conformance tests of
these documents that quote samples are checks of the reference algorithm: an implementation that
follows the reference meets them to 1e-4 unless the test states its own tolerance; one that does not replaces them with the comparison
criteria and says so in its `Implementation.lean`.

**Free.** Everything not observable: architecture, threads (within the real-time rules),
allocation strategy (within the bounds and the rule that the audio callback never allocates,
locks or blocks), how the terminal is drawn (the visible content, layout and colors of
`terminal.md` are normative; the escape sequences that produce them are not), how the carpet and
the HUD of a recording are produced (`terminal.md` 5 and `services.md` 1.7-1.9 are the reference;
their pixels are compared by eye, not by value).

**Performance** is a hard requirement in every tier: no missed audio deadline at 64 frames and
48 kHz with the bench NAM capture `patches/bench-a2.nam` (`nam.md` 6.12), the sympathetic strings and the reverb running (protocol
`AudioPeriod`, the bench). Where a reference algorithm cannot meet it in some language, the
implementation chooses a comparable one that does.

## Documents

| Document | Covers |
|---|---|
| `commands.md` | The command language: every command, its syntax, values, ranges, effects and messages |
| `tuning.md` | Pitch names, the oud lattice, jins and maqam tables, phrase parsing, rhythm, timing |
| `timeline.md` | The timeline: entries, ids, playback, jumps, controls, ticks; sessions, globals |
| `synthesis.md` | Voices, drums, envelopes, the sympathetic strings, soft clipping |
| `signal-chain.md` | VCF, effects, cabinet, buses, live input, mixing, devices, underruns |
| `nam.md` | The NAM model format and inference, nam commands, cache, downloads, TONE3000 |
| `services.md` | Recording to MP4, LLM editing, MIDI clock in and out, command mode |
| `terminal.md` | Command line arguments, startup, the TUI layout, keys, the carpet, the help overlay |
| `eventlog.md` | The event log: sessions, line format, which messages each interaction logs |

Each document ends with **Conformance tests**: concrete inputs and the outputs they must give.
Every implementation turns these into its own tests.

Shared inputs these documents name: `docs/help.md` (the text the help overlay shows, upstream's
README at revision 72c11f5, kept verbatim) and the session files in `patches/`.

**Precedence.** These documents supersede the short markdown summaries in `spec/Requirements.lean`
(grammar, ranges, timing, session, live-input) wherever they are more detailed. A disagreement
between two documents is a defect of the specification and is fixed before any implementation
follows either. Owners where topics meet: phrase parsing, jins lookup, ratios and scales
`tuning.md`; rows, playback, cycles, sessions, the audio command channel and bounds
`timeline.md`; the command-line syntax, messages and row sources `commands.md` (deferring to the
owners above for what they own); the recording HUD `services.md` 1.8; the `--render` path
`signal-chain.md` with `services.md` 2; `nam` behavior `nam.md`; the event log `eventlog.md`; the
language reference text (help, LLM system prompt) `commands.md` Appendix A; the OS error text
that ends many failure messages (C's `strerror` text, nothing added) `commands.md` 1.1.
