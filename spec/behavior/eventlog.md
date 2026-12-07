# The event log

Exact tier (`README.md`). With `MAQAM_EVENT_LOG=<path>` set, every implementation appends to
`<path>` one line per message of protocol `MaqamLive` (`spec/Maqam.leanfm`) that it takes part
in, and the log conforms to that protocol (LeanFM `session_conform`). Unset, no file is opened and
nothing is written. This is the hook that makes implementations comparable at the level of
interactions; `--bench --period-log` writes the stream of protocol `AudioPeriod` in the same line
format (`signal-chain.md`, `terminal.md` 1).

## 1. Sessions

The App numbers **interactions** 1, 2, 3, … in the order they start, per process; the number,
as a decimal string, is the `session` of every event of that interaction, except the messages of
a `sessions { }` block of the protocol. One interaction is:

- one part of a typed line (lines are split on `;`, `commands.md` 2), including an LLM prompt
  and the clock commands;
- one part given after `--` on the command line (command mode, `services.md` 5);
- the session load that `--render` or `--bench` performs before it starts (session 1).

**Messages to the Audio callback.** In `spec/Maqam.leanfm` every message from App to Audio
(`Phrase`, `Resync`, `Apply`, `NamModel`, `Stop`) sits in a `sessions { }` block: each such
message is a session of its own, nested in its interaction. Its `session` is the interaction's
number, a `.`, and its position among that interaction's messages to Audio, counted from 1 in send
order: the first `Phrase` of interaction 1 is session `1.1`, the next `1.2`; the `Stop` of a quit
interaction 3 is `3.1`. Every other line of the interaction carries the plain number. (LeanFM
checks each block instance as its own session; a log that put these lines under the plain number
would not conform.)

Loading the globals at startup is not an interaction and is not logged. Interactions overlap: a
recording, an LLM request or a NAM download finishes on its worker thread while later
interactions start, so lines of different sessions interleave; the lines of one session are in
the order the protocol gives.

## 2. Line format

Each line is one JSON object, UTF-8, ended by LF, with these members in this order:

| member | value |
|---|---|
| `ts` | decimal string: nanoseconds of one monotonic clock of the machine; strictly increasing within the file (an event whose clock reading is not greater than the previous line's takes the previous `ts` + 1) |
| `session` | the interaction's number as a decimal string, or for a message to Audio that number, `.` and the message's position (section 1) |
| `from`, `to` | role names exactly as the protocol writes them: `Performer`, `App`, `Audio`, `Recorder`, `Ffmpeg`, `Llm`, `Web`, `Disk` |
| `label` | the protocol's message label |
| `cause` | the `ts` of the event the protocol names as this message's cause; omitted when the protocol names none |
| `fields` | an object holding exactly the fields of the message's structure in `spec/Maqam.leanfm`, in declaration order; `Nat` as a decimal string, `String` as a JSON string, an absent `Option` omitted; the member is omitted when the label has no structure |

Example: `{"ts":"81234567890","session":"3","from":"Performer","to":"App","label":"Command","fields":{"line":"bpm 140"}}`.

No line ever holds a secret (API key, TONE3000 token, OAuth code or verifier, credentials file
content, a signed query string) or a field its message does not declare. URLs are logged without
query and fragment.

## 3. Who writes

The App writes every line, including those for messages it sends to the Audio callback and those
its workers observe (Recorder, Ffmpeg, Llm, Web, Disk outcomes are reported to the App, which logs
them). The audio callback never logs. Lines are written whole (one write per line) and serialized
across threads. If the file cannot be opened or a write fails, the App shows
`✗ event log: {reason}` (the OS error text, `commands.md` 1.1) once in the response area, stops
logging and keeps running. The hooks (`--render`, `--bench`) have no response area: they write
that line once to stderr, stop logging and go on; the exit code does not change.

## 4. Which branch, which lines

The branch is fixed by what the interaction is; the lines follow the branch in protocol order.

**Command** (every interaction not listed below). `Command` (Performer → App, `line` = the part,
trimmed, as typed). Then, only if the part succeeds, one `Phrase` (App → Audio) per audio command
it sends, in send order, after the App has changed its own timeline: `kind` = the audio command's
name (`commands.md` 1.1), `entry_id` = the id of the timeline row it adds, changes or removes, or
absent: `MovePhrase` carries the id of the moved row; `QueueNextPhrase`, `SetCurPhrase`,
`Rotate` and the `AddPhrase` of an audition row (`commands.md` 8.24, a row not in the timeline)
carry none. Then `Shown` (App → Performer, cause `Command`) when the part's final message does not
begin with `✗ `, otherwise `Rejected` (cause `Command`), and a rejected part has sent no audio
command (`commands.md`: a rejected command changes nothing). Interactions that are rejected
before their own branch starts (an `m` whose preconditions fail, an LLM prompt with no key or
while another is in flight, a `nam` fetch refused before its download, a `save` with no path
while there is no session path, rejected `usage: save <path>` before any disk access) are
Command interactions ending in `Rejected`.

**Session** (`save`, `load`, and the load of `--render`/`--bench`). `Session` (Performer → App),
`ReadOrWrite` (App → Disk, cause `Session`), then `Failed` (Disk → App, cause `ReadOrWrite`: the
file could not be read or written) and `LoadFailed`; or `Done` (Disk → App, cause `ReadOrWrite`)
and then: for a save, `SessionSaved`; for a load whose text does not parse (`timeline.md` 7),
`LoadFailed`; for a load that succeeds, one `Resync` (App → Audio) per audio command the resync
sends, then `Loaded`. The answers to the Performer have cause `Session`.

**Record** (`m`, `services.md` 1.12): `Record`, `Render`, then `Encode` and either `Encoded`,
`WriteMp4` and `Written`, `Saved` (`path`), `RecordDone` (or, when the rename fails, `WriteFailed`,
`RenderFailed`, `RecordFailed`), or `EncodeFailed`, `RenderFailed`, `RecordFailed`; or, when the
render fails before ffmpeg starts, `RenderFailed`, `RecordFailed`.

**Prompt** (an LLM prompt, `services.md` 3): `Prompt` (`provider` = `openai` or `anthropic`,
`text` = the prompt after its prefix), `Ask`, then `Commands` (`count`) followed by one `Apply` per
held audio command and `Applied`, or `RolledBack` with no `Apply`; or `Answer`, `Explained`; or
`LlmFailed`, `AskFailed`.

**Fetch** (a `nam` command that downloads, `nam.md` 8): `Fetch` (`url`, `name` sanitized), one
`Phrase` per audio command for the timeline row a typed `nam pin` or `nam tone3000` adds,
`Download` (App → Web), then `Model`, `CacheWrite` (App → Disk, the rename into the cache) and
either `Cached` followed by `NamModel` (App → Audio, one per model handed over) and `NamLoaded`, or
`Cached` followed by `NamCached` (`nam import`: cached, not loaded), or `CacheFailed` and
`NamFailed`; or `DownloadFailed` and `NamFailed`. `nam.md` 8 lists which commands are fetches
(`nam <URL>`, `nam import <URL>`, an uncached `nam pin` or `nam tone3000`, typed, inserted or
edited) and when each line is written. A load from the cache is a Command interaction. A download
started by a session load or by an LLM edit belongs to that interaction and logs no Fetch-branch
lines; the `SetNamModel` it issues when it finishes comes after that interaction has ended
(`Loaded`, `Applied`) and is not logged either.

**Quit** (`q`, `quit`, Ctrl-C, Ctrl-Q, the end of command mode): `Quit`, then one `Stop` (App →
Audio). The end of command mode is a Quit interaction only when no `q` or `quit` part of the run
already logged one (`maqam-live d bayati 44 -- q` logs one Quit, the `q`'s, test 2). A TUI ended
from outside (SIGTERM, SIGHUP, SIGINT or SIGQUIT) or by the end of terminal input (`terminal.md`
1.5) logs no Quit interaction.

**Not logged.** Besides the startup globals (section 1): the tempo a running `clockin` sends to
the Audio callback (`SetBpm`, `services.md` 4.2), which belongs to no interaction and is not a
message of `MaqamLive`, and the `SetNamModel` of a load- or LLM-started download (above).

## 5. Conformance tests

1. `MAQAM_EVENT_LOG` unset: run command mode `maqam-live d bayati 44 -- q`; no file is created.
2. Command mode `maqam-live d bayati 44 -- bpm 999 -- q` (`terminal.md` 1.3) with the log set gives three interactions: session
   1 `Command{line:"d bayati 44"}`, session 1.1 `Phrase{kind:"AddPhrase", entry_id:"0"}`, session
   1 `Shown`; session 2 `Command{line:"bpm 999"}`, `Rejected`; session 3 `Quit`, session 3.1
   `Stop`; `session_conform` accepts it.
3. `save /nonexistent-dir/x.mq` logs `Session`, `ReadOrWrite`, `Failed`, `LoadFailed`.
4. `load patches/default.mq` logs `Session`, `ReadOrWrite`, `Done`, then one `Resync` per audio
   command, then `Loaded`; every `cause` names the `ts` of the event the protocol names.
5. `ts` is strictly increasing over the whole file; every `session` is a decimal string, or
   (messages to Audio only) two decimal strings joined by `.`.
6. A prompt with no API key set logs `Command`, `Rejected` and never `Prompt` or `Ask`.
7. No line of any test log contains a field not declared in `spec/Maqam.leanfm`, nor the value of
   any `*_API_KEY` or `TONE3000_ACCESS_TOKEN` variable set for the test.
