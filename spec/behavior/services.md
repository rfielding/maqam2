# Services: recording, the offline render, LLM editing, MIDI clock, command mode

This document fixes everything the performer, the file system, ffmpeg, a remote LLM service, a
web search service and a MIDI device can observe of maqam-live's services. It is normative. The
DSP of voices, filters, effects and clipping is defined in `synthesis.md` and `signal-chain.md`;
this document says exactly which of those stages each service runs and in which order. Command
syntax in general is `commands.md`; timeline semantics (rows, ids, jumps, control rows, cycles)
are `timeline.md`; the TUI (where messages and the recording progress bar appear) is
`terminal.md`; NAM commands, the NAM cache and TONE3000 are `nam.md`.

Conventions:

- A **message** is the one-line (or multi-line, for LLM answers) status text the App shows in the
  terminal's message area (`terminal.md`) and prints in command mode (section 4). Messages are
  quoted exactly; `{x}` marks a substituted value. A message that begins with `✗ ` (U+2717 and a
  space) is an error message. Every error string in this document that is shown "as `✗ {e}`" is
  prefixed that way when shown.
- Number formats: `{x:.N}` is the decimal rendering with exactly N digits after the point,
  correctly rounded from the binary value with ties to even (so 1.25 at `.1` is `1.2`, 0.5 at `.0`
  is `0`, 2.5 at `.0` is `2`); `{x:<W}` pads with spaces on the right to W characters
  (characters = Unicode scalar values) and never truncates; `{x:>W}` pads on the left; `{x:02}`
  pads an integer with zeros to 2 digits. Integers print in decimal without separators.
- `floor`, `round` (half away from zero), `trunc` (toward zero) are explicit. "f32" and "f64"
  are IEEE-754 binary32 and binary64.
- JSON objects: key order is not significant; arrays are ordered. Strings are JSON-escaped as
  usual.

---

## 1. Recording to MP4 (`m`, `m<N>`)

### 1.1 Command

`m` records one cycle of the timeline to an MP4 file in the current directory; `m<N>` and
`m <N>` record N cycles. Parsing (it happens after the LLM prefix check and after the exact
keywords `q quit ? help clear rot stop sym... start pause`, see `commands.md`):

1. The trimmed line `m` is `m1`.
2. Otherwise take the first whitespace-separated token and lower-case it. If it starts with `m`
   and does not start with `ma`, the line is a record command: if the token has characters after
   the `m`, N is those characters parsed as a non-negative decimal integer; if the token is just
   `m`, N is the next token parsed the same way. If parsing fails or there is no next token,
   N = 1. N = 0 becomes 1. Further tokens are ignored.

So `m3`, `M3`, `m 3` record 3 cycles; `mx`, `m foo`, `m0`, `mute` record 1 cycle.

### 1.2 Preconditions (checked by the App, before anything starts)

In this order; the first failing check rejects the line with the given message and nothing else
happens (no file is touched, no worker starts):

1. A recording is rendering or encoding, or its result has not yet been shown:
   `✗ already rendering`.
2. The timeline has no rows: `✗ nothing to record; add a phrase first, then run m again`.
3. Expanding one cycle (1.4) yields no musical occurrence:
   `✗ no musical phrases to render; add a non-control phrase first, then run m again`.
4. The total audio length L (1.5: all bars of all N cycles plus the tail, in samples at 44100 Hz)
   exceeds 600 s (26 460 000 samples):
   `✗ recording too long: {L/44100:.1} s exceeds the 600 s limit; record fewer cycles or shorter phrases, then run m again`.
5. ffmpeg check: run the program `ffmpeg` (looked up on `PATH`, no shell) with the single
   argument `-version`, stdin, stdout and stderr connected to the null device, and wait for it.
   - Program not found: `✗ video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again`
   - Exit status not success: `✗ ffmpeg is installed but did not run successfully; run ffmpeg -version in your shell, fix that error, then run m again`
   - Could not be started for another reason (reason = the OS error text):
     `✗ could not check ffmpeg: {reason}; make sure ffmpeg runs from your shell, then run m again`

If all pass, the App takes a copy of the timeline rows and of the **start settings** (1.3),
shows `◉ rendering {N}×…` (U+25C9, U+00D7, U+2026; N as given after the N = 0 → 1 rule, e.g.
`◉ rendering 1×…`), and starts the recorder on a worker thread. The live audio keeps playing;
the recorder touches no state of the live engine.

### 1.3 Start settings

Start with bpm 120, sustain 1.25 s, the default VCF bank and the default effect settings
(`signal-chain.md`). Walk the timeline rows from the top: a control row applies its value
(bpm row: bpm; sustain row: sustain; VCF row: the VCF change applied to the bank, ignored if it
fails; FX row: the FX change applied to the settings, ignored if it fails; every other control
row, i.e. sym, NAM, vol, bus vol, dry and stop rows, is skipped); a jump row is skipped; the first
musical (phrase) row ends the walk. These are the same start settings the live engine uses after
a resync (`timeline.md`).

### 1.4 Expanding one cycle

The recorder expands one cycle of the timeline into a list of **occurrences** without playing it.
State: row index `cur` = 0; a jump counter per jump row id, all 0; current bpm, sustain, VCF bank,
FX settings = the start settings; a VCF generation and an FX generation, both 0; `arrived` = none.
Repeat, at most 10 000 000 steps (then stop expanding) and while fewer than
(number of rows × 512 + 1) occurrences were produced:

1. If `cur` ≥ number of rows: stop.
2. Jump row with id J, target T, optional failure target F, times K:
   - K = 0 (`always`): `cur` = position of the row with id T (position 0 if no such row, and at
     most the last position); `arrived` = J; next step.
   - Otherwise let c = counter(J) + 1 (saturating). If c < max(K, 1): counter(J) = c, `cur` =
     position of T (0 if missing, at most the last position), `arrived` = J. Else counter(J) = 0
     and `cur` = position of F if F is given and exists, otherwise `cur` + 1. Next step.
3. Control row: stop row: stop expanding. bpm row: bpm = value. Sustain row: sustain = value.
   VCF row: apply the change to the current bank; if it succeeds the VCF generation increases by
   1. FX row: likewise for the FX settings and the FX generation. Every other control row has no
   effect here. `cur` += 1; next step.
4. Musical row: append an occurrence {row position, current bpm, sustain, VCF bank, FX settings,
   VCF generation, FX generation, `arrived`, and a **snapshot** of every jump row's (counter,
   times) as they are now}; `arrived` = none; `cur` += 1.

Note (required, as upstream): control rows above the first musical row are applied once by the
start settings and again by the expansion; for an absolute value this changes nothing, for a
relative VCF or FX change (`cut=+100`, `*1.5`) it is applied twice.

The **sequence** for N cycles is the cycle's occurrences repeated N times (every cycle is
identical; counters are not carried between cycles); each occurrence becomes
`max(repeat, 1)` **entries** (plays 0, 1, …, repeat−1 of that phrase), each carrying the
occurrence's settings; `arrived` is kept only on play 0. The **tail sustain** is the sustain of
the last occurrence of the cycle.

### 1.5 The recorder's mix loop

The recorder has its own mix loop at a fixed sample rate SR = 44100 Hz. It does not use the live
engine. It renders no sympathetic strings, no NAM, no live input or mic signal, no cabinet, no
master or bus volumes and no dry mix. It uses its own private copy of the phrases (their bars
evolve, see below) and its own instance of the synth PRNG (`synthesis.md`), seeded with the
PRNG's default seed when the render starts, so the recorder's audio depends only on the rows,
the start settings and N.

Per entry, with that entry's bpm:

- subdivision length `sub = SR × 60 / (bpm × 2)` samples (f64, not rounded);
- bar length `bs = max(1, round(sub × total_subdivs))` samples, total_subdivs being the phrase's
  number of subdivisions (`tuning.md`).

State: a voice list (empty), six stereo filters (`all`, `mic`, `bass`, `kanun`, `drums`, `sym`;
each a pair of the Moog ladder of `signal-chain.md`, at 44100 Hz), one FX processor
(`signal-chain.md`: flanger, chorus, ping-pong delay, reverb, at 44100 Hz). Before the first
entry: the current bank and FX settings and generations are those of the first entry; the filters
are set to the bank ("set": state reset) and the FX processor to the settings.

For each entry in sequence order:

1. If the entry's VCF generation differs from the current one, the current bank becomes the
   entry's bank and the filters are set to it; likewise the FX generation, settings and processor.
2. On play 0 of the entry: `spawn_phrase_start(root_hz, sustain)` and
   `spawn_sub_bass(root_hz, min(total_subdivs × (sub/SR) × max(repeat,1), 3.0))`
   (`synthesis.md`), root_hz being the phrase's root frequency.
3. For each sample position p = 0 … bs−1 of the bar:
   1. If total_subdivs > 0: `curr = min(floor(p / sub), total_subdivs − 1)`. When `curr` differs
      from the previous sample's `curr` in this bar (always at p = 0), event `curr` of the bar
      fires with a milestone: `PhraseStart` if play 0 and curr = 0; else, if this is the last play
      (play + 1 ≥ repeat) and the last subdivision (curr + 1 ≥ total_subdivs): `Turnaround` when
      a next entry exists and belongs to a different row, otherwise `LoopWarning`
      (`synthesis.md` names; upstream `CrossPhraseWarning`); else
      `None`. Firing means: `spawn_voices(event, sustain, milestone, bar frequencies, root_hz,
      subdivision_seconds = 0.25)` (the recorder always passes 0.25 s, whatever the bpm), then
      the current VCF bank and FX settings each advance one tick (per-tick steps, `commands.md`),
      the filters are updated to the bank ("update": state kept) and the FX processor is set to
      the settings.
   2. Mix one frame (below).
4. After the bar: `evolve_bar(bar, last = true)` on the recorder's copy of this phrase
   (`synthesis.md`); the next play of the phrase uses the evolved bar.

**Mix one frame** (L, R are f32):

1. Remove finished voices.
2. If no voice is left: reset all six filters; if any effect is active (flanger, chorus, reverb
   or delay on): (L, R) = FX(0, 0), then soft clip each channel (`synthesis.md`), then if
   `vcf all` is enabled filter through `all`; clamp each to [−1, 1] and append. If no effect is
   active append (0, 0). Done.
3. Otherwise, for each voice: if `vcf all` is enabled, its partition is none; else its partition
   is `bass` for a sub-bass voice, `kanun` for the melody voice, `drums` for the floor-tom (kick)
   voice and none for every other voice kind, and only if that partition's VCF is enabled
   (otherwise none). Its sample s is the voice's next sample at 44100 Hz, with its oscillator
   waveform replaced by the partition's `wave` when it has a partition and that wave names an
   oscillator (`sin tri squ saw`; `mic` replaces nothing). Pan: θ = (pan + 1) × π/4,
   l = s × cos θ, r = s × sin θ. Add (l, r) to the partition's bus, or to the dry sum when none.
4. (L, R) = dry sum; unless `vcf all` is enabled, for each of `mic`, `bass`, `kanun`, `drums`,
   `sym` whose VCF is enabled, add that bus filtered through its filter (filters of disabled
   partitions do not run).
5. If any effect is active, (L, R) = FX(L, R).
6. Soft clip each channel.
7. If `vcf all` is enabled, filter through `all`.
8. Clamp each to [−1, 1]; append; remove finished voices.

**Tail.** After the last entry the filters are set to the current bank and the FX processor to
the current settings; then `spawn_phrase_start(root_hz₀, sustain₀)` and
`spawn_sub_bass(root_hz₀, min(sustain₀, 2.0))` with the root and sustain of the first entry; then
`floor(SR × (tail_sustain + 1.0))` frames are mixed as above with no events.

**Normalization.** peak = the largest |sample| over both channels of the whole buffer.
gain = 0.9 / peak if peak > 0.001, else 1.0. Each sample becomes the 16-bit integer
`trunc(clamp(x × gain × 32767, −32768, 32767))`.

