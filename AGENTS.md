# maqam2 agent instructions

maqam2 is a live-coding sequencer for just-intonation maqam, built as a LeanFM project in its own
repository. It exists to test languages: one specification, several implementations generated
from it. This directory is the project's exclusive root; nothing it owns lives elsewhere.

## The rule

**Implementations are generated from the specification alone.** Code in `impl/<name>/` may be
written only from `spec/`, `book/`, `docs/` and `patches/`. It never reads, copies or ports code
from another implementation, here or elsewhere. When an implementation needs something the
specification does not say, the specification is incomplete: change the specification first, then
every implementation.

## Layout

- `spec/` the specification: `Requirements.lean` (observable requirements), `Maqam.leanfm` and
  `AudioPeriod.leanfm` (protocols), `Requirements.proto`. Shared by every implementation.
- `patches/` the `.mq` session files and the bench NAM capture `bench-a2.nam`. Shared: every
  implementation loads the same files.
- `docs/` and `book/` the documents. Shared.
- `impl/<name>/` one implementation: source code, its build, its tests, and its
  `Implementation.lean` mapping requirements to that source. Nothing else.
  Planned: `rust-a`, `rust-b`, `zig-a`, `zig-b`, `mojo`, `c` (plain C, no C++).
- `logs/events.log` the event log every implementation writes (LeanFM's project-log convention).

## References (read only)

The specification is being worked out from two existing codebases. Read them to learn what the
specification must say; never copy from them into `impl/`:

- `~/code/maqam`: the live Rust app, the newest behavior.
- `~/code/leanFM/projects/Maqam`: an earlier reverse-engineered specification (the seed of
  `spec/`) with `impl/rust` and `impl/zig`. The Zig port is reported to go around the specification
  in places; treat it as evidence of gaps in the specification, not as a source.

## Working

Read `~/code/leanFM/AGENTS.md` and `~/code/leanFM/SKILL.md`; the LeanFM method applies here.
Work in three layers, in order, checking each before the next: observable requirements, then each
implementation's mapping, then source. State each feature's positive invariant and its negative
requirements, and map each material negative requirement to a control and a negative test.

LeanFM is reached through MCP (`make mcp` writes `.mcp.json`); use its tools on this project
(`project` "maqam2", files under `spec/`) for checks, diagrams and log conformance, and show
generated views rather than hand-drawn ones.

Run `make check` before reporting. Never copy, print or commit `.tone3000-auth.json`, `.nam/`
captures, API keys, `.globals.ml` or recordings. Review and acceptance happen in git: stage your
work with `git add`, never commit or push, and report `git status --short`.
