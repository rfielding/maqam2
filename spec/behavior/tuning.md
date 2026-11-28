# Tuning, ajnas, phrases and rhythm

This document fixes how a pitch name becomes a frequency, what every built-in jins is, how custom
ajnas are made, and how a phrase line `<root> <jins> [rhythm] [, ...] [rN|N]` becomes a bar: a list
of subdivisions, each with a frequency and a drum hit. Everything here is **exact** tier
(`README.md`): frequencies agree between implementations to 1e-9 relative (the tests print 4
decimals unless stated), messages byte for byte, and the subdivisions, kicks and snares of a bar
exactly. Playback of bars over time (repeats, jumps, the sample clock) is in `timeline.md`; how a
note or drum hit sounds is in `synthesis.md` (comparable tier); the command grammar around phrases
is in `commands.md`.

Every message below is the text after the `✗ ` prefix the terminal shows for a rejection
(`commands.md`); a rejected line changes nothing (no row, no id, no remembered rhythm).

## 1. Numbers and rounding

* Frequencies, ratios and the tuning base are IEEE-754 binary64 ("f64"). A ratio `p/q` is the f64
  value `p / q` computed from `p` and `q` converted to f64. "`x * p / q`" means `(x * p) / q`
  evaluated left to right in f64.
* `round(x)` is round half away from zero. `floor` and `min`/`max` have their usual meaning.
* `log2` is the base-2 logarithm in f64. A distance in cents between `f` and `g` is
  `|log2(f / g)| * 1200`; the algorithms below compare `|log2(f / g)|` against `cents / 1200`
  directly and so must implementations.
* `clamp(x, lo, hi)` is `min(max(x, lo), hi)`. Wherever this document clamps with bounds that could
  cross (`lo > hi`), it says how; an implementation never traps on crossed bounds.

## 2. Pitch names

### 2.1 Syntax

A pitch token is matched after converting it to ASCII lower case:

```
pitch  = letter [accidental] [octave] [anything]
letter = "c" | "d" | "e" | "f" | "g" | "a" | "b"
accidental = "+" | "#"      (sharp, +1)
           | "-"            (flat, -1)
octave = one ASCII digit 0..9   (default 4)
```

Rules, in order:

1. The first character must be one of `cdefgab` (after lower-casing), otherwise the token is not a
   pitch.
2. If the next character is `+` or `#` the accidental is +1; if it is `-` the accidental is -1; it
   is consumed. Only one accidental is read.
3. If no character remains, the octave is 4. If the next character is an ASCII digit, it is the
   octave and anything after it is ignored (`d45` is d, octave 4; `d4x` is d4). Any other next
   character makes the token not a pitch (`dx`, `d+-`, `d++` are not pitches).

There is no quarter-tone sign in pitch names. `#` is a synonym of `+`. Case never matters (`D#3`
is `d+3`). The canonical spelling of a pitch (its *source token*) is the lower-case letter, then
`+` or `-` for an accidental, then the octave digit only when the octave is not 4: `D#4` is `d+`,
`b-5` is `b-5`.

### 2.2 The D-based oud lattice

The lattice is twelve just ratios over a base frequency `B` (the frequency of `d4`). The pitch
table, in this exact order (the order matters for snapping ties, 2.4):

| # | name | ratio | value |
|---|---|---|---|
| 1 | d | 1/1 | 1.0 |
| 2 | d+ | 256/243 | 1.0534979 |
| 3 | e- | 256/243 | 1.0534979 |
| 4 | e¾ | 12/11 | 1.0909091 |
| 5 | e | 9/8 | 1.125 |
| 6 | f | 32/27 | 1.1851852 |
| 7 | f+ | 81/64 | 1.265625 |
| 8 | g- | 81/64 | 1.265625 |
| 9 | g | 4/3 | 1.3333333 |
| 10 | g+ | 1024/729 | 1.4046639 |
| 11 | a- | 1024/729 | 1.4046639 |
| 12 | a | 3/2 | 1.5 |
| 13 | a+ | 128/81 | 1.5802469 |
| 14 | b- | 128/81 | 1.5802469 |
| 15 | b | 27/16 | 1.6875 |
| 16 | c- | 27/16 | 1.6875 |
| 17 | c | 16/9 | 1.7777778 |
| 18 | c+ | 1/1 | 1.0 |

`e¾` (the quarter-tone e, 12/11) is a lattice point for snapping only; no pitch name reaches it.

The ratio of a pitch (letter, accidental): look up `letter` followed by `+` (accidental +1), `-`
(accidental -1) or nothing; if that name is in the table, use its ratio; otherwise use the ratio of
the bare letter. So `e+`, `b+`, `f-`, `c#`... : `e+` is 9/8 (no `e+` row), `b+` is 27/16, `f-` is
32/27, while `c+` is 1/1 (the row exists: c sharp is the d of the octave *below* the next d, see
2.3).

Note that the octave of a lattice pitch runs from d up to c+: `c4` (16/9) lies above `d4`, about
522 Hz, and `c+4` (1/1) is the same frequency as `d4`.

### 2.3 Pitch frequency

```
hz(letter, accidental, octave) = B * ratio(letter, accidental) * 2^(octave - 4)
```

with `ratio` as an f64 `p / q`, `B * p / q` computed as `(B * (p/q))` — that is `B` times the f64
ratio — then times the power of two (exact).

### 2.4 Snapping to the lattice

`snap(f)` for a positive finite frequency `f`:

1. Fold into one octave: while `f < B`, `f = f * 2`; while `f >= 2B`, `f = f / 2`.
2. `r = f / B`.
3. For each row of the pitch table in order, `d = |log2(row_ratio / r)|`; keep the first row with
   the strictly smallest `d`.
4. The result is `B * row_ratio` (f64 `B * (p/q)`).