**Progress.** The total is the number of frames of all bars plus the tail; after each entry the
recorder publishes frames done; the TUI shows the progress bar of `terminal.md` while the
recorder renders. The recorder should yield the processor briefly (about 250 µs every 4096
frames) so the live audio thread is not starved; this has no other observable effect.

### 1.6 Files

The recorder creates a private directory `<tmp>/maqam-live-<16 lowercase hex digits from a random
source>/`, mode 0700, where `<tmp>` is the value of `TMPDIR` if it is set, absolute and made only
of the characters `A-Z a-z 0-9 / . _ -` (without a trailing `/`), and `/tmp` otherwise. In it:

| File | Content |
|---|---|
| `maqam-live.wav` | the normalized audio, 16-bit PCM stereo (below) |
| `maqam-live.ass` | the subtitles (1.8) |
| `maqam-carpet.ppm` | carpet background layer (1.7) |
| `maqam-gosper.ppm` | centre Gosper overlay layer |
| `maqam-jumps.ppm` | jump-arrows overlay layer |
| `maqam-filter.txt` | the filter graph with subtitles (1.9) |
| `maqam-filter-plain.txt` | the fallback filter graph, only when it is longer than 100 000 bytes |
| `maqam-ffmpeg.log` | ffmpeg's stderr |

`maqam-live.wav` is exactly: `RIFF`, u32 36 + D, `WAVE`, `fmt `, u32 16, u16 1 (PCM), u16 2
(channels), u32 44100, u32 176400, u16 4, u16 16, `data`, u32 D, then the frames as interleaved
little-endian i16 (L, R), D = 4 × frames. All integers little-endian.

The output name uses `ts` = the Unix time in whole seconds read once after the audio is rendered.
ffmpeg writes `./.maqam-{ts}.partial.mp4`; only after ffmpeg succeeded is it renamed to
`./maqam-{ts}.mp4` (an existing file of that name is replaced). The returned path is the literal
string `./maqam-{ts}.mp4`.

### 1.7 Video

The video is 1280 × 720 at 30 frames per second, H.264 (libx264, yuv420p), as long as the audio.
It is composed by ffmpeg from four inputs: the audio (input 0), the carpet background still
(input 1), the Gosper overlay still (input 2) and the jump-arrows overlay still (input 3), each
still a binary PPM (`P6\n1280 720\n255\n` followed by 1280 × 720 RGB bytes, rows top to bottom).

Layers, bottom to top: the carpet background; the Gosper overlay with near-black keyed out
(similarity 0.02, blend 0.05) and rotated about its centre by an angle that follows the playing
subdivision; the jump-arrows overlay with near-black keyed out (0.003, 0.02); the **tick
highlights** (drawn boxes, 1.9); a waveform of the audio (`showwaves`, cline mode, colour
0x20140C) in the lower half, keyed and faded to alpha 0.16; the subtitles (1.8).

The pixel content of the three still layers is derived from the timeline (the carpet design of
`docs/carpet-renderer.md` and `docs/carpet-target.md`: a dark woven field, the score ring, a
Hilbert border, phrase labels with ratios, the centre Gosper curve, jump arcs). Their pixels are specified
in `terminal.md` 5 (score geometry, drawing primitives, the background and the two overlay images,
label boxes, composition), which is normative for them. Black (0, 0, 0) pixels of the two overlays
are transparent after keying, so an all-black overlay is invisible. The geometry below is restated
here because it appears in the filter graph and the subtitles; it must agree with `terminal.md` 5.1.

**Ring geometry** (all in f32). Centre (CX, CY) = (640, 360). `point(r, t)`: a = (t − 0.25) × 2π,
point = (CX + r cos a, CY + r sin a), so t = 0 is the top and t grows clockwise on screen.

- **Score ticks.** Walk the musical rows in timeline order (jump and control rows are skipped;
  repeats do not duplicate). Each row contributes one tick per subdivision of its rhythm groups:
  for each group g of length n, ticks (g, 0) … (g, n − 1). A row's tick count is the sum of its
  group lengths. Number all ticks globally 0 … T−1. Tick k has start_t = k/T, end_t = (k+1)/T,
  position `point(214, (start_t + end_t)/2)`, and is a **kick** tick when it is the first of its
  group. Each tick is identified by (row id, score_tick) where score_tick counts from 0 within
  its row.
- **Jump routes.** For each jump row in timeline order: its source is the nearest musical row
  above it (control rows skipped); with none, no route. Its target is the target id if that is a
  musical row, else the first musical row whose id ≥ the target id, else the first musical row.
  source_t = end_t of the source row's last tick; target_t = start_t of the target row's first
  tick. Routes are numbered by `order` = 0, 1, … in that order.
- **Jump link cells** of route `order`: r = max(175 − 22 − 18 × order, 58); let t₁ = target_t
  decreased by 1 while t₁ ≥ source_t; steps = max(ceil(|source_t − t₁| × 130), 12); for
  step = 0 … steps: cell at `point(r, source_t + (t₁ − source_t) × step/steps)`, size 7 for the
  last step and 5 otherwise.
- **Jump counter positions** of route `order`: `point(max(175 − 48 − 20 × order, 46), source_t)`.

Positions are rounded to integers with `round` where the filter graph needs pixels; `{:.0}` is
used in the subtitles. (A one-pixel difference caused by a different `sin`/`cos` implementation
is tolerated by conformance tests.)

### 1.8 Subtitles (`maqam-live.ass`)

Time stamps: `fmt(s)` = `{h}:{m:02}:{sec:02}.{cs:02}` with h = trunc(s/3600),
m = trunc((s mod 3600)/60), sec = trunc(s mod 60), cs = trunc((s mod 1) × 100) (f64 `mod` is the
floating remainder). Example: 3725.456 → `1:02:05.45`.

Times: entry i of the sequence starts at sample S_i (the sum of the bar lengths before it);
start_s = S_i/44100, end_s = (S_i + bs)/44100, t0 = fmt(start_s), t1 = fmt(end_s), and
sub_s = 60/(bpm × 2) seconds. total_secs = all frames (bars and tail)/44100.

The file is these lines, each ended by LF, in this order:

~~~~
[Script Info]
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720
WrapStyle: 2
[V4+ Styles]
Format: Name,Fontname,Fontsize,PrimaryColour,SecondaryColour,OutlineColour,BackColour,Bold,Italic,Underline,Strikeout,ScaleX,ScaleY,Spacing,Angle,BorderStyle,Outline,Shadow,Alignment,MarginL,MarginR,MarginV,Encoding
Style: Line,DejaVu Sans Mono,24,&H00000000,&H00000000,&H00102004,&H00102004,-1,0,0,0,100,100,0,0,1,0,0,7,20,20,10,1
Style: URL,Arial,20,&H0078DD78,&H0078DD78,&H00102004,&H00102004,-1,0,0,0,110,102,0,0,1,3,1,1,20,20,38,1
Style: JumpCounter,DejaVu Sans Mono,18,&H00909090,&H00909090,&H00102004,&H00102004,-1,0,0,0,100,100,0,0,1,3,1,5,0,0,0,1
[Events]
Format: Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text
~~~~

then, for each entry i (row position P, play number q, the row's repeat R = max(repeat, 1)):

1. Header: `Dialogue: 2,{t0},{t1},Line,,0,0,0,,{\1c&H00A0FF70&}{hdr}` where
   hdr = `   bpm:{round(bpm):<4} sus:{sustain:.1}s{cyc}` (three leading spaces), cyc =
   `  cycle {k}/{N}` when N > 1 (k = floor(i / E) + 1, E = the number of entries per cycle) and
   empty otherwise. Example: bpm 120, sustain 1.25, N = 1 → `   bpm:120  sus:1.2s`.
2. `Dialogue: 2,{t0},{t1},URL,,0,0,0,,https://github.com/rfielding/maqam`
3. For each jump route (1.7) in order, with that jump row's (pass, total) from the entry's
   snapshot (or (0, times) if absent):
   `Dialogue: 1,{t0},{t1},JumpCounter,,0,0,0,,{\pos({x:.0},{y:.0})}[{min(pass+1, max(total,1))}/{total}]`
   at the route's counter position.
4. The timeline rows, one Dialogue each, with MarginV starting at 30 and increasing by 26 after
   every row line (and after the extra stop line below).

Definitions for step 4:

- **next row**: the row of the first later entry whose row differs from P; if there is none and
  this is the last entry, the first stop row of the timeline if there is one; else none.
- **leaving**: q + 1 ≥ R.
- **status width** W = max(10, the largest length of `[{t}/{t}]` over all rows, where t is the
  jump times for a jump row and max(repeat, 1) for any other row).
- **text routes**: for each jump row whose target id exists and whose position differs from the
  jump row's own position: (target position, source position = the jump row's position, jump id,
  times), in timeline order.
- **upcoming jump source**: scan from position (P + 1) mod rows, at most `rows` steps, advancing
  mod rows: a jump row is the answer; a musical row ends the scan with none; a control row
  continues.
- **lanes(d)** for display position d: the concatenation over text routes of a 4-character cell:
  `    ` (4 spaces) if d is not between target and source (inclusive); else `┌──>` if d is the
  target and target < source, `└──>` if d is the target and target > source; else `●   ` if d is
  the source, the source is the upcoming jump source, pass + 1 < max(total, 1) (from the
  snapshot) and leaving; else `│   `.
- **colour**: `{\1c&H0000FF00&}` for the active row (the row at P; a jump row is never active),
  `{\1c&H00FF8080&}` for the next row, else `{\1c&H00909090&}`.
- **marker**: `▶ ` for the active row; for the next row `▸ ` when leaving, else `▷ `; else `· `.
- **id**: `{id:>3}: `.
- **src**: the row's display text (`timeline.md`: the source with ` r{repeat}` appended when the
  repeat is above 1 and not already written).
- **rhythm**: the bar's subdivisions as characters, `X` for a kick subdivision and `.` for a
  snare subdivision, of the original (unevolved) phrase; **ratios**: the bar's ratio strings
  joined with ` | ` (`tuning.md`).
- Every row text below is finally transformed by replacing each space with the two characters
  `\h`. Colour tags contain no spaces.

Row texts (prefix = `•` + colour + id + marker + lanes(d)):

- Jump row: prefix + `{"[{min(pass+1,max(total,1))}/{total}]":<W} ` + src, plus
  `  [missing target]` if its target id is not in the timeline.
  Line: `Dialogue: 2,{t0},{t1},Line,,0,0,{mv},,{text}`.
- Control row: prefix + `{status:<W} ` + src, status `[stop]` for a stop row, `[settings]`
  otherwise. Same line form.
- Active musical row: ctr = `[{q+1}/{R}]`; with n = max(number of subdivisions, 1), for
  si = 0 … n−1 a line `Dialogue: 2,{fmt(start_s + si×sub_s)},{fmt(min(start_s + (si+1)×sub_s, end_s))},Line,,0,0,{mv},,{text}`
  where text = prefix + `{ctr:<W} {src:<28} {rh}` + (`  {ratios}` if ratios is not empty), and
  rh is rhythm with character si replaced by
  `{\1c&H00000000&\3c&H00FFFFFF&\bord6\shad0}{ch}{\1c&H0000FF00&\3c&H00000000&\bord0\shad0}`.
  Then, if start_s + n × sub_s < end_s, one more line from fmt(start_s + n × sub_s) to t1 with
  the plain rhythm. (All these lines share one MarginV.)
- Other musical row: prefix + `{"[1/{max(repeat,1)}]":<W} {src:<28} {rhythm}` + (`  {ratios}`
  if not empty). Line from t0 to t1.
- After the row at the position of the sequence's last entry, when the timeline has no stop row:
  a stop line `•{c}---: {m}{lanes(d+1)}{"[stop]":<W} stop` with c = `{\1c&H00FF8080&}` and
  m = `▸ ` when this entry is the last, else c = `{\1c&H00909090&}` and m = `· `; line from t0 to
  t1 at the current MarginV, after which MarginV increases by 26.

