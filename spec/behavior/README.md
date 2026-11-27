# Behavioral specification

These documents are the detailed, normative half of the maqam2 specification. `spec/Requirements.lean`
is the registry: actors, messages, tasks, properties and proof obligations, and it includes each
document here as a markdown section. An implementation in `impl/<name>/` is written from these
documents, the registry, the protocols (`spec/*.leanfm`), `docs/`, `book/` and the session files
in `patches/`, and from nothing else.

Each document states what a performer, a session file, a recording, the terminal or a remote
service can observe: every command, value, range, default, formula, constant, file format and
message text needed to reproduce the behavior. Where a document says "exactly", byte-for-byte
or sample-for-sample agreement is required; elsewhere the wording fixes behavior, not code.
Algorithms are given as formulas and ordered steps, never as code in a particular language.

Each document ends with **Conformance tests**: concrete inputs and the outputs they must give.
Every implementation turns these into its own tests.

| Document | Covers |
|---|---|
| `commands.md` | The command language: every command, its syntax, values, ranges, effects and messages |
| `tuning.md` | Pitch names, the oud lattice, jins and maqam tables, phrase parsing, rhythm, timing |
| `timeline.md` | The timeline: entries, ids, playback, jumps, controls, ticks; sessions, globals |
| `synthesis.md` | Voices, drums, envelopes, the sympathetic strings, soft clipping |
| `signal-chain.md` | VCF, effects, cabinet, buses, live input, mixing, devices, underruns |
| `nam.md` | The NAM model format and inference, nam commands, cache, downloads, TONE3000 |
| `services.md` | Recording to MP4, LLM editing, MIDI clock in and out |
| `terminal.md` | Command line arguments, startup, the TUI layout, keys, the carpet, the help overlay |

Shared inputs these documents name: `docs/help.md` (the text the help overlay shows, upstream's
README at revision 72c11f5, kept verbatim) and the session files in `patches/`.

**Precedence.** These documents supersede the short markdown summaries in `spec/Requirements.lean`
(grammar, ranges, timing, session, live-input) wherever they are more detailed. A disagreement
between two documents is a defect of the specification and is fixed here before any
implementation follows either. Owners where topics meet: phrase parsing and scales `tuning.md`;
rows, playback, sessions and bounds `timeline.md`; the recording HUD subtitles `services.md` 1.8;
the `--render` path `signal-chain.md` (with `services.md` 2); `nam` behavior `nam.md`.