The result is always in `[B, 2B)`; the octave of the input is discarded. There is no 2/1 row, so a
frequency just below `2B` snaps down to 16/9 (for example `snap(580)` with the default base is
522.0708), never up to the next d. A frequency that is not positive and finite (never produced by a
pitch name) snaps to `B`.

### 2.5 The tuning base and `tuneto`

* At startup, before the globals file is read (`timeline.md`, section 9), `B = 293.6648` exactly.
* `tuneto <pitch>` sets the base so that the named pitch sounds at its 12-tone equal-tempered
  frequency with A4 = 440 Hz:

  ```
  midi(p)  = (octave + 1) * 12 + pc(letter) + accidental,
             pc: c=0 d=2 e=4 f=5 g=7 a=9 b=11
  std(p)   = 440 * 2^((midi(p) - 69) / 12)
  B        = std(p) / (ratio(letter, accidental) * 2^(octave - 4))
  ```

  The octave cancels: `tuneto a`, `tuneto a2` and `tuneto a7` give the same base. The accidental
  enters `midi` as a semitone even where `ratio` ignores it (`tuneto e+` uses F4 = 349.2282 Hz over
  9/8, so B = 310.4251).
* Resulting bases (4 decimals): `tuneto d` 293.6648 (exactly 293.66476791740756, which differs
  from the startup constant in the 5th decimal), `tuneto a` 293.3333, `tuneto c` 147.1644 (C4 =
  261.6256 over 16/9; every phrase then sounds about an octave lower), `tuneto b-` 294.9943,
  `tuneto c+5` 277.1826, `tuneto e+` 310.4251.
* `tuneto` is live state: it is written to the globals file (`timeline.md`, section 9) and never to
  a session; loading a session and `clear` keep it. It affects phrases built after it, not the
  frequencies of rows already in the timeline (a row keeps the frequencies it was built with until
  it is rebuilt by an edit or a load).
* Messages: success `tuneto <tok> → standard MIDI <tok>` where `<tok>` is the source token of the
  pitch (`tuneto C#` shows `tuneto c+ → standard MIDI c+`). No token:
  `type a pitch after tuneto, like tuneto c or tuneto b-`. Not a pitch:
  `unknown pitch '<token>'; type a pitch like c, d, a, or b- after tuneto` (the token as typed).
  The globals file is written first (`timeline.md` 9): if that write fails, `tuneto` is rejected
  with the write error and the base stays as it was.

## 3. The jins registry

### 3.1 Built-in ajnas

The registry maps a name to a non-empty list of ratios. At startup, and whenever it is reset (every
session load, `timeline.md`), it holds exactly these 22 entries:

| Name | Ratios | Notes |
|---|---|---|
| Ajam | 1/1 9/8 5/4 4/3 3/2 | 5-limit major pentachord |
| Aeolian | 1/1 9/8 32/27 4/3 3/2 128/81 16/9 | Pythagorean |
| Bayati | 1/1 12/11 32/27 4/3 3/2 | neutral second 12/11 |
| Diminished | 1/1 9/8 6/5 4/3 64/45 8/5 5/3 15/8 | 8 notes |
| Dorian | 1/1 9/8 32/27 4/3 3/2 27/16 16/9 | Pythagorean |
| Hijaz | 1/1 256/243 81/64 4/3 3/2 | |
| Ionian | 1/1 9/8 81/64 4/3 3/2 27/16 243/128 | Pythagorean |
| Jiharkah | 1/1 9/8 5/4 4/3 3/2 | same ratios as Ajam |
| Kurd | 1/1 256/243 32/27 4/3 3/2 | |
| Locrian | 1/1 256/243 32/27 4/3 1024/729 128/81 16/9 | Pythagorean |
| Lydian | 1/1 9/8 81/64 729/512 3/2 27/16 243/128 | Pythagorean |
| Major | 1/1 9/8 5/4 4/3 3/2 5/3 15/8 | 5-limit |
| Minor | 1/1 9/8 32/27 4/3 3/2 27/16 16/9 | same ratios as Dorian |
| Mixolydian | 1/1 9/8 81/64 4/3 3/2 27/16 16/9 | Pythagorean |
| Nahawand | 1/1 9/8 32/27 4/3 3/2 | |
| Nikriz | 1/1 256/243 81/64 4/3 3/2 | same ratios as Hijaz |
| Phrygian | 1/1 256/243 32/27 4/3 3/2 128/81 16/9 | Pythagorean |
| Rast | 1/1 9/8 27/22 4/3 3/2 | neutral third 27/22 |
| Saba | 1/1 13/12 32/27 5/4 | 4 notes, ends on 5/4 |
| Suznak | 1/1 9/8 27/22 4/3 3/2 | same ratios as Rast |
| Zaba | 1/1 12/11 32/27 11/8 | 4 notes, ends on 11/8 |
| Zamzam | 1/1 16/15 32/27 6/5 | 4 notes, ends on 6/5 |

Endpoints: no built-in list contains 2/1. The five-note ajnas end on the fifth (3/2); Saba, Zaba and
Zamzam end on 5/4, 11/8 and 6/5; the Western modes and Diminished end below the octave (15/8, 16/9,
243/128). The octave is never added automatically; a phrase reaches above a list's last ratio only
by stacking another jins (section 5).

Western mode names are ordinary registry names: Major, Minor, Ionian, Dorian, Phrygian, Lydian,
Mixolydian, Aeolian, Locrian, Diminished. There are no aliases other than the prefix matching of
3.2 (`maj` is Major, `mi` is Minor).

### 3.2 Looking a jins up by name

`lookup(s)`:

1. If `s` has fewer than 2 bytes, there is no match.
2. If a registry name equals `s` exactly (case-sensitive), it is the match.
3. Otherwise, among names equal to `s` ignoring ASCII case, the match is the one that is smallest
   in byte order (`Minor` before `minor`).
