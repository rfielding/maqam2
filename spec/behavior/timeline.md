# The timeline: rows, ids, playback, sessions and globals

The timeline is the ordered list of rows the performer builds. The App owns the authoritative copy;
the audio side holds a playing copy it walks one output frame at a time. This document fixes the
row kinds, how ids are allocated and referenced, what every structural edit does to the timeline
and to playback, the playback state machine exactly, the session file formats (MAQAM_SESSION_V3
byte for byte, V2 and V1 for loading), the globals file, and the bounds. How a phrase row's bar is
built is in `tuning.md`; the syntax and messages of the setting commands that create control rows
(bpm, s, vcf, fx, vol, dry, nam, sym) are in `commands.md`; how notes and drums sound is in
`synthesis.md`; the effect of a control on the signal path is in `signal-chain.md`, `nam.md`.

Messages are quoted without the terminal's prefix; a rejection is shown as `✗ <message>` and
**changes nothing**: no row, no id, no remembered rhythm, no audio command (Requirements: "A
rejected command changes nothing"). "No message" means the message line is cleared.

## 1. Rows

Every row has an **id** (an integer 0..4294967295, unique within the timeline) and a **source**
(the text shown for it and, for most kinds, saved for it). There are three families:

* **Phrase rows** (kind P): a bar (`tuning.md`) and a **repeat** count 1..20 (passes per visit).
* **Jump rows** (kind J): a **target** id, an optional **failure target** id, and **times**
  (0 = always, otherwise 1..10000).
* **Control rows**: one setting change that takes effect when playback reaches the row.

| Kind | Session letter | Made by | Source text | When reached |
|---|---|---|---|---|
| Phrase | P | a phrase line | the line as typed, trimmed | plays `repeat` passes |
| Jump | J | `j` | `j <t> always` (times 0, failure target not shown), `j <t> else <f> <n>`, or `j <t> <n>` | branches (section 4.3) |
| Tempo | B | `bpm` | `bpm <v>` (v as in 7.2) | sets bpm |
| Sustain | S | `s`, `sus` | `s <v>` | sets sustain |
| Filter | V | `vcf` and its aliases | canonical vcf text (`commands.md`) | applies the vcf change |
| Effects | F | `fx` and its aliases | canonical fx text (`commands.md`) | applies the fx change |
| Volume | L | `i`/`edit` with `vol` | `vol <v>` or `vol <bus> <v>` | sets vol or a bus vol on the audio side only |
| Dry | D | `i`/`edit` with `dry` | `dry <percent>` | sets the dry mix on the audio side only |
| NAM | N | `nam off/gain/input/load/pin/tone3000` | the canonical nam text (`nam.md`) | `nam off` disables, gain/input set, every model form enables |
| Sympathetic | Y | `sym` and its aliases | canonical sym text (`commands.md`) | applies the sym change |
| Stop | T | `stop` | `stop` | nothing during live playback; ends a cycle (section 6) |

Typing `vol ...`, `dry ...` or `tuneto ...` alone changes the live setting and the globals file
(section 9), never the timeline; only `i <id> vol ...` / `edit <id> vol ...` (and `dry`) make L and
D rows. All other setting commands append a row **and** apply the setting immediately.

The **display source** of a row (shown in the TUI and in the LLM view): the source, except for a
phrase row with repeat > 1 whose source does not end in a word `r<digits>` (any case): then, if the
last word is a bare `r`, it is replaced by `r<repeat>`, otherwise ` r<repeat>` is appended
(`f saba 62332 r` with repeat 4 shows `f saba 62332 r4`; `d bayati 4 ` with repeat 4 shows
`d bayati 4 r4`; a source ending in `r7` is shown as is even when the repeat field says 2).

## 2. Ids

### 2.1 Allocation

The App keeps **next id**, 0 at startup.

* Every accepted command that adds a row (append or insert) gives the row the current next id and
  increments next id. A rejected command consumes no id.
* `edit` keeps the edited row's id. Delete, move, rotate and edit never renumber any row.
* `clear` empties the timeline and sets next id to 0.
* A successful load sets next id to one more than the largest id in the loaded timeline (0 for an
  empty one); V2 files give sequential ids (7.6).
* An LLM rollback restores the next id of its snapshot (5.6).
* If next id would exceed 4294967295, a command that adds a row is rejected with
  `out of ids; clear the timeline or load a session`.

Ids are never reused while their row exists. After a deletion a jump may name an id that no longer
exists (a *dangling* reference); playback defines what that does (4.3).

### 2.2 Id references in commands

Where a command takes a row reference `ref`:

* A non-negative integer names that id (the row may or may not exist; each command says what a
  missing row means).
* A negative integer `-k` names the k-th row from the end (`-1` the last row); `k` larger than the
  number of rows is a missing row reported as `no phrase id -k` (the ref as typed).
* `start` (any case) names the first row's id; with an empty timeline it is reported as
  `no phrase id start`. `start` is accepted only as a separate word: as the target of `j`
  (`j start 2`), as the argument of `z` (`z start`), and as the command `start` itself. `i`,
  `edit`, `up`, `down`, `x` and the failure target of `j` take integers only (`jstart`, `zstart`,
  `istart` are not commands at all).

Integer syntax: an optional `-` or `+` sign and ASCII digits.

## 3. Structural edits

Each edit first changes the App's timeline and then sends the audio side the matching command
(Requirements: "Timeline first, audio second"). What the playing copy does is in the "playback"
column; "the current row keeps playing" means the same row (by id) continues from where it is.

| Command | Effect on the timeline | Message | Playback |
|---|---|---|---|
| a phrase line | append a P row | none | appended; current row keeps playing |
| `j <to> [<n>\|always]`, `j <to> else <fail> [<n>]` | append a J row | none | appended |
| `bpm`, `s`, `vcf`..., `fx`..., `sym`..., `nam` (schedulable) | append the control row | the setting's message (`commands.md`) | appended, and the setting applies at once (3.2) |
| `stop` | append a T row | `stop line added` | appended |
| `i <ref> <command>` | insert a row before the row `ref` | 3.3 | inserted; current row keeps playing |
| `edit <ref> <command>` | replace the row `ref`, keeping its id | 3.4 | 3.4 |
| `x <ref> [<ref> ...]` | delete rows | none | removed; 3.5 |
| `up <ref>` / `down <ref>` | swap with the previous / next row | `moved <id> up` / `moved <id> down` | swapped; current row keeps playing |
| `rot` | move the first row to the end | none | rotated; current row keeps playing |
| `clear` | delete every row, next id 0 | `cleared` | everything stops (3.6) |

### 3.1 Jumps (`j`)

`j <to> [<times>]` or `j <to> else <fail> [<times>]`; the target may be glued to the command
(`j2 3`). `<times>`: omitted means 1; `always`, `forever` or `∞` (any case) mean 0 (always); else a
non-negative decimal integer. Checks, in order:

1. Syntax: no target or a target that is neither an integer nor `start`: `usage: j <pos> [times]`;
   `else` without a failure target: `usage: j <success> else <fail> [times]`; a failure target that
   is not an integer: `bad jump failure address`; times not a number:
   `jump times must be a number or `always`` (with the backquotes).
2. Times 1: `jump ×1 is a no-op; use j <id> 2 or omit the jump` (× is U+00D7).
3. Times above 10000: `jump times <n> is too many; use at most 10000, or always`.
4. The target must resolve (2.2) to an existing row: else `no phrase id <ref>`.
5. A failure target must resolve to an existing row: else `no failure phrase id <ref>`.

A jump may target any row kind, including another jump or itself. A failure target given with
`always` is stored and saved but never used.

### 3.2 Settings appended while playing

A setting command appends its row and also sends the setting to the audio side at once, after the
row: `bpm` sets the audio tempo immediately (which restarts the current phrase's bar at subdivision
0, keeping its pass count, section 4.2), `s` the sustain, `vcf`/`fx`/`sym` apply the change, a
schedulable `nam` command is applied as `nam.md` says. The App's own live values (`bpm`, sustain,
vcf, fx) follow the command; they are the base for the next relative change (`bpm +10`).

