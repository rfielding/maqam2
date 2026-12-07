# Synthesis: voices, drums, the sympathetic strings, soft clipping

This document is normative. It fixes what maqam2 synthesizes for every sequencer event: which
voices exist, how each one is computed sample by sample, how voices are allocated and freed, the
shared random generator, the sympathetic-string resonator bank, the soft clip, and the order in
which all of it reaches the per-bus sums that `signal-chain.md` takes over. It also fixes what
the recorder (`services.md`) synthesizes, which differs from the live path.

**Tiers** (`README.md`). What is spawned is **exact**: the random generator and the order of its
draws, melody evolution, which voices are created in which frame with which kind, frequency,
sustain and gain, how many samples each voice lasts, the voice pool and the onset record (section
11 lists them). How the voices, the strings and the soft clip sound is **comparable**: sections 5,
7.2, 7.3 and 8 give a **reference algorithm**. Its stages, their order, its parameters, ranges
and defaults and the constants that give it its character are normative; an implementation may
realize any stage with another algorithm or numeric precision whose output is comparable to the
reference by the registry's markdown section `comparison`. Where this document says "exactly", it
speaks of the exact tier. Behavior was taken from the upstream Rust at revision 72c11f5
(`synth.rs`, `sympathetics.rs`, `analog.rs`, `audio.rs`, `record_old.rs`); where its documents
disagree with it, the code is what is specified here ("Gaps closed").

Notation: `sr` is the output sample rate in Hz. `f64` and `f32` are IEEE 754 binary64 and
binary32; the types written in the formulas are binding for the exact tier and are the
reference's elsewhere (section 11). `TAU64` is 2*pi rounded to f64 (6.283185307179586); `TAU32`
is 2*pi rounded to f32 (6.2831855); `QPI32` is pi/4 rounded to f32 (0.7853982).
`clamp(x, lo, hi)` is `min(max(x, lo), hi)`.
`trunc`, `floor` and `round` are the usual functions; `round` rounds halves away from zero.
`fract32(x) = x - trunc(x)` in f32. `fmod32(x, y)` is the exact IEEE remainder with the sign of
`x` (C `fmodf`). Lists are 0-indexed.

## 1. Instruments and how a phrase note selects them

There are six voice kinds. None is chosen by the performer: every sequencer event and milestone
spawns a fixed set of voices (section 3). There is no oud voice and no per-note instrument
selection; register comes only from the frequencies computed below.

| Kind | Name (onset `voice`, 3.4) | Role | Routing slot (section 9 step 9) | Sym partition (7.4) |
|---|---|---|---|---|
| MelodyFm | `kanun` | every note of the phrase melody and its added octaves and fifths | kanun | kanun |
| SubBass | `bass` | root bass, sub-octave ladder, turnaround leading tone | bass | bass |
| FloorTom | `kick` | pitched tom/kick on kicks and two milestones | drums | drums |
| Snare | `snare` | noise burst on snares | none (always dry) | drums |
| Crash | `crash` | noise and 10x shimmer on a phrase start | none (always dry) | drums |
| PhraseChange | `phrase-change-tom` | swept tom on a phrase change milestone | none (always dry) | none |

In prose the last kind is called the phrase-change tom.

A rhythm subdivision is a kick or a snare (`tuning.md`: the first subdivision of a group of two or
more is a kick, every other subdivision, and every group of one, is a snare). Each event carries
the melody frequency `hz` of its subdivision (`tuning.md`: `frequencies[min(degree, n-1)]`).

## 2. The random generators

Two generators of the same algorithm supply every random value: **`E`** serves only the melody
evolution of section 4 and is **exact** (it decides pitches, so every implementation draws from it
exactly as written); **`R`** serves the synthesis (snare and crash noise, voice pans) and is
**comparable**: the algorithm below is its reference, and an implementation may use any
deterministic generator with the same distributions (noise in [-1, 0], pans in [0, 0.5], see G2),
drawn in any order, because noise and pans only change how a render sounds. The algorithm, for
either generator (`E` must follow it exactly): the state is one unsigned 64-bit integer `s`.

- Initial state: `s0 = 0xDEADBEEFCAFEF00D`.
- `next()`: `s := (s * 2862933555777941757 + 3037000493) mod 2^64`; return the new `s`.
- `rand_signed()`: `u = next() >> 33` (an integer in 0 .. 2^31-1); convert `u` to f32 with
  round-to-nearest-even; divide by 2147483648.0 in f32; subtract 1.0 in f32. **Range [-1, 0]**,
  not [-1, 1): see G2. Required exactly.
- `rand_unit()`: `u = next() >> 33`; convert to f32 (round to nearest even); divide by
  4294967296.0 in f32. **Range [0, 0.5]**, not [0, 1): see "Gaps closed" G2. Required exactly.
- `rand_bool(p)`: `rand_unit() < p` (one draw), compared in f32 with `p` the f32 nearest the
  written constant.
- `rand_range(lo, hi)`: if `lo >= hi` return `lo` **without drawing**; else
  `lo + (next() mod (hi - lo))` with unsigned 64-bit arithmetic.

These functions use only integer arithmetic, one integer-to-f32 conversion, a division by a power
of two and one f32 subtraction, so `E` is reproduced exactly everywhere.

Each engine has one `E` and one `R`. The live engine's start at `s0` when the process starts and
are never reseeded (Clear and loads do not reseed them). The offline render (`--render`) sets both
to `s0` immediately before its first sample. The recorder has its own pair, set to `s0` at the
start of each recording (G1). Nothing outside the audio engine (or the recorder) draws from them.
`E` is drawn only by evolution, in the order section 4 gives; the reference draws `R` within a
frame for spawning (pans, in spawn order), then voice sampling (noise, in voice-list order).

## 3. Spawning

### 3.1 Milestones

The sequencer (`timeline.md`) reports at most one milestone per frame:

| Milestone | When (`timeline.md` decides) |
|---|---|
| PhraseStart | the first subdivision (index 0) of the first play of a phrase |
| Turnaround | the last subdivision of the last play, when the phrase that follows is a different one |
| LoopWarning | the last subdivision of the last play, when the same phrase follows (upstream name CrossPhraseWarning) |
| PhraseChange | the frame in which the bar wraps after the last play and the current entry changes, when no other milestone was set in that frame |

The bar wrap happens after the event of its frame is determined, so a PhraseChange milestone
almost never coincides with an event; its voice is spawned only together with an event (3.3), and
therefore it is heard only when a subdivision begins on the very frame the bar wraps (G10).

### 3.2 Voice parameters

Every voice has: kind; `age` (unsigned integer, starts at 0); `freq` (f64 Hz); `phase` (f64,
starts at 0.0); `sus` (f64 seconds); `gain` (f32); `pan` (f32 in [-1, 1]); `done` (boolean,
starts false). Default gains by kind: kick 0.65, snare 0.28, crash 0.42, phrase-change tom 0.50,
kanun 0.20, bass 0.50. A spawned voice uses its kind's default gain unless the table below gives
another. "Panned" means `pan := (rand_unit() - 0.5) * 1.8` computed in f32 (one draw, made when
the voice is spawned, in the listed order); otherwise `pan = 0.0`.