4. Otherwise, among names that start with `s` ignoring ASCII case, the match is the shortest; among
   equally short ones, the smallest in byte order.
5. Otherwise there is no match.

The match's registry name (its own spelling) is the *canonical name* of the jins in that phrase.
Examples with the built-ins: `ba` Bayati, `ma` Major, `mi` Minor (shorter than Mixolydian), `za`
Zaba (shorter than Zamzam), `zam` Zamzam, `aj` Ajam, `ae` Aeolian, `b` no match (too short),
`xx` no match. With a custom `bayati2` present, `bay` is still Bayati (shorter) and `bayati2`
matches only itself. With a custom `minor` and the built-in `Minor`, `minor` is the custom one,
`Minor` the built-in, and `MINOR` the built-in.

### 3.3 Custom ajnas: `create` and `delete`

`create <Name> <ratio> <ratio> ...` adds or replaces a registry entry. The checks run in this
order and the first that fails decides the message. Parsing (`commands.md` 8.25 makes these parse
errors):

1. No name at all: `usage: create <Name> <ratios…>` (the ellipsis is U+2026).
2. `<Name>` is the second whitespace-separated word, stored with its case. It must be 2 to 32
   characters from `A-Z a-z 0-9 _ -`, the first a letter, otherwise:
   `jins name '<Name>' must be 2 to 32 letters, digits, - or _, starting with a letter`.
3. Each ratio, in order, is `p/q` or `p` (meaning `p/1`), `p` and `q` decimal integers
   1..4294967295 (an optional leading `+` is accepted). Anything else, including a zero numerator
   or denominator, is rejected with `bad ratio '<token>'` (the first bad token).
4. At least one ratio: `need at least one ratio`.
5. At most 64 ratios: `a jins has at most 64 ratios`.

Then, when it executes:

6. Some ratio has `p == q` (any `n/n` counts as the unison), otherwise `scale must include 1/1`.
7. The f64 values strictly increase along the list, otherwise
   `scale ratios must be strictly ascending`. Ratios below 1 (such as 8/9, a lower leading tone)
   and above 2 are allowed.
8. The registry holds at most 256 names; creating a new name beyond that:
   `too many jins (256); delete one first`. Replacing an existing name is always allowed.
* A name may equal a built-in (case-sensitively it replaces it; with different case it is a
  separate entry, 3.2).
* Success: `created jins <Name>`.

`delete <Name>` removes the entry whose name equals `<Name>` exactly (case-sensitive), built-ins
included. Success `deleted jins <Name>`; none: `no jins '<Name>'`; no name: `usage: delete <Name>`.

Effects on the timeline: none. A phrase row keeps the frequencies and the ratio text it was built
with; a changed or deleted jins only matters to phrases built afterwards (new lines, edits, loads).

What a session saves (`timeline.md`): one `create` line for every entry whose ratios differ from the
built-in entry of the same name or that has no built-in of that name, sorted by name in byte order.
A deleted built-in is not recorded and returns at the next load. Loading resets the registry to the
built-ins before reading the file; `clear` does not touch it.

### 3.4 The registry listing (`ls`) and jins colors

`ls` lists every entry sorted by name in byte order (upper case before lower case), each as the
name left-aligned in 14 columns followed by its ratios `p/q` joined by two spaces, drawn in the
entry's color (layout: `terminal.md`).

The color of a ratio list is computed from the text key `p1/q1|p2/q2|...` (ratios joined by `|`):

1. `h = 2166136261` (32-bit unsigned). For each byte `b` of the key: `h = (h * 16777619) mod 2^32`,
   then `h = h XOR b`.
2. Palette (RGB): 0 (188,72,84), 1 (58,136,92), 2 (72,116,184), 3 (188,136,52), 4 (120,86,188),
   5 (48,154,154), 6 (196,92,44), 7 (150,124,60). `base = palette[h mod 8]`.
3. `bump = ((h >> 8) mod 23) - 11` (an integer -11..11).
4. Color = `(c(base.r + bump), c(base.g - bump * 0.4), c(base.b + bump * 0.2))` where
   `c(x) = clamp(round(x), 0, 255)`, computed in f64.

Built-in colors: Aeolian (195,133,53), Ajam (182,74,83), Bayati (59,150,156), Diminished
(193,70,85), Dorian (152,123,60), Hijaz (52,138,91), Ionian (111,90,186), Jiharkah (182,74,83),
Kurd (115,88,187), Locrian (187,72,84), Lydian (179,140,50), Major (68,118,183), Minor
(152,123,60), Mixolydian (197,68,86), Nahawand (157,121,61), Nikriz (52,138,91), Phrygian
(118,87,188), Rast (126,84,189), Saba (192,134,53), Suznak (126,84,189), Zaba (71,116,184), Zamzam
(60,135,92).

## 4. Phrase syntax

### 4.1 The line

A phrase is any command line that is not one of the other commands (`commands.md` decides which
words are commands). After trimming:

```
phrase   = body [ws repeat]
body     = spec { "," spec }
spec     = ws* root ws+ jins [ws+ rhythm] {ws+ ignored-word} ws*
repeat   = ("r" | "R") digits          (rN)
         | digits                      (bare N, only when its value is at most 20)
```

The repeat is taken off first (4.2), then the body is split on every `,` and each part is parsed as
a spec (4.3). The phrase's *source* is the whole trimmed line as typed, repeat suffix included; it is
what the timeline shows and saves.

### 4.2 The repeat suffix

Look at the last whitespace-separated word `w`, lower-cased:

* Let `a` be the leading ASCII letters of `w` and `d` the rest.
* If `a` is `r` and `d` is non-empty and consists of ASCII digits only: it is a repeat of `d`
  passes (`r0` counts as 1).
