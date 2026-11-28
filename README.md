# maqam2

A live-coding sequencer for just-intonation maqam, specified once and implemented in several
languages from that specification alone: two in Rust, two in Zig, one in Mojo and one in C.

The `.mq` session files in `patches/` and the documents in `docs/` and `book/` are shared by every
implementation. Each implementation lives in `impl/<name>/` and holds only its source, build and
tests.

## Start

You need a LeanFM checkout, built once (`make build` in it). It is expected at `~/code/leanFM`;
give another location with `LEANFM=/path/to/leanFM` on any `make` command.

```sh
cd ~/code/maqam2
make mcp          # writes .mcp.json pointing at your LeanFM checkout
make spec-check   # checks spec/Requirements.lean
make claude       # starts Claude Code here, connected to LeanFM
```

In Claude Code, `/mcp` should list `leanfm` as connected. Ask it to "list the projects with
project_view": `maqam2` should be among them.

To see the project in LeanFM's browser views instead, run `make serve` and open
http://127.0.0.1:8080.

## Layout

| Path | What | Shared |
|---|---|---|
| `spec/` | requirements, protocols, proto | yes |
| `patches/` | `.mq` session files, the bench NAM capture | yes |
| `docs/`, `book/` | documents | yes |
| `impl/<name>/` | one implementation's source, build, tests and mapping | no |
| `logs/events.log` | the event log the implementations write | (not in git) |

## Status

The specification is complete enough to generate an implementation from: `spec/Requirements.lean`
(the registry), the behavioral documents in `spec/behavior/` (start with its `README.md`), the
protocols `spec/Maqam.leanfm` and `spec/AudioPeriod.leanfm`, and the book (`book/main.pdf`, the
overview and reading guide). Implementations are listed in `manifest.json`; each place an
implementation has to guess is fixed in the specification first.

`make check` runs the spec check and then every implementation's own `make check`.