`snap(x, scale)`: if `scale` is empty, return `x`. Otherwise, for each scale frequency `f` in
order and each octave `k` = -2, -1, 0, 1, 2 in that order, the candidate `c = f * 2^k` (f64, the
power exact) has distance `max(c / x, x / c)` (f64 divisions; the same order as `|log2(c / x)|`,
and exact everywhere, G15); return the first candidate with the strictly smallest distance.

Inputs of a spawn: the event and its `hz`; the current sustain `S` (the `s`/`sus` setting,
0.05..10 s, default 1.25; voices keep the value they were spawned with); `scale` and `root`, the
frequency list and `root_hz` of the timeline entry that is current after the frame's tick (a jump
or control entry has an empty list and `root_hz` 293.6648, D4 on the oud lattice, as upstream's
empty phrase does; if no entry exists at all, the list is empty and `root = 0.0`);
`sub = 60 / (bpm * 2)` seconds (one subdivision, f64; the recorder uses 0.25, section 10);
`P`, the phrase duration below.

### 3.3 What is spawned

Within one frame the order is fixed: (a) if the milestone is PhraseStart and playback is not
paused, the phrase-start voices and then the sub-bass ladder; (b) if there is an event and playback
is not paused, first the milestone voices of 3.3.3 and then the event voices of 3.3.4. Paused
playback spawns nothing (the sequencer still advances, `timeline.md`).

3.3.1 Phrase-start voices (not panned), in order:

| # | kind | freq | sus | gain |
|---|---|---|---|---|
| 1 | kanun | root | S * 2.5 | 0.22 |
| 2 | kanun | root * 0.5 | S * 2.0 | 0.14 |

3.3.2 Sub-bass ladder: `P = min(total_subdivs * sub * repeat, 3.0)` (f64, left to right, with the
subdivision count and repeat count of the timeline entry that is current after the frame's tick,
the same entry that gives `scale` and `root`, 3.2, also when the bar wraps in that frame). For `(factor, gain)` in order (1.0, 0.04), (0.5,
0.10), (0.25, 0.15), (0.125, 0.11), (0.0625, 0.06), (0.03125, 0.02): `f = root * factor`; if
`f < 8.0` stop the ladder; otherwise spawn bass with freq `f`, sus `P`, that gain, pan 0.

3.3.3 Milestone voices (only with an event):

| Milestone | voices, in order |
|---|---|
| Turnaround | kick freq 35.0; then bass freq `((root * 0.5) * 3.0) / 4.0`, sus `sub * 0.5`, gain 0.45 |
| LoopWarning | kick freq 60.0 |
| PhraseStart | crash freq 400.0 |
| PhraseChange | phrase-change tom freq 60.0 |
| none | nothing |

3.3.4 Event voices:

Kick event `hz`, in order: kick freq 40.0 (pan 0); kanun freq `hz`, sus `S`, panned; kanun freq
`snap(root / 8.0, scale)`, sus `S * 0.85`, gain 0.1, panned; kanun freq `snap(root / 4.0, scale)`,
sus `S * 0.20`, gain 0.1, panned; bass freq `root * 0.5`, sus `sub * 0.95`, gain 0.15, pan 0.

Snare event `hz`, in order: snare (freq 0.0: it has no pitch), panned; kanun freq `hz`, sus `S`,
panned; kanun freq `snap(hz * 1.5, scale)`, sus `S * 0.50`, gain 0.06, panned.

Drum voices ignore `sus`. A voice spawned in a frame is sampled in that same frame at `age` 0.

All of section 3 is exact: frequencies, sustains and gains are computed in the written types and
order (f64 for `freq` and `sus`), and pans are the f32 operations on R's values given in 3.2.

### 3.4 The onset record (`--render … --onsets <path>`)

The onset record is the exact-tier trace of what this section spawns during an offline render
(the flag: `terminal.md` 1.1; how renders are compared: the registry's markdown section
`comparison`). **Every voice created by 3.3** writes one line: the phrase-start voices (3.3.1),
each voice of the sub-bass ladder (3.3.2), the milestone voices (3.3.3) and the event voices
(3.3.4), drum hits included (kick, snare, crash, phrase-change tom: one line per voice). Lines
follow spawn order: frames ascending, and within a frame the order of 3.3. Only frames the render
writes to its WAV count. A voice that is not created because the pool is full (section 6) writes
no line. Nothing else writes a line: not the
sympathetic strings or their modes, not the effects, the live input, NAM, a control row or an
evolution.

Each line is one JSON object followed by `\n`, the keys in this order, no spaces, every value a
JSON string:

```
{"frame":"<frame>","voice":"<voice>","bus":"<bus>","freq_hz":"<freq>"}
```

- `frame`: the index of the frame in which the voice is spawned (and sampled at age 0), counted
  from 0 at the render's first frame, in decimal without leading zeros.
- `voice`: the kind's name from the table of section 1: `kanun`, `bass`, `kick`, `snare`, `crash`
  or `phrase-change-tom`.
- `bus`: the accumulator the voice is added to in that frame (section 9 step 9): `bass`, `kanun`
  or `drums` when `vcf all` is off and the VCF of the voice's routing slot is on, otherwise `dry`.
  Snare, crash and phrase-change tom are always `dry`. (`sym` never appears: the sym bus carries
  only the strings, which spawn nothing.)
- `freq_hz`: the voice's `freq` (3.2) with exactly six decimals, rounded from its exact binary
  value, ties to even (`{:.6}` of `terminal.md` 0): `0.000000` for a snare.

Two implementations' records of one session, cycle count and rate are equal: frame, voice and bus
exactly, `freq_hz` to 1e-6 relative.

## 4. Melody evolution (the only consumer of E)

After every completed play of a phrase (each bar wrap, `timeline.md`), the live engine evolves
that phrase's bar (never the audition row's, `tuning.md` 7); the recorder does the same after each rendered play. A bar has `groups` (the
rhythm group sizes), `frequencies` (n_freq values), `group_degrees` (n = len(groups) + 1
waypoints), and from them `degrees` and the events. The build of a phrase (`tuning.md`) uses the
same two helpers:

- `zigzag(n_groups, peak)`: `peak := min(peak, 4)`. If `n_groups = 0` return `[0]`. Otherwise
  `w` = n_groups + 1 zeros; for i = 1 .. n_groups-1: `w[i] = peak` for odd i, `max(peak div 2, 1)`
  for even i; if `n_groups = 1`, `w[1] = peak`; finally `w[n_groups] = 0`.
- `expand(w, groups)`: for each group index gi with size g: `from = w[gi]` (0 if absent),
  `to = w[gi+1]` (`from` if absent); emit `from`; for s = 1 .. g-1 emit
  `min(round(from + (s/g) * (to - from)), 7)` computed in f64. (Degrees are capped at 7 even for
  longer scales; the event lookup caps again at n_freq - 1.)

Section 4 is exact: it decides which degrees, and so which pitches, the next play has. `r` is
compared in f32 with the f32 nearest each written constant (0.08, 0.20).