* If `a` is empty and `d` consists of ASCII digits only, forming an integer `n` with `n <= 20`: it
  is a repeat of `n` passes (`0` counts as 1). If `n > 20` the word is not a repeat (it is a rhythm
  or an ignored word).
* Otherwise there is no repeat suffix and the repeat is 1. No sign is allowed (`r+3` and `+5` are
  not repeats), and digits too many for a 64-bit unsigned integer are not a repeat either.

When there is a suffix, the body is the line with its last word removed, then trailing white space
removed (`d bayati 4444 R2` has the body `d bayati 4444`). If the body is then empty:
`empty phrase` (lines `r3`, `5`).

Bound: a repeat larger than 20 is rejected:
`repeat <n> is too many; a phrase repeats at most r20 (use a jump for longer loops)`. The bound is
checked before the empty-body rule: the line `r25` gives the repeat message, not `empty phrase`.

Consequences performers meet: `d bayati 4` is d Bayati played 4 times with the remembered rhythm
(the `4` is a repeat, not a rhythm); `d bayati 12` likewise repeats 12 times; `d bayati 000` is one
pass with the remembered rhythm; `d bayati 21` is the rhythm 2-1; `d bayati 4444 3` is rhythm 4444
three times; `d bayati 4444 21` is rhythm 4444 once (the 21 is not a repeat and, as a fourth word,
is ignored).

### 4.3 A spec

Split the part on white space:

1. The first word must be a pitch (2.1): none at all gives `missing pitch` (so a trailing comma,
   `d bayati,`, is rejected); not a pitch gives `unknown pitch '<word>'`.
2. The second word is looked up as a jins (3.2): none gives `missing maqam`; no match gives
   `unknown maqam '<word>'  (nah bay hij rast kurd saba ajam major minor modes)` (two spaces
   before the parenthesis).
3. The optional third word is the rhythm: its characters `1`..`9` in order, one group per digit;
   every other character (including `0`, letters and punctuation) is dropped. If nothing remains:
   `rhythm '<word>' must be non-zero digits`. More than 64 groups:
   `rhythm '<word>' has more than 64 groups`.
4. Further words are ignored (the bare `r` placeholder in `f saba 62332 r` is such a word).

A phrase stacks at most 8 specs: `a phrase stacks at most 8 ajnas`.

### 4.4 Rhythms and the remembered rhythm

The app remembers the *last rhythm*: `3 3 2` at startup, after `load` the rhythm left by the
session's last phrase row (starting from `3 3 2`), unchanged by `clear`.

Each spec's rhythm is resolved from right to left: walking from the last spec to the first, a spec
without a rhythm takes the rhythm of the nearest spec to its right that has one; specs with no
rhythm to their right take the remembered rhythm. Only the **last** spec's resolved rhythm shapes
the bar. After a phrase is accepted (added, inserted, edited, or read from a session) the remembered
rhythm becomes the last spec's resolved rhythm.

So `d bayati, a hijaz 4444` plays 4444 (and both specs carry it), while `d bayati 4444, a hijaz`
plays the remembered rhythm: a rhythm never flows to the right.

Digit semantics: each digit `g` is one group of `g` subdivisions. One subdivision lasts one eighth
note, `60 / (2 * bpm)` seconds (0.25 s at 120 bpm), so a group of 4 is a half note. There are no
rests: every subdivision plays a melody note and a drum hit. A group's first subdivision is a kick
when the group has 2 or more subdivisions; every other subdivision is a snare, including the only
subdivision of a group of 1 (rhythm `1111` is four snares and no kick). The rhythm display of a bar
is `X` for a kick and `.` for a snare (`332` is `X..X..X.`); the rhythm groups display is the digits
concatenated (`332`).

## 5. From specs to a scale

Given the specs `s0 .. s(k-1)` (k >= 1) of a phrase, with roots and canonical ajnas:

1. Root frequencies: `R_i = snap(hz(root_i))` (2.3, 2.4). Every root lands in `[B, 2B)`; the octave
   digit of a phrase root has no audible effect.
2. `U = 2 * R_0` (the upper bound) and the dedup threshold `T = 50/1200` when `k > 1`, `T = 23/1200`
   when `k = 1`.
3. Candidates, in spec order and, within a spec, in the jins' ratio order: `f = R_i * p / q` for
   each ratio of the jins as it is in the registry when the phrase is built. Drop `f` when
   `f > U * 1.001`. When spec `i` is not the last, also drop `f` when
   `|log2(f / R_(i+1))| < 70/1200` (a note within 70 cents of the next jins' root yields to it).
4. Dedup: keep a surviving candidate only if `|log2(f / g)| > T` for every `g` already kept
   (earlier ajnas win ties of closeness). Each kept note remembers its owner spec `i`.
5. Sort the kept notes ascending by frequency, stably.
6. Find the first note with `|log2(f / R_0)| < 1/1200`; if there is one, rotate the list left so
   that it comes first. Notes below the tonic (from ratios below 1/1 or from a lower-rooted later
   spec) therefore wrap to the end of the list, after the highest note.
7. The result is the bar's *scale* `F[0..n)`, `n >= 1` (the last spec's own root always survives
   step 3, so the scale is never empty). The *jins boundaries* are the indices `j >= 1` where the
   owner of `F[j]` differs from the owner of `F[j-1]` (display only).

The bar also records, per spec, its ratio text (`p/q` joined by single spaces, from the registry at
build time) and, for display, the first spec's root pitch, `R_0` (the bar's root frequency) and the
first spec's canonical jins name.

## 6. From a scale to subdivisions

### 6.1 The peak

A phrase is built with a *peak degree* `P`:

* `P = 4` for a phrase inserted (`i`), edited (`edit`), read from a session, or auditioned.
* For a phrase appended by typing it: `P = 4` when the timeline is empty; otherwise
  `P = clamp(floor(floor(S / N) / 2), 2, 4)` where `N` is the number of timeline rows of every kind
  and `S` the sum of their subdivision counts (control and jump rows count 0).

The bar's peak is `p = clamp(floor(P * n / 8), lo, n - 1)` with `lo = min(2, n - 1)` (so a
one-note scale has peak 0 and a two-note scale peak 1; an implementation must not trap here).

### 6.2 Waypoints

For `G` groups (`G >= 1`) and peak `p`, with `p' = min(p, 4)`, the waypoints `W[0..G]` (G+1 values)
are: `W[0] = 0`; for `1 <= i <= G-1`, `W[i] = p'` when `i` is odd and `max(floor(p'/2), 1)` when `i`
is even; `W[G] = 0`. (A single group therefore walks 0 to 0.)

### 6.3 Degrees

For group `j` with `g` subdivisions, `from = W[j]`, `to = W[j+1]`: the group's degrees are `from`,
then for `s = 1 .. g-1`: `min(round(from + (s / g) * (to - from)), 7)` (computed in f64). The bar's
degrees are the groups' degrees concatenated; the total number of subdivisions is the sum of the
digits.

### 6.4 Events

Subdivision `t` (in group `j`, position `s` within it) plays `F[min(degree_t, n - 1)]`, as a kick
when `s = 0` and the group has `g >= 2` subdivisions, otherwise as a snare (4.4).

Worked example, `d bayati 4444` at the startup base, P = 4: scale 293.6648 320.3616 348.0472
391.5531 440.4972 (n = 5); p = clamp(floor(20/8)=2, 2, 4) = 2; W = 0 2 1 2 0; degrees
0 1 1 2 | 2 2 2 1 | 1 1 2 2 | 2 2 1 1; events K293.6648 S320.3616 S320.3616 S348.0472
K348.0472 S348.0472 S348.0472 S320.3616 K320.3616 S320.3616 S348.0472 S348.0472 K348.0472
S348.0472 S320.3616 S320.3616.

## 7. Melody evolution between plays

After every completed play of a phrase row (each repeat, `timeline.md`), the audio side evolves that
row's waypoints, so later plays vary. Evolution changes only the playing copy: the App's timeline,
the saved session and a resync keep the waypoints the phrase was built with. The audition row
(section 8) never evolves: its walk loops unchanged and its plays draw nothing from `E`.

### 7.1 The random stream

Evolution draws from the generator `E` of `synthesis.md` section 2, which serves evolution and
nothing else (the synthesis's noise and pans come from a separate generator `R`, comparable tier),
so the evolved pitches are the same in every implementation; `next` below is `E`'s `next()`, `u01`
its `rand_unit`, `chance` its `rand_bool` and `pick` its `rand_range`. Each engine has one `E`: the
live engine's starts at `0xDEADBEEFCAFEF00D` when the process starts and is never reseeded (Clear
and loads do not reseed it); `--render` sets it to that value immediately before its first frame;
the recorder has its own, set to that value at the start of each recording (`synthesis.md` 2). The
order of draws is part of the behavior (exact tier).

* State `x`, initially `0xDEADBEEFCAFEF00D` (reset only as just said).
* `next()`: `x = (x * 2862933555777941757 + 3037000493) mod 2^64`; return `x`.
* `u01()`: `v = next() >> 33` (a value below 2^31), converted to binary32 with round-to-nearest-
  even, divided in binary32 by 4294967296.0; the result lies in [0, 0.5].
* `chance(p)`: `u01() < p` with `p` as binary32 (0.08, 0.20, 0.15, 0.5 below).
* `pick(lo, hi)`: if `lo >= hi`, `lo` without drawing; else `lo + (next() mod (hi - lo))`.

The first three outputs of `next()` are 0xC28F90157BF12006, 0x5AD7617F2675B91B,
0xF75572E9262F72DC.

### 7.2 One evolution step

With waypoints `W[0..m)` (`m = G + 1`) and scale size `n`:

1. If `m < 2` or `n = 0`, nothing happens (no draw).
2. `mid = max(floor(n / 2), 1)`; `r = u01()`.
3. If `r < 0.08`: `W = waypoints(G, pick(max(mid - 1, 0), min(mid + 2, n - 1)))` (6.2).
   Else if `r < 0.20`: for `i = 1 .. m-2`, if `W[i] > 0` then `W[i] = min(W[i] + 1, n - 1)`.
   Else: for `i = 1 .. m-2`, if `W[i] > 0` (no draw otherwise) and `chance(0.15)`: the shift is +1
   if `chance(0.5)` else -1, and `W[i] = clamp(W[i] + shift, 1, max(n - 1, 1))`.
4. `W[0] = 0` and `W[m-1] = 0`.
5. If `m >= 3` and `chance(0.5)`: `W[m-2] = mid`.
6. Recompute degrees and events (6.3, 6.4) from the new waypoints.

Draws happen exactly where written, left to right, and nowhere else. Example from process start,
`d bayati 4444 r4` alone in the timeline: plays 1, 2 and 3 use waypoints
0 2 1 2 0, play 4 uses 0 3 1 2 0 (the steps give 0 2 1 2 0, 0 2 1 2 0, 0 3 1 2 0, 0 3 1 2 0,
0 4 2 2 0, 0 4 3 2 0).

## 8. Audition

`audition <Name>` plays the jins named (3.2, the whole rest of the line is the name) from d;
`audition <root> <Name> [rhythm] [, <root> <Name> ...]` (used when the first word after `audition`
is a pitch) plays the stacked scale. Errors: no argument
`usage: audition <Name> | audition <root> <Name> [, <root> <Name> ...]`; unknown name
`unknown maqam '<rest>'`; spec errors as in 4.3, including its bound of 8 stacked specs
(`a phrase stacks at most 8 ajnas`).