After all entries, when (sum of bar frames)/44100 < total_secs (always, since the tail is at
least one second), one closing line from fmt(sum of bar frames/44100) to fmt(total_secs):
`Dialogue: 2,{a},{b},Line,,0,0,{30 + floor(rows/2) × 26},,{text}` with
text = `•{\1c&H0000FF00&}{sid}▶ {sl}{"[stop]":<W} {ssrc}` (spaces → `\h`), where for the first
stop row (if any) sid = `{id:>3}: ` and ssrc its display text and sl = per text route
(`┌──>`/`└──>` if the stop row is the target, as above; `│   ` if between; else 4 spaces); with no
stop row sid = `---: `, ssrc = `stop`, sl = 4 spaces per text route.

### 1.9 Filter graphs

**Tick highlights.** Build a map from key (layer, x, y, w, h, colour) to a list of time ranges
(start, end) in seconds, appending in the order below; bar_total = (sum of bar frames)/44100.
For a tick at (tx, ty) let o = 6 and i = 3 for a kick tick, o = 4 and i = 2 otherwise; the outer
box is (round(tx) − floor(o/2), round(ty) − floor(o/2), o, o) and the inner box
(round(tx) − floor(i/2), round(ty) − floor(i/2), i, i).

1. For every tick: outer box, layer 0, colour `0x666666@0.72`, range (0, bar_total); inner box,
   layer 1, colour `0xA0A0A0@0.88`, range (0, bar_total).
2. For each entry (start_s, end_s as in 1.8): if a later entry with a different row exists, for
   every tick of the first such row: outer box layer 2 `0x8080FF@0.42` and inner box layer 3
   `0xD0D0FF@0.88`, range (start_s, end_s − 0.0001). Then for each subdivision j of the entry's
   bar (0 … number of subdivisions − 1): the tick (row id, j mod tick_count(row)) if it exists;
   range (start_s + j × sub_s, start_s + j × sub_s + sub_s − 0.0001): outer box layer 4
   `0x44FF88@0.20`, inner box layer 5 `0xD8FFAA@0.82`; and when j = 0 and the entry arrived via a
   jump with id J: for every 7th link cell of J's route (cell index 0, 7, 14, … among that
   route's cells), size z = max(cell size + 3, 8), box (round(cx) − floor(z/2),
   round(cy) − floor(z/2), z, z), layer 6, colour `0xD8B060@0.70`, same range.

Sort the keys lexicographically by (layer, x, y, w, h, colour) (integers numerically, colour as a
byte string). For each key, split its ranges, in insertion order, into chunks of 64; each chunk is
one filter
`drawbox=x={x}:y={y}:w={w}:h={h}:color={colour}:t=fill:enable='{E}'` with E = the chunk's
ranges as `between(t,{start:.6},{end:.6})` joined by `+`. The **highlight chain** is all these
filters joined by `,`, or `null` when there are none.

**Gosper rotation expression.** E_c = the first floor(entries / N) entries (at least 1);
cycle_secs = their bar frames/44100. clock = `mod(t,{cycle_secs:.6})` if N > 1 and
cycle_secs > 0, else `t`. For each entry of E_c and each subdivision j whose tick exists (as
above) with tick ring times start_t, end_t: the term
`{α:.6}*between({clock},{a:.6},{b:.6})` with α = ((start_t + end_t)/2, widened to f64) × 2π,
a = start_s + j × sub_s, b = a + sub_s − 0.0001 (times measured from the start of the
recording). Reduce the list by pairing neighbours, `({left}+{right})`, an odd last term carried
unchanged, until one term remains; with no terms the expression is `0`.

**Graphs** (G = the Gosper chain, A = the ASS file path, H = the highlight chain, ρ = the rotation
expression):

G = `[2:v]format=rgba,colorkey=0x000000:0.02:0.05,rotate='ρ':ow=iw:oh=ih:c=black@0[gosper];[3:v]format=rgba,colorkey=0x000000:0.003:0.02[jumps];[1:v][gosper]overlay=format=auto[carpet0];[carpet0][jumps]overlay=format=auto[carpet1];[carpet1]H[carpet]`

with subtitles (written to `maqam-filter.txt`, no trailing newline):
`G;[0:a]showwaves=s=1280x360:mode=cline:rate=30:colors=0x20140C,pad=1280:720:0:360:color=black,colorkey=0x000000:0.04:0.25,format=rgba,colorchannelmixer=aa=0.16[wv];[carpet][wv]overlay=format=auto[base];[base]subtitles=A[v]`

plain (fallback):
`G;[0:a]showwaves=s=1280x360:mode=cline:rate=30:colors=0x20140C,pad=1280:720:0:360:color=black,colorkey=0x000000:0.04:0.25,format=rgba,colorchannelmixer=aa=0.16[wv];[carpet][wv]overlay=format=auto[v]`

### 1.10 ffmpeg

On Linux and macOS ffmpeg runs as the program `nice` with arguments `-n 10 ffmpeg …` (no shell);
stdin is the null device, stdout the null device, stderr the file `maqam-ffmpeg.log` (created or
truncated; if it cannot be created, stderr goes to the null device). With D the private
directory and ts as in 1.6, the first attempt's arguments after `ffmpeg` are exactly:

```
-y -i D/maqam-live.wav
-loop 1 -framerate 30 -i D/maqam-carpet.ppm
-loop 1 -framerate 30 -i D/maqam-gosper.ppm
-loop 1 -framerate 30 -i D/maqam-jumps.ppm
-filter_complex_script D/maqam-filter.txt
-map [v] -map 0:a
-c:v libx264 -preset veryfast -threads 1 -crf 18 -pix_fmt yuv420p -movflags +faststart
-c:a aac -b:a 320k -r 30 -shortest ./.maqam-{ts}.partial.mp4
```

(one argument per whitespace-separated word; line breaks are for reading only). If it exits
unsuccessfully, a second attempt runs with the same arguments except that
`-filter_complex_script D/maqam-filter.txt` is replaced by `-filter_complex <plain graph>` when the
plain graph is at most 100 000 bytes, or by `-filter_complex_script D/maqam-filter-plain.txt`
(the plain graph written there) when longer. The second attempt has no subtitles. The log file is
truncated again for the second attempt.

Outcomes (each shown as `✗ {e}` by the App, or `saved → {path}` on success):

- Either attempt cannot start because the program is not found:
  `video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again`
- Either attempt cannot start for another reason (reason = OS error text):
  `could not start ffmpeg: {reason}; make sure ffmpeg runs from your shell, then run m again`
- Both attempts exit unsuccessfully:
  `ffmpeg failed to create MP4; read {D}/maqam-ffmpeg.log, fix the ffmpeg error shown there, then run m again`
- Any other I/O error (writing a temp file, creating the directory, the rename):
  `could not record: {reason}; check free disk space and the temp directory, then run m again`
- Success: the App shows `saved → ./maqam-{ts}.mp4` (U+2192) and remembers it as the last
  recording (command mode prints it, section 4).

### 1.11 Cleanup (property "A failed recording leaves no partial mp4")

- On success the private directory and everything in it is deleted after the rename.
- On every failure `./.maqam-{ts}.partial.mp4` is deleted if it exists and `./maqam-{ts}.mp4` is
  never created. Every temp file is deleted, except that when ffmpeg itself failed (both attempts
  exited unsuccessfully) the directory is kept holding only `maqam-ffmpeg.log`, since the message
  names it.
- The "recording in progress" state is cleared on every exit of the worker, success or failure.
  When the App has shown the result, a new `m` is accepted.
- If the process quits while a recording is running, the worker may be abandoned; the
  `.partial.mp4` it leaves is never presented as a finished movie (it is hidden and named
  `.partial`).

### 1.12 Event log

With `MAQAM_EVENT_LOG` set (`Requirements.lean`, markdown `comparison`): the `m` line is logged as
`Record` (Performer → App) instead of `Command`; a precondition failure (1.2) is logged as
`Command` then `Rejected` (it is a rejected command line, not a recording). A started recording
logs `Render` (App → Recorder, cause Record), `Encode` (Recorder → Ffmpeg, cause Render) when the
first ffmpeg attempt starts, then either `Encoded`, `WriteMp4` (at the rename), `Written`,
`Saved` (field `path`), `RecordDone`, or `EncodeFailed`, `RenderFailed`, `RecordFailed`, with the
causes of protocol `MaqamLive` in `spec/Maqam.leanfm`. An I/O failure before ffmpeg starts logs
`RenderFailed` and `RecordFailed` directly after `Render` (see Open questions: the protocol does
not yet have this branch). Paths are logged; nothing else.

---

## 2. The offline render hook (`--render`)

### 2.1 Which path

`--render` renders the **live** output path offline, as `signal-chain.md` section 6.5 and
`synthesis.md` section 9 define it (the live chain with no input, mono `(L + R) * 0.5`). It does
not use the recorder of section 1, which is a different mix (44.1 kHz only, no sympathetic
strings, no volumes, normalized, MP4). This section only adds what those documents leave to
`services.md`; where they speak, they govern.

### 2.2 Invocation and messages

Synopsis, argument rules, usage line, exit codes and the stderr messages
(`maqam-live: could not read …`, `could not load …`, `could not write …`) are `terminal.md`
section 1.1 and its exit-status table. Success writes nothing on stdout and exits 0.

### 2.3 What is rendered

1. The session is loaded as `load` does (`timeline.md`). Environment, fixed for determinism: no
   audio device, no TUI, no MIDI, no network. `.globals.ml` is not read: vol 1, every bus vol 1,
   dry 0, the default tuning (no `tuneto`). NAM rows (`N|`) are ignored entirely (nothing is
   downloaded or loaded; NAM is off). The live input is silence (`raw = 0`, `mic_in = 0`). The
   synth PRNG is set to its default seed immediately before the first frame (`synthesis.md`).
2. The engine starts as after a load (Clear, start settings, every row added, current row 0,
   playing) at sample rate hz = `--rate`, and is run in blocks of 64 frames. After each block,
   rendering stops if the sequencer has wrapped from the last row to the first n = `--cycles`
   times (a "cycle", `timeline.md`), or has executed a stop row, or 600 × hz frames have been
   produced. (The samples do not depend on the block size, `synthesis.md` section 9; only where
   the render stops does, which is why the block size is fixed here.)
3. Output: every frame of every processed block, truncated to at most 600 × hz frames; each frame
   becomes the mono f32 sample `(L + R) * 0.5` of the final output samples.
4. `out.wav`: `RIFF`, u32 50 + D, `WAVE`, `fmt `, u32 18, u16 3 (IEEE float), u16 1, u32 hz,
   u32 4 × hz, u16 4, u16 32, u16 0 (cbSize), `fact`, u32 4, u32 frames, `data`, u32 D, then the
   samples as little-endian f32 bit patterns; D = 4 × frames; the header is 58 bytes; all
   integers little-endian.

Property "Renders are deterministic": the same session, n and hz give the same bytes on every run;
between implementations the comparison rule of `signal-chain.md` 0.1 and `synthesis.md` 11
applies.

With `MAQAM_EVENT_LOG` set, the render logs the load interaction exactly as a `load` command
does (`Session`, `ReadOrWrite`, `Done` or `Failed`, one `Resync` per row sent to the engine,
`Loaded` or `LoadFailed`) and nothing else.

---

## 3. LLM editing and questions

### 3.1 Recognizing a prompt

`handle_command` first splits the typed line on `;` (no escaping) and treats each trimmed,
non-empty part separately (`commands.md`); so `claude: add d rast; e rast 4` is the prompt
`add d rast` followed by the phrase command `e rast 4`. A part is an LLM prompt when it contains
`:` and the text before the first `:`, trimmed and lower-cased, is one of `chatgpt`, `gpt`,
`openai` (provider **chatgpt**) or `claude`, `anthropic` (provider **claude**). The prompt is the
text after the first `:`, trimmed. This check comes before every other command (after
`clockin `/`clockout `, section 5). An empty prompt is rejected:
`✗ type a question after the colon, like chatgpt: how do i set a vcf filter?`.

### 3.2 Edit request or question

Let `p` = the prompt with leading whitespace removed, lower-cased (ASCII). The prompt is an **edit
request** when any of these hold, otherwise a **question**:

1. `p` starts with one of `find `, `search `, `look up `, `lookup `, `browse ` and contains one of
   `set it here`, `use it here`, `load it here`, `apply it here`, `set that here`,
   `use that here`, `load that here`, `apply that here`;
2. `p` starts with one of `let's `, `lets `, `i need `, `we need `, `i want `, `we want `,
   `please `, `can you `, `make `, `add `, `do `, `put `, `use `, `enable `, `turn on `, `set `,
   `create `, `change `, `replace `, `insert `, `delete `;
3. **how-to action**: `p` does not start with `what ` or `why `, does not contain `valid value`
   or `explain`, and starts with one of `how do i get `, `how do i add `, `how do i use `,
   `how do i enable `, `how do i turn on `, `how can i get `, `how can i add `,
   `how can i use `, `how can i enable `, `how can i turn on `.

### 3.3 Starting a request

Only one LLM request is in flight at a time. In order:

1. A request is in flight: question → `✗ already asking LLM`; edit →
   `✗ already asking LLM; wait for the current answer, then try again`.
2. Credentials. chatgpt: `OPENAI_API_KEY`. claude: `ANTHROPIC_API_KEY`, else `CLAUDE_API_KEY`.
   A variable that is unset **or empty** does not count. Missing:
   - chatgpt question: `✗ environment variable OPENAI_API_KEY needs to be set to talk to chatgpt`
   - claude question: `✗ environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to talk to claude`
   - chatgpt edit: `✗ environment variable OPENAI_API_KEY needs to be set to ask chatgpt to edit`
   - claude edit: `✗ environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to ask claude to edit`
3. Model: chatgpt `OPENAI_MODEL` if set and non-empty, else `gpt-4o-mini`; claude
   `ANTHROPIC_MODEL` if set and non-empty, else `claude-haiku-5-5` (upstream defaulted to
   `claude-3-5-haiku-latest`, which is no longer served; see Open questions).
4. The App captures, at this moment, the history (3.6), the score context (3.5) and the prompt to
   send: a question sends the prompt itself; an edit sends the **edit prompt** (3.7).
5. It shows `asking {provider}...` (question) or `asking {provider} for edits...` (edit), with
   `{provider}` = `chatgpt` or `claude` and three ASCII full stops, and runs the request on a
   worker thread. The TUI stays live.

Failures 1 and 2 are rejected command lines (event log `Command`, `Rejected`). A started request
logs `Prompt` (fields `provider` = `chatgpt`|`claude`, `text` = the prompt as typed after the
colon), then `Ask`.