`evolve(bar)`, in order, with draws from `E` exactly where written (`rand_unit`, `rand_range` and
`rand_bool` below are `E`'s):

1. If `n < 2` or `n_freq = 0`, stop (no draws).
2. `mid = max(n_freq div 2, 1)`. `r = rand_unit()`.
3. If `r < 0.08`: `peak = rand_range(max(mid - 1, 0), min(mid + 2, n_freq - 1))`;
   `group_degrees = zigzag(len(groups), peak)`.
   Else if `r < 0.20`: for i = 1 .. n-2, if `group_degrees[i] > 0` it becomes
   `min(group_degrees[i] + 1, n_freq - 1)` (no draws).
   Else: for i = 1 .. n-2, if `group_degrees[i] > 0` (no draw otherwise) and `rand_bool(0.15)`:
   `shift = +1 if rand_bool(0.5) else -1`; `group_degrees[i] = max(1, min(group_degrees[i] + shift,
   n_freq - 1))`.
4. `group_degrees[0] = 0`; `group_degrees[n-1] = 0`.
5. If `n >= 3` (no draw otherwise) and `rand_bool(0.50)`: `group_degrees[n-2] = mid`.
6. `degrees = expand(group_degrees, groups)`; recompute the events (`tuning.md`).

Evolution rewrites the bar in place; the lengths of `group_degrees`, `degrees` and the events never
change, so it needs no allocation.

## 5. Voices, sample by sample

The waveforms and envelopes of this section are the reference algorithm (comparable): their
shapes, frequencies, harmonic weights, sweep and decay rates, envelope times and gains are
normative, the f64/f32 arithmetic is the reference's. A voice's lifetime is exact: `dt`, `t` and
every `fin` comparison are computed in f64 exactly as written, because they fix how many samples
the voice lasts and so how many noise draws a snare or crash makes.

5.1 Common steps. For one sample of a voice:

1. `dt = 1.0 / sr` (f64); `t = age * dt` (f64; `age` converted exactly; never `age / sr`).
2. Compute `osc` (f32), `amp` (f32) and `fin` (boolean) by kind (5.2-5.7).
3. `age := age + 1`; if `fin`, `done := true` (this sample is still output).
4. `out = clamp(((osc * amp) * gain) * 1.0, -1.0, 1.0)` in f32 (the factor 1.0 is the
   unused upstream release gain, G4; it does not change the value). The clamp is required in
   every implementation.

A voice is therefore sampled for ages 0, 1, ..., k, where k is the first age with `k * dt > T_end`,
and is removed at the end of the frame in which it produced that last sample.

The waveform override `wave` (section 9 step 9) is one of none, sin, tri, squ, saw. `W(phase)`
with an override: `p = phase - floor(phase)` (f64); sin: `f32(sin(p * TAU64))`; tri:
`f32(1.0 - 4.0 * |p - 0.5|)`; squ: `1.0` if `p < 0.5` else `-1.0`; saw: `f32(2.0 * p - 1.0)`.
Without an override, `W(phase) = f32(sin(phase * TAU64))` (no floor) except for the kanun (5.6).

5.2 Kick (FloorTom). `f = freq * (1.0 + 1.8 * exp(-t * 12.0))` (f64); `phase := phase + f * dt`;
`osc = W(phase)`; `amp = f32(exp(-t * 7.0))`; `fin = t > 0.55`. Override: the drums slot.

5.3 Phrase-change tom. `f = freq * 3.0 * (1.0 + 1.5 * exp(-t * 20.0))` (f64, left to right);
`phase := phase + f * dt`; `osc = W(phase)` (never overridden); `amp = f32(exp(-t * 14.0))`;
`fin = t > 0.25`.

5.4 Snare. `osc = rand_signed()` (one draw per sample per snare voice); `amp = f32(exp(-t *
28.0))`; `fin = t > 0.14`. Phase unused.

5.5 Crash. `phase := phase + (freq * 10.0) * dt`; `shimmer = f32(sin(phase * TAU64))`;
`noise = rand_signed()` (one draw); `osc = noise * 0.7 + shimmer * 0.3` (f32);
`amp = f32(t / 0.004)` if `t < 0.004`, else `f32(exp(-t * 5.0))`; `fin = t > 0.80`.

5.6 Kanun (MelodyFm). `phase := phase + freq * dt`; `p = phase * TAU64`.
With an override (the kanun slot): `osc = W(phase)` (a pure sine for the default wave sin).
Without: `osc = f32((sin(p) + sin(2.0 * p) * 0.25) + sin(3.0 * p) * 0.10) / 1.35`, the sum in f64,
then the division in f32. Envelope, the first matching branch, computed in f64 and converted
to f32:

| condition | amp |
|---|---|
| `t < 0.015` | `t / 0.015` |
| `t < 0.20` | `1.0 - ((t - 0.015) / 0.185) * 0.5` |
| `t < sus` | `0.50` |
| `t < sus + 0.5` | `max(0.5 * (1.0 - (t - sus) / 0.5), 0.0)` |
| otherwise | `0.0` |

`fin = t > sus + 0.55`. (With `sus < 0.20` the first two branches still run to 0.20 s; the third
never matches and the release runs from 0.20 s to `sus + 0.5`, starting below 0.5.)

5.7 Bass (SubBass). `phase := phase + freq * dt`; `osc = W(phase)` (override: the bass slot).
Envelope, first matching branch, f64 then f32:

| condition | amp |
|---|---|
| `t < 0.10` | `t / 0.10` |
| `t < sus` | `1.0` |
| `t < sus + 0.20` | `max(1.0 - (t - sus) / 0.20, 0.0)` |
| otherwise | `0.0` |

`fin = t > sus + 0.25`.

5.8 Durations (`T_end`): kick 0.55 s, phrase-change tom 0.25 s, snare 0.14 s, crash 0.80 s, kanun
`sus + 0.55`, bass `sus + 0.25`. A kanun voice reaches at most 10 * 2.5 + 0.55 = 25.55 s.

5.9 Pan. After a voice's sample `out`: `a = (pan + 1.0) * QPI32`, `l = out * cos32(a)`,
`r = out * sin32(a)`, all f32. Pan 0 gives `cos32(QPI32) = sin32(QPI32) = 0.70710677`
(bits 0x3F3504F3). For the sympathetic excitation the voice's mono value is `(l + r) * 0.5` (f32).

## 6. The voice pool

All voices live in one pool preallocated before the audio starts, with capacity
**1024** voices (G3). The pool is an ordered list: a spawned voice is appended after all live
voices; removing finished voices keeps the others in their order. Voices are sampled and summed in
list order, which fixes the order of noise draws (exact); the reference also sums them in that
order.

- Allocation: spawning appends; nothing is allocated or freed on the audio path.
- Full pool: a voice that does not fit is not created. Its pan draw (if it is panned) is still
  made, so R stays in step with an unbounded list. No voice is stolen. (A dense session at bpm 400
  with sustain 10 holds a few hundred voices, so the bound is not reached in practice.)
- Freeing: at the end of every frame the voices with `done` are removed.
- Clear (`timeline.md`) empties the pool. Nothing else ends a voice early.

## 7. The sympathetic strings

The sympathetic strings ("sym", aliases tanbura, tambura, sympathetics) are a bank of four
partitions, each a resonator bank of its own: **mic**, **kanun**, **bass**, **drums**. All four
are tuned identically; each has its own excitation, decay, gain and state. The bank's output is
`mic + kanun + bass + drums` (f32, in that order), one mono sample per frame.

The settings, ranges, defaults and commands (7.1), when the bank retunes (7.2 "When") and what
excites each partition (7.4) are normative behavior. The rest of 7.2 and 7.3 is the reference
algorithm (comparable): its character is the 320..640 Hz fold, the partial table, the 4500 Hz
limit, the 8-cent merge, the drift (rates 0.08..0.32 Hz, depth 1.7 cents), the decay law, the
excitation detector and the output stage; the bounds (at most 64 targeted modes, capacity 256 per
partition, no allocation on retune) are required of every implementation. The f32 arithmetic is
the reference's.

### 7.1 Settings and defaults

- Master enable: off at start and after the session reset (`timeline.md`, ResetSessionState).
  `sym` / `sym on` turns it on, `sym off` off (a line without a partition name).
- Per partition: `enabled` true; `amount` (send level 0..512): mic 1.0, kanun 0.0, bass 0.0,
  drums 0.0; `decay` 0.999 (retention per millisecond, clamped to 0.9..0.99999); `gain` (input
  drive, alias drive) 2.0, clamped to 0..512.
- Bank: `targets` (the scale of the current entry, f64 list), `interval` 1.0 (ratio 1/4..4),
  `harmony` none (at most 8 components `(ratio 1/4..4, weight 0..512)`).
- A sym command without a partition applies decay, gain and amount to all four partitions and
  its on/off to the master enable; with a partition, to that partition only (on/off sets that
  partition's `enabled`). `mic|kanun|bass|drums <n>` set that partition's amount. On one line
  `amount` is applied first and the per-partition sends after it, whatever their written order
  (`sym amount 2 mic 0.5` leaves mic at 0.5 and kanun, bass and drums at 2). `interval`/`up`
  /`down` set `interval` (down: 1/ratio) and clear `harmony`; `harmony` sets `harmony`; when one
  line has both, interval is applied first. Either retunes the bank (7.2). (Syntax: `commands.md`.)
- The session reset replaces the bank with a new one in this default state (no modes). Clear does
  not touch the strings.

### 7.2 Tuning

**When.** At every frame, after the tick and its control are applied, if the id of the entry at
the current timeline position differs from the id the bank was last tuned for, the bank stores
that entry's frequency list as `targets` (empty for a control or jump entry) and retunes; it then
remembers the id. Editing a phrase in place (same id) does not retune (G8). An empty timeline
leaves the tuning as it is. Retuning also happens on every interval or harmony change.

**Weighted list.** Without harmony: `x_i = targets_i * interval` (f64); the list is every `x_i`
with weight 1.0, followed, when `x` is not empty, by `(x_0 * 4.0) / 3.0` and `(x_0 * 3.0) / 2.0`
with weight 1.0 (the taraf's fourth and fifth). With harmony: `W = max(sum of max(w_j, 0), 1.0)`
(f32); for each target (outer loop) and each component (inner loop, in written order) the pair
`(targets_i * ratio_j, max(w_j, 0) / W)`. No fourth and fifth are added.

**Partials.** Start with an empty candidate list (capacity 576, G6). For each `(frequency, weight)`
in order: `w = max(weight, 0)`; skip if `w <= 1.1920929e-7` (f32 epsilon), if the frequency is not
finite, if it is not greater than 0, or if `f32(frequency)` is infinite or 0 (a finite f64 beyond
binary32's range or below its smallest subnormal, which would never fold) (G6).
`h = f32(frequency)`; while `h >= 320` halve it;
then while `h < 320` double it (so 320 <= h < 640). For `(k, c)` in order (1, 1.00), (2, 0.92),
(3, 0.78), (4, 0.66), (5, 0.56), (6, 0.46), (8, 0.38), (10, 0.30), (12, 0.24): `q = h * k` (f32);
skip if `q > 4500`; `c' = c * w` (f32); if some candidate `(f, a)` has
`1200 * |log2_32(q / f)| < 8` (f32), the first such one in list order gets `a := a + c'`;
otherwise append `(q, c')`. Candidates are pairwise at least 8 cents apart within 320..4500 Hz,
so there are at most 573 of them. Sort the candidates by frequency ascending (stable; IEEE total
order) and keep the first **64**.

**Modes.** Each partition holds an ordered list of modes `{freq f32, coupling f32, targeted,
mphase f32, mrate f32, y1 f32, y2 f32}` with capacity **256** (G5). Mark every mode untargeted.
Then for each kept candidate `(q, a)` in ascending order: if some mode has
`1200 * |log2_32(q / mode.freq)| < 8`, the first such one (in list order, comparing with its
current `freq`, which an earlier candidate may just have set) gets `freq := q`, `coupling := a`,
`targeted := true` and keeps `y1`, `y2`, `mphase`, `mrate`. Otherwise a new mode is appended with
`freq = q`, `coupling = a`, `targeted = true`, `mphase = fract32(q * 0.071) * TAU32`,
`mrate = 0.08 + fract32(q * 0.013) * 0.24`, `y1 = y2 = 0`. If the list is full, first remove the
untargeted mode with the smallest `max(|y1|, |y2|)` (the first such on ties); one always exists,
since at most 64 modes are targeted. Retuning never allocates.

Strings that are no longer targeted keep ringing and decay; they are dropped once silent (7.3).

### 7.3 One sample of one partition

Input `x` (f32) is the partition's excitation (7.4). The reference computes in f32 in this order;
the state starts `env = 0`, `prev_env = 0`, `floor = 0.002`, `gate = 0`, `prev_in = 0`:

1. `d = tanh32(x * gain)`; `m = |d|`.
2. `env := env + (m - env) * 0.0025`.
3. `onset = max(env - prev_env, 0)`; `prev_env := env`.
4. If `env < floor * 2.0`: `floor := floor + (env - floor) * 0.0002`. Then
   `floor := clamp(floor, 0.00005, 0.05)`.
5. `thr = max(floor * 3.5, 0.0015)`; `want = 1.0` if `env > thr` else `0.0`;
   `rate = 0.01` if `want > gate` else `0.0008`; `gate := gate + (want - gate) * rate`.
6. `edge = d - prev_in`; `prev_in := d`.
7. `sus_x = (d * 0.72 + edge * 3.5) * gate`; `strike = onset * 300.0`.
8. If the partition has no modes, output 0.0 (steps 1-7 still update the state).
9. `sum = 0`. For each mode in list order:
   - `mphase := fmod32(mphase + (TAU32 * mrate) / sr32, TAU32)`, `sr32 = f32(sr)`;
   - `drift = sin32(mphase) * 1.7`; `fs = freq * pow32(2.0, drift / 1200.0)`;
   - `fd = sqrt32(max(fs / 440.0, 0.5))`; `rad = pow32(decay, fd / (sr32 * 0.001))`;
   - `coef = (2.0 * rad) * cos32((TAU32 * fs) / sr32)`;
   - `drive = (sus_x * (1.0 - rad) + strike * 0.003)` if targeted, else `0`;
   - `y = ((coef * y1) - ((rad * rad) * y2)) + (drive * coupling)`;
   - `y2 := y1`; `y1 := clamp(y, -4.0, 4.0)`; `sum := sum + y1 * coupling`.
10. `raw = (sum / 8.0) * 0.65`; output `tanh32(raw + tanh32(raw * 3.0) * 0.22)`.
11. Remove every mode that is untargeted and has `max(|y1|, |y2|) <= 0.00001`, keeping the
    others in order.

A partition "has energy" when some mode has `max(|y1|, |y2|) > 0.00001`.

Each mode is a two-pole resonator at `fs` with pole radius `rad`; `decay` is retention per
millisecond, and higher strings damp faster (`fd` grows as the square root of frequency above
220 Hz). The bank divides by the fixed 8, not by the number of modes, so adding strings never turns
down what already rings.

### 7.4 Excitation

Per frame, from the voices of that frame (section 9) and the live input:

| Partition | Excitation source |
|---|---|
| mic | the live input after NAM and the cabinet (`signal-chain.md`), 0 when there is none |
| kanun | the sum of the mono values (5.9) of the kanun voices, in list order |
| bass | the sum of the mono values of the bass voices |
| drums | the sum of the mono values of the kick, snare and crash voices (not the phrase-change tom) |

`x = source * amount` if the master enable and the partition's `enabled` are both on, else
`x = 0.0`. The bank runs every frame that is not silenced (9, step 8), on or off: switching sym off
closes the bridge but strings already ringing decay into the output. By default only the mic
partition is excited (the other amounts are 0), so voices excite the strings only after for
example `sym kanun 1`.

## 8. Soft clipping

`soft_clip(x)`: `d = x * 0.85`; `y = d + 0.2 * ((d * d) * d)`; return `tanh32(y)`. The curve is
normative; the reference computes it in f32, and an implementation may evaluate it with any
precision or approximation of `tanh` that stays comparable and bounded by 1 in magnitude.
It is odd, about 0.85x for quiet signals, and strictly inside (-1, 1) for finite x (1.0 once
tanh32 rounds to 1). The live path applies it to each channel of the master mix after the
effects and `vol` (`signal-chain.md`); the recorder applies it after its effects. Nothing else in
the synthesis uses it; the sympathetic strings have their own tanh stages (7.3).

## 9. The per-frame order (live engine and offline render)

One frame (one sample per channel) of the audio engine, in this order (the order is normative;
steps 1, 2, 4 and 5, when step 3 retunes, and the routing of step 9 are exact):

1. Sequencer tick (`timeline.md`): may evolve a bar (section 4) and returns an optional event, an
   optional milestone and an optional control.
2. Apply the control, if any (bpm, sustain, sym settings, ...).
3. Retune the strings if the current entry changed (7.2).
4. PhraseStart and not paused: phrase-start voices and the sub-bass ladder (3.3.1, 3.3.2).
5. Event and not paused: milestone voices, then event voices (3.3.3, 3.3.4); then the VCF and
   effect tick automation (`signal-chain.md`).
6. Read the live input frame and pass it through NAM and the cabinet (`signal-chain.md`): `mic_in`.
7. (Voices that finished in an earlier frame were removed at its end, section 6.)
8. Quiet frame (`signal-chain.md` 4.6 owns the rule; its wording): after the live input stage, a
   frame is **quiet** when all of these hold: there is no input device, no voice is sounding (the
   pool is empty after this frame's spawning), the effects chain is not active (active:
   flanger, chorus, reverb or ping-pong on; the cabinet does not count), `sym` is off, the
   sympathetic strings have no energy (7.3), the all VCF and the mic VCF are off, and NAM is not
   active. On a quiet frame all six filters are reset, every output channel is 0, and steps 9 to
   11 are skipped (the sympathetic strings do not run). The decision is made for every frame,
   never once per block.
9. Voices, in list order. For each voice: its override `wave` is the waveform of its slot (kick:
   drums, kanun: kanun, bass: bass; the others never) when `vcf all` is off and that slot's VCF
   is on and its wave is not `mic`; otherwise none. Compute `out` (5), then `l`, `r` and mono (5.9).
   Add mono to its partition's excitation sum (7.4). Add `(l, r)` to exactly one accumulator:
   the slot's bus accumulator (bass, kanun or drums) when `vcf all` is off and that slot's VCF is
   on; otherwise the dry accumulator. Snare, crash and phrase-change tom always go to dry.
   Accumulators start at 0.0 every frame; the reference sums them in f32 in list order.
10. Sympathetic bank: if sym is on, the four partitions get `(mic_in, kanun sum, bass sum, drums
    sum)` scaled as in 7.4; if off, all four get 0.0. Output `sym` (mono, f32).
11. Hand-off to `signal-chain.md`: the stereo accumulators `dry`, `bass`, `kanun`, `drums`, the
    mono `sym` and `mic_in`. Signal-chain adds `mic_in` and `sym` to its buses (sym to the dry
    accumulator after the voices and the live input, or to the sym bus when `vcf sym` is on),
    then filters, scales, mixes, applies the effects, `vol`, the soft clip (8) and the dry mix.
12. End of frame: remove finished voices.

The engine's output does not depend on the device block size: commands from the app are taken
only between blocks, and every step above runs per frame. An implementation may compute a slowly
varying quantity of the comparable tier (for example the resonators' drift and coefficients) at a
control rate instead of every frame, when the result stays comparable and the control grid is
counted in frames from the engine's start, never per device block (G7). The offline render runs
the same engine with no live input stream (`mic_in` = 0.0 every frame), R set to `s0` first,
commands only from the loaded session, and writes `(left + right) * 0.5` of each output frame;
its length follows from the frames of n cycles as `timeline.md` 6 defines them, by the stop rule
of `services.md` 2.3 (`signal-chain.md` 6.5), and with `--onsets` it also writes the onset record
(3.4).

The engine publishes no meter of the voices or buses; the input and NAM level meters are
`signal-chain.md`'s.

## 10. The recorder

The recorder (`m`, `services.md`) does not reuse the live path. It renders the timeline offline
at a fixed **44100 Hz** with its own copy of the phrases, its own pool (same rules as section 6)
and its own R (set to `s0` at the start of each recording). It synthesizes as follows; its frame
counts, spawns and draws are exact, its samples comparable (section 11).

1. It expands one cycle of the timeline (`services.md`): controls change bpm, sustain, VCF and
   effects for the entries after them; sym, NAM, vol, bus vol and dry controls are ignored; a stop
   ends the cycle. Each playing entry is repeated `repeat` times (each repeat a "play").
2. For each play, in order, with that entry's bpm and sustain: `sub_samples = 44100 * 60 /
   (bpm * 2)` (f64), `bar = max(round(sub_samples * total_subdivs), 1)` frames.
   - On the first play of an occurrence, before its first frame: the phrase-start voices and the
     sub-bass ladder (3.3.1, 3.3.2), with `P = min(total_subdivs * (60 / (bpm * 2)) * repeat, 3.0)`.
   - Each frame `i` of the play: `curr = min(floor(i / sub_samples), total_subdivs - 1)`; when
     `curr` differs from the previous frame's, the subdivision's event fires with milestone
     PhraseStart (first play and `curr = 0`), else Turnaround or LoopWarning (last play and last
     subdivision: Turnaround when the next play in the expanded sequence is a different phrase,
     LoopWarning otherwise, including at the very end), else none. There is **no PhraseChange**
     and no pause. Spawning uses `sub = 0.25` s regardless of bpm (so the kick's root bass lasts
     0.2375 s and the turnaround leading tone 0.125 s), the entry's sustain, and that phrase's
     scale and root. Then the VCF and effect tick automation.
   - Remove finished voices. If the pool is then empty: reset the VCF filters; output the effects
     run on (0, 0), soft-clipped, through `vcf all` when on, clamped, if any effect is on; else
     (0, 0). Otherwise sample the voices as in section 9 step 9 (no excitation sums, no strings,
     no live input), and mix: dry plus each enabled bus's VCF output **without bus vol**, then the
     effects, the soft clip (8), then `vcf all` when on, clamped to [-1, 1]. No `vol`.
   - After the play's last frame, evolve the bar (section 4).
3. Tail: with the last occurrence's VCF and effects, spawn the phrase-start voices of the first
   entry (its root, its sustain `S1`) and the sub-bass ladder with `P = min(S1, 2.0)`; then render
   `trunc(44100 * (S_last + 1.0))` frames, `S_last` the sustain of the last occurrence of the cycle,
   removing finished voices before each frame, as above.
4. Peak-normalize: `peak` = the largest |sample| of both channels; `g = 0.9 / peak` if
   `peak > 0.001`, else 1.0; each sample becomes the 16-bit integer `clamp(s * g * 32767.0,
   -32768.0, 32767.0)` truncated toward zero; stereo 16-bit PCM WAV at 44100 Hz.

## 11. Tiers, precision and determinism

**Exact** (every implementation agrees exactly; conformance compares exactly):
- `E`: its state, every value it returns and the order of its draws (sections 2 and 4); `R` is
  comparable (section 2);
- melody evolution, `zigzag`, `expand` (section 4) and `snap` (3.2);
- spawning (section 3): which voices are created, in which frame and order, with which kind,
  `freq`, `sus` and `gain` (the pan is comparable: it comes from `R`);
- each voice's lifetime in samples (section 5: `dt`, `t`, the `fin` comparisons) and the pool
  (section 6): its capacity, its order, which voices exist;
- the routing of each voice to an accumulator (section 9 step 9; the quiet rule of step 8 is
  normative, but whether the strings still have energy depends on comparable values);
- the onset record (3.4), and the recorder's frame counts, spawns and draws (section 10).

These use integer arithmetic, IEEE basic operations (+, -, *, /, comparisons, conversions) and
`round`, `floor`, `trunc`, and no transcendental function, so each is computed exactly as written,
in the stated types and order, without contracting these few expressions (no fused multiply-add
in them), and agrees everywhere.

**Comparable** (everything else: every sample value): the voices' waveforms and envelopes, the
pan law, the sympathetic strings, the soft clip, the recorder's samples. The formulas are the
reference algorithm. An implementation may realize any stage with other numeric types (f32
throughout, f64 throughout, mixed), another order of operations, fused multiply-add, SIMD,
approximations of `sin`, `cos`, `exp`, `pow`, `tanh`, `log2`, a control rate for slowly varying
quantities (section 9), or another algorithm with the same character, when its output is
comparable to the reference by the registry's markdown section `comparison`. Performance comes
first: where the reference would miss the audio deadline in some language, the implementation
substitutes a cheaper comparable algorithm (`signal-chain.md` 6.6) and records it in its
`Implementation.lean`.

**Determinism within one implementation**: the same session, rate and cycle count give the same
samples on every run (no unseeded randomness, no order that depends on thread timing, no
uninitialized state), and the samples do not depend on the device or render block size.

**Safety** (every implementation): each voice's output is clamped to [-1, 1] (5.1); the strings'
resonator state is bounded (the reference clamps each mode to [-4, 4], 7.3) and their output
passes a bounded stage (`tanh` in the reference); the soft clip is bounded by 1; nothing on the
audio path allocates, frees or blocks (sections 6 and 7.2). An implementation may flush
subnormals to zero (FTZ/DAZ) anywhere in this document.

**How the test values were computed** (a note, not a requirement): the reference in the written
types, every operation rounded in the written order without contraction, correctly rounded `sin`,
`cos`, `exp`, `log2`, `pow` and `tanh`, subnormals kept.

## 12. Gaps closed

- **G1 Seeding.** Upstream has one process-wide generator shared by the audio thread and the
  recorder thread, so neither is reproducible. Here: the live engine's R starts at `s0`; the
  offline render resets it to `s0`; the recorder has its own R reset to `s0` per recording. The
  same holds for E. Separating E (evolution, exact) from R (noise and pans, comparable) is a
  decision of this specification: upstream evolution shared R with the noise, which would tie the
  exact pitches to every implementation's noise.
- **G2 `rand_unit` range.** Upstream divides a 31-bit value by 2^32, so `rand_unit` lies in
  [0, 0.5], and `rand_signed` divides it by 2^31 and subtracts 1, so it lies in [-1, 0]. Kept
  exactly, with its consequences: snare and crash noise is one-sided (all samples at or below 0,
  a DC offset of about -0.5 times the envelope); pans lie in [-0.9, 0.0] (panned voices are center
  or left, never right); `rand_bool(0.5)` is almost always true; in evolution the zigzag branch has
  probability 0.16, the raise branch 0.24, a waypoint moves with probability 0.30 and nearly always
  up, and the penultimate waypoint is nearly always reset to `mid`. (Open question Q2.)
- **G3 Pool.** Upstream grows an unbounded list in the callback. Here: 1024 preallocated, new
  voices dropped when full, pan draws kept, no stealing.
- **G4 Release.** Upstream has a per-voice forced release (`release_frames`, 441-sample fade) that
  nothing ever sets. Not specified; voices end only by their envelopes or Clear.
- **G5 Mode capacity.** Upstream lets untargeted, still-ringing modes accumulate without bound
  (at decay 0.99999 a mode rings for about 20 minutes). Here: 256 modes per partition, the
  quietest untargeted mode replaced when full.
- **G6 Targets.** Non-finite and non-positive target frequencies are skipped (upstream loops
  forever on infinity). The candidate list's bound, 573, follows from the 8-cent merge.
- **G7 Per-frame decisions.** The earlier Zig port computed the resonator coefficients and the
  silence decision once per device block. The quiet decision is made for every frame (a voice
  starting inside a block is never silenced); slowly varying coefficients may be computed at a
  control rate counted in frames from the engine's start, when the output stays comparable and
  does not depend on the block size (section 9).
- **G8 Retune triggers.** Retuning follows the current entry's id, including a one-frame retune to
  an empty list when the position rests on a control or jump entry, and not an in-place phrase
  edit. Kept as upstream.
- **G9 Silence.** The quiet-frame condition (section 9 step 8, worded and owned by
  `signal-chain.md` 4.6) is required: it decides whether the strings and filters advance. This
  document used to state it differently (any effect on, the cabinet included; "no live input
  stream"); `signal-chain.md`'s wording wins.
- **G10 PhraseChange.** Its voice spawns only with an event in the same frame, which is rare; kept.
- **G11 Arithmetic.** Upstream leaves libm, contraction and subnormals to the platform, so its
  samples differ between machines. Here the exact items of section 11 are computed as written and
  agree everywhere; every sample value is comparable to the reference and deterministic within one
  implementation. No implementation is required to reproduce another's samples bit for bit.
- **G12 Recorder.** Section 10 is the whole recorder synthesis, including its omissions.
- **G13 Documents.** README says the default sym tuning behaves like `sym harmony root 1.0`; the
  code adds the fourth and fifth of the first target without harmony and not with it (7.2). Code
  wins. The routing comment in upstream (`Turnaround` = "half-vol kick", `CrossPhraseWarning` =
  "rimshot") is swapped relative to its code; section 3.3.3 follows the code. Snare and crash are
  not on the drums bus: `vcf drums` and `vol drums` reach only the kick.
- **G14 Evolution with one note.** `max(1, min(x, n_freq - 1))` replaces upstream's clamp, which
  panics when `n_freq = 1`; identical for two notes or more.
- **G15 `snap` distance.** Upstream compares `|log2(c / x)|`, whose last bit depends on the
  platform's `log2`. Here `max(c / x, x / c)` is compared (3.2): the same order, computed with
  IEEE divisions only, so the snapped pitch, an exact-tier result, agrees everywhere.
- **G16 Root of a non-phrase entry.** Upstream gives jump and control entries an empty phrase
  whose root is D4 (293.6648 Hz) with no scale; the specification said only that such an entry has
  no scale. Now stated in 3.2: `root_hz` 293.6648, the scale empty.

## 13. Conformance tests

Unless stated, `sr = 48000`, R freshly set to `s0`, the voice sampled alone from age 0, values are
`out` before panning.

**Which checks are exact.** The generator algorithm's values (tests 1 to 3, exact for `E`; for `R`
they check the reference), every sample count ("exactly N samples", "N samples"), `snap` (18), the spawn lists except their pans (19 to
21), evolution (30, 31), the pool (33), the recorder's frame counts and gain (34), determinism
(35) and the onset record (36) are exact: printed decimals are met to the printed digits.
**Every other value checks the reference algorithm**: an implementation that follows the
reference meets it within 1e-4 (relative for a frequency in Hz); one that realizes a stage
differently replaces those checks with the comparison criteria of the registry's markdown section
`comparison` and says so in its `Implementation.lean`.

1. **R.** `next()` x3 from `s0`: 0xC28F90157BF12006, 0x5AD7617F2675B91B, 0xF75572E9262F72DC.
2. **rand_signed** x5 from `s0`: -0.239997, -0.645151, -0.033852, -0.617785, -0.354011.
3. **rand_unit** x5 from `s0`: 0.380002, 0.177424, 0.483074, 0.191108, 0.322995; the largest of the
   first 10^6 values is 0.49999994 and none exceeds 0.5.
4. **Kick 40 Hz.** out[0..4] = 0.009529, 0.019052, 0.028566, 0.038070, 0.047562; out[48] = 0.423480;
   out[480] = 0.294389; out[4800] = 0.303453; out[9600] = 0.042448; out[24000] = -0.001637;
   exactly 26402 samples (ages 0..26401).
5. **Kick at 44100 Hz** (recorder rate): out[0..4] = 0.010372, 0.020736, 0.031090, 0.041430,
   0.051755; out[100] = 0.639532; exactly 24257 samples.
6. **Turnaround kick 35 Hz:** out[0] = 0.008338, out[48] = 0.378270, out[480] = -0.203017,
   out[4800] = 0.283160; 26402 samples. **LoopWarning kick 60 Hz:** out[0] = 0.014293,
   out[48] = 0.567262, out[4800] = 0.311624.
7. **Kick waveform override** (drums slot on): tri out[0] = -0.643933, out[4800] = -0.071471;
   squ out[0] = 0.650000, out[1] = 0.649905, out[4800] = 0.322780; saw out[0] = -0.646967,
   out[4800] = -0.197126; sin equals test 4 to 6 decimals.
8. **Snare:** out[0..4] = -0.067199, -0.180537, -0.009468, -0.172677, -0.098892; out[480] =
   -0.186145; out[4800] = -0.005073; 6722 samples, one R draw per sample.
9. **Crash 400 Hz:** out[0] = 0.000000; out[1] = -0.000420; out[2] = 0.001209; out[192] = 0.036262;
   out[480] = -0.186068; out[4800] = -0.014921; 38402 samples.
10. **Phrase-change tom 60 Hz:** out[0..2] = 0.029435, 0.058744, 0.087825; out[480] = 0.434370;
    out[4800] = -0.111536; 12002 samples.
11. **Kanun 440 Hz, sus 1.25, gain 0.2, no override:** out[1] = 0.000042; out[720] = -0.070621;
    out[4800] = 0.011810; out[9600] = 0.007666; out[60000] = 0.007666; out[72000] = 0.003833;
    out[84000] = 0.000000; 86402 samples.
12. **Kanun envelope values:** amp at t = 0.0075 s is 0.5; at 0.1 s 0.770270; at 0.2 s and at
    1.0 s (sus 1.25) 0.5; at 1.5 s 0.25; at 1.75 s and later 0.0.
13. **Kanun with the sin override** (kanun slot on): out[1] = 0.000032; out[720] = -0.126676;
    out[9600] = 0.005756; saw override: out[720] = 0.043667, out[9600] = -0.098167.
14. **Kanun sus 0.05:** out[720] = -0.070621, out[9600] = 0.007666 (amp still 0.5 at 0.2 s);
    exactly 28802 samples (`T_end` = 0.6 s).
15. **Bass 146.8324 Hz, sus 1.0, gain 0.15:** out[1] = 0.0000012; out[4800] = -0.138145;
    out[9600] = 0.109642; out[48000] = -0.128891; out[52800] = -0.008791; out[57600] = 0.000000;
    60002 samples. **Bass 110 Hz, sus 0.05, gain 0.5:** out[2400] = -0.003600;
    out[4800] = 0.007199; out[9600] = 0.001800; 14402 samples.
16. **Pans:** six panned spawns from `s0` get -0.215997, -0.580636, -0.030467, -0.556006,
    -0.318610, -0.832596. Pan law: pan 0 gives l = r = out * 0.70710677; pan -0.9 gives
    cos 0.996917, sin 0.078459; pan -0.215997 gives cos 0.816338, sin 0.577574.
17. **Soft clip:** soft_clip(0) = 0; 0.1 -> 0.084918; 0.25 -> 0.211192; 0.5 -> 0.413937;
    0.8 -> 0.630886; 1.0 -> 0.749943; 1.5 -> 0.934088; 2.0 -> 0.990690; -2.0 -> -0.990690;
    -0.3 -> -0.252720; 10.0 -> 1.000000.
18. **snap**, scale (293.6648, 330.3729, 348.0, 391.5531): snap(36.7081) = 73.4162;
    snap(73.4162) = 73.4162; snap(495.55935) = 587.3296; with an empty scale snap(x) = x.
19. **Kick event with PhraseStart**, `hz` 293.6648, root 293.6648, that scale, S 1.25, sub 0.25,
    from `s0` (spawn_voices only): crash 400 (pan 0); kick 40 (pan 0); kanun 293.6648 sus 1.25
    gain 0.2 pan -0.215997; kanun 73.4162 sus 1.0625 gain 0.1 pan -0.580636; kanun 73.4162 sus 0.25
    gain 0.1 pan -0.030467; bass 146.8324 sus 0.2375 gain 0.15 pan 0.
20. **Snare event with Turnaround**, continuing R after test 19, `hz` 330.3729: kick 35; bass
    110.1243 sus 0.125 gain 0.45; snare pan -0.556006; kanun 330.3729 sus 1.25 pan -0.318610;
    kanun 587.3296 sus 0.625 gain 0.06 pan -0.832596.
21. **Sub-bass ladder,** P 3.0: root 293.6648 gives 293.6648/0.04, 146.8324/0.10, 73.4162/0.15,
    36.7081/0.11, 18.35405/0.06, 9.177025/0.02 (6 voices); root 40 gives 40/0.04, 20/0.10,
    10/0.15 (stops before 5 Hz).
22. **Strings tuned to (220)** without harmony: 19 modes, ascending, (freq, coupling): (330, 1),
    (440, 1), (586.6667, 1), (660, 0.92), (880, 0.92), (990, 0.78), (1173.3334, 0.92), (1320, 1.44),
    (1650, 0.56), (1760, 1.44), (1980, 0.46), (2200, 0.56), (2346.6667, 0.66), (2640, 0.84),
    (2933.3335, 0.56), (3300, 0.30), (3520, 0.84), (3960, 0.24), (4400, 0.30); the first mode's
    mphase 2.701772 and mrate 0.149600.
23. **Strings tuned to the scale of test 18:** 34 modes from 330.3729 to 4404.9717; the first four
    (330.3729, 1), (348, 1), (391.5531, 2), (440.4972, 1).
24. **Impulse:** tuned to (220, 275, 330) (22 modes), defaults, one sample x = 0.2 then zeros:
    y[0] = 0.003789, y[1] = 0.007394, y[2] = 0.010654, y[10] = 0.020097, y[100] = -0.007819,
    y[480] = 0.006630, y[4800] = 0.002798, y[24000] = 0.003978, y[48000] = 0.000278.
25. **Decay:** tuned to (220), x = 0.2 then zeros, y[4800]: decay 0.9 gives 0.0000000 (to 6
    decimals) and no energy after 48001 samples; 0.999 gives -0.000211 and 0.99999 gives
    -0.000257, both still with energy.
26. **Matching input:** tuned to (440), x = 0.05 * sin32(TAU32 * 440 * n / 48000) for n < 12000,
    then 0, for 48000 samples: peak |y| = 0.273284; y[24000] = 0.073022.
27. **Retune keeps ringing strings:** tuned to (440), 4800 samples of 0.1 * sin at 440 Hz, retune
    to (554): 38 modes, 19 untargeted; the next sample for x = 0 is -0.057053 (nonzero).
28. **Silent bank:** a partition without modes returns 0.0 for x = 0.5; tuned to (440) with no
    excitation it returns 0.0.
29. **Harmony weights:** targets (220), harmony root 0.50, 6/5 0.25, 3/2 0.25 give the weighted
    list (220, 0.50), (264, 0.25), (330, 0.25), summing to 1, and no fourth or fifth.
30. **Evolution:** groups (3, 3, 2), scale of test 18, `group_degrees = zigzag(3, 3)` = (0, 3, 1, 0),
    degrees (0, 1, 2, 3, 2, 2, 1, 1). From `s0`, evolve once: four draws, result (0, 3, 2, 0),
    degrees (0, 1, 2, 3, 3, 2, 2, 1); five further evolutions leave it unchanged.
31. **zigzag/expand:** zigzag(4, 4) = (0, 4, 2, 4, 0); zigzag(1, 3) = (0, 0); zigzag(0, 2) = (0);
    zigzag(5, 9) = (0, 4, 2, 4, 2, 0); expand((0, 4, 2, 0), (4, 3, 2)) = (0, 1, 2, 3, 4, 3, 3, 2, 1).
32. **Default excitation:** sym on, a kanun voice sounding, no live input, amounts at their
    defaults: every partition's input is 0.0 and the bank's output stays 0.0; after `sym kanun 1`
    the kanun partition's input equals the kanun voices' mono sum.
33. **Pool bound:** with 1024 live voices, a snare event creates no voice, still makes three pan
    draws, and the next value of R equals that of an unbounded reference.
34. **Recorder tail:** a one-phrase session with sustain 1.25 adds exactly trunc(44100 * 2.25) =
    99225 tail frames; a session whose peak is 0.45 is written with gain 2.0.
35. **Determinism** (within one implementation): two `--render` runs of one session, cycle count
    and rate write identical files; running the engine in blocks of 64 and of 4096 frames gives
    identical samples.
36. **Onset record** (`--render … --onsets`): for a session whose first row is a phrase with root
    `r` whose first subdivision is a kick at `hz` (`tuning.md`), with nothing turned on, the
    phrase's first frame writes, in order: `kanun` r, `kanun` r * 0.5, one `bass` line per ladder
    voice of 3.3.2 (r, r * 0.5, ... while at least 8 Hz), `crash` `400.000000`, `kick`
    `40.000000`, `kanun` hz, `kanun` snap(r / 8), `kanun` snap(r / 4), `bass` r * 0.5; every `bus`
    is `dry`. With a row `vcf kanun 800` before the phrase, the same lines appear and the `kanun`
    lines have bus `kanun`. A snare's line has `freq_hz` `0.000000`. With 1024 voices sounding, a
    new event writes no line. Two runs write identical files.
37. **Root of a non-phrase entry** (`--render … --onsets`): an event spawned while the current
    entry after the tick is a jump or control row uses `root` 293.6648 and an empty scale, so the
    lines of 3.3 that use the root have `freq_hz` from 293.6648 (bass `146.832400`), and those that
    snap to the scale keep their unsnapped value.

## Open questions

- **Q1** (resolved) Cross-implementation tolerance: renders are not bit-identical across
  implementations; the exact items of section 11 agree exactly and every sample value is
  comparable to the reference (registry markdown `comparison`). No correctly rounded math library
  is mandated.
- **Q2** G2 keeps upstream's halved ranges (`rand_unit` in [0, 0.5], `rand_signed` in [-1, 0]) so
  the live sound is preserved (left-only pans, one-sided noise, biased evolution). Fix them to
  [0, 1) and [-1, 1) as a deliberate change instead? Every test value that depends on R changes.