The scale is built as in section 5 (P = 4, rhythms resolved with a default of `1`, the remembered
rhythm neither used nor changed). It then plays degrees `0,0,1,1,...,n-1,n-1` followed by
`n-2,n-2,...,0,0` (each degree twice; the descent only when `n > 1`), each as a group of one
subdivision, so every note is a snare. `audition bayati` plays 293.6648 ×2, 320.3616 ×2,
348.0472 ×2, 391.5531 ×2, 440.4972 ×2, 391.5531 ×2, 348.0472 ×2, 320.3616 ×2, 293.6648 ×2 and
loops, unchanged on every pass (the audition row never evolves, section 7). Message: `auditioning <label>` where the label is `d <CanonicalName>` for the first form and
the specs as typed joined by `, ` for the second. How the audition replaces and then restores
playback is in `timeline.md` (section 5.4).

## 9. Relative-key completion

Pressing Tab on a command line holding exactly one word that is a pitch completes it from the last
phrase row of the timeline (control and jump rows skipped), when the pitch-class interval from that
phrase's first root to the typed pitch (`(pc(typed) - pc(root)) mod 12`, with `pc` from 2.5
including the accidental) and that phrase's canonical jins name give a relative key:

| current jins | interval | completion jins |
|---|---|---|
| Bayati | 10 | `rast` |
| Minor or Aeolian | 3 | `major` |

The completed line is `<typed word> <jins> <rhythm>` plus ` r<repeat>` when the phrase repeats more
than once, where `<rhythm>` is the last all-digit word of the phrase's source. No completion
otherwise (also when the source has no all-digit word). After `d bayati 4444 r2`, `c`+Tab gives
`c rast 4444 r2`; after `d minor 332` (built-in Minor), `f`+Tab gives `f major 332`. Leading white
space typed before the word is kept.

## Gaps closed

What the old specification left open, where the Zig port had to decide, and what is now required:

1. **Scales of fewer than 3 notes.** Upstream computes `clamp(2, n-1)` and crashes for `n <= 2`
   (Requirements: no input crashes the app); the Zig port rejected such phrases. Required here: they
   play. The peak lower bound is `min(2, n-1)` (6.1) and evolution clamps to `max(n-1, 1)` (7.2), so
   a one-note jins (`create Drone 1/1`) plays its root on every subdivision with kicks and snares as
   usual, and a two-note jins walks between its two notes.
2. **Name lookup ties.** Upstream picks among equal case-insensitive names, or equally short
   prefixes, by hash-map order (nondeterministic; it matters for `create minor` beside `Minor`, used
   by several bundled sessions). Required: exact case first, then byte order (3.2). The Zig port
   chose byte order without the exact-case step; this specification adds it so a custom
   lower-case name is reachable.
3. **Octaves of phrase roots.** Not stated before: snapping folds every root into `[B, 2B)`, so
   `d3`, `d4` and `d5` give the same phrase (2.4, 5).
4. **`c+` and accidentals without a row.** `c+` is 1/1 of the same octave (equal to `d`); `e+`,
   `b+`, `f-`, `c-`... fall back as stated in 2.2, while `tuneto` still counts the semitone (2.5).
5. **The startup base vs `tuneto d`.** 293.6648 exactly at startup, 293.66476791740756 after
   `tuneto d` (which the globals file always contains once written, `timeline.md`).
6. **The bare repeat.** A trailing bare number up to 20 is a repeat even when the performer meant a
   rhythm (`d bayati 4`, `d bayati 12`, `000`); larger ones are not repeats. Stated in 4.2.
7. **Rhythm resolution direction.** Rhythms are carried right to left only, and only the last
   spec's rhythm shapes the bar (4.4). The old text said nothing; the Zig port copied it.
8. **Kick on a group of one.** The registry's timing text says the first subdivision of each group
   is a kick; upstream plays a group of 1 as a snare. Required: the upstream behavior (4.4, 6.4).
9. **Rests and zeros.** There are no rests; `0` and other non-digits in a rhythm are dropped (4.3).
10. **The scale algorithm.** Thresholds (1.001 octave bound, 70-cent yield to the next root, 23 or
    50 cent dedup, 1-cent tonic match), sort, rotation and boundaries are now exact (section 5).
11. **The peak rule for typed phrases** depends on the timeline (6.1); loads, inserts and edits use
    4. Stated, so a reloaded phrase may walk differently from the one typed.
12. **Evolution.** The random generator, its float conversion (`u01` never exceeds 0.5, so
    `chance(0.5)` is almost always true) and the order of draws are specified (section 7).
13. **Bounds chosen here** (upstream has none): repeats at most 20 (the registry grammar's N <= 20,
    as the Zig port also chose), at most 8 stacked ajnas, at most 64 rhythm groups, jins names of 2
    to 32 safe characters, at most 64 ratios per jins, at most 256 registry names, ratio terms
    1..4294967295 (a zero numerator, which upstream accepted as a 0 Hz note, is rejected).