The API key is used only in the request header. It never appears in a message, the score
context, the history, a file, the event log or a recording (property "Secrets stay out of files,
scores and prompts").

### 3.4 The system prompt

The system prompt is exactly the concatenation of:

1. `You help with maqam-live, a terminal live-coding sequencer.` LF LF
2. the **language reference** below (74 lines, each ended by LF);
3. LF `Current score context:` LF
4. the score context (3.5);
5. LF LF `LLM behavior:` LF and the six lines below, LF between them and none after the last.

Language reference (verbatim; this is what is sent even if `commands.md` words its own help
differently):

~~~~
maqam-live command language reference

Core rule: use only this command language; do not invent English aliases.

Patterns:
- `<root> <jins> [rhythm]`: add a phrase using one jins or Western mode; roots are c d e f g a b with optional + or -, e.g. b-; jins/modes include bayati, hijaz, rast, kurd, saba, ajam, nahawand, major, minor, dorian, phrygian, lydian, mixolydian, aeolian, locrian, diminished; rhythm is a run of group lengths such as 4444 or 332332; there is no time signature setting; express time signatures and meter by grouping rhythm chunks; for 7/8 use 43, 34, 223, or similar groupings; 4433 is two 7/8 bars
- `<root> <jins>, <root> <jins> [rhythm]`: add a phrase that changes jins inside the phrase; use this for compact turnarounds and mixed modal phrases
- `<phrase> r<N>`: repeat a phrase locally before moving to the next timeline row; prefer repeats over many duplicated phrase rows; when the user asks for N bars of one phrase, use r<N>; 16 bars in 7/8 is usually `<root> <jins> 43 r16`; if using a two-bar grouping like 4433, use r8
- `j <success-id> [else <fail-id>] <times|always>`: jump back or forward to an existing timeline id; use jumps only to restart a multi-row section after its intended duration; do not use a jump where one phrase repeat like r16 expresses the requested bars; jump times count passes through the jump row, not phrase rows and not bars; for a restart after 16 bars, count 16 steps in time, not 16 phrase rows; count time bars from rhythm group totals and phrase repeats, then place one jump at that point; a jump with times 1 is a no-op; do not generate `j <id> 1`; `else <id>` replaces fall-through with an explicit failure address when the counter exhausts; keep generated scores readable in about a dozen timeline rows
- `i <id> <command>`: insert a phrase or control command before an existing id; the current timeline id may be used as the insertion point
- `edit <id> <command>`: replace an existing timeline row; tab completion after edit id should offer the row's current command
- `x <id> [id ...]`: delete one or more timeline rows
- `up <id> | down <id> | rot | stop`: move rows, rotate the timeline, or insert a stop line
- `bpm <20..400>`: add a tempo control line; write `bpm 180`, never `set tempo 180`
- `s <0.05..10> | sus <0.05..10>`: add a sustain control line in seconds
- `sym on | sym off`: turn sympathetic resonators on or off; if the user says `add in sympathetics`, make the edit; do not merely explain it; a useful default is `sym on` followed by `sym decay 0.999 drive 2 kanun 0.5 bass 0.5`
- `sym decay <0.9..0.99999> drive <0..512>`: set global sympathetic decay and drive on one control line; `sym gain <0..512>` is accepted as an alias for drive; decay 0.999 is typical; drive practical edit values are usually 0.5..8; drive values above 16 are extreme unless the user explicitly asks
- `sym decay <n> drive <n> kanun <n> bass <n>`: set multiple sympathetic parameters on a compressed global line; only mentioned values change; omitted values keep their current value
- `sym up <interval> | sym down <interval> | sym interval <ratio>`: transpose sympathetic resonator target strings; named intervals include second, third, fourth, fifth, sixth, seventh, and octave; named intervals use ideal ratios: minor-third=6/5, major-third=5/4, fourth=4/3, fifth=3/2, octave=2/1; generic third means minor-third; use major-third when the harmony needs 5/4; explicit ratios like `sym interval 3/2` are accepted
- `sym harmony <interval> [weight] [interval weight ...]`: combine multiple sympathetic target harmonies with weighted energy; example: `sym harmony root third fourth octave`; example with explicit split: `sym harmony root 0.50 third 0.25 fifth 0.25`; default behavior is equivalent to `sym harmony root 1.0`; weights are normalized to a total energy of 1.0 before retuning
- `sym <all|mic|kanun|bass|drums> decay <n> drive <n> amount <n>`: set one sympathetic partition independently; amount/source sends have hard range 0..512; practical amount/source send values are usually 0..4
- `vcf off | vcf <all|mic|bass|kanun|drums|sym> off`: turn all VCFs off or turn one VCF partition off
- `vcf <target> cut <10..22000> res <0..0.98> drive <0.1..12> wave <sin|tri|squ|saw|mic>`: set one VCF partition with named parameters; only mentioned values change; omitted values keep their current value; instrument targets default wave to their own source; vcf all ignores wave and filters the final outgoing mix
- `flanger on/off | flanger rate <0.01..8> depth <0..1> delay <0.1..10> feedback <-0.95..0.95> mix <0..1>`: turn the post-amp flanger on or off and edit modulation parameters; named parameters may be combined on one line
- `chorus on/off | chorus rate <0.01..8> depth <0..1> delay <5..35> mix <0..1>`: turn the post-amp chorus on or off and edit modulation parameters; named parameters may be combined on one line
- `reverb on/off | reverb mix <0..1> decay <0..0.98>`: turn reverb on or off and edit reverb parameters; named parameters may be combined on one line
- `delay on/off | delay time <0.01..2> feedback <0..0.95> mix <0..1>`: turn ping-pong delay on or off and edit delay parameters; `pingpong` is accepted as an alias for delay
- `cab <vintage|modern|open> [mix <0..1>] | cab off`: apply a portable cabinet impulse response after the live NAM amp; vintage is a warm 4x12, modern is a tight 4x12, and open is an open-back 1x12
- `fx off`: turn all effects and the cabinet stage off
- `nam login | nam logout | nam tone3000 ID as name | nam pin URL as name | nam import FILENAME.nam [as name] | nam input left|right|stereo | nam latency left|right | nam search <query> | nam <name|FILENAME.nam|URL> | nam load <name|FILENAME.nam|URL> | nam ls | nam off | nam gain <0..100>`: cache, load, list, or bypass Neural Amp Modeler A1/A2 captures on live mic input; `nam pin URL as name` writes an unambiguous downloadable dependency into the loaded .mq file; `nam login` opens TONE3000 OAuth in a browser while the TUI keeps running; `nam logout` forgets it; do not invent fake NAM paths; use a real local .nam file or URL; import a capture once, then load it later by cached name; `nam ls` browses cached captures plus .nam files in the current directory; `nam search Fender clean A2` searches for real capture pages and direct .nam links; use `vcf mic` to filter the modeled input bus or `vcf all` to filter the final mix
- `create <Name> <ratios...> | delete <Name>`: create or delete a custom jins; ratios use forms like 1/1 9/8 5/4

Nouns:
- `vcf`: voltage-controlled filter lines; each target can have its own partition, and vcf all filters the final outgoing mix (aliases: filter, filt, cut, cutoff, res, q, drive, drv)
  targets: all (aliases: mix, master), mic (aliases: input, live), bass (aliases: sub, subbass), kanun (aliases: qanun, melody), drums (aliases: drum, kick, kicks), sym (aliases: tanbura, tambura, sympathetics)
  first parameter for completion: `cut`
  parameters:
  - `cut` (aliases: cutoff, freq, frequency): filter cutoff frequency; range 10..22000 Hz; typical 700..4000 for audible sweeps
  - `res` (aliases: q, reso, resonance): filter resonance; range 0..0.98; typical 0.2..0.75; values near 0.98 can ring sharply
  - `drive` (aliases: drv): filter input drive; range 0.1..12; typical 1..4
  - `wave` (aliases: wav, shape): VCO/source waveform used by instrument VCFs; values sin|tri|squ|saw|mic; typical target instrument defaults to its own source; vcf all ignores wave because it filters the final outgoing mix
  - `off`: turn the selected VCF off
  note: named parameters may be combined on one line; omitted values keep their current value
  note: instrument targets default wave to their own source, so `vcf mic ... wave mic` is redundant
  note: relative values like cut=+100, res=-0.1, drive=*1.5, and tick values like cut=+2t are accepted
- `sym`: sympathetic resonator lines partitioned by all, mic, kanun, bass, and drums (aliases: sympathetics, tanbura, tambura)
  targets: all (aliases: mix, master), mic (aliases: input, live), kanun (aliases: qanun, melody), bass (aliases: sub, subbass), drums (aliases: drum, kick, kicks)
  first parameter for completion: `decay`
  parameters:
  - `decay`: sympathetic string decay time; range 0.9..0.99999; typical 0.999; higher values ring longer
  - `drive` (aliases: gain): sympathetic resonator excitation drive; range 0..512; typical 0.5..8; default is 2; values above 16 are extreme unless the user explicitly asks
  - `amount` (aliases: amt, level, send): source send amount into a target sympathetic partition; range 0..512; typical 0..4; hard range is wide for sound design; ordinary edits should stay small
  - `up` (aliases: interval, transpose): multiply sympathetic resonator target strings upward by an ideal interval ratio; values unison|second|third|fourth|fifth|sixth|seventh|octave; range 0.25..4 ratio; typical third, fourth, fifth, octave; `sym down <interval>` uses the reciprocal interval; `sym harmony root third fourth octave` combines weighted target intervals; explicit ratios are accepted, e.g. `sym interval 3/2`; third and sixth quality matters; use minor-third/major-third or minor-sixth/major-sixth
  - `mic` (aliases: input, live): mic source send amount; range 0..512; typical 0..4
  - `kanun` (aliases: qanun, melody): kanun source send amount; range 0..512; typical 0..4
  - `bass` (aliases: sub, subbass): bass source send amount; range 0..512; typical 0..4
  - `drums` (aliases: drum, kick, kicks): drum source send amount; range 0..512; typical 0..4
  - `on`: turn sympathetics on
  - `off`: turn sympathetics off
  note: named parameters may be combined on one line; omitted values keep their current value
  note: partitioned lines let mic have different decay, drive, and amount from kanun, bass, or drums
  note: `gain` is accepted as an alias for `drive`, but prefer `drive` when generating commands
- `nam`: live mic-input Neural Amp Modeler A1/A2 amp stage
  first parameter for completion: `load`
  parameters:
  - `load`: load a cached NAM capture name, .nam file path, or URL for live mic input name/path/url; typical nam metallica; the `load` word is optional; `nam metallica` and `nam load metallica` are accepted; use `nam import FILENAME.nam as name` before loading by cached name; URL loads download into the local cache first and show progress
  - `import` (aliases: pull): copy or download a .nam file into the local NAM capture cache path/url/name; typical nam import https://example.com/amp.nam as amp; without `as name`, the cache name is derived from the file name or URL; by default captures are cached in ./.nam, which is created automatically; URL imports show a progress meter while downloading
  - `ls` (aliases: list): list cached NAM captures and .nam files in the current directory
  - `gain` (aliases: drive): input gain before the NAM model; range 0..8; typical 0.5..2; use this to control how hard the amp model is driven
  - `off`: bypass the live input NAM model
  note: NAM is live input state and is not saved in .mq files
  note: the chain is mic input -> NAM -> cabinet IR -> vcf mic or vcf all -> output
  note: cached captures live under ./.nam unless MAQAM_NAM_CACHE_DIR is set
  note: NAM models have an expected sample rate; set the audio device to that rate if the model sounds wrong
~~~~

Behavior lines (verbatim):

~~~~
- The request includes the current score plus prior user prompts and prior assistant answers/tool-command results; use that continuity.
- For questions, answer concisely and prefer exact commands.
- When the user asks to find, browse, or download a NAM capture or amp model, use the find_nam_captures tool; never claim you cannot browse, and never invent URLs or fake local paths.
- For direct .nam URLs found by the tool, suggest `nam import URL as name` or `nam URL`; for result pages, tell the user to open the page and copy the .nam download URL.
- For edit requests, use the apply_maqam_commands tool with valid commands only.
- Never return save, load, m/record, q/quit, z/playback, pause, start, clock, help, ls, audition, clear, vol, tuneto, or nam commands.
~~~~

So the reference's last line is followed by an empty line and then `Current score context:`.

### 3.5 Score context

With no rows: `score is empty; time steps are sounding phrase repeat passes, not timeline rows`.

Otherwise one line per row in timeline order, joined with LF (no trailing LF). A counter
`step` starts at 0. With src = the row's display text (1.8 **src**):

- jump row: `{id}: {src}  [jump row; restarts at id {target} for {times} passes; consumes no sounding time step]`
  (`times` is 0 for `always`);
- control row: `{id}: {src}  [control row; consumes no sounding time step]`;
- musical row, R = max(repeat, 1):
  `{id}: {src}  [time steps {step}..{step+R-1}; {R} repeat pass(es); rhythm groups {G}; {S} subdivisions per pass]`
  where G is the rhythm group lengths written as decimal digits concatenated without separators
  and S the number of subdivisions per pass; then step += R.

Note the two spaces before `[`.

### 3.6 History

The history is a list of (role, content) messages, role `user` or `assistant`, initially empty,
kept for the life of the process (it is not cleared by `clear` or `load`). After a request
completes successfully the App appends one exchange: (user, the sent prompt) and
(assistant, the result):

- question: sent prompt = the prompt as typed (without the automatic NAM research of 3.10);
  result = the cleaned answer.
- edit: sent prompt = the edit prompt (3.7, without the NAM research); result =
  `Tool returned commands:` LF {the commands as returned by the tool after splitting (3.11),
  joined with LF} LF LF `Application result:` LF {the message shown after applying (3.12), or
  `LLM edit produced no visible result` if there is none}.

A failed request (3.9) appends nothing. The history holds at most 16 exchanges (32 messages):
before appending a 17th, the oldest exchange is dropped. (Upstream kept it unbounded.)

### 3.7 Edit prompt

For an edit request the sent prompt is `User wants this edit:` LF {prompt} LF LF followed by this
paragraph (one line, verbatim):

~~~~
User wants this edit:
make it faster

This is an action request: make the change with the apply_maqam_commands tool instead of explaining how the user could do it. Use the current score from the system prompt as context. Return only new maqam-live commands to apply the edit, separated by newlines or semicolons. Never concatenate two commands without a separator; use `sym on; sym decay 0.999 drive 2`, not `sym on sym decay 0.999 drive 2`. Do not include existing score lines, ids, markdown, bullets, explanations, or comments. Never return save, load, m/record, q/quit, z/playback, pause, start, clock, help, ls, audition, or clear commands. NAM edits must be portable: use only `nam tone3000 ID as name` or `nam pin DIRECT_URL as name`, never a bare local alias.
~~~~

### 3.8 Requests

All requests use HTTPS, `Content-Type: application/json`, header `User-Agent: maqam-live/1.1`,
a 30-second overall timeout, and read at most 4 MiB of response body (more is a failure:
`LLM response exceeded 4 MiB; try again` shown as `✗ {e}`). SYSTEM below is the system prompt
of 3.4 built from the captured score context; HISTORY is the captured history as a list of
`{"role": role, "content": content}`; PROMPT is the sent prompt, after the automatic NAM research
(3.10) has possibly extended it.

**Tools** (exact JSON):

`apply_maqam_commands` input schema, written APPLY_SCHEMA:

```json
{"type": "object", "additionalProperties": false,
 "properties": {"commands": {"type": "array",
   "description": "maqam-live commands to apply. Commands may also contain semicolon-separated maqam-live commands. If returning multiple commands, separate them with array items, semicolons, or newlines; never concatenate commands like `sym on sym decay 0.999 drive 2`.",
   "items": {"type": "string"}, "minItems": 1}},
 "required": ["commands"]}
```

APPLY_DESC = `Apply only valid maqam-live score-edit commands from the command language in the system prompt. Use bpm 180, never set tempo 180. Do not include save, load, record, playback, clock, help, audition, or clear commands.`

`find_nam_captures` input schema, written FIND_SCHEMA:

```json
{"type": "object", "additionalProperties": false,
 "properties": {"query": {"type": "string",
   "description": "Amp, artist, tone, or capture search terms, for example `Metallica Mesa Mark IIC+ NAM`."}},
 "required": ["query"]}
```

FIND_DESC = `Search the web for real Neural Amp Modeler (.nam) capture pages or direct .nam download links. Use this when the user asks for an amp model, NAM capture, or a style such as Metallica. Return only real links from the tool result; never invent local paths or URLs.`

OpenAI form of a tool: `{"type": "function", "function": {"name": N, "description": DESC, "parameters": SCHEMA}}`.
Anthropic form: `{"name": N, "description": DESC, "input_schema": SCHEMA}`.

**chatgpt** — `POST https://api.openai.com/v1/chat/completions`, header
`Authorization: Bearer {key}`. MESSAGES = `[{"role": "system", "content": SYSTEM}] + HISTORY + [{"role": "user", "content": PROMPT}]`.

- Question body: `{"model": M, "messages": MESSAGES, "temperature": 0.2, "tools": [find (OpenAI form)], "tool_choice": "auto"}`.
- Edit body: `{"model": M, "messages": MESSAGES, "temperature": 0.2, "tools": [apply (OpenAI form)], "tool_choice": {"type": "function", "function": {"name": "apply_maqam_commands"}}}`.

**claude** — `POST https://api.anthropic.com/v1/messages`, headers `x-api-key: {key}` and
`anthropic-version: 2023-06-01`. MESSAGES = HISTORY + `[{"role": "user", "content": PROMPT}]`.

- Question body: `{"model": M, "max_tokens": 500, "system": SYSTEM, "messages": MESSAGES, "tools": [find (Anthropic form)]}`.
- Edit body: `{"model": M, "max_tokens": 500, "system": SYSTEM, "messages": MESSAGES, "tools": [apply (Anthropic form)], "tool_choice": {"type": "tool", "name": "apply_maqam_commands"}}`.

### 3.9 Responses

`clean(text)`: split into lines (LF, with a CR before it removed), collapse each line's runs of
whitespace to single spaces and trim it, drop empty lines, join with LF.

HTTP errors (any request in this section):

- Non-2xx status C with body B: `LLM HTTP {C}: {msg}; check the API key, model name, and account access, then try again`
  where msg = clean(the string at `/error/message`, else at `/error/error/message`, of B parsed as
  JSON; else B trimmed).
- Transport failure (DNS, connect, TLS, timeout): `LLM request failed: {reason}; check your network connection and try again`.

All failures are shown as `✗ {e}`, logged `LlmFailed`, `AskFailed`, and leave the history and the
score unchanged.

**chatgpt question.** Parse failure: `chatgpt response parse failed: {reason}`. If
`/choices/0/message/tool_calls` is a non-empty array: append the assistant message
(`/choices/0/message` as received; missing → `chatgpt tool response had no assistant message; ask again`)
to MESSAGES; for each call in order: id at `/id` (missing → `chatgpt tool call had no id; ask again`),
name at `/function/name` (missing → `chatgpt tool call had no function name; ask again`),
arguments string at `/function/arguments` (missing → `chatgpt tool call had no arguments; ask again`)
parsed as JSON (failure → `chatgpt tool arguments were not valid JSON: {reason}; ask again`),
executed (3.10), and `{"role": "tool", "tool_call_id": id, "content": result}` appended. Then a
second request with body `{"model": M, "messages": MESSAGES, "temperature": 0.2}`; parse failure
`chatgpt response parse failed after NAM search: {reason}`; answer = clean(`/choices/0/message/content`);
missing or empty → `chatgpt returned no message after NAM search; try again, or paste a direct .nam URL and run `` `nam import URL as name` ``.
Without tool calls: answer = clean(`/choices/0/message/content`); missing or empty →
`chatgpt returned no message content; try asking again, or set OPENAI_MODEL to a chat-capable model`.

**claude question.** Parse failure: `claude response parse failed: {reason}`. `content` must be an
array, else `claude returned no content; try asking again, or set ANTHROPIC_MODEL to a messages-capable model`.
If it holds `tool_use` blocks named `find_nam_captures`: append `{"role": "assistant", "content": <the content array as received>}`;
for each such block: id at `id` (missing → `claude NAM search tool call had no id; ask again`),
name (missing → `claude tool call had no name; ask again`), `input` (missing →
`claude tool call had no input; ask again`), executed (3.10) into
`{"type": "tool_result", "tool_use_id": id, "content": result}`; append
`{"role": "user", "content": [those results]}`; second request with body
`{"model": M, "max_tokens": 500, "system": SYSTEM, "messages": MESSAGES, "tools": [find (Anthropic form)]}`
(upstream omitted `tools` here, which the API rejects when the history holds tool blocks); parse
failure `claude response parse failed after NAM search: {reason}`; answer = clean(the `text`
fields of the content blocks that have one, joined with LF); empty →
`claude returned no text after NAM search; try again, or paste a direct .nam URL and run `` `nam import URL as name` ``.
Without such tool calls: answer = clean(text fields joined with LF); empty →
`claude returned no text content; try asking again, or set ANTHROPIC_MODEL to a messages-capable model`.

A question's answer is shown as the message (multi-line allowed), logged `Answer`, `Explained`,
and remembered (3.6). Only one round of tool calls is executed; tool calls in the second response
are ignored.

**chatgpt edit.** Parse failure: `chatgpt tool-call response parse failed: {reason}`.
`/choices/0/message/tool_calls` must be an array, else
`chatgpt did not call apply_maqam_commands; ask again, or set OPENAI_MODEL to a model that supports tool calling`.
The first call whose `/function/name` is `apply_maqam_commands` must have a string at
`/function/arguments`, else
`chatgpt called the edit tool without command arguments; ask again with the edit request`;
it is parsed as JSON (failure → `chatgpt edit tool arguments were not valid JSON: {reason}; ask again`)
and the commands extracted (3.11).

**claude edit.** Parse failure: `claude tool-call response parse failed: {reason}`. `content` must
be an array, else `claude returned no content; ask again, or set ANTHROPIC_MODEL to a model that supports tool calling`.
The first block with `type` `tool_use` and `name` `apply_maqam_commands` must have `input`, else
`claude did not call apply_maqam_commands; ask again, or set ANTHROPIC_MODEL to a model that supports tool calling`;
the commands are extracted from `input` (3.11).

### 3.10 NAM research and the find_nam_captures tool

**Automatic research** runs before a question's first request and before an edit's request.
Let `l` = the prompt to send, lower-cased (ASCII). It runs when (A and B):

- A: `l` contains `.nam`, ` nam `, `neural amp`, `amp model` or `amp capture`; or starts with
  `nam `; or contains `tone` and one of `distort`, `overdrive`, `fuzz`, `crunch`, `high gain`,
  `clean`, `bass`, `guitar`;
- B: `l` contains one of `find`, `search`, `browse`, `download`, `add`, `use`, `common`,
  `get me`, `look up`, `lookup`, `where can i get`, `where do i get`, `metallica`, `mesa`,
  `marshall`, `5150`, `soldano`, `rectifier`.

The query is the prompt; for an edit prompt (starting `User wants this edit:` LF) it is the text
between that line and the first LF LF. results = search(query) (below); a search failure fails the
whole request with its message. The prompt to send becomes
`{prompt}` LF LF `maqam-live already performed NAM capture research for this request:` LF
`{results}` LF LF `Use a researched result directly. Prefer an exact `` `nam tone3000 ID as name` `` command when one is listed. Otherwise, if there is a direct .nam URL, use `` `nam pin URL as name` ``. Do not tell the user to browse or research amp models.`

**Tool execution**: `find_nam_captures` takes `query` (trimmed; missing or empty →
`find_nam_captures needs a non-empty query; ask for a specific amp, artist, or tone`) and returns
search(query); any other tool name → `unknown LLM tool `` `{name}` ``; ask again using maqam-live tools only`.
Failures fail the request.

**search(query)**:

1. If a TONE3000 access token is available (`nam.md`): `GET https://www.tone3000.com/api/v1/tones/search?query={enc(terms)}&page=1&page_size=5&sort=best-match&format=nam&architecture=2`
   with `Authorization: Bearer {token}`, 20 s timeout. terms: with `q` = query lower-cased, the
   first of `distorted`, `distortion`, `overdrive`, `fuzz`, `crunch`, `high gain`, `clean`
   contained in q (flavor) and the first of `bass`, `guitar` (instrument): `{flavor} {instrument}`,
   or whichever exists, or the query trimmed. Results: for each element of `data` with an
   unsigned integer `id`: title = `title` trimmed (default `TONE3000 tone`); name = title with
   every character that is not ASCII alphanumeric replaced by `_`, ASCII letters lower-cased,
   runs of `_` collapsed, leading/trailing `_` removed, cut to 40 characters, or `tone_{id}` if
   empty. If at least one result: return `TONE3000 NAM A2 results for `` `{query}` `` (portable commands ready to apply):`
   followed by one line per result `- {title} — `` `nam tone3000 {id} as {name}` `` (U+2014),
   joined with LF. Any failure or no result falls through to step 2 silently.
2. `GET https://duckduckgo.com/html/?q={enc(query + " Neural Amp Modeler NAM capture download")}`,
   20 s timeout. Failure: status C → `NAM search HTTP {C} for `` `{query}` ``: {msg}; try a different query, or paste a direct .nam URL and run `` `nam import URL as name` ``
   (msg as in 3.9); transport → `NAM search failed for `` `{query}` ``: {reason}; check your network connection, or paste a direct .nam URL and run `` `nam import URL as name` ``;
   unreadable body → `NAM search response could not be read: {reason}; paste a direct .nam URL and run `` `nam import URL as name` ``.
3. Links from the page, at most 8: scan for each `href="…"`; decode the entities `&amp; &quot;
   &#39; &lt; &gt;`; if it starts with `//duckduckgo.com/l/?`, `https://duckduckgo.com/l/?`,
   `http://duckduckgo.com/l/?` or `/l/?`, take the percent-decoded value of its `uddg=` parameter;
   keep only `http://`/`https://` URLs not already listed; title = the text after the next `>`
   up to `</a>`, tags removed, entities decoded, clean()ed, or the URL when empty; keep only when
   URL + " " + title, lower-cased, contains `.nam`, `neural amp modeler`, `tonehunt` or
   `nam capture`.
4. Direct links: the kept results whose URL contains `.nam` (case-insensitive); then for each of
   the first 4 results whose URL does not contain `.nam`, while fewer than 8 direct links: GET the
   page (10 s timeout, same User-Agent; failures ignored) and collect up to 4 hrefs (entity
   decoded; absolute; `//x` → `https://x`; `/p` → scheme://host of the page + `/p`; others
   skipped) containing `.nam`, titled by the percent-decoded last path segment (or
   `NAM download`), not already present. The direct links are placed in front of the results.
5. No results: `No NAM capture links were found for `` `{query}` ``. Try a more specific query such as `` `Mesa Mark IIC+ NAM` ``, `` `5150 NAM` ``, or paste a direct .nam URL and run `` `nam import URL as name` ``.`
   Otherwise: `Real search results for `` `{query}` ``:` LF
   `Use a direct .nam URL with `` `nam import URL as name` ``; if a result is a page, open it and copy the .nam download URL.`
   then `{k}. {title} — {url}` for k = 1, 2, …, joined with LF.

enc(s): each byte of the UTF-8 string: ASCII letters, digits and `- _ . ~` unchanged, space as
`+`, every other byte as `%XX` (upper-case hex). Percent-decoding: `%XX` with two hex digits
becomes that byte, `+` becomes a space, invalid UTF-8 is replaced by U+FFFD.

(Note: in the text above a run like `` `{query}` `` means the backtick characters are part of the
message.)

### 3.11 Extracting commands

The tool input must have `commands` as an array, else
`the edit tool needs a commands array; ask again with the edit request`. Its string elements, in
order (non-strings ignored), are each split: on `;`, each piece trimmed, empty pieces dropped;
then a piece whose first token is `sym`, `sympathetics`, `tanbura` or `tambura`
(case-insensitive) and that has at least 3 tokens is cut before every later token that is one of
those words (tokens re-joined with single spaces). No commands left:
`the edit tool returned no commands; ask it to return maqam-live commands`. These are "the
commands as returned" for the history, and `Commands` is logged with `count` = their number.

### 3.12 Checking and applying (properties "LLM commands are checked before any is applied" and "The LLM never saves, loads, records or plays")

1. Zero commands: `✗ the LLM did not return any commands; ask it to return maqam-live commands separated by semicolons or newlines`.
2. **Minimize repeated phrases** (3.13).
3. **Check all**, in order, before anything is applied. Each command is parsed with the command
   parser (`commands.md`; `clockin`/`clockout` are not special here, so they fail to parse). The
   first failure ends the edit with nothing applied:
   - parse error E: `✗ LLM returned `` `{command}` ``, which is not valid: {E}; ask it to return maqam-live commands only`
   - a NAM command not on the allowlist: `✗ LLM returned `` `{command}` ``, but NAM is live input state, not a score edit; import a real .nam file with `` `nam import FILENAME.nam as name` ``, then run `` `nam name` `` yourself`
   - any other command not on the allowlist: `✗ LLM returned `` `{command}` ``, but LLM edits cannot run save/load/playback/system commands; ask it for score-edit commands only`
4. **Allowlist** — exactly these commands may be applied:
   - a phrase (`<root> <jins> [rhythm] [, …] [rN]`), `create <Name> <ratios…>`, `delete <Name>`;
   - `j …` (every jump form), `i <id> <command>` (every insert form the parser accepts),
     `edit <id> <command>` (every edit form), `x <id>…`, `up <id>`, `down <id>`, `rot`, `stop`;
   - `bpm …`, `s …` / `sus …`;
   - every `vcf …` form and its head aliases (`filter`, `filt`, `cut`, `cutoff`, `res`, `q`,
     `drive`, `drv`);
   - every `flanger`, `chorus`, `reverb`, `delay`/`pingpong`, `cab` form and `fx off`;
   - every `sym`/`sympathetics`/`tanbura`/`tambura` form (bare, on, off, decay, drive/gain,
     partitions, sends, up/down/interval, harmony);
   - `nam tone3000 <ID> as <name>` and `nam pin <URL> as <name>` only.

   Everything else is refused, in particular: `save`, `load`, `m`/`m<N>`, `q`/`quit`, `z …`,
   `pause`, `start`, `?`/`help`, `ls`, `audition`, `clear`, `vol …` (all forms), `dry`, `tuneto`,
   every other `nam` form, and an LLM prompt (`claude: …`).
5. **Apply**: snapshot the score state (rows, next id, last rhythm, bpm, sustain, VCF bank, FX
   settings, paused). Execute the commands in order exactly as if typed, except that every
   command to the audio engine is held back. After each command, if the message then begins with
   `✗`: restore the snapshot, discard the held audio commands (the engine never saw any of the
   edit), and show `{error}; restored the previous phrases, so ask for a simpler edit or try again`
   where {error} is that message (with its `✗ `). Logged `RolledBack`.
6. All succeeded: send the held audio commands in order (each logged `Apply`), show
   `LLM applied {k} edit command(s)` with k the number of commands applied (after minimizing),
   logged `Applied`.

A rollback also restores the custom jins registry as it was before the edit (upstream did not;
decided here so that a rolled-back edit leaves no trace in the score). `nam tone3000` / `nam pin`
are allowed (the edit prompt asks for them) and never write the session file (`nam.md`: only
`save` writes it); a download one of them started before a later command failed is not cancelled,
but its capture is not loaded and its row is removed with the rest of the edit.

### 3.13 Minimizing repeated phrase commands

With the commands c₀ … c_{n−1} and the App's next row id X:

1. If n < 4, or any command fails to parse, keep them unchanged.
2. Let k = the index of the last command that is not a phrase. If there is none, the run is all
   n commands with first id X. Otherwise the run is c_{k+1} … c_{n−1}, which must have at least 4
   commands (else unchanged), with first id X + the number of c₀ … c_k that **consume a timeline
   id**: phrases, `j`, every `i` form, `stop`, every `sym` form, `bpm`, `s`/`sus`, every `vcf`
   form, every effect form (`flanger … fx off`). (`edit`, `x`, `up`, `down`, `rot`, `create`,
   `delete`, `nam` consume none.)
3. In the run, each command as (source, repeat) where source is the trimmed command text and
   repeat its parsed repeat. For block length b = 1 … floor(len/2) with len divisible by b and
   len/b ≥ 2: if every consecutive block of b equals the first (same source and repeat), replace
   the run: b = 1 → the single command `{base} r{repeat × len}` where base is the source with a
   trailing `r<digits>` token removed (the source unchanged if it has none, a source of one token
   gets ` r{…}` appended); b > 1 → the b sources of the first block followed by
   `j {first id} {len/b}`. The first b that matches wins; none → unchanged.

Examples: `["e minor 43 r2" ×4]` → `["e minor 43 r8"]`; `["sym on", "d rast 4", "e rast 4",
"d rast 4", "e rast 4"]` with X = 5 → `["sym on", "d rast 4", "e rast 4", "j 6 2"]`.

---

## 4. MIDI clock

MIDI clock uses raw MIDI device files (Linux ALSA raw MIDI, e.g. `/dev/snd/midiC2D0`). On systems
without them the commands still parse and fail at open (5.3).

### 4.1 Commands

Before the command parser (after the line is split on `;`), a part that starts with exactly
`clockin ` (lower case, one space) is clockin and one that starts with `clockout ` is clockout;
the device is the rest, trimmed. An empty device is rejected: `✗ usage: clockin <device>`
(resp. `✗ usage: clockout <device>`). Otherwise the App shows `clock ← {device}` (U+2190) for
clockin or `clock → {device}` (U+2192) for clockout and starts a worker thread. If the device
cannot be opened the worker reports it and the App shows
`✗ clockin: cannot open {device}: {reason}` (resp. `clockout`), reason the OS error text. Errors
after opening (end of file, read or write errors) stop the worker silently. A new clockin replaces
(stops) a running clockin worker; a new clockout replaces a running clockout worker, which first
writes 0xFC (Stop). There is no command to stop them; they end with the process.

### 4.2 clockin

Opens the device for reading and reads one byte at a time. 0xF8 (Timing Clock): the first one
only sets the reference time; each later one records the interval since the previous 0xF8 in
whole microseconds (truncated) into a ring of the last 8 intervals. Once at least 2 intervals are
recorded: avg = mean of the recorded intervals (all 8 once the ring is full);
bpm = 60 000 000 / (avg × 24) (24 pulses per quarter note); if |bpm − last sent| > 0.5 (last sent
starts at 0) the worker sends bpm, clamped to [20, 400], to the audio engine as a set-bpm command
and remembers the unclamped value as last sent. 0xFA, 0xFB, 0xFC and every other byte are
ignored.

The set-bpm command changes the engine's tempo immediately (the timing of the current and later
phrases is rebuilt, `timeline.md`), as a bpm control row does when played. It changes neither the
timeline, nor the App's bpm, nor clockout; the next bpm row that plays sets the tempo again.