### 3.3 Insert (`i`)

`i <ref> <command>` or `i<ref> <command>` (`i3 d bayati`, `i-1 bpm 90`). `<command>` may be a
phrase, a jump, `bpm`, `s`, `vcf`, `fx`, `vol` (all or one bus), `dry`, `nam` or `sym`; anything
else: `unsupported command after insert`. Missing ref or command:
`usage: i <pos> <phrase|j target times|bpm n|s n>` (for the glued form with a bad ref:
`usage: i<pos> <phrase|j target times|bpm n|s n>`).

Position: a non-negative ref inserts before the row with that id, or at the end when no row has it;
a negative ref inserts before that row; a negative ref out of range: `no phrase id <ref>`.

Jump inserts check as 3.1 except that times 1 gives
`jump ×1 is a no-op; insert a phrase/control line or use j <id> 2`. Values are validated as for the
appending command (a `bpm` out of range is rejected with its message). Inserted rows are not applied
immediately; they act when reached.

Messages (pos is the 0-based index the row now has): phrase `inserted at <pos>`; jump none; bpm
`inserted bpm at <pos>`; sustain `inserted sustain at <pos>`; vcf `inserted vcf at <pos>`; fx
`inserted <fx description>` (`commands.md`); vol, bus vol, dry, sym `inserted control at <pos>`;
nam as `nam.md` says for the command.

### 3.4 Edit (`edit`)

`edit <ref> <command>` with the same command set as insert (otherwise
`unsupported command after edit`; missing parts
`usage: edit <id> <phrase|j target [times]|bpm n|s n>`). The row `ref` must exist
(`no phrase id <ref>`); the command is parsed before the row is looked up, so a parse error wins.
The row is replaced by a row of the new kind with the same id; any kind may become any kind. Values
relative to a current value (`bpm +10`, `s *2`) are relative to the App's live value.

Messages: phrase `edited <id>`; jump `edited <id> → jump to <to> ×<times>` (times as a number, 0
for always) with the jump checks of 3.1 (times 1:
`jump ×1 is a no-op; edit the row to a phrase/control line or use j <id> 2`); bpm
`edited <id> → bpm <v with 2 decimals>`; sustain `edited <id> → s <v with 2 decimals>s`; vcf
`edited <id> → <vcf description>`; fx `edited <id> → <fx description>`; vol, bus vol, dry, sym
`edited <id> → control`; nam as `nam.md` says.

Playback: the playing copy of the row is replaced (its bar position restarts at subdivision 0, its
pass count is kept). Editing a **phrase** additionally moves playback to the edited row at once:
its pass count and subdivision become 0, a queued `z` target is dropped, and the published position
(4.6) immediately shows that row at subdivision 0, pass 0, with next and exit unknown.

### 3.5 Delete (`x`)

`x <ref> [<ref> ...]` or `x<ref> [...]`. A word that is not an integer: `bad id '<word>'` (glued
ref invalid: `usage: x<N> [N …]`); no ref: `usage: x<N>`. Every ref must name an existing row,
otherwise nothing is deleted and the message is `no id <r1> <r2> ...` listing the missing refs as
typed, in order. Otherwise all named rows are deleted (no message); a row named twice is deleted
once.

Playback: rows are removed from the playing copy one by one in the order given. When a removed row
is before the current row, the current row keeps playing. When the current row itself is removed,
playback continues at the first row of the timeline (index 0), at pass 0, subdivision 0. Jump
counters are kept.

### 3.6 Clear, move, rotate

* `clear`: the timeline becomes empty, next id 0, message `cleared`. The audio side drops every row,
  silences every sounding voice at once, forgets the queued `z` target and all jump counters, and
  sets the current index to 0. Live settings, the App's bpm/sustain/vcf/fx, the remembered rhythm,
  the jins registry and the session path are kept.
* `up <ref>` / `down <ref>`: missing row `no phrase id <ref>`; already first
  `id <id> is already at top`; already last `id <id> is already at bottom` (these two are
  informational, not rejections, and change nothing); missing number `usage: up <id>` /
  `usage: down <id>`.
* `rot` with fewer than 2 rows: `nothing to rotate` (changes nothing).

## 4. Playback

### 4.1 State

The audio side holds:

* the playing rows `R[0..n)` (copies of the App's rows, in order);
* `cur`, the current index;
* for every phrase row: `passes` (completed passes in this visit), `pos` (frames into the current
  pass), `last` (the subdivision whose event last fired in this pass, or none); a row that is not
  current always has `passes = 0`, `pos = 0`, `last = none`;
* `C[id]`, the pass counter of each jump row (absent means 0);
* `queued`, an optional row id (from `z`);
* the tempo `bpm` (default 120), the sustain (default 1.25 s), the vcf bank, fx, volumes, dry mix,
  NAM and sympathetic settings (`signal-chain.md`, `nam.md`, `synthesis.md`);
* `paused` (false at startup);
* the output sample rate `sr` (48000 live; the render rate when rendering).

The length of a subdivision in frames is `D = sr * 60 / (2 * bpm)` (f64, not rounded). A pass of a
phrase with `T` subdivisions lasts `L = max(round(D * T), 1)` frames (round half away from zero).

### 4.2 One output frame

For every output frame (one sample per channel), before the frame is mixed:

1. If `n = 0`, nothing happens this frame.
2. **Resolve** — repeat at most `n + 1` times:
   1. If `cur >= n`, set `cur = 0`.
   2. If `R[cur]` is a **jump** with id `j`, target `t`, failure target `f`, times `N`:
      * `N = 0`: `cur` = index of the row with id `t`, or 0 if there is none. (JumpTaken with pass
        0.)
      * `N >= 1`: `c = C[j] + 1`. If `c < N`: `C[j] = c` and `cur` = index of `t`, or 0 if there is
        none (JumpTaken with pass `c`). Otherwise `C[j] = 0` and `cur` = index of `f` when `f` is
        given and exists, else `(cur + 1) mod n` (JumpExhausted).

      Continue resolving.
   3. If `R[cur]` is a **stop** row: `cur = (cur + 1) mod n` (ControlApplied `T`); continue
      resolving. A stop row takes no frame.
   4. If `R[cur]` is another **control** row: `cur = (cur + 1) mod n`, then apply the control
      (4.4; ControlApplied with its letter). **This frame ends here**: no phrase advances and no
      event fires in it. Each such control row therefore occupies exactly one frame.
   5. If `R[cur]` is a **phrase** row, stop resolving and go to step 3.

   If the `n + 1` steps are used up without reaching a phrase or a control (a timeline of jumps
   that only lead to jumps), the frame is silent: no event, no milestone, nothing advances beyond
   what the steps did, and the next frame resolves again from `cur`.
3. **Look ahead** (4.5) to compute `next` and `exit`, and publish them.
4. **Step the phrase** `R[cur]` with `T` subdivisions, events `E[0..T)` and repeat `r`:
   1. `k = min(floor(pos / D), T - 1)`.
   2. If `last != k`: set `last = k`; the frame fires event `E[k]` (its frequency and kick/snare,
      `tuning.md`); publish subdivision `k` and `passes`. Milestone: if `passes = 0` and `k = 0`,
      **PhraseStart**; else if `passes + 1 >= r` and `k + 1 >= T` (the last subdivision of the
      last pass), **Turnaround** when `next != cur`, **CrossPhraseWarning** when `next = cur`.
   3. `pos = pos + 1`. If `pos >= L`: `pos = 0`, `last = none`, `passes = passes + 1`, and the row's
      melody evolves once (`tuning.md`, section 7). Then, if `passes >= r`: `passes = 0` (publish
      passes 0), and `cur` becomes the index of `queued` when it is set and exists (then `queued`
      is cleared), else `(cur + 1) mod n`; if `cur` changed and this frame has no milestone yet,
      the milestone is **PhraseChange**.

The frame's event and milestone go to the voices (`synthesis.md`): no voice is started while
`paused`, but everything above still runs while paused — positions advance, jump counters count
and controls apply silently. After the step, whenever the id of the row at `cur` differs from the
one the sympathetic strings were last tuned to, they are retuned to that row's scale (empty for a
control or jump row; `synthesis.md`).

### 4.3 Jumps, summarised

* `j X N` (N >= 2) placed after a passage makes the passage play N times in all: arriving at the
  jump row N-1 times sends playback to X (counter 1, 2, ..., N-1), the N-th arrival resets the
  counter to 0 and continues with the row after the jump (or the failure target). The cycle then
  repeats identically the next time playback arrives, because the counter is back at 0.
* `j X always` (times 0) always goes to X and never touches a counter.
* Times 1 cannot be typed (3.1) but may be loaded from a file: it never jumps (counter stays 0) and
  playback continues after it at once.
* `j X else F N`: N-1 arrivals go to X, the N-th goes to F instead of the next row.
* A missing target (dangling, or a file naming a non-existent id) is the first row (index 0); a
  missing failure target is the next row.
* Counters belong to jump ids, start at 0, and are cleared only by the audio side's Clear (on
  `clear`, on every load and on every resync, section 5). Edits other than these keep them.
* Resolution takes no frame: the frame that leaves a phrase's last subdivision is followed directly
  by the next phrase's first subdivision, whatever jumps lie between; only control rows (not stop
  rows) cost one frame each.

### 4.4 Applying a control row

| Row | Effect on the audio side |
|---|---|
| B `v` | `bpm = v`; `D` is recomputed and **every** phrase row's `pos` and `last` reset (passes kept) |
| S `v` | sustain = v |
| V change | applied to the current vcf bank as the live `vcf` command would be; an invalid result is ignored |
| F change | applied to the current fx settings exactly as the live `fx` command would be (cabinet model included); an invalid result is ignored |
| L `vol v` / `vol <bus> v` | the audio master volume / that bus volume = v (the App's live value and the globals file are untouched) |
| D `dry p` | the audio dry mix = p % (live value untouched) |
| N | `nam off`: NAM disabled; `nam gain g`: gain = clamp(g, 0, 100); `nam input x`: input route; any model form (`nam <name>`, `nam load`, `nam pin`, `nam tone3000`): NAM enabled |
| Y | applied to the sympathetic strings as the live command |
| T | nothing |

### 4.5 Look-ahead: next and exit

`computed`:

* If `queued` is set: the index of the row with that id (none if it no longer exists).
* Otherwise walk from `p = (cur + 1) mod n`, at most `n` steps: a jump row with `times = 0` or
  `C + 1 < times` moves `p` to its target's index (0 if missing); an exhausted jump with a failure
  target moves `p` to the failure target's index (`(p + 1) mod n` if missing); an exhausted jump
  without one, a control row or a stop row moves `p` to `(p + 1) mod n`; a phrase row ends the walk
  with `computed = p`. If the walk ends on the current row's own id, or finds nothing, `computed` is
  none.

Then `exit = computed`, or `cur` when none; `next = exit` on the last pass of the current phrase
(`passes + 1 >= r`), otherwise `next = cur` (a repeat is a self-loop).

### 4.6 What is published to the App

After each frame the audio side publishes, without blocking (atomics), for the TUI and the event
log:

* the current index `cur` (whenever it changes, including during resolution);
* the subdivision `k` and `passes`, whenever an event fires and when passes return to 0;
* `next` and `exit` (4.5) on every frame that steps a phrase;
* a copy of all jump counters after every counted jump step, and the counter value just written;
* the input meters and latency (`signal-chain.md`).

The registry's `Position` message carries the id of the row at `cur`, `k`, `passes` and the
latency. The registry's playback events: **PhraseStart** `{entry_id, repeat}` when a phrase row's
subdivision-0 event fires (repeat = passes completed in this visit, 0-based; only `repeat = 0` is
the PhraseStart milestone of 4.2); **JumpTaken** `{entry_id, target_id, pass}` and
**JumpExhausted** `{entry_id, next_id}` (next_id = id of the row moved to) for each jump step of
4.2; **ControlApplied** `{entry_id, control}` with the row's session letter.

## 5. Sending the timeline to the audio side

### 5.1 Start settings

The **start settings** of a timeline are found by scanning from the first row while rows are
control or jump rows (jumps are skipped, not followed), stopping at the first phrase row: starting
from bpm 120, sustain 1.25, the default vcf bank and default fx, each B row sets the bpm, each S row
the sustain, each V and F row is applied (an invalid change is ignored). Other rows are ignored by
the scan. These are the values the audio side starts with before it walks (and applies) the same
rows again from row 0.

### 5.2 Resync

A **resync** rebuilds the playing copy from the App's timeline, in this order: Clear (4.1 state
emptied, voices silenced, counters and `queued` cleared); tempo, sustain, vcf bank and fx = the
start settings; master volume, every bus volume and dry mix = the App's live values; `paused` = the
App's paused flag; every row in order; current index 0 (when the timeline is not empty; that row at
pass 0, subdivision 0). A resync happens when an audition ends (5.4) and after an LLM rollback
(5.6).