14. **Snapping non-finite input** returns the base (the Zig port's choice; upstream loops forever),
    unreachable from pitch names.
15. **A rejected phrase changes nothing**: upstream updated the remembered rhythm before a failing
    insert; here the remembered rhythm changes only when the phrase is accepted.
16. **A sign in a repeat.** Upstream parsed the repeat candidate with Rust's integer parser, which
    accepts a leading `+`, so `r+3` and `+5` were repeats; here a repeat is ASCII digits only
    (4.2), and the body is the line without its last word (upstream searched for the word's last
    occurrence, which is the same thing stated less directly).
17. **`create` check order** is fixed: the parse checks (usage, name, ratios, count, the 64-ratio
    bound) before the execution checks (unison, ascending, the 256-name bound) (3.3, with
    `commands.md` 8.25).
18. **`tuneto` and the globals file.** Upstream rebased the lattice and then reported a failed
    globals write as an error; here the write comes first and a failed write rejects `tuneto` with
    the base unchanged (2.5, `timeline.md` 9).
19. **The generator** is one per engine (7.1, `synthesis.md` 2): the live engine's is never
    reseeded, `--render` resets it before its first frame and the recorder has its own, reset per
    recording; upstream shared one process-wide generator between the audio thread and the
    recorder.

## Conformance tests

All frequencies at the startup base B = 293.6648 (no globals file, no `tuneto`), 4 decimals.
"Fresh" means an empty timeline, so P = 4. `K`/`S` mark kick/snare.

1. Pitch tokens: `d` → (d, 0, 4); `D#3` → (d, +1, 3); `b-` → (b, -1, 4); `e45` → (e, 0, 4); `c` →
   (c, 0, 4); `h`, `dx`, `d+-` → not a pitch.
2. `hz`: d4 293.6648, D#3 154.6876, b-4 464.0629, c4 522.0708, c+4 293.6648, e+4 330.3729,
   a5 880.9944, d0 18.3541, g-2 92.9174.
3. `snap`: 300 → 293.6648; 580 → 522.0708; 100 → 391.5531; 1000 → 495.5593; 311 → 309.3753;
   415 → 412.5004.
4. `tuneto a` then `hz(d4)` → 293.3333 and `hz(a4)` → 440.0000; message
   `tuneto a → standard MIDI a`.
5. `tuneto c` → B 147.1644; then fresh `g hijaz 4444` scale 196.2192 206.7165 248.3399 261.6256
   294.3288.
6. `tuneto b-` → B 294.9943; fresh `c rast 4444` scale 524.4342 589.9885 643.6238 699.2456
   786.6513. `tuneto c+5` → B 277.1826 and message `tuneto c+5 → standard MIDI c+5`.
   `tuneto e+` → B 310.4251.
7. `tuneto h` → `unknown pitch 'h'; type a pitch like c, d, a, or b- after tuneto`; `tuneto` →
   `type a pitch after tuneto, like tuneto c or tuneto b-`.
8. After `tuneto d`, fresh `d bayati 4444` scale 293.6648 320.3616 348.0471 391.5530 440.4972
   (vs 348.0472 391.5531 at the startup base).
9. Lookup: `ba` Bayati, `ma` Major, `mi` Minor, `za` Zaba, `zam` Zamzam; `d b 44` →
   `unknown maqam 'b'  (nah bay hij rast kurd saba ajam major minor modes)`.
10. Fresh `d bayati 4444`: exactly the worked example of 6.4; rhythm display `X...X...X...X...`;
    ratio text `1/1 12/11 32/27 4/3 3/2`.
11. Fresh `d bayati, a nahawand 332`: scale 293.6648 320.3616 348.0472 391.5531 440.4972 495.5593
    522.0708 587.3296; boundaries [4]; W 0 4 2 0; degrees 0 1 3 4 3 3 2 1; events K293.6648
    S320.3616 S391.5531 K440.4972 S391.5531 S391.5531 K348.0472 S320.3616.
12. Fresh `g hijaz 4444`: scale 391.5531 412.5004 495.5593 522.0708 587.3296; degrees as test 10.
13. Fresh `c rast 332332`: scale 522.0708 587.3296 640.7232 696.0943 783.1061; W 0 2 1 2 1 2 0;
    degrees 0 1 1 2 2 1 1 2 2 2 1 1 1 2 2 1; rhythm `X..X..X.X..X..X.`.
14. Fresh `d saba, b- saba 664`: scale 293.6648 318.1369 348.0472 367.0810 464.0629 502.7348
    550.0005 580.0786; W 0 4 2 0; degrees 0 1 1 2 3 3 4 4 3 3 3 2 2 2 1 1.
15. `create bayati2 8/9 1/1 12/11 32/27 4/3 3/2` → `created jins bayati2`; fresh
    `d bayati2 44422`: scale 293.6648 320.3616 348.0472 391.5531 440.4972 261.0354 (8/9 wrapped to
    the end); W 0 3 1 3 1 0; degrees 0 1 2 2 3 3 2 2 1 2 2 3 3 2 1 1.
16. `create tri 1/1 5/4 3/2`; fresh `d tri 4444`: scale 293.6648 367.0810 440.4972; degrees as test
    10; events K293.6648 S367.0810 S367.0810 S440.4972 K440.4972 ...
17. Fresh `d bayati 4`: one row, repeat 4, groups 3 3 2, W 0 2 1 0, degrees 0 1 1 2 2 1 1 1;
    display source `d bayati 4 r4`.
18. Fresh `d bayati 1111`: groups 1 1 1 1, degrees 0 2 1 2, events S293.6648 S348.0472 S320.3616
    S348.0472, rhythm `....`.
19. Fresh `d bayati 4444, a hijaz`: groups 3 3 2 (remembered), scale 293.6648 320.3616 348.0472
    391.5531 440.4972 464.0629 557.5043 587.3296; remembered rhythm afterwards 3 3 2.
20. Fresh `d bayati, a hijaz 4444`: groups 4 4 4 4, W 0 4 2 4 0, degrees 0 1 2 3 4 4 3 3 2 3 3 4 4
    3 2 1; remembered rhythm afterwards 4 4 4 4.
21. Fresh `a hijaz, d hijaz 332332`: scale 440.4972 464.0629 557.5043 587.3296 660.7458 293.6648
    309.3753 371.6695 391.5531; boundaries [5]; W 0 4 2 4 2 4 0.
22. `create bright 1/1 13/12 12/11 11/10 10/9 9/8 8/7 7/6 6/5 5/4 4/3 3/2`; fresh
    `d bright 864332`: n = 10, scale 293.6648 318.1369 323.0313 330.3729 335.6169 342.6089 352.3978
    367.0810 391.5531 440.4972; W 0 4 2 4 2 4 0; 26 subdivisions.
23. Peak from history: fresh `d bayati 21` (groups 2 1, 3 subdivisions), then the same `create
    bright ...`, then `d bright 4444`: P = clamp(floor(3/1/2)=1, 2, 4) = 2, p = floor(2*10/8) = 2,
    W 0 2 1 2 0.
24. Fresh `e- kurd 4040`: groups 4 4, scale 309.3753 325.9262 366.6670 412.5004 464.0629. Then
    `f+ ajam 9`: repeat 9, groups 4 4 (remembered), scale 371.6695 418.1282 464.5869 495.5593
    557.5043.
25. Fresh `D4 BAYATI 4444` is identical to `d bayati 4444`; fresh `c+ rast 4444` has root
    293.6648, scale 293.6648 330.3729 360.4068 391.5531 440.4972.
26. Fresh `d4 major 1234567`: groups 1..7, scale 293.6648 330.3729 367.0810 391.5531 440.4972
    489.4413 550.6215, W 0 3 1 3 1 3 1 0; rhythm `.X.X..X...X....X.....X......`.
27. One-note jins: `create Drone 1/1`, fresh `d drone 44`: scale 293.6648; peak 0; W 0 0 0; events
    K293.6648 S S S K293.6648 S S S (all 293.6648); no error.
28. Two-note jins: `create Pair 1/1 3/2`, fresh `d pair 4444`: scale 293.6648 440.4972; peak 1;
    W 0 1 1 1 0; degrees 0 0 1 1 1 1 1 1 1 1 1 1 1 1 1 0.
29. Rejections: `h bayati` → `unknown pitch 'h'`; `d` → `missing maqam`; `d bayati,` →
    `missing pitch`; `r3` and `5` → `empty phrase`; `25` → `unknown pitch '25'`; `d bayati x` →
    `rhythm 'x' must be non-zero digits`; `d bayati 4444 r25` and `r25` alone →
    `repeat 25 is too many; a phrase repeats at most r20 (use a jump for longer loops)`. None adds a
    row or changes the remembered rhythm.
30. Repeats: `d bayati 4444 r0` repeat 1; `d bayati 4444 3` repeat 3 with display
    `d bayati 4444 3 r3`; `d bayati 4444 21` repeat 1; `d bayati 000` repeat 1, remembered rhythm.
31. `create` rules: `create Qq 9/8 4/3` → `scale must include 1/1`; `create Qq 1/1 1/1` →
    `scale ratios must be strictly ascending`; `create Qq 1/0` → `bad ratio '1/0'`;
    `create Qq 0/1 1/1` → `bad ratio '0/1'`; `create Qq` → `need at least one ratio`; `create` →
    `usage: create <Name> <ratios…>`; `create x 1/1` →
    `jins name 'x' must be 2 to 32 letters, digits, - or _, starting with a letter`;
    `create wide 1/1 3/1` → `created jins wide`.
32. `delete Nope` → `no jins 'Nope'`; `delete Rast` → `deleted jins Rast`, after which
    `d rast 332` → `unknown maqam 'rast'  (nah bay hij rast kurd saba ajam major minor modes)`.
33. Case: `create bayati 1/1 9/8 5/4`; fresh `d bayati 4444` uses the custom entry (scale 293.6648
    330.3729 367.0810); `d Bayati 4444` uses the built-in.
34. Audition: `audition bayati` → message `auditioning d Bayati`, events (all snares) 293.6648,
    293.6648, 320.3616, 320.3616, 348.0472, 348.0472, 391.5531, 391.5531, 440.4972, 440.4972,
    391.5531, 391.5531, 348.0472, 348.0472, 320.3616, 320.3616, 293.6648, 293.6648;
    `audition xx` → `unknown maqam 'xx'`; `audition d saba, b- saba` →
    `auditioning d saba, b- saba`.
35. Evolution from process start: `next()` outputs as in 7.1; `d bayati 4444 r4` plays waypoints
    0 2 1 2 0 three times, then 0 3 1 2 0.
36. Colors: Bayati (59,150,156), Hijaz (52,138,91), Major (68,118,183).
37. Completion: after `d bayati 4444 r2`, `c`+Tab → `c rast 4444 r2`; after `d hijaz 4444`,
    `c`+Tab → no completion.
38. Repeats without a sign: `d bayati r+3` is one row with repeat 1 and rhythm `3` (the word is the
    rhythm, not a repeat); `d bayati 4444 +5` has repeat 1 (`+5` is an ignored fourth word);
    `d bayati 4444 R2` has repeat 2 and the body `d bayati 4444`, source `d bayati 4444 R2`.
39. `create` order: `create x 0/1` → `jins name 'x' must be 2 to 32 letters, digits, - or _, starting with a letter`;
    `create Qq 9/8 x` → `bad ratio 'x'` (before the unison check); `create Qq` followed by 65 copies
    of `1/1` → `a jins has at most 64 ratios` (before the ascending check); with 256 names in the
    registry, `create Newname 9/8` → `scale must include 1/1` and `create Newname 1/1` →
    `too many jins (256); delete one first`, while `create Rast 1/1 9/8` → `created jins Rast`.
40. `MAQAM_GLOBALS_PATH=/nonexistent-dir/g.ml`, `tuneto a` →
    `✗ could not write /nonexistent-dir/g.ml; check directory permissions, then try the command again: No such file or directory`
    (the OS error text, `commands.md` 1.1); `hz(d4)` stays 293.6648 and a fresh `d bayati 4444` still has the scale of test 10.