### 4.3 clockout

Opens the device for writing, writes 0xFA (Start), then sends 0xF8 24 times per quarter note:
bpm = max(App's current bpm, 1); interval = 60 / (bpm × 24) s; next = now + interval. Loop: take
every pending bpm update, adopting one when |new − bpm| > 0.1 and new > 1 (then interval is
recomputed); if now ≥ next: write 0xF8, next += interval, and if now > next + interval then
next = now + interval (no catch-up bursts); otherwise sleep min(next − now, 2 ms). Each byte is
written and flushed individually.

The App sends a bpm update to clockout only when the `bpm <value>` command (the one that adds a
bpm row) is executed, with the resulting value. (Upstream; edits, inserts, loads, playback of bpm
rows and clockin do not update clockout. See Open questions.)

---

## 5. Command mode (non-interactive)

### 5.1 Selection

After `--bufsize=…` arguments are removed (`terminal.md`): no arguments → the TUI; first argument
`--render` → section 2; first argument `--bench` → the bench hook (`Requirements.lean`, markdown
`comparison`); any other arguments → command mode.

### 5.2 Commands

The arguments are split into commands at every argument that is exactly `--`; each command is its
arguments joined with single spaces; empty commands are dropped. Example:
`maqam-live load bayati.mq -- m2` gives the commands `load bayati.mq` and `m2`;
`maqam-live "d rast 4; bpm 90"` gives one command, which is then split on `;` as usual.

### 5.3 Running

1. Start the live audio output with the requested buffer size (`signal-chain.md`). If it cannot
   be started, print these two lines on stderr and continue without playback:
   `audio output unavailable ({reason}); continuing command mode without live playback` and
   `to hear live playback, run maqam-live in an environment with an audio device`.
2. Create the App as the TUI would (globals loaded, `terminal.md`).
3. For each command: print `> {command}` on stderr; handle it exactly as a typed line; if it
   started an LLM request, poll every 100 ms until the request has completed and its result has
   been handled (upstream did not wait, so the answer was lost); poll once more; if a message is
   then set, print it on stderr (the message may be one left from an earlier command, as
   upstream; a command that clears the message prints nothing).
4. Then, while a recording is pending or rendering, poll every 100 ms; poll once more.
5. Print on stdout exactly one line: the path of the last successful recording of this run
   (`./maqam-{ts}.mp4`) if there is one, else the current message if one is set, else nothing.
6. Exit with status 0 (also after errors). Audio stops when the process exits.

---

## 6. Gaps closed

Where the reference code is silent, unbounded or unsafe, this specification decides:

1. Recording temp files live in a fresh private directory (mode 0700) instead of fixed names in
   the shared temp dir, and are cleaned up (1.6, 1.11); upstream left every temp file and, on
   some failures, the `.partial.mp4`.
2. The recorder uses its own PRNG instance seeded with the default seed, so its audio is
   deterministic; upstream shared the process-wide PRNG with the live audio thread.
3. Record preconditions (busy, empty, no musical phrase, too long, ffmpeg check) are checked in
   the App before the worker starts, so they are rejected command lines in the event log;
   upstream showed `◉ rendering…` first. "Busy" also covers a finished recording whose result is
   not yet shown.
4. Bounds: 600 s of recorded audio; 10 000 000 expansion steps (upstream looped forever on a
   cycle of `j … always` rows without a musical row); 600 s for `--render`; 16 LLM exchanges of
   history; 4 MiB of LLM/search response body.
5. ffmpeg: stdin from the null device; a start error other than "not found" has its own message;
   a long fallback graph goes through a script file instead of exceeding the argument limit; the
   ASS path never needs escaping because `<tmp>` is restricted to safe characters.
6. `--render` (with `signal-chain.md` 6.5 and `terminal.md` 1.1): live path, no globals, no NAM,
   silent input, default seed, mono (L+R)/2, 32-bit float WAV, and the stop rule on 64-frame
   block boundaries (section 2).
7. LLM: an empty key variable counts as unset; every request sends `User-Agent: maqam-live/1.1`;
   the Anthropic follow-up request after a tool call carries the tool definition; the default
   Anthropic model is a served one; audio effects of an edit are held until every command
   succeeded, so a rolled-back edit never reaches the engine (protocol `MaqamLive`: no `Apply`
   in the `RolledBack` branch).
8. Command mode waits for an LLM request before the next command.
9. MIDI: the first 0xF8 is a reference, not an interval (upstream measured from thread start);
   received tempi are clamped to the bpm range; open failures and empty devices are reported;
   a new clockin/clockout replaces the old one (upstream let the old thread run forever).

## 7. Open questions

1. (Decided: the carpet still layers are specified in `terminal.md` 5.)
2. (Decided: `nam tone3000`/`nam pin` stay allowed; they never write the session file, and a
   rollback removes their rows and restores the jins registry; see 3.12.)
3. Newer Claude models (Opus 5.5, Sonnet 5.5, Fable 5.1 and later) reject a forced `tool_choice`
   (`{"type": "tool", …}`) with HTTP 400, so edit requests fail on them. Keep forcing (works on
   the default `claude-haiku-5-5`), or switch to `tool_choice: auto` and treat a reply without the
   tool call as the existing "did not call apply_maqam_commands" error? Also confirm the OpenAI
   default `gpt-4o-mini`.
4. Recent ffmpeg releases deprecate `-filter_complex_script`; if it is removed the first attempt
   fails and every video falls back to the version without subtitles. Switch to the
   `-/filter_complex <file>` form when available?
5. `spec/Maqam.leanfm` has no branch for a recorder failure before ffmpeg starts (temp-file I/O
   error); 1.12 logs `Render`, `RenderFailed`, `RecordFailed`. Also `Requirements.lean` names the
   record messages `RecordSaved`/`RecordFailed` (Recorder → App) where the protocol has
   `Saved`/`RenderFailed` and `RecordDone`/`RecordFailed` (App → Performer).
6. clockout follows only the `bpm` command, not bpm rows as they play, edits, loads or clockin.
   Follow the engine's actual tempo instead?
7. Leading relative VCF/FX rows are applied twice by the recorder (1.4). Keep (as upstream) or fix?
8. The video shows `https://github.com/rfielding/maqam`; should maqam2 show its own URL?
9. The `;` split makes an LLM prompt containing `;` lose its tail to separate commands (3.1).

## 8. Conformance tests

Unless stated otherwise the App starts with an empty timeline and next id 0. SYSTEM(ctx) is the
system prompt of 3.4 with score context ctx.

**Allowlist (3.12)** — the edit's single command, and whether it passes the check:

1. `d bayati 4444` → allowed. 2. `e minor 43 r16` → allowed. 3. `j 0 else 3 2` → allowed.
4. `i 0 bpm 140` → allowed. 5. `edit 0 d hijaz 332` → allowed. 6. `x 0 1` → allowed.
7. `sym decay 0.999 drive 2 kanun 0.5 bass 0.5` → allowed. 8. `vcf mic cut 1200` and `cut 800`
→ allowed. 9. `pingpong on`, `cab vintage`, `fx off` → allowed. 10. `create Foo 1/1 9/8 6/5 4/3`
and `delete Foo` → allowed. 11. `nam tone3000 12345 as foo` and
`nam pin https://example.com/a.nam as foo` → allowed.
12. `nam foo` → refused with
`✗ LLM returned `` `nam foo` ``, but NAM is live input state, not a score edit; import a real .nam file with `` `nam import FILENAME.nam as name` ``, then run `` `nam name` `` yourself`.
13. Each of `save`, `save x.mq`, `load x.mq`, `m`, `m2`, `q`, `z 0`, `pause`, `start`, `help`,
`ls`, `audition d rast`, `clear`, `vol 0.5`, `vol mic 0.5`, `dry 20`, `tuneto a4`,
`chatgpt: hi` → refused with
`✗ LLM returned `` `{command}` ``, but LLM edits cannot run save/load/playback/system commands; ask it for score-edit commands only`.
14. `set tempo 180` → `✗ LLM returned `` `set tempo 180` ``, which is not valid: unknown pitch 'set'; ask it to return maqam-live commands only`;
`clockin foo` likewise with `unknown pitch 'clockin'`.
15. Check-all: timeline `d bayati 4444` (id 0); commands `["e rast 4", "save"]` → the refusal
message for `save`, the timeline unchanged, nothing sent to the engine, next id still 1.
16. Rollback: timeline `d bayati 4444`; commands `["e minor 332", "edit 999 d major 332"]` →
message `{E}; restored the previous phrases, so ask for a simpler edit or try again` where E is
the `✗ …` error `commands.md` gives for `edit 999 …` on a missing id; timeline back to the one row
`d bayati 4444`, next id 1, no audio command sent.
17. Success: empty timeline, commands `["bpm 140", "d rast 4"]` → rows `0: bpm 140`,
`1: d rast 4`, message `LLM applied 2 edit command(s)`.

**Splitting and minimizing (3.11, 3.13)**

18. `"sym on sym decay 0.999 drive 2"` → `["sym on", "sym decay 0.999 drive 2"]`;
`"bpm 120; d rast 4 ;; e rast 4"` → `["bpm 120", "d rast 4", "e rast 4"]`;
`"sym decay 0.9 tanbura on"` → `["sym decay 0.9", "tanbura on"]`;
`"vcf mic cut 1 vcf bass cut 2"` → unchanged (one command, which then fails to parse or parses as
the parser decides).
19. X = 7: `["e minor 43" ×4]` → `["e minor 43 r4"]`;
`["e minor 332", "d major 332332"] ×3` → `["e minor 332", "d major 332332", "j 7 3"]`;
`["bpm 140", "e minor 332", "d major 332332", "e minor 332", "d major 332332"]` →
`["bpm 140", "e minor 332", "d major 332332", "j 8 2"]`;
`["e minor 332", "bpm 140", "e minor 332", "bpm 140"]` → unchanged.
20. X = 5: `["e minor 43 r2" ×4]` → `["e minor 43 r8"]`; `["d rast 4" ×3]` → unchanged;
`["i 0 bpm 90", "d rast 4" ×4]` → `["i 0 bpm 90", "d rast 4 r16"]` (a trailing number ≤ 20 is
the phrase's repeat, `commands.md`, so each command has repeat 4 and 4 × 4 = 16; the base keeps
the `4` because it is not an `r<digits>` token);
`["up 0", "a rast 4", "b rast 4", "a rast 4", "b rast 4"]` → `["up 0", "a rast 4", "b rast 4", "j 5 2"]`.

**Edit detection and research (3.2, 3.10)** — prompt → (edit?, research?):

21. `let's add a d rast` → (yes, no); `Please make it faster` → (yes, no); `how do i add sym?` →
(yes, no); `how do i add sym? explain` → (no, no); `what is sym` → (no, no);
`find a mesa tone and use it here` → (yes, no); `find a mesa tone` → (no, no); `turn on sym` →
(yes, no); `turn off sym` → (no, no); `  add x` → (yes, no); `can i have nam` → (no, no);
`find a metallica amp model` → (no, yes); `use a 5150 nam capture` → (yes, yes).
22. TONE3000 terms: `Metallica Mesa` → `Metallica Mesa`; `distorted bass tone` → `distorted bass`;
`clean guitar` → `clean guitar`; `Crunch` → `crunch`. Names:
`{"data":[{"id":42,"title":"  Mesa Boogie -- Mark IIC+ (Lead)! "},{"id":7,"title":"!!!"},{"id":"x"}]}`
→ (42, `Mesa Boogie -- Mark IIC+ (Lead)!`, `mesa_boogie_mark_iic_lead`), (7, `!!!`, `tone_7`).
23. enc(`a b/c~d.é`) = `a+b%2Fc~d.%C3%A9`. clean(`"  hello   world \n\n\t x  y\n  "`) =
`"hello world\nx y"`.

**Score context (3.5)**

24. Empty: `score is empty; time steps are sounding phrase repeat passes, not timeline rows`.
25. After `bpm 140`, `d bayati 43 r16`, `e rast 332`, `j 1 2`, `vcf mic cut 1200 res 0.6`,
`c hijaz 4444 r2`, `s 2`, `stop`:

```
0: bpm 140  [control row; consumes no sounding time step]
1: d bayati 43 r16  [time steps 0..15; 16 repeat pass(es); rhythm groups 43; 7 subdivisions per pass]
2: e rast 332  [time steps 16..16; 1 repeat pass(es); rhythm groups 332; 8 subdivisions per pass]
3: j 1 2  [jump row; restarts at id 1 for 2 passes; consumes no sounding time step]
4: vcf mic cut 1200 res 0.6  [control row; consumes no sounding time step]
5: c hijaz 4444 r2  [time steps 17..18; 2 repeat pass(es); rhythm groups 4444; 16 subdivisions per pass]
6: s 2  [control row; consumes no sounding time step]
7: stop  [control row; consumes no sounding time step]
```

**Requests (3.8)**

26. chatgpt question, `OPENAI_API_KEY=k`, `OPENAI_MODEL` unset, history
[(user, `what is sym?`), (assistant, `sym controls sympathetics`)], score `d bayati 4444` only,
prompt `how do i filter mic?` (no research): `POST https://api.openai.com/v1/chat/completions`,
headers `Authorization: Bearer k`, `Content-Type: application/json`,
`User-Agent: maqam-live/1.1`, body
`{"model":"gpt-4o-mini","messages":[{"role":"system","content":SYSTEM(ctx)},{"role":"user","content":"what is sym?"},{"role":"assistant","content":"sym controls sympathetics"},{"role":"user","content":"how do i filter mic?"}],"temperature":0.2,"tools":[{"type":"function","function":{"name":"find_nam_captures","description":FIND_DESC,"parameters":FIND_SCHEMA}}],"tool_choice":"auto"}`
with ctx = `0: d bayati 4444  [time steps 0..0; 1 repeat pass(es); rhythm groups 4444; 16 subdivisions per pass]`.
27. claude edit, `ANTHROPIC_API_KEY=k`, `ANTHROPIC_MODEL=m1`, empty history and score, prompt
`make it faster`: `POST https://api.anthropic.com/v1/messages`, headers `x-api-key: k`,
`anthropic-version: 2023-06-01`, body
`{"model":"m1","max_tokens":500,"system":SYSTEM("score is empty; …"),"messages":[{"role":"user","content":EP}],"tools":[{"name":"apply_maqam_commands","description":APPLY_DESC,"input_schema":APPLY_SCHEMA}],"tool_choice":{"type":"tool","name":"apply_maqam_commands"}}`
where EP = `User wants this edit:\nmake it faster\n\n` + the paragraph of 3.7. The message while
waiting is `asking claude for edits...`.
28. `ANTHROPIC_API_KEY=""` and `CLAUDE_API_KEY` unset, `claude: what is a jins?` →
`✗ environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to talk to claude`,
no request. `OPENAI_API_KEY` unset, `chatgpt: add sym` →
`✗ environment variable OPENAI_API_KEY needs to be set to ask chatgpt to edit`.
29. `claude:` → `✗ type a question after the colon, like chatgpt: how do i set a vcf filter?`.
30. HTTP 401 with body `{"error":{"message":"invalid  x-api-key"}}` →
`✗ LLM HTTP 401: invalid x-api-key; check the API key, model name, and account access, then try again`.
31. History after a successful edit returning `["d major 332", "g major 332"]` to the prompt
`make a d major turnaround` on an empty score: (user, `User wants this edit:\nmake a d major turnaround\n\n…`)
and (assistant, `Tool returned commands:\nd major 332\ng major 332\n\nApplication result:\nLLM applied 2 edit command(s)`).
After 20 question exchanges the history holds exchanges 5 … 20 (32 messages).

**Recording (section 1)**

32. Parse: `m` → 1, `m3` → 3, `M 4` → 4, `m0` → 1, `mx` → 1, `mute` → 1; `major` is not a record
command (`ma`).
33. Empty timeline, `m` → `✗ nothing to record; add a phrase first, then run m again`, no file
created, no worker. Timeline `bpm 90` only → `✗ no musical phrases to render; add a non-control phrase first, then run m again`.
34. `PATH` without ffmpeg, timeline `d rast 4`, `m` →
`✗ video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again`.
35. Lengths: timeline `d bayati 4444` (16 subdivisions), start bpm 120, sustain 1.25, `m`: one
entry, sub = 11025 samples, bs = 176400; tail = floor(44100 × 2.25) = 99225; total 275625
frames; the WAV's data size is 1 102 500 bytes and its header is
`RIFF` 1102536 `WAVE` `fmt ` 16 1 2 44100 176400 4 16 `data` 1102500. `m2` of the same: 2 entries,
352800 + 99225 frames. A timeline whose N cycles exceed 600 s, e.g. `bpm 20; d rast 4444 r20`
with `m40`, is rejected with the `recording too long` message, and nothing is written.
36. ffmpeg argv, D = `/tmp/maqam-live-0123456789abcdef`, ts = 1764201600:
`nice -n 10 ffmpeg -y -i /tmp/maqam-live-0123456789abcdef/maqam-live.wav -loop 1 -framerate 30 -i /tmp/maqam-live-0123456789abcdef/maqam-carpet.ppm -loop 1 -framerate 30 -i /tmp/maqam-live-0123456789abcdef/maqam-gosper.ppm -loop 1 -framerate 30 -i /tmp/maqam-live-0123456789abcdef/maqam-jumps.ppm -filter_complex_script /tmp/maqam-live-0123456789abcdef/maqam-filter.txt -map [v] -map 0:a -c:v libx264 -preset veryfast -threads 1 -crf 18 -pix_fmt yuv420p -movflags +faststart -c:a aac -b:a 320k -r 30 -shortest ./.maqam-1764201600.partial.mp4`.
On success the result message is `saved → ./maqam-1764201600.mp4`, `./.maqam-1764201600.partial.mp4`
no longer exists and D is gone.
37. With an `ffmpeg` on PATH that answers `-version` with success and exits 1 otherwise: two
attempts run (the second with `-filter_complex` and the plain graph); the message is
`✗ ffmpeg failed to create MP4; read /tmp/maqam-live-…/maqam-ffmpeg.log, fix the ffmpeg error shown there, then run m again`;
no `maqam-*.mp4` and no `.maqam-*.partial.mp4` exist in the current directory; D holds only
`maqam-ffmpeg.log`.
38. Ring geometry, one row `d rast 22` (groups 2, 2: 4 ticks, ticks 0 and 2 are kicks): tick centres
(791.32, 208.68), (791.32, 511.32), (488.68, 511.32), (488.68, 208.68); rounded (791, 209),
(791, 511), (489, 511), (489, 209); tick 0 is a kick: outer box drawbox `x=788:y=206:w=6:h=6`,
inner `x=790:y=208:w=3:h=3`; tick 1 outer `x=789:y=509:w=4:h=4`. Rotation angles
0.785398, 2.356194, 3.926991, 5.497787; at bpm 120 (sub_s = 0.25) the first term is
`0.785398*between(t,0.000000,0.249900)`, and with 4 terms ρ =
`((0.785398*between(t,0.000000,0.249900)+2.356194*between(t,0.250000,0.499900))+(3.926991*between(t,0.500000,0.749900)+5.497787*between(t,0.750000,0.999900)))`.
39. ASS: fmt(3725.456) = `1:02:05.45`; header line for bpm 120, sustain 1.25, N = 1, first
entry `Dialogue: 2,0:00:00.00,0:00:02.00,Line,,0,0,0,,{\1c&H00A0FF70&}   bpm:120  sus:1.2s`
(for a 16-subdivision bar at bpm 120, which lasts 4 s, t1 is `0:00:04.00`; the example shows the
format).

**Offline render (section 2)**

40. `maqam-live --render s.mq --cycles 2 --rate 48000` (no `--wav`) → the usage line of
`terminal.md` on stderr, exit 2. `--cycles 0` → exit 2. A missing session file → exit 1.
41. WAV of 2 samples 0.5, −1.0 at 48000: 66 bytes; bytes 0–3 `RIFF`, u32 at 4 = 58, u16 at 20 = 3,
u16 at 22 = 1, u32 at 24 = 48000, u32 at 28 = 192000, u16 at 32 = 4, u16 at 34 = 32, u16 at 36 = 0,
`fact` at 38, u32 at 42 = 4, u32 at 46 = 2, `data` at 50, u32 at 54 = 8, f32 at 58 = 0.5,
f32 at 62 = −1.0.
42. Running the same render twice gives identical files; the frame count is a multiple of 64 (or
600 × rate); a session whose first row is `T` (stop) gives one 64-frame block.

**MIDI clock (section 4)**

43. clockin, 0xF8 bytes arriving with intervals (µs) 20833, 20833, 20833 then 10416 × 10 (the
first byte is the reference): bpm values sent after the 2nd interval and then:
120.0019 (2nd), 137.146 (4th), 150.0042 (5th), 160.0051 (6th), 168.0059 (7th), 174.5521 (8th),
192.0086 (9th), 213.3447 (10th), 240.0154 (11th); nothing after, as the average no longer moves.
(The 3rd interval gives 120.0019 again and is not sent.)
44. clockin with a steady 0xF8 every 5000 µs gives 500 → the engine receives 400 (clamped).
45. clockout at App bpm 120: first byte 0xFA, then 0xF8 every 20 833.3 µs (60/(120×24) s) on
average; after `bpm 90`, every 27 777.8 µs; after `bpm 90.05` no change (|Δ| ≤ 0.1).
46. `clockin ` (nothing after) → `✗ usage: clockin <device>`; `clockout /nonexistent` →
`clock → /nonexistent` then `✗ clockout: cannot open /nonexistent: {reason}`.

**Command mode (section 5)**

47. Arguments `load bayati.mq -- m2` → commands `load bayati.mq`, `m2`; arguments `-- -- x --`
→ the single command `x`.
48. `maqam-live "d rast 4" -- m` with ffmpeg available: stderr `> d rast 4`, `> m`,
`◉ rendering 1×…`; stdout exactly `./maqam-{ts}.mp4`; exit 0. Without ffmpeg: stdout
`✗ video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again`;
exit 0.