### 5.3 Pause, `z`, `start`

* `z` or `pause` toggles the paused flag. Pausing: message `⏸ paused`. Resuming: playback restarts
  at index 0 (that row at pass 0, subdivision 0, `queued` dropped) and the message is `▶ playing`.
  While paused the walk continues silently (4.2).
* `z <ref>` / `z<ref>` (ref may be `start`): the row must exist (`no phrase id <ref>`); it becomes
  `queued`: when the current phrase completes its last pass, playback goes to that row instead of
  the following one. Message `next → phrase <id>`. A later `z <ref>` replaces it; a phrase edit, a
  resume, Clear and resync drop it. Usage error: `usage: z [phrase-id]`.
* `start` is `z start`: it queues the first row.
* Recording (`m`, `m<N>`, `m <N>`) renders on a worker from a copy of the timeline (section 6) and
  never changes live playback or its position.

### 5.4 Audition

`audition ...` (`tuning.md`, section 8) sets the App's paused flag to false and replaces the
playing copy with a single audition row (not part of the timeline, not saved): Clear; tempo,
sustain, vcf bank and fx = the App's live values; master volume and dry = live; unpaused; the
audition row; index 0. It loops until the next command that is not `create`, `audition`, `help`
(or `?`) or `ls`; before that command runs, a resync (5.2) restores the timeline and playback
restarts at index 0.

### 5.5 Load

After a successful load (section 7) the audio side receives: Clear; a session reset (NAM model
removed, NAM disabled, gain 1, input stereo; sympathetic strings off and reset; vcf bank and fx
defaults; dry 0); the start settings; master volume, bus volumes and dry = live values; unpaused;
the NAM model commands the session's NAM rows produced (`nam.md`); every row in order; index 0.

### 5.6 LLM snapshot and rollback

Before applying a batch of LLM-returned commands (`services.md`), the App takes a **snapshot**: the
timeline, next id, the remembered rhythm, its bpm, sustain, vcf, fx, paused flag and the jins
registry. If any command of the batch is rejected, the snapshot is restored and a resync (5.2)
follows; playback restarts at index 0.

The **score view** given to the LLM is one line per row, joined by newlines (empty timeline:
`score is empty; time steps are sounding phrase repeat passes, not timeline rows`):

* jump: `<id>: <display source>  [jump row; restarts at id <target> for <times> passes; consumes no sounding time step]`
* control: `<id>: <source>  [control row; consumes no sounding time step]`
* phrase: `<id>: <display source>  [time steps <a>..<b>; <r> repeat pass(es); rhythm groups <digits>; <T> subdivisions per pass]`

where time steps count phrase passes in row order from 0 (a phrase with repeat r covers `a..a+r-1`),
ignoring jumps. Two spaces precede each `[`.

## 6. One cycle (recording and rendering)

`m`, `m<N>` and the offline render (`--render ... --cycles <n>`) play **cycles**. One cycle is the
list of phrase visits produced by this walk over a copy of the timeline, independent of live
playback:

1. Start with the start settings (5.1), no jump counters, `p = 0`, and an empty visit list.
2. While the list has fewer than `512 * n + 1` visits: if `p >= n`, stop (no wrap-around). A jump
   row acts as in 4.2 with its own counters, except that an exhausted jump without an existing
   failure target goes to `p + 1`. A stop row ends the cycle. A B, S, V or F row updates the walk's
   settings and goes to `p + 1`; other control rows just go to `p + 1`. A phrase row appends a visit
   (the row, the walk's settings at that moment, and the jump counters) and goes to `p + 1`.
3. Each visit plays the row's `repeat` passes.

An empty timeline cannot be recorded: `nothing to record; add a phrase first, then run m again`; a
cycle without visits: `no musical phrases to render; add a non-control phrase first, then run m again`
(`services.md` owns rendering and these messages' context).

## 7. Session files

### 7.1 Commands

* `save [<path>]`: the path is the rest of the line, trimmed (it may contain spaces). Without one,
  the session path (the last path saved or loaded) is used; with neither: `usage: save <path>`. The
  file is overwritten with the V3 text (7.2). Success: `saved session → <path>`, and the session
  path becomes `<path>`. Failure: `save failed: <system error text>`.
* `load <path>`: the path is the rest of the line, trimmed; none: `usage: load <path>`. Failure:
  `load failed: <reason>` with the reasons of 7.4–7.7, and then **nothing changes** (timeline,
  ids, registry, settings, NAM state, session path and playback stay as they were). Success: section
  7.8.

### 7.2 Writing MAQAM_SESSION_V3 (exact)

The file is UTF-8, lines end with LF (`\n`), the last line too, with no blank lines:

1. `MAQAM_SESSION_V3`
2. For every custom jins (`tuning.md` 3.3: entries whose ratios differ from the built-in of the same
   name, or with no built-in of that name), sorted by name in byte order:
   `create <name> <p/q> <p/q> ...` (ratios as `p/q` even when q = 1, single spaces).
3. One record per row, in timeline order:

| Row | Record |
|---|---|
| jump without failure target | `J\|<id>\|<target>\|<times>` |
| jump with failure target | `J\|<id>\|<target>\|<fail>\|<times>` |
| stop | `T\|<id>\|stop` |
| tempo | `B\|<id>\|<bpm>` |
| sustain | `S\|<id>\|<seconds>` |
| filter, effects, volume, dry, NAM, sympathetic | `V\|`, `F\|`, `L\|`, `D\|`, `N\|`, `Y\|` then `<id>\|<escaped source>` |
| phrase | `P\|<id>\|<repeat>\|<escaped source>` |

Times are written as stored (0 = always). Numbers in B and S records, and every number a row source
contains (`commands.md`), are written as the shortest decimal string that reads back as the same
value (binary64 for bpm and sustain; binary32 for the other settings), without exponent, without a
trailing `.0` (120 is `120`, 1.5 is `1.5`, 0.9375 is `0.9375`, 120 × 1.1 is `132`). Escaping of
sources: `\` becomes `\\`, then `|` becomes `\|`, then a newline becomes `\n`. Ids, targets and
counts are plain decimal integers.

The live settings (vol, bus volumes, dry, tuneto) are never written. Loading and saving a session
that was saved by this rule reproduces it byte for byte.

### 7.3 Reading a file: common rules

* The file must be valid UTF-8, else `load failed: <system error text>`; an unreadable file likewise.
* Lines are split at LF; a trailing CR is removed (CRLF files load). The first line, trimmed, is the
  header: `MAQAM_SESSION_V3`, `MAQAM_SESSION_V2` or `MAQAM_SESSION_V1`. A file with no line:
  `empty file`; any other header:
  `bad header (expected MAQAM_SESSION_V3, MAQAM_SESSION_V2, or MAQAM_SESSION_V1)`.
* Every following line is trimmed; empty lines and lines starting with `#` are skipped.
* Errors name the line: `line <N>: <reason>`, N counting the header as line 1.
* Reading starts from a registry reset to the built-ins (`tuning.md`), and the remembered rhythm
  `3 3 2`; it uses phrase peak 4. The first error ends the load (and nothing changes, 7.1).
* Bounds: more than 4096 rows: `line <N>: the timeline holds at most 4096 entries` (N = the line of
  the row that would be the 4097th); a repeat field above 20:
  `line <N>: repeat <n> is too many; a phrase repeats at most r20 (use a jump for longer loops)`;
  jump times above 10000: `line <N>: jump times <n> is too many; use at most 10000, or always`; an
  id, target or failure target above 4294967295 is a bad id / bad target (7.4).

### 7.4 Reading V3

First, every line after the header (skipped lines included) is split as a record (below); every
line whose second field is a valid id **reserves** that id.

Then each line, in order:

1. `create ` (case-sensitive, with the space): a jins definition, applied at once (`tuning.md` 3.3;
   its errors as `line <N>: <message>`). Not a create command after all: `expected create line`.
2. `vol ` prefix: ignored (old files carried the live volume).
3. First word `nam` (any case): a bare NAM line. It is parsed as the `nam` command (errors as
   `line <N>: <message>`). If it is schedulable (`off`, `gain`, `input`, a model name, `load`,
   `pin`, `tone3000`) it becomes an N row with a **legacy id** and its line text as source;
   otherwise no row. What it does to the NAM model and the warnings it may leave are in `nam.md`.
4. A **plain control line**: starts with `bpm `, `s ` or `sus ` (case-sensitive), or its first word
   is (any case) one of `vcf filter filt cut cutoff res q drive drv`, or
   `fx flanger flange chorus choir reverb rev delay pingpong cab cabinet`, or `sym`. It gets a
   legacy id and is parsed as that command: bpm and s/sus values are applied to the running values
   (starting at 120 and 1.25; relative forms allowed; out of range as the command says) and become
   `bpm <v>` / `s <v>` rows; vcf and fx changes are applied to the running bank / settings and become
   rows with canonical sources; sym lines become Y rows. Parse errors `line <N>: <message>`; a line
   that parses as another command: `expected control line`.
5. Anything else is a **record**: split into fields at every `|` not escaped by `\`, unescaping
   `\n` (newline), `\|` and `\\`; a backslash before any other character, or at the end, stays as is.
   * Field 2, trimmed, must be present (`missing id`) and an integer 0..4294967295 with optional
     `+` (`bad id`). It must not repeat an id already used by a record or a legacy row of this file
     (`duplicate id <id>`).
   * By field 1 and the number of fields:

| Record | Fields | Meaning and errors |
|---|---|---|
| `T` | 3, field 3 trimmed is `stop` | stop row |
| `B` | 3 | field 3 trimmed is a decimal number (`bad bpm`), 20..400 inclusive (`bpm out of range`; NaN and infinities are out of range); row source `bpm <v>` |
| `S` | 3 | decimal number (`bad sustain`), 0.05..10 inclusive (`sustain out of range`); source `s <v>` |
| `V` | 3 | field 3 parsed as a command, which must be a vcf command (`expected vcf line`), applied to the running bank (its error as the message); source canonical |
| `F` | 3 | an fx command (`expected fx line`), applied to the running fx; source canonical |
| `L` | 3 | `vol <v>` or `vol <bus> <v>` (`expected vol line`); source = field 3 verbatim |
| `D` | 3 | a `dry` command (a parse error as `invalid dry control: <message>`; another command: `expected dry line`); source verbatim |
| `N` | 3 | a `nam` command (`expected nam line`) that is schedulable (`NAM command cannot be scheduled`); source verbatim; its model effect: `nam.md` |
| `Y` | 3 | a sym command (`expected sym line`); source canonical |
| `V` | 5 to 8 | legacy filter record `V\|id\|[target\|]cut\|res\|drive[\|on\|off[\|wave]]`: with 6 or more fields field 3 is the target (`bad vcf target`), else the bank's current focus; then cutoff, resonance, drive as numbers (`bad vcf cutoff`, `bad vcf resonance`, `bad vcf drive`); with 7 or more fields, field 7 (any case) `on`/`true`/`1` or `off`/`false`/`0` (`bad vcf enabled flag`), else on; with 8 fields, field 8 a wave (`bad vcf wave`), else the target's current wave. Becomes a vcf row with canonical source |
| `J` | 4 or 5 | target (`bad jump target`); with 5 fields field 4 is the failure target (`bad jump failure target`); times last (`bad jump times`). Targets are **not** checked against the file: dangling targets and times 1 load |
| `P` | 4 | field 3 trimmed is the repeat (`bad repeat`; 0 reads as 1); field 4 is the source, kept verbatim, parsed as a phrase (`tuning.md`; its errors as the message; another command: `expected phrase command`). The source's own repeat suffix is ignored: the record's repeat counts |
| anything else | | `malformed V3 record` |

Numbers in B, S and legacy V fields are trimmed and read as decimal floating point: optional sign,
digits with an optional fraction, optional exponent (`+20`, ` 400 `, `1e2` are numbers).

**Legacy ids**: each bare NAM row and plain control line takes the smallest id that is neither
reserved nor already taken in this file, scanning upward from the previous legacy id. A file
`bpm 180`, `s 1.2`, `P|2|1|g hijaz 4444` loads with ids 0, 1, 2.

### 7.5 What a load sets

On success the App takes: the rows; next id = largest id + 1 (0 if none); the remembered rhythm left
by the file's phrase rows (`3 3 2` if none); its bpm and sustain = the last tempo and sustain values
the file set, in file order, wherever the rows are (120 and 1.25 if none; V1: see 7.7); its vcf and
fx = every filter and effects row applied in file order from the defaults; paused = false; the
session path = the loaded path. It keeps the live volume, bus volumes, dry and tuning base. The
command line, its history position and any open overlay are reset. The audio side is set up as in
5.5. Message: `loaded session ← <path>`, unless the session leaves a NAM model to fetch or name, in
which case `nam.md` gives the message.

### 7.6 Reading V2

Each line is a command, applied in order with sequential ids from 0 (each accepted row takes the
next):

* `bpm` and `s`/`sus` (relative to the running values from 120 / 1.25) become `bpm <v>` / `s <v>`
  rows; `vcf` and `fx` commands become rows (applied to running values from the defaults);
* `vol <v>` is ignored;
* a phrase line becomes a P row with its own repeat;
* `j ...` becomes a J row; a negative or `start` target:
  `negative ids are only supported in interactive commands`; a negative failure target:
  `negative failure ids are only supported in interactive commands`; times 0 (always) is read as 1;
  targets are not checked;
* `clear` empties the rows read so far, restarts ids at 0 and the remembered rhythm at `3 3 2`;
* `create` defines a jins (errors as messages); `delete` removes one (a missing one is ignored);
* any other command: `unsupported command in session`; a parse error: its message.

Next id = the number of ids handed out after the last `clear`.

### 7.7 Reading V1

V1 starts from the App's current bpm, sustain, vcf and fx (not the defaults). Lines:

* `create ...`: a jins definition;
* prefix `bpm `, `s ` or `sus `, or a first word that is a vcf or fx alias: a control row with a
  legacy id (as 7.4, reserving every explicit id of the file's `P|` and `J|` lines); a line that
  parses as something else: `expected bpm line`, `expected sustain line`, `expected vcf line`,
  `expected fx line`;
* prefix `vol `: ignored;
* `J|<id>|<target>|<times>` (split into at most three parts after `J|`): `missing jump id`,
  `bad jump id`, `missing jump target`, `bad jump target`, `missing jump times`, `bad jump times`;
  times 0 is read as 1;
* `P|<id>|<repeat>|<source>` (at most three parts; the source may contain `|`; no escaping):
  `missing phrase id`, `bad phrase id`, `missing repeat`, `bad repeat`, `missing phrase source`;
  the repeat is the field when it is above 1, else the source's own repeat suffix; the row source is
  the source without an added suffix; not a phrase: `expected phrase command`;
* anything else: `unrecognized line`.

Duplicate explicit ids: `duplicate id <id>`. Next id = largest id + 1.

### 7.8 Round trip

* `load(save(timeline))` gives the same rows in the same order with the same ids, kinds, sources,
  repeats, jump targets, failure targets and times, and the same custom jins (Requirements:
  "Session round trip"). Next id becomes largest id + 1. Phrase bars are rebuilt with peak 4, so a
  phrase typed into a non-empty timeline may walk differently after a reload (`tuning.md` 6.1).
* `save(load(file))` is byte-identical to `file` when the file is canonical. Every bundled session
  in `patches/` is canonical except `bayati.mq`, whose bare line
  `nam tone3000 45809 as ampeg_svt_cl_bass_head` becomes the first timeline record
  `N|0|nam tone3000 45809 as ampeg_svt_cl_bass_head` (written after the create line).
* Every bundled session loads without error.

## 8. Bounds

Upstream grows these without limit; this specification requires the limits (Requirements markdown
"bounds"):

| Quantity | Limit | Over the limit |
|---|---|---|
| rows in the timeline | 4096 | a command adding a row: `the timeline holds at most 4096 entries; delete some with x <id> first`; a load: 7.3 |
| phrase repeat | 1..20 | `tuning.md` 4.2; load 7.3 |
| jump times | 0 (always) or 1..10000 | `jump times <n> is too many; use at most 10000, or always` |
| ids | 0..4294967295 | 2.1, 7.4 |
| jump counters | one per jump row (at most 4096); a deleted jump row's counter is discarded, which is unobservable because ids are not reused before a Clear | cannot overflow |
| one cycle | `512 * rows + 1` visits | the cycle ends (section 6) |
| app-to-audio commands | 512 queued (Requirements) | `commands.md` |

Every row and every playing structure fits in memory sized for 4096 rows before audio starts, so the
audio side never allocates (Requirements: "The audio callback never blocks").

## 9. The globals file

The live settings — master volume, the five bus volumes, dry, tuneto — are kept in the globals file,
never in a session.

* Path: the value of the environment variable `MAQAM_GLOBALS_PATH` when it is set, else
  `.globals.ml` in the working directory.
* Written (the whole file replaced) after every live `vol`, `vol <bus>`, `dry` and `tuneto` command:

  ```
  vol <vol>
  vol <bus> <value>      one line per bus whose value is not 1, in the order all, mic, bass, kanun, drums, sym
  dry <percent>          only when dry is not 0
  tuneto <pitch token>   always (tuning.md 2.1; d at startup)
  ```

  Numbers as in 7.2 (binary32 shortest: `vol 0.5`, `dry 25`). Example after `vol 0.5`,
  `vol kanun 1.5`, `vol mic 1`, `dry 25%`, `tuneto c+5`:

  ```
  vol 0.5
  vol kanun 1.5
  dry 25
  tuneto c+5
  ```

  A write failure replaces the command's message with
  `could not write <path>; check directory permissions, then try the command again: <system error>`
  (the setting still takes effect).
* Read once at startup, after the tuning base is set to 293.6648 and before audio starts. A missing
  file is not an error. Each line is trimmed; empty lines and `#` lines are skipped; each other line
  is parsed as a command and must be `vol <v>`, `vol <bus> <v>`, `dry <p>` or `tuneto <pitch>`
  (applied in order; tuneto rebases the lattice). A parse error: `<path> line <N>: <message>`;
  another command: `<path> line <N>: globals only support vol, dry, and tuneto`; an unreadable file:
  `could not read <path>; check file permissions or remove the file, then restart maqam-live: <system error>`.
  The first error stops reading (earlier lines stay applied) and is shown as the startup message.
  Then the audio side receives the master volume, every bus volume not equal to 1, and dry.
* Because the file always ends with a `tuneto` line, once it has been written the next start uses
  the base of that pitch (`tuneto d` gives 293.66476791740756, not the startup 293.6648).

## Gaps closed

What the old specification and the Zig port left open, and what is now required:

1. **Control rows cost a frame.** The registry says controls take no time; upstream applies one
   control per output frame and fires nothing in that frame, while jumps and stop rows take none.
   Required exactly (4.2), so renders agree sample for sample.
2. **Jump arithmetic** with counters per jump id, the failure branch, `always`, times 1 from files,
   dangling targets (row 0) and dangling failure targets (next row): 4.2, 4.3.
3. **A timeline of jumps that never reaches a row.** Upstream treats the stuck jump row as an empty
   phrase and fires a phrase-start sound every frame; required: silent frames (4.2).
4. **Rows left mid-pass.** Upstream could leave a phrase half played (when playback was moved away
   by an edit or a resume) and resume it mid-bar later; required: only the current row has a
   position (4.1).
5. **A tempo change restarts the current bar** (4.4, 3.2) — kept from upstream and stated.
6. **Paused playback keeps walking silently** — kept and stated (4.2, 5.3).
7. **Look-ahead, milestones and published position** (Turnaround when a different row follows,
   CrossPhraseWarning when the same row loops; the code's comments say the opposite): 4.2, 4.5, 4.6.
8. **Timeline F rows** did not switch the cabinet impulse upstream (only the live command and start
   settings did); required: an F row acts exactly like the live command (4.4).
9. **Live bus volumes after load and resync.** Upstream restored only the master volume, so a
   session's L rows could leave a bus volume changed after loading another session; required: all
   live volumes and dry are restored (5.2, 5.5).
10. **Atomic edits and loads.** Upstream consumed an id when an insert failed, updated the remembered
    rhythm before a failure, deleted the valid ids of `x 3 99` while reporting 99, and reset the jins
    registry (and NAM state) when a load failed. Required: a rejected command or failed load changes
    nothing (3.3, 3.5, 7.1).
11. **`start` in messages.** Upstream printed the internal sentinel (-9223372036854775808) for
    `start` with an empty timeline; required: `no phrase id start` (2.2).
12. **LLM rollback** now restores the jins registry too (5.6).
13. **V3 reading** is now exact: legacy bare lines inside V3, reserved and legacy ids, verbatim vs
    canonical sources per record, unescaping, the legacy 5..8-field V record, unchecked jump
    targets, the line numbering and every message (7.4).
14. **V1 duplicate ids.** Upstream gave V1 control lines ids that could collide with explicit ids;
    required: legacy ids as in V3 and `duplicate id` for repeated explicit ids (7.7).
15. **V2 `always` jumps** load as times 1 (upstream behavior, kept and stated, 7.6).
16. **Number formatting** in records and the globals file is the shortest round-trip decimal (7.2).
17. **Bounds** (section 8) where upstream had none: 4096 rows (the Zig port's limit and message),
    repeats 20, jump times 10000, ids below 2^32.
18. **One cycle** (section 6) is defined for recording and rendering, including the no-wrap rule and
    the visit cap.

## Conformance tests

Unless stated, start from a fresh App (empty timeline, next id 0, no globals file). Traces use a
sample rate of 4 Hz at 120 bpm, so `D = 1` frame per subdivision; `frame:id` names the phrase row
stepped in that frame, `C` a frame spent on a control row, `K`/`S` the event, and `/PS`, `/TA`,
`/CW`, `/PC` the milestones PhraseStart, Turnaround, CrossPhraseWarning, PhraseChange. Rhythm `22`
has 4 subdivisions.

1. `bpm 180`, `s 1.5`, `d bayati 4444`, `j 2 3` → rows with ids 0 (B), 1 (S), 2 (P), 3 (J
   `j 2 3`); next id 4; messages `BPM line → 180.00`, `s line → 1.50s`, none, none.
2. Then `j 2 1` → `jump ×1 is a no-op; use j <id> 2 or omit the jump`; `j 9 3` →
   `no phrase id 9`; `j 2 else 9 4` → `no failure phrase id 9`; `j x 2` →
   `usage: j <pos> [times]`; `j 2 x` → ``jump times must be a number or `always` ``; `j 2 20000` →
   `jump times 20000 is too many; use at most 10000, or always`. None consumes an id: the next row
   gets id 4.
3. Fresh: `d bayati 22`, `j start 2` → row id 1 with source `j 0 2`; `j -1 2` → id 2 with source
   `j 1 2`.
4. Fresh: `j start 2` → `no phrase id start`.
5. Fresh: `d bayati 22`, `g hijaz 22`, `i 1 c rast 332` → `inserted at 1`, order ids 0, 2, 1;
   `i 99 d rast 22` → `inserted at 3` (appended); `i 1 bpm 90` → `inserted bpm at 2` (row 1 is at
   index 2 by then);
   `i 1 j 0 1` → `jump ×1 is a no-op; insert a phrase/control line or use j <id> 2`;
   `i -9 bpm 90` → `no phrase id -9`; `i start bpm 90` →
   `usage: i <pos> <phrase|j target times|bpm n|s n>`.
6. Fresh: `d bayati 22`, `g hijaz 22`; `x 1 99` → `no id 99` and both rows remain; `x 1` → no
   message, one row left.
7. Fresh: `d bayati 22`, `g hijaz 22`: `up 0` → `id 0 is already at top`; `down 1` →
   `id 1 is already at bottom`; `up 1` → `moved 1 up` (order 1, 0); `rot` → order 0, 1; with one
   row `rot` → `nothing to rotate`.
8. `stop` → `stop line added`, a T row; `clear` → `cleared`, empty timeline, next row gets id 0, a
   custom jins created before `clear` still exists.
9. Edits: after test 1, `edit 2 d hijaz 4444 r2` → `edited 2` (id 2 kept, repeat 2); `edit 0 bpm 100`
   → `edited 0 → bpm 100.00`; `edit 3 j 2 5` → `edited 3 → jump to 2 ×5`; `edit 9 bpm 100` →
   `no phrase id 9`; `edit 2 xyz` → `unknown pitch 'xyz'`.
10. Values: from bpm 180, `bpm *2` → `BPM line → 360.00`; `bpm +500` → `bpm 860 out of range`;
    `bpm /0` → `division by zero`; `s 0.01` → `sustain 0.01s out of range` (no rows added by the
    three rejections).
11. Exact V3 text. Fresh, then: `create Hijaz2 1/1 15/14 6/5 4/3 3/2`, `bpm 180`, `s 1.5`,
    `d bayati 4444 r2`, `a hijaz2, d hijaz 332`, `j 2 3`, `f saba 62332 r`, `stop`, `i 3 bpm 90`,
    `j 3 else 5 always`, `edit 6 j 2 else 3 2`, `up 7`, `rot`, `save s.mq` writes exactly:

    ```
    MAQAM_SESSION_V3
    create Hijaz2 1/1 15/14 6/5 4/3 3/2
    S|1|1.5
    B|7|90
    P|2|2|d bayati 4444 r2
    P|3|1|a hijaz2, d hijaz 332
    J|4|2|3
    P|5|1|f saba 62332 r
    J|6|2|3|2
    J|8|3|5|0
    B|0|180
    ```

    with message `saved session → s.mq`; row 8's source is `j 3 always`; row 6 was the stop row
    before the edit.
12. The score view of test 11's timeline, line 3 and line 8:
    `2: d bayati 4444 r2  [time steps 0..1; 2 repeat pass(es); rhythm groups 4444; 16 subdivisions per pass]`
    and
    `8: j 3 always  [jump row; restarts at id 3 for 0 passes; consumes no sounding time step]`;
    line 1 `1: s 1.5  [control row; consumes no sounding time step]`.
13. Number formatting: `bpm 120`, `bpm *1.1`, `s *3` (from 1.25), `s /4` → records `B|0|120`,
    `B|1|132`, `S|2|3.75`, `S|3|0.9375`.
14. Escaping: `d bayati 4444 |x` and `d rast 332 back\slash` → records `P|0|1|d bayati 4444 \|x` and
    `P|1|1|d rast 332 back\\slash`; loading that file gives the sources back unchanged.
15. `save` with no path and no session path → `usage: save <path>`; after a successful load of
    `a.mq`, `save` writes `a.mq`.
16. Load errors (header line counted as 1): `P|0|1|d bayati 4444` then `P|0|1|d rast 332` →
    `load failed: line 3: duplicate id 0`; blank line, `# c`, `B|1|500` →
    `load failed: line 4: bpm out of range`; `B|x|120` → `line 2: bad id`; `Q|1|zz` →
    `line 2: malformed V3 record`; `P|1|1|d nope 44` →
    `line 2: unknown maqam 'nope'  (nah bay hij rast kurd saba ajam major minor modes)`;
    `P|1|x|d bayati` → `line 2: bad repeat`; `T|2|halt` → `malformed V3 record`; `B|1|nan` →
    `bpm out of range`; `P|1|1|bpm 120` → `expected phrase command`; `B|1` →
    `malformed V3 record`; `  MAQAM` → `line 2: missing id`; `L|1|vol 3` →
    `line 2: vol 3 out of range 0–2`; `D|1|vol 1` → `line 2: expected dry line`;
    `create X 9/8` → `line 2: scale must include 1/1`; `P|1|1|d bayati 4444|extra` →
    `malformed V3 record`; header `HELLO` →
    `load failed: bad header (expected MAQAM_SESSION_V3, MAQAM_SESSION_V2, or MAQAM_SESSION_V1)`;
    an empty file → `load failed: empty file`; `P|1|25|d bayati` →
    `line 2: repeat 25 is too many; a phrase repeats at most r20 (use a jump for longer loops)`.
17. A failed load changes nothing: with rows 0..2 and a custom jins `Q`, loading a file whose line 3
    is bad leaves the three rows, `Q`, next id and the playing position unchanged.
18. Accepted oddities: `J|1|99|1`, `J|2|99|0`, `P|3|0|d bayati 4444` loads: rows `j 99 1`,
    `j 99 always`, phrase with repeat 1; next id 4.
19. `S|1|0.05`, `B|2|+20`, `B|3| 400 `, `P|4|1|d bayati 4444 r3`, `P|5|2|d rast 332 r7` loads with
    sources `s 0.05`, `bpm 20`, `bpm 400`, repeats 1 and 2, App bpm 400, sustain 0.05; it saves back
    as `S|1|0.05`, `B|2|20`, `B|3|400`, `P|4|1|d bayati 4444 r3`, `P|5|2|d rast 332 r7`.
20. Legacy ids: `P|3|1|d bayati 4444`, `bpm 100`, `s 2`, `P|1|1|d rast 33` → ids 3, 0, 2, 1 in
    that order, next id 4, App bpm 100, sustain 2. CRLF line ends load identically.
21. V2: `bpm 140`, `d bayati 4444`, `j 1 always`, `clear`, `d rast 332`, `j 0 3`, `s 2` → rows
    `P|0|1|d rast 332`, `J|1|0|3`, `S|2|2`, next id 3, App bpm 140, sustain 2. V2 `edit 0 d rast`
    → `line 2: unsupported command in session`; V2 `j -1 2` →
    `line 2: negative ids are only supported in interactive commands`.
22. V1: `create Zx 1/1 9/8 5/4`, `bpm 100`, `P|3|2|d zx 4444`, `J|7|3|0`, `P|1|1|d rast 33`, `s 2`
    → rows `B|0|100`, `P|3|2|d zx 4444`, `J|7|3|1`, `P|1|1|d rast 33`, `S|2|2`; next id 8.
23. Every file in `patches/` loads; saving each reproduces it byte for byte except `bayati.mq`
    (7.8).
24. Trace, `P|0|2|d bayati 22`, `J|1|0|3`, `S|5|2`, `P|2|1|g hijaz 22`, `J|4|2|0`:
    0:0K/PS 1:0S 2:0K 3:0S 4:0K 5:0S 6:0K 7:0S/CW 8:0K/PS ... 15:0S/CW 16:0K/PS ... 23:0S/TA 24:C
    25:2K/PS 26:2S 27:2K 28:2S/CW 29:2K/PS ...; jump counter of row 1: 1 after frame 7, 2 after
    frame 15, 0 after frame 23; frame 0 plays 293.6648, frame 25 plays 391.5531.
25. Trace with a failure target, `P|0|1|d bayati 22`, `J|1|0|3|2`, `P|2|1|g hijaz 22`,
    `P|3|1|c rast 22`: 0:0/PS 3:0/CW 4:0/PS 7:0/TA 8:3/PS 11:3/TA 12:0/PS 15:0/CW 16:0/PS 19:0/TA
    20:3/PS; row 2 never plays.
26. Trace, `P|0|1|d bayati 22`, `J|1|99|1`, `J|2|99|0`: row 0 plays every 4 frames (PS at 0, 4, 8,
    ...; CW at 3, 7, 11, ...); no control frames.
27. Nested loops, `P|0|1|d bayati 22`, `J|1|0|2`, `P|2|1|g hijaz 22`, `J|3|0|2`: phrase order
    0, 0, 2, 0, 0, 2, ... with PS at frames 0, 4, 8, 12, 16, 20; TA at 7, 11, 19, 23; CW at 3, 15.
28. Controls and stop, `S|5|2`, `T|6|stop`, `P|0|2|d bayati 22`, `S|7|1`, `S|8|1.5`: 0:C
    1:0K/PS 2..7 8:0S/CW 9:C 10:C 11:C 12:0K/PS ... (frames 9, 10, 11 apply rows 7, 8, 5; the stop row
    takes no frame).
29. Only jumps, `J|1|2|0`, `J|2|1|0`: every frame silent, no event, no milestone.
30. Queue: rows `P|0|1|d bayati 22`, `P|1|1|g hijaz 22`, `P|2|1|c rast 22`; `z 2` during frame 1 →
    message `next → phrase 2`; frame 3 is 0S/TA; frame 4 is 2K/PS (row 1 skipped); frame 8 is
    0K/PS. `z 99` → `no phrase id 99`.
31. Pause: `z` → `⏸ paused`, `z` → `▶ playing` and playback restarts at index 0, pass 0.
32. Insert keeps the current row: while row id 5 at index 2 plays, `i 0 bpm 90` → it is at index 3
    and keeps its pass and subdivision.
33. Deleting the current row: while index 2 plays, `x <its id>` → playback continues at index 0,
    pass 0, subdivision 0.
34. Editing a phrase moves playback: while index 0 plays, `edit <id of index 3> d rast 22` →
    published position index 3, subdivision 0, pass 0; the next frame fires that row's subdivision 0
    with PhraseStart.
35. A live `bpm 140` in the middle of a phrase's pass: the next frame fires subdivision 0 of the same
    pass again at the new tempo (pass count kept).
36. Start settings of `B|0|180`, `J|1|3|2`, `S|2|2`, `P|3|1|d bayati 22`, `B|4|90`: bpm 180,
    sustain 2.
37. Globals: after `vol 0.5`, `vol kanun 1.5`, `vol mic 1`, `dry 25%`, `tuneto c+5` the file is
    exactly the four lines of section 9; after `tuneto d`, `dry 0`, `vol 1`, `vol kanun 1` it is
    `vol 1` and `tuneto d`. A globals file containing `bpm 120` gives the startup message
    `✗ <path> line 1: globals only support vol, dry, and tuneto`.
38. `MAQAM_GLOBALS_PATH=/x/g.ml` with `/x/g.ml` containing `tuneto a`: at startup `hz(d4)` is
    293.3333; with no such file and the variable unset, `.globals.ml` in the working directory is
    read, and its absence is not an error.
