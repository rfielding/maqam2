# Signal chain

This document fixes everything between the voice samples and the device: the voltage-controlled
filters (VCF), the effects (flanger, chorus, ping-pong delay, reverb, cabinet), the buses, the live
input, the master mix, the dry mix, the clamps, the output channel mapping, the audio devices,
underruns, real-time scheduling, the commands the audio callback receives and the values it
publishes to the terminal. `synthesis.md` hands over, per output frame, each sounding voice's
mono sample and pan and the sympathetic strings' output; `timeline.md` decides, per frame, which
control rows and subdivision events fire; `commands.md` fixes the syntax and messages of the
commands that change the values used here; `nam.md` fixes the NAM model's per-sample function.

Source of truth: the live Rust app at revision 72c11f5 (`src/vcf.rs`, `src/fx.rs`,
`src/analog.rs`, `src/audio.rs`, `src/command.rs`, `src/main.rs`), except where a section says
"replaces upstream" or "Gaps closed" says otherwise.

## 0. Conventions

### 0.1 Tiers and the reference arithmetic

This document spans two tiers of `README.md`.

**Exact**: the settings and their commands (1.1, 2: value changes, range checks, focus,
exclusivity, on/off, per-tick steps), when filters and effects receive parameters (1.3, 2.1),
the routing of voices, the live input and the strings to buses (4.2 steps 4 and 6, 4.3, 4.4 as a
structure), the quiet-frame rule (4.6), the channel mapping (4.5), the live input queue and its
backlog bound (5.3), devices, buffer sizes and underruns (6), the audio commands (7) and the
published values (8). They use comparisons and IEEE basic operations, computed as written.

**Comparable**: every sample value. The ladder (1.2), the effects (3), the soft clip and the
arithmetic of the mix (4.4) are a **reference algorithm**. Its stages, their order, its
parameters, ranges and defaults and the constants that give it its character (the ladder's four
tanh stages, its resonance scaling 1.65, leak 0.9995, makeup and 5 ms cutoff glide; the effects'
delay times, LFO shapes, feedback paths and clamps; the cabinet models and their 6 ms response;
the soft clip curve) are normative. An implementation may realize any stage with another
algorithm or numeric precision (f32 or f64 throughout, fused multiply-add, SIMD, approximations of
`exp`, `tanh`, `sin`, `cos`, `pow`, coefficients at a control rate, a partitioned or FFT
convolution for the cabinet) whose output is comparable to the reference by the registry's
markdown section `comparison`. The reverb is held to its measured properties rather than to its
reference waveform (3.5). An implementation that departs from a reference says so in its
`Implementation.lean`.

**The reference arithmetic.** The formulas below are written in this model and the conformance
values were computed with it. No implementation is bound to it: one that follows the formulas
meets those values within 1e-4 (section 11), one that does not is held to the comparison.

1. Signal values are IEEE-754 binary32 ("f32"): every sample, every filter and effect state
   value, every parameter (cutoff, resonance, drive, mixes, volumes, delays, rates, LFO phases),
   and every coefficient named in this document, unless a line says binary64.
2. Every binary operation is one IEEE operation rounded to nearest-even, evaluated left to right
   in the order written (`a + b * c` is `a + (b * c)`; `a * b * c` is `(a * b) * c`), without
   contraction.
3. Transcendental functions (`exp`, `tanh`, `sin`, `cos`, `pow`) are accurate to 1 ulp of their
   type; for a binary32 argument the test values evaluated them in binary64 on the widened
   argument and rounded once. `sqrt` is correctly rounded.
4. Constants written with a decimal point (`0.85`, `0.9995`) are the binary32 value nearest the
   decimal unless the line says binary64. `TAU` is binary32 `6.2831855` (nearest to 2 pi), `PI` is
   binary32 `3.1415927`, `FRAC_PI_4` is binary32 `0.7853982`. `-2 * PI` is computed in binary32.
5. Subnormal numbers are kept, except where the reverb flushes (section 3.5).

**Definitions** used by every formula, exact and reference alike:

6. `clamp(x, lo, hi)` = `lo` if `x < lo`, `hi` if `x > hi`, else `x`.
7. `round(x)` rounds half away from zero. `floor`, `ceil` are the usual. An integer conversion of
   a non-negative float truncates toward zero after the named rounding.
8. `sr` is the sample rate in Hz. `sr_f` is its binary32 value (exact for every rate up to
   16 777 216 Hz). The sequencer uses `sr` as binary64 (`timeline.md`); this document uses `sr_f`.

**Determinism and safety** (every implementation, whatever it substitutes):

- Within one implementation the same input frames and the same commands applied before the same
  frame give the same output samples on every run. The per-sample processing of sections 1 to 5
  never depends on the block size: a quantity computed at a control rate runs on a grid counted
  in frames from the stream's start, never per device block.
- Every output sample is in [-1, 1] (4.7); the clamps of 3 and 4.4 that bound feedback paths and
  the output are kept.
- The reverb flushes its state (3.5). Elsewhere an implementation may flush subnormals to zero
  (FTZ/DAZ) or keep them.
- The callback never blocks, allocates, frees or takes a lock (6.4, 6.6, 7).

### 0.2 Names

- **Buses**: `all` (the master mix), `mic` (live input), `bass` (sub-bass voices), `kanun`
  (melody voices), `drums` (floor-tom voices only, see 4.3), `sym` (sympathetic strings).
  Index order everywhere (`vol` per bus, `.globals.ml`): all=0, mic=1, bass=2, kanun=3, drums=4,
  sym=5.
- **Frame**: one sample per output channel. The engine computes one stereo pair (L, R) per frame.
- **Tick**: a subdivision event that fires while not paused (`timeline.md`). Per-tick parameter
  steps (`+nt` values) advance once per tick.

## 1. VCF (resonant four-pole low-pass, "Moog ladder")

### 1.1 Settings and the bank

One **setting** per bus target: `enabled` (bool), `cutoff` (Hz), `res` (resonance), `drive`,
three per-tick steps `cutoff_step`, `res_step`, `drive_step`, and `wave`.

| Parameter | Range (accepted) | Default | Per-tick clamp |
|---|---|---|---|
| cutoff | 10..22000 Hz | 1200 | 10..22000 |
| res | 0..0.98 | 0.35 | 0..0.98 |
| drive | 0.1..12 | 1.5 | 0.1..12 |
| steps | any number | 0 | |
| wave | sin, tri, squ, saw, mic | sin (mic for the mic target) | |
| enabled | | false | |

The **bank** holds six settings (all, mic, bass, kanun, drums, sym) and a **focus** target
(default all). Target words: `all|mix|master`, `mic|input|live`, `bass|sub|subbass`,
`kanun|qanun|melody`, `drums|drum|kick|kicks`, `sym|tanbura|tambura|sympathetics`
(case-insensitive). The bank's names for display are all, mic, bass, kanun, drums, sym.

**Computing a new setting from a VCF change** (an immediate `vcf`/`cut`/`res`/`drive` command, or
a V| timeline row when it plays; syntax in `commands.md`). Let `t` = the change's target, or the
bank's focus when the change names none; `cur` = the bank's setting for `t`. For each of cutoff,
res, drive, with value change `c` (absent, absolute `n`, `+n`, `-n`, `*k`, `/k`, or step `nt`):

1. `nt`: the step becomes `n` (binary32); the value stays.
2. `+0` (also `-0`): the step becomes 0; the value stays.
3. any other `c`: value = `c` applied to the current value, computed in binary64 from the widened
   current value and rounded to binary32 (`/0` is rejected with "division by zero"). The step
   stays.
4. absent: value and step stay.

Then the value is checked: cutoff in [10, 22000] else "vcf cutoff <v> Hz out of range 10..22000";
res in [0, 0.98] else "vcf resonance <v> out of range 0..0.98"; drive in [0.1, 12] else
"vcf drive <v> out of range 0.1..12" (checked in that order; the first failure rejects the whole
change and nothing changes). `enabled` = the change's on/off when it has one, else `cur.enabled`.
`wave`: for target all, `cur.wave` (the wave is unused there); for mic, always `mic`; otherwise the
change's wave when given, else `cur.wave`.

**Applying a setting to the bank** (exclusivity between `all` and the per-bus filters):

- focus becomes `t`.
- `t` = all: the all setting is replaced, and mic, bass, kanun, drums and sym are each set to
  `enabled = false` (their other values are kept). So `vcf off` (target all) turns every VCF off.
- `t` = any bus: `all.enabled` becomes false and the bus's setting is replaced.

A VCF change rejected in the audio thread (a timeline row whose result is out of range) changes
nothing and is not reported there.

**Per tick**, for each target in the order all, mic, bass, kanun, drums, sym whose setting is
enabled: `cutoff = clamp(cutoff + cutoff_step, 10, 22000)`, `res = clamp(res + res_step, 0, 0.98)`,
`drive = clamp(drive + drive_step, 0.1, 12)` (binary32). Disabled settings do not move.

### 1.2 The filter

Reference algorithm (0.1). Each bus has one **stereo filter**: two independent mono ladders
(left, right) with the same parameters. Six stereo filters (all, mic, bass, kanun, drums, sym).
A mono ladder's state: `cs` (smoothed cutoff), `ct` (target cutoff), `res`, `drive`, `z1..z4`,
constant `as`.

**Creation** (at audio start and at ResetSessionState): `cs = ct = 1200`, `res = 0.35`,
`drive = 1.5`, `z1..z4 = 0`, `as = exp(-1 / (0.005 * sr_f))` (binary32 operations; at 48 kHz
`as` = 0.995842).

**Parameter update without reset** (`update`): `ct = clamp(cutoff, 10, sr_f * 0.45)`,
`res = clamp(res, 0, 0.98)`, `drive = clamp(drive, 0.1, 12)`. `cs` is not touched: the cutoff
glides to `ct` (5 ms time constant).
**Parameter update with reset** (`set`): `update`, then `z1 = z2 = z3 = z4 = 0` (`cs` still not
touched).
**Reset**: `z1..z4 = 0` only.

**Per sample** `y = ladder(x)`, in this order:

1. `cs = ct + as * (cs - ct)`
2. `fc = clamp(cs, 10, sr_f * 0.45)`
3. `g = clamp(1 - exp((-TAU * fc) / sr_f), 0.0001, 0.98)`
4. `k = res * 1.65`
5. `u = clamp(x - k * z4, -8, 8)`
6. `y = tanh(u * drive)`
7. for stage `i` = 1, 2, 3: `zi = zi + g * (y - zi)`; `zi = zi * 0.9995`; `y = tanh(zi)`
8. stage 4: `z4 = z4 + g * (y - z4)`; `z4 = z4 * 0.9995`; `y = z4`
9. output `clamp(y * (1 + 0.15 * res), -1, 1)` (the makeup `1 + 0.15 * res` computed first)

Wave: the filter has no oscillator. A bus setting's `wave` (sin, tri, squ, saw) replaces the
oscillator of the voices routed to that bus while its VCF is on (4.3; waveform formulas in
`synthesis.md`); `mic` means no replacement.

### 1.3 When filters receive parameters

| Event | Bank | Filters |
|---|---|---|
| SetVcfBank (session start, load) | replaced | all six: `set` (with reset) from their settings |
| VCF change (command or V| row) | setting applied as 1.1 | only target `t`'s filter: `set` (with reset); other filters untouched even when their `enabled` was cleared |
| Tick | stepped as 1.1 | all six: `update` (no reset) |
| Quiet frame (4.6) | | all six: reset |
| ResetSessionState | default bank | all six re-created |

A filter runs (its state advances) only on frames where 4.4 calls it.

## 2. Effects settings

| Effect | Parameter (words) | Range | Default | Step |
|---|---|---|---|---|
| flanger (`flanger`, `flange`) | rate (`rate`,`hz`,`speed`) Hz | 0.01..8 | 0.22 | yes |
| | depth (`depth`,`width`) | 0..1 | 0.75 | yes |
| | delay (`delay`,`time`,`ms`) ms | 0.1..10 | 2.8 | yes |
| | feedback (`feedback`,`fb`,`regen`) | -0.95..0.95 | 0.45 | yes |
| | mix | 0..1 | 0.35 | yes |
| chorus (`chorus`, `choir`) | rate Hz | 0.01..8 | 0.7 | yes |
| | depth | 0..1 | 0.55 | yes |
| | delay ms | 5..35 | 18 | yes |
| | mix | 0..1 | 0.32 | yes |
| reverb (`reverb`, `rev`) | mix | 0..1 | 0.18 | yes |
| | decay (`decay`,`room`,`feedback`) | 0..0.98 | 0.65 | yes |
| ping-pong (`delay`, `pingpong`) | time (`time`,`t`,`secs`,`seconds`) s | 0.01..2 | 0.28 | yes |
| | feedback (`feedback`,`fb`) | 0..0.95 | 0.42 | yes |
| | mix | 0..1 | 0.22 | yes |
| cabinet (`cab`, `cabinet`) | model | vintage (`4x12`), modern (`tight`), open (`1x12`, `open-back`) | vintage | |
| | mix | 0..1 | 1 | no (a step is accepted and ignored) |

Every effect is off by default. Value changes follow the same four rules as 1.1 (step `nt`,
`+0` stops the step, others applied in binary64 and rounded). After all values of one change are
applied, every parameter is checked in table order (flanger rate, depth, delay, feedback, mix,
chorus rate, depth, delay, mix, reverb mix, decay, delay time, feedback, mix, cabinet mix); the
first out of range rejects the whole change with the message in `commands.md`. On/off: naming an
effect with parameters, with no argument, or with `on` turns it on; `<effect> off` turns it off;
`fx off` turns flanger, chorus, reverb, ping-pong **and the cabinet** off (parameters kept).

**Active**: the effects chain is active when flanger, chorus, reverb or ping-pong is on (the
cabinet does not count).

**Per tick** (after the VCF tick): for each effect that is on, each stepped parameter becomes
`clamp(value + step, lo, hi)` with its range above, in table order; then the effect processor
receives the new settings (2.1).

### 2.1 Receiving settings

Whenever the processor receives settings (SetFxSettings, an FX change, an F| row, a tick):

1. `n_pp = clamp(round(time * sr_f), 1, L_pp - 1)` (ping-pong delay in samples; `time * sr_f` in
   binary32).
2. If reverb decay changed, recompute the reverb's gains (3.5).
3. If the reverb was off and is now on, clear the reverb state (3.5).
4. If the cabinet model changed, rebuild the impulse response and clear the cabinet history (3.6).
   This applies on every path, F| rows included (see Gaps closed). "Changed" compares the received
   model with the model the cabinet processor uses now (its impulse response), not with the
   previous settings: after ResetSessionState (which restores the default settings, model
   vintage, but keeps the processor's model) a `SetFxSettings` naming vintage rebuilds the
   response when the processor still uses another model.

The flanger, chorus and ping-pong keep their buffers, positions and LFO phases when they are
turned off and on again (a stale tail can sound); the cabinet keeps its history. ResetSessionState
clears every effect state (buffers to 0, positions and phases to 0, the reverb as in 3.5) and
restores default settings; it does not touch the cabinet's history or model (the SetFxSettings
that follows a load sets the model).

## 3. Effect algorithms

Sections 3.1 to 3.4 and 3.6 are reference algorithms (0.1); 3.5 states the reverb's requirements
and then its reference. Every effect's memory is allocated before the audio starts, sized for the
longest delay its range allows (ping-pong 2 s).

### 3.1 Buffers (allocated before the audio starts)

| Buffer | Length (per channel) | 48 kHz | 44.1 kHz |
|---|---|---|---|
| flanger `L_f` | `ceil(sr_f * 0.025) + 4` | 1204 | 1107 |
| chorus `L_c` | `ceil(sr_f * 0.060) + 4` | 2884 | 2650 |
| ping-pong `L_pp` | `ceil(sr_f * 2) + 1` | 96001 | 88201 |

**Fractional read** `read(buf, pos, d)` (length `L`, write position `pos`, delay `d` binary32):
`r = float(pos) - d`; if `r < 0` then `r = r + float(L)`; `i0 = int(floor(r)) mod L`;
`i1 = (i0 + 1) mod L`; `frac = r - floor(r)`; result `buf[i0] * (1 - frac) + buf[i1] * frac`.

**LFO advance**: `next = phase + (TAU * rate) / sr_f`; if `next >= TAU` then `next = next - TAU`.
Phases start at 0.

The chain, when active, is applied to the stereo pair in the order **flanger, chorus, ping-pong,
reverb**, each one skipped (state untouched) while it is off.

### 3.2 Flanger (stereo, one LFO)

Per sample, input (l, r):

1. `lfo = 0.5 + 0.5 * sin(phase)`
2. `base = delay_ms * sr_f * 0.001`; `sweep = base * depth`
3. `d = clamp(base + sweep * (lfo - 0.5) * 2, 1, float(L_f) - 2)`
4. `wl = read(fl, pos, d)`, `wr = read(fr, pos, d)`
5. `fl[pos] = clamp(l + wl * feedback, -1, 1)`; `fr[pos] = clamp(r + wr * feedback, -1, 1)`
6. `pos = (pos + 1) mod L_f`; advance `phase` with `rate`
7. `dry = 1 - mix`; output `clamp(l * dry + wl * mix, -1, 1)`, `clamp(r * dry + wr * mix, -1, 1)`

### 3.3 Chorus (stereo, quadrature-ish LFO pair, no feedback)

1. `lfo_l = 0.5 + 0.5 * sin(phase)`; `lfo_r = 0.5 + 0.5 * sin(phase + PI * 0.67)`
2. `base = delay_ms * sr_f * 0.001`; `sweep = base * depth * 0.75`
3. `dl = clamp(base + sweep * (lfo_l - 0.5) * 2, 1, float(L_c) - 2)`; `dr` likewise with `lfo_r`
4. `wl = read(cl, pos, dl)`, `wr = read(cr, pos, dr)`
5. `cl[pos] = l`; `cr[pos] = r` (unclamped)
6. `pos = (pos + 1) mod L_c`; advance `phase` with `rate`
7. output `clamp(l * (1 - mix) + wl * mix, -1, 1)`, `clamp(r * (1 - mix) + wr * mix, -1, 1)`

### 3.4 Ping-pong delay (cross-feedback)

1. `j = (pos + L_pp - n_pp) mod L_pp`; `a = pl[j]`; `b = pr[j]`
2. `pl[pos] = clamp(l + b * feedback, -1, 1)`; `pr[pos] = clamp(r + a * feedback, -1, 1)`
3. `pos = (pos + 1) mod L_pp`
4. output `clamp(l + a * mix, -1, 1)`, `clamp(r + b * mix, -1, 1)` (the dry signal is not reduced)

An impulse into the left channel returns on the left after `n_pp` samples, then alternates sides
every `n_pp` samples, scaled by `feedback` per pass.

### 3.5 Reverb (replaces upstream)

This is the specification's reverb (Requirements markdown `reverb`). Upstream's two clamped echoes
into one shared buffer are not implemented by anyone. Commands, ranges and defaults:
`reverb on|off`, mix 0..1 (0.18), decay 0..0.98 (0.65). It is the last effect of the chain (3.1),
on the stereo pair, and its output is `dry * (1 - mix) + wet * mix` clamped to [-1, 1].

**Requirements** (every implementation; the registry's reverb properties). With
`T60 = 0.25 * 16^(decay / 0.98)` seconds (0.25 s at decay 0, 4 s at 0.98):

1. **The tail follows its decay.** For an impulse into the reverb with decay d, the wet level
   (RMS over 50 ms) at 1.5 * T60 is at least 60 dB below its level 30..80 ms after the impulse,
   and at 0.5 * T60 it is less than 60 dB below it.
2. **Dense and wide.** For the same impulse into both channels, every wet sample 100..200 ms
   after it is nonzero (no gaps between isolated echoes), and the left and right wet signals there
   correlate with |rho| < 0.3.
3. **Linear and stable.** No clamp, saturation or other nonlinearity inside the reverb (its wet
   output for `a * x` is `a` times its wet output for `x`, 0 < a <= 1), every feedback loop has
   gain below 1, and no two delay lines share samples. The only clamp is the final one on the
   output.
4. **A clean low end.** A steady 40 Hz sine gives a wet level at least 12 dB below the wet level
   of a 1 kHz sine of the same amplitude.
5. **No denormals.** Every value written into reverb state is set to 0 when its magnitude is
   below 1e-15 (-300 dB, inaudible), so a fading tail never slows a block down.
6. **Lifecycle** as stated at the end of this section; all of its memory allocated before the
   audio starts.

**Reference algorithm.** The feedback delay network below meets 1 to 6: two high-pass stages at
120 Hz (requirement 4), four allpasses per channel for diffusion and an eight-line tank with a
Householder feedback matrix, per-line gains below 1 and 5 kHz damping (requirements 1 to 3), and
a wet gain `0.6 / sqrt(T60 / 1 s)` so the wet level stays about the same at every decay. C14 to
C17 check it. An implementation may use it as written or another reverb (another network, other
delay lengths, another precision) that meets 1 to 6; C31 to C35 check those, for every
implementation.

**Constants** (computed in binary64, rounded to binary32 when stored; `sr` binary64):

- `T60 = 0.25 * 16^(decay / 0.98)` seconds (`decay` the widened binary32 value): 0.25 s at 0,
  1.572501 s at 0.65, 4 s at 0.98.
- Delay lengths in samples: `D(ms) = max(1, round(ms * sr / 1000))`, the product formed as
  `(ms * sr) / 1000` in binary64.
- High-pass coefficient `a = exp(-2 pi 120 / sr)`.
- Damping coefficient `c = 1 - exp(-2 pi 5000 / sr)`.
- Allpass delays, left: `D(4.77)`, `D(3.59)`, `D(12.73)`, `D(9.31)` in series in that order;
  right: `D(1.07 * 4.77)`, `D(1.07 * 3.59)`, `D(1.07 * 12.73)`, `D(1.07 * 9.31)` (the factor
  multiplied in binary64 first).
- Tank delays `D_0..D_7` = `D(29.7)`, `D(37.1)`, `D(41.1)`, `D(43.7)`, `D(53.3)`, `D(59.9)`,
  `D(67.7)`, `D(73.3)`.
- Line gains `g_i = 10^(-3 * D_i / (sr * T60))`; wet gain `k = 0.6 / sqrt(T60)`; both recomputed
  whenever decay changes (a command, an F| row, a tick).

| sr | allpass L | allpass R | tank |
|---|---|---|---|
| 48000 | 229, 172, 611, 447 | 245, 184, 654, 478 | 1426, 1781, 1973, 2098, 2558, 2875, 3250, 3518 |
| 44100 | 210, 158, 561, 411 | 225, 169, 601, 439 | 1310, 1636, 1813, 1927, 2351, 2642, 2986, 3233 |

At 48 kHz: `a` = 0.984415, `c` = 0.480297; at decay 0.65, `k` = 0.478471 and `g` = 0.877653,
0.849597, 0.834799, 0.825304, 0.791281, 0.768655, 0.742723, 0.724728.

**State** (binary32): per channel two high-pass stages (`x1', y1', x2', y2'`), four allpass
buffers of their lengths with positions, eight tank lines of `D_i` samples with positions, eight
damping states `z_0..z_7`. A delay buffer of length `D` is read and then written at the same
position, so the value read was written `D` samples earlier; positions then advance modulo `D`.
**Flush**: `flush(v)` = 0 when `|v| < 1e-15`, else `v`. Every value written into state goes
through `flush`.

**Per sample**, input (l, r), mix `m`:

1. For each channel `x` (left then right):
   1. `y1 = flush(a * ((y1' + x) - x1'))`; `x1' = flush(x)`; `y1' = y1`
   2. `y2 = flush(a * ((y2' + y1) - x2'))`; `x2' = y1`; `y2' = y2`
   3. `v = y2`; for each allpass `j` in order: `b = buf_j[p_j]`; `w = v + 0.6 * b`;
      `o = b - 0.6 * w`; `buf_j[p_j] = flush(w)`; advance `p_j`; `v = o`
   4. the channel's diffused input is `v` (`il` for left, `ir` for right)
2. For `i` = 0..7: `s_i = line_i[q_i]`; `z_i = flush(z_i + c * (g_i * s_i - z_i))`.
3. `S = ((((((z_0 + z_1) + z_2) + z_3) + z_4) + z_5) + z_6) + z_7`; `h = S / 4`.
4. For `i` = 0..7: `line_i[q_i] = flush((z_i - h) + in_i)` with `in_i = il` for even `i`, `ir` for
   odd `i`; advance `q_i`.
5. `wet_l = k * (((z_0 + z_2) + z_4) + z_6)`; `wet_r = k * (((z_1 + z_3) + z_5) + z_7)`.
6. Output `clamp(l * (1 - m) + wet_l * m, -1, 1)`, `clamp(r * (1 - m) + wet_r * m, -1, 1)`. This is
   the reverb's only clamp; nothing inside it saturates.

**Lifecycle** (every implementation): while off it does not run and its state is not touched.
Turning it on after it was off (reverb on, any reverb command, an F| row, a settings
replacement), and ResetSessionState, clear all of its state (in the reference: every buffer,
`x', y'`, `z_i` to 0, every position to 0) so it starts from silence, with no tail left from
before. All of its memory is allocated when the audio starts, for the stream's `sr`.

### 3.6 Cabinet (live input only)

**Impulse response** for model parameters (low Hz, high Hz, resonance Hz, damping):
vintage (85, 5200, 115, 32), modern (105, 6400, 145, 42), open (70, 7200, 92, 25). All binary32:

1. `s = max(sr_f, 8000)`
2. `N = clamp(round(s * 0.006), 64, 384)` (6 ms of samples; 288 at 48 kHz, 265 at 44.1 kHz, 64 at
   8 kHz and below, 384 from 64 kHz up)
3. `alpha = 1 - exp(((-2 * PI) * high) / s)`; `beta = exp(((-2 * PI) * low) / s)`
4. `lp = 0`, `hs = 0`. For `n` = 0..N-1:
   1. `t = float(n) / s`
   2. `e = imp + sin(((2 * PI) * resonance) * t) * exp((-damping) * t) * 0.22`, `imp` = 1 for
      `n` = 0 and 0 otherwise, the product formed as `(sin(..) * exp(..)) * 0.22` and added last
   3. `lp = lp + alpha * (e - lp)`
   4. `hp = lp - hs`; `hs = lp + beta * hp`
   5. `h[n] = hp * exp(-70 * t)`
5. `peak = max(max_n |h[n]|, 0.000001)`; every `h[n] = h[n] / peak` (peak-normalized: the largest
   magnitude is exactly 1).

The response depends only on the model and `sr`; its length does not depend on the model, so a
model change never reallocates.

**Processing** (history ring of `N` samples, position `p`, mix `m`), only while the cabinet is on;
while off the input passes unchanged and the history is not written:

1. `hist[p] = x`
2. `wet = 0`; `j = p`; for `n` = 0..N-1: `wet = wet + hist[j] * h[n]`; `j = j - 1`, or `N - 1`
   when `j` was 0 (accumulated in this order)
3. `p = (p + 1) mod N`
4. output `x * (1 - m) + wet * m` (the caller clamps)

## 4. The output callback

### 4.1 Callback steps

Each output callback, for a block of `F` frames:

1. **Trim the live input backlog** (5.3).
2. **Drain commands**: receive without blocking until the queue is empty; apply each in order
   (section 7).
3. For each frame, in order: the sequencer step, control rows, retuning and voice spawning
   (`timeline.md`, `synthesis.md`), the tick of 1.1 and 2 when a subdivision event fires while
   not paused, then the removal of voices that finished on an earlier frame, then 4.2 to 4.7.

### 4.2 Live input stage (every frame, also on quiet frames)

1. Take one input frame `(in_l, in_r)` from the input queue, or `(0, 0)` when it is empty or there
   is no input device.
2. Meter peaks: `peak_l = max(peak_l, |in_l|)`, `peak_r = max(peak_r, |in_r|)` (8).
3. Latency estimate when a frame was taken (8).
4. **Raw input** by route (`nam input`): left `raw = in_l`; right `raw = in_r`; both/stereo (the
   default) `raw = (in_l + in_r) * 0.5`.
5. If a NAM model is loaded, it processes `raw * nam_gain` on every frame, also while bypassed
   (its state advances); `modeled = clamp(model output, -1, 1)`. NAM is **active** when it is
   enabled and a model is loaded.
6. `live = modeled` when NAM is active, else `live = raw` (no clamp here; no parallel clean
   signal).
7. `live = clamp(cabinet(live), -1, 1)` (the cabinet passes `live` unchanged when off).
8. Meter peak `peak_nam = max(peak_nam, |live|)`; publish meters when due (8).

### 4.3 Voice routing

Let `ALL` = `all.enabled`. For each sounding voice, in voice-list order (`synthesis.md`):

1. Its bus target: sub-bass -> bass, melody -> kanun, floor tom -> drums; snare, crash and the
   phrase-change accent have none.
2. Its **setting**: none when `ALL`; otherwise the bank setting of its target when that is
   enabled; otherwise none.
3. Its sample `s` = the voice's next sample (`synthesis.md`), with the oscillator replaced by the
   setting's wave when there is a setting and its wave is not `mic` (default `sin`).
4. Pan law: `angle = (pan + 1) * FRAC_PI_4`; `left = s * cos(angle)`; `right = s * sin(angle)`;
   `mono = (left + right) * 0.5`.
5. Sympathetic drive sums (`synthesis.md`): sub-bass adds `mono` to `sym_bass`, melody to
   `sym_kanun`, floor tom, snare and crash to `sym_drums`; the phrase-change accent to none.
6. Bus sums: with a setting, `(left, right)` is added to the bass, kanun or drums bus pair of
   its target; with none, to the **dry** pair.

All sums start at 0 each frame and accumulate in voice order.

### 4.4 Mix (per frame, after 4.2 and 4.3)

1. **Sympathetic strings**: `sym = strings(live, sym_kanun, sym_bass, sym_drums)` when `sym` is
   on, else `strings(0, 0, 0, 0)` with the bridge closed (ringing strings still decay into the
   output; `synthesis.md`).
2. Live input: when not `ALL`, `mic_l = mic_r = live`; when `ALL`, `live` is added to both dry
   channels.
3. Sympathetic output: when `ALL`, `sym` is added to both dry channels; else when `sym`'s VCF is
   enabled, `sym_bus_l = sym_bus_r = sym`; else `sym` is added to both dry channels.
4. `(L, R) = dry`.
5. When not `ALL`:
   1. `post_mic` = the mic filter of `(mic_l, mic_r)` when the mic VCF is enabled, else
      `(mic_l, mic_r)`.
   2. For bus in the order bass, kanun, drums, sym: when its VCF is enabled,
      `(fl, fr)` = its filter of its bus pair; `L = L + fl * vol_bus`; `R = R + fr * vol_bus`.
      A bus whose VCF is off has already gone into dry, unscaled by its `vol`.
6. When the effects chain is active (2): `(L, R) = fx(L, R)` (3.1 order).
7. `(L, R) = (softclip(L * vol), softclip(R * vol))` where
   `softclip(x)`: `d = x * 0.85`; result `tanh(d + 0.2 * (d * d * d))`.
8. When `ALL`: `(fl, fr)` = the all filter of `(L, R)`; `L = clamp(fl * vol_all, -1, 1)`,
   `R = clamp(fr * vol_all, -1, 1)`. Otherwise `L = clamp(L, -1, 1)`, `R = clamp(R, -1, 1)`.
9. When not `ALL`: `gm = vol * vol_mic`; `L = clamp(L + clamp(post_mic_l, -1, 1) * gm, -1, 1)`;
   `R` likewise.
10. **Dry mix** with `dd = dry_percent / 100` clamped to [0, 1] (binary32):
    `L = clamp(L * (1 - dd) + raw * dd, -1, 1)`; `R = clamp(R * (1 - dd) + raw * dd, -1, 1)`.
    `raw` is 4.2 step 4: the selected interface input, untouched by NAM, cabinet, VCF, FX or gain.

`vol` is the master volume and `vol_<bus>` the per-bus volumes (0..2, default 1; `commands.md`).
The ordering in `book/buses-effects-order.png` is a sketch; this list is normative (the all VCF
comes after the effects and the soft clip).

### 4.5 Output channel mapping

The device frame has `C` channels. `C >= 2`: channel 0 = L, channel 1 = R, channels 2.. = 0.
`C = 1`: channel 0 = `(L + R) * 0.5`. Output samples are binary32; a device that needs another
sample format receives each value converted from the binary32 value, saturating at full scale.

### 4.6 Quiet frames

After 4.2, a frame is **quiet** when all of these hold: there is no input device, no voice is
sounding, the effects chain is not active, `sym` is off, the sympathetic strings have no energy
(`synthesis.md`), the all VCF and the mic VCF are off, and NAM is not active. On a quiet frame all
six filters are reset (1.3), every output channel is 0, and 4.3 to 4.5 are skipped (the
sympathetic strings do not run). The decision is made for every frame, never once per block (a
voice starting inside a block is never silenced). This is the wording `synthesis.md` section 9
step 8 uses.

### 4.7 Invariants

- Every output sample is in [-1, 1] (4.4 steps 8 to 10 and 4.5).
- With `vol`, every `vol_<bus>` at 1, dry 0, everything else off, no voices and NAM off, the
  output equals `clamp(raw, -1, 1)` on both channels.
- The reverb is linear in its input (3.5); the only nonlinear stages are the VCF, the soft clip,
  NAM and the clamps.

## 5. Live input

### 5.1 Device and format

The live input is the system's default input device (Linux: ALSA `default` or the platform API's
default capture endpoint; macOS: the default input device). It is opened as 32-bit float
samples; when the device (with the platform's own conversion) cannot deliver 32-bit float, there
is no live input. Channels: the device's default channel count (2 when the API has no default).
Each captured frame becomes a pair: `left` = channel 0, `right` = channel 1, or `right = left`
when the device has one channel. Further channels are ignored.

No input device, or one that fails to open or start: the app runs without live input
(`raw = 0`, quiet frames possible, 4.6), with no message.

### 5.2 Rate and buffer

The input is asked for the output's rate when the device supports it (same channel count, f32);
otherwise it runs at its own default rate and the app writes to stderr before the TUI starts
`warning: input runs at <in> Hz but output at <out> Hz; use the same interface for input and
output, at the same rate in Audio MIDI Setup`. **There is no resampling**: one captured frame is
consumed per output frame whatever the rates, and 5.3 keeps the latency bounded when the input
runs fast; a slow input yields `(0, 0)` frames when the queue is empty.

The input buffer is the output's chosen buffer size (6.2) clamped to the input device's supported
range. If the device refuses that buffer, the app writes `warning: input rejected <n> frames at
<rate> Hz (<error>); using device default` and opens the device with its default configuration.

### 5.3 The input queue and the backlog bound

The capture side pushes each frame (with its capture time, 8) into a single-producer
single-consumer queue of **16384 frames** without blocking; a frame that does not fit is dropped
(the newest are lost when full). It also records the frame count of the last capture chunk, `I`.

At the start of every output callback of `F` frames, before the commands are drained:
`B = max(3 * F, I + F)`; while the queue holds more than `B` frames, drop the oldest. Then the
callback takes one frame per output frame (4.2). So no frame is handed to the callback while
more than `B` earlier frames wait (Requirements "Live input never lags behind a backlog").

An implementation whose platform delivers capture synchronously in the output thread (reading the
capture device once per output block) satisfies this section when it hands at most `B` frames of
backlog to the callback and drops older ones the same way.

## 6. Devices

### 6.1 Output device

The output is the system's default output device. Its default configuration gives the sample
rate `sr` and channel count `C`; when the platform API has no default (ALSA `default` PCM), the app
asks for 48000 Hz and 2 channels and uses what the device grants. No output device: in TUI mode
startup fails with the error `no audio output device` (exit status nonzero); in command-line mode
(`terminal.md`) the app writes `audio output unavailable (<error>); continuing command mode
without live playback` and `to hear live playback, run maqam-live in an environment with an audio
device` to stderr and continues without audio. A stream error during playback is written to
stderr as `audio error: <text>`.

### 6.2 Buffer size

`--bufsize=<frames>` (default 64; an unparsable value prints `Failed to parse: <error>` and keeps
64) is the requested period. When the device reports a supported range `[min, max]`, the request
is `clamp(bufsize, min, max)`; otherwise `bufsize` itself. Before opening the stream the app prints
`Requested buffer size: Fixed(<n>)` to stderr (`terminal.md` 1, never stdout, so it does not
disturb the TUI). The callback must accept any block length the
device actually delivers.

### 6.3 Underruns

Every underrun of the output device is counted (an atomic 64-bit counter, starting at 0) before
the app recovers from it: on ALSA a write returning `-EPIPE` (the count increments, then the
stream is recovered and the write retried); on CoreAudio and other pull APIs a block whose device
sample time is more than 0.5 frame past the end of the previous block (a backwards jump, a device
restart, is not counted); on other APIs whatever the driver reports as an xrun. The terminal
header shows the count from the first underrun on (`terminal.md`). The count is never reset while
the app runs.

### 6.4 Real-time scheduling and memory

- Before the output device starts, every page the callback uses is resident: lock all current and
  future mappings in RAM where the system allows it (Linux `mlockall(MCL_CURRENT | MCL_FUTURE)`);
  where it does not (macOS), write every buffer the callback uses once first and render one
  silent block before starting the device, with the sequencer not yet started so the block spawns
  and advances nothing. The bench writes every buffer once but renders no such block (it would
  advance playback); on macOS it reports `memory_locked` false.
- The thread that runs the callback asks once, before its loop and never from inside the callback,
  for real-time scheduling: Linux `SCHED_FIFO` at priority 10, else RealtimeKit
  (`MakeThreadRealtimeWithPID`, priority 10, after setting `RLIMIT_RTTIME` to 200000 us); macOS
  the Mach time-constraint policy (period = block duration, computation at most half of it), which
  CoreAudio's own I/O thread already has. Where real-time scheduling is refused, an implementation
  may lower the thread's timer slack (Linux `prctl(PR_SET_TIMERSLACK, 1)`); this is free-tier and
  reported nowhere. Failure to get either is not an error; the bench reports
  what it got (`fifo`, `rtkit`, `mach`, `none`) and whether memory was locked.
- The callback never blocks: no lock other than a try-lock, no blocking channel send or receive,
  no file, terminal, network or process operation, no allocation and no freeing (7).

### 6.5 Offline render and bench

**Render.** `--render` runs this output path (sections 1 to 4, with `synthesis.md` section 9)
without devices: `sr` = `--rate`, no input device (`raw = 0`, quiet frames possible), the session
loaded and every row sent to the engine before the first frame (the environment: `services.md`
2.3), and each frame's mono sample `(L + R) * 0.5` written as 32-bit float. Its length follows
from the frames of n cycles as `timeline.md` 6 defines them, by the one stop rule of `services.md`
2.3 (the 64-frame blocks that contain them, at most 600 * rate frames); this document adds no stop
rule of its own. With `--onsets <path>` the render also writes the onset record of `synthesis.md` 3.4.
Within one implementation a render writes the same samples on every run; between implementations
renders are compared by the registry's markdown section `comparison` (equal frame counts, equal
onset records, comparable levels and band energies).

**Bench.** `--bench` (`terminal.md` 1.2) runs the same path against the null device of the
registry's markdown section `comparison`, with the requested frames per block and 6.4 applied to
the timed thread. Its environment is the render's (`services.md` 2.3: no globals file, no MIDI,
no network, the session's NAM rows kept as rows without NAM effect), except:

1. **Input.** A live input is present and deterministic: the input frame `n` (counted from 0 at
   the first frame of the run) is `in_l = in_r = 0.5 * sin(2 pi * 82.4069 * n / sr)` on both
   input channels (computed in any precision; route both, so `raw` is the same sine). The bench
   supplies one input frame per output frame, so the queue of 5.3 never holds a backlog.
2. **NAM.** With `--nam <capture.nam>` the capture is loaded (`nam.md` 6) and installed with
   `SetNamModel` before the first block: NAM is enabled and active, gain 1, route both, so the
   same signal goes into the NAM capture and `live` is its output. Without `--nam`, NAM is off.
   A capture that cannot be read or does not build ends the bench before the run with exit 1
   (`terminal.md` 1.2, 1.5).
3. **Sympathetic strings and reverb.** After loading the session and before the first block, the
   bench executes the command lines `sym on` and `reverb on`, in that order, once, as typed
   commands (`commands.md`: each appends its control row and sends its audio commands). Session
   rows then apply as usual when the sequencer reaches them (a later `sym off` or `reverb off`
   row turns them off).

### 6.6 Performance (hard requirement)

Performance is required in every tier and is not traded for fidelity to a reference:

- The callback never blocks, allocates, frees or takes a lock (6.4, 7).
- `--bench <session> --frames 64 --rate 48000 --nam patches/bench-a2.nam`, with the input, the
  sympathetic strings and the reverb of 6.5, reports `deadline_misses` 0: no block of protocol
  `AudioPeriod` is Skipped (registry proof "No missed audio deadline").
- The reference algorithms of this document, `synthesis.md` and `nam.md` fix what is heard, not
  how it is computed. Where following one would miss a deadline in some language, the
  implementation substitutes a cheaper comparable algorithm (f32 instead of f64, SIMD,
  approximations of transcendental functions, coefficients at a control rate counted in frames,
  a partitioned convolution, another reverb meeting 3.5's requirements, block-wise NAM inference,
  ...) and records the substitution in its `Implementation.lean`. A substitution never changes an
  exact-tier result (pitch, timing, the onset record, messages, files).
- `callback_p99_us` and `callback_max_us` of the bench are how implementations are compared for
  performance (registry markdown `comparison`).

## 7. Audio commands

The app sends commands to the audio thread over a bounded channel of 512; the App never blocks on
it and keeps, in order, what does not fit (`timeline.md` 5.7, "Sending audio commands"). The callback
receives with a non-blocking try-receive only, at the start of each callback (4.1), takes every
command it can, applies each in order, and allocates nothing. Anything a command releases (a
replaced NAM model, removed timeline rows) is handed back to a non-real-time thread to free;
resets happen in place in preallocated memory.

The names are those of `commands.md` 1.1 (AudioCmd) and `nam.md`.

| Command | Effect on the signal chain |
|---|---|
| `AddPhrase(row)`, `RemovePhrase(id)`, `InsertPhrase(pos, row)`, `ReplacePhrase(row)`, `Rotate`, `MovePhrase(id, down)`, `SetCurPhrase(pos)`, `QueueNextPhrase(id)` | `timeline.md` |
| `SetBpm(x)`, `SetSustain(x)` | `timeline.md`, `synthesis.md` |
| `SetPaused(b)` | ticks stop (no VCF/FX steps) while paused; `timeline.md` |
| `SetVcfBank(bank)` | bank replaced; all six filters `set` (1.3) |
| `SetVcf(change)` | 1.1 computed against the bank and applied; target filter `set`; rejected silently when out of range |
| `SetFxSettings(settings)` | settings replaced; 2.1 (cabinet model included) |
| `SetFx(change)` | computed against the current settings (2); when valid, settings replaced and 2.1; rejected silently otherwise |
| `SetNamModel(model)` | installs a loaded model in place of the current one (released as above); NAM enabled; publishes NAM active true and NAM status 1 |
| `ClearNamModel` | unloads the model (released as above); publishes NAM active false and NAM status 0 |
| `SetNamEnabled(b)` | enabled flag (on/off bypass); publishes NAM active (= enabled and a model is loaded) and status 0 (no model), 1 (enabled) or 5 (bypassed) |
| `SetNamGain(x)` | `nam_gain = clamp(x, 0, 100)` |
| `SetNamInput(route)` | left, right or stereo (both) route of the raw input (4.2) |
| `NamLatencyProbe(route)` | the latency request of `nam latency` for the left or right input: answered at the next frame that takes an input frame (8), with a non-blocking send |
| `SetVol(x)` | master `vol` |
| `SetBusVol(bus, x)` | `vol_<bus>` |
| `SetDry(percent)` | `dd = clamp(percent / 100, 0, 1)` |
| `SetSympathetics(b)`, `SetSympatheticDecay(x)`, `SetSympatheticGain(x)`, `SetSympathetic(change)` | `synthesis.md` section 7 |
| `Clear` | timeline and voices cleared (`timeline.md`); the signal chain is untouched |
| `ResetSessionState` | NAM model none, NAM disabled, gain 1, route both, NAM active false and status 0; sympathetics off and re-initialized; VCF bank default and all six filters re-created; FX settings default and every effect state cleared (2.1); dry 0. Not reset: `vol`, the bus volumes, paused, the cabinet history and model |

Control rows (B, S, V, F, L, D, N, Y) reached by the sequencer apply the same effects at their
frame (`timeline.md`), including the FX change's 2.1 steps.

## 8. Values published to the terminal

The audio thread publishes through atomics with relaxed ordering (never a lock):

| Value | Meaning | When |
|---|---|---|
| input level left, right | peak `|in_l|`, `|in_r|` since the last publication, as `round_down(min(peak, 4) * 1000000)` (u32) | every `10 * sr` frames processed |
| NAM output level | peak `|live|` (4.2 step 7) likewise | same |
| latency left, right (us) | the smoothed capture-to-playback latency, `max(1, round(ms * 1000))`; 0 = unknown | same, when an estimate exists |
| NAM active, NAM status | 7 | when a NAM command is applied, and when an N row reached in playback applies (`timeline.md` 4.4: it changes `enabled`), with the same values as `SetNamEnabled` |
| underruns | 6.3 | at each underrun |
| current row, subdivision, plays, next/exit row, jump value | `timeline.md` | per frame |

After a publication the three peaks restart at 0. Latency: for each frame taken from the input
queue, `measured_ms` = the device's playback time of the current output block minus the capture
time of that frame's chunk, in ms (binary64); when the platform gives no timestamps, the estimate
is the capture chunk's duration plus the output device's reported playback delay. The smoothed
value is `measured_ms` for the first frame, then `0.9 * previous + 0.1 * measured_ms`. A pending
latency measurement is answered with `measured_ms` of the next frame taken, or with the error
`audio device timestamps use incompatible clocks` when the two times cannot be compared.

## 9. Negative requirements and their controls

| Must never | Control | Negative test |
|---|---|---|
| an output sample outside [-1, 1] | final clamps 4.4 steps 8 to 10 | C18, C21 |
| block, allocate or free in the callback | preallocation, try-receive, release to the app | run sessions through the callback with a failing allocator |
| a missed audio deadline at 64 frames and 48 kHz with the bench capture (`nam.md` 6.12), the strings and the reverb | 6.6: nothing blocking in the callback, preallocation, cheaper comparable algorithms where needed | C38 |
| a reverb nonlinearity, feedback gain >= 1, shared lines | 3.5 requirement 3 (reference: `g_i < 1`, Householder matrix, separate lines) | C14, C17, C33 |
| a reverb tail that ignores its decay | 3.5 requirement 1 | C31 |
| a sparse or narrow reverb | 3.5 requirement 2 | C32 |
| a reverb that muddies the low end | 3.5 requirement 4 (reference: two 120 Hz high-pass stages) | C34 |
| reverb denormals | `flush` on every state write | C15, C35 |
| live input behind more than `B` frames | 5.3 trim | C25 |
| a silent underrun | 6.3 counter | C30 |
| a stale reverb tail after off/on or a load | 3.5 lifecycle | C16 |
| a sounding voice silenced by a per-block quiet decision | 4.6, decided per frame | C36 |

## 10. Gaps closed

1. **Reverb**: replaced (3.5) by requirements measured on its output (the registry's reverb
   properties) and a reference network that meets them; the network's details are the
   reference, not a requirement on every implementation.
2. **Arithmetic** (0.1): upstream is f32 throughout and leaves libm, contraction and subnormals
   to the platform. Here the exact tier is computed as written; every sample value is comparable
   to a reference whose arithmetic fixes the test values, deterministic within one
   implementation; no implementation has to match another bit for bit.
3. **Underruns** were not counted upstream (cpal hides them); 6.3 fixes detection per platform,
   following the Zig port's evidence (ALSA `-EPIPE`, CoreAudio sample-time jumps).
4. **Real-time scheduling and memory locking** were absent upstream; 6.4 states them.
5. **No allocation or freeing in the callback**: upstream grows vectors, re-creates the effect
   processor and sympathetic bank on ResetSessionState and drops NAM models in the callback; 7
   requires in-place resets and release to the app.
6. **Cabinet model on F| rows**: upstream changes the model only for immediate commands and
   settings replacement; an F| row `cab modern` turned the cabinet on with the previous model's
   response. Here every path applies the model (2.1 step 4).
7. **Channels beyond two** were left untouched upstream; they are 0 (4.5).
8. **Device defaults** where the API has none (ALSA `default`): 48000 Hz, 2 channels (6.1).
9. **Input**: no resampling, one frame per output frame (upstream); a non-float input means no
   input (upstream disables it); the synchronous-capture variant is allowed (5.3).
10. **Meter publication** every `10 * sr` frames instead of upstream's 10 s of wall clock (same
    period live, deterministic, no clock read per sample).
11. **Latency without device timestamps** (ALSA, CoreAudio as used by the Zig port): estimated as
    in 8.
12. **Per-bus volumes**: `vol bass|kanun|drums|sym` scale only while that bus's VCF is on; with the
    VCF off the bus mixes into dry unscaled (upstream, kept). `vol mic` always applies (without
    `vcf all`); `vol all` applies only with `vcf all`.
13. **Drums bus** carries floor-tom voices only; snare and crash always mix into dry (upstream).
14. **The all VCF** runs after the effects and the soft clip, not before the effects as the book
    diagram suggests (4.4).
15. **Turning on a per-bus VCF replaces that bus's oscillator** with the setting's wave, `sin` by
    default, so `vcf kanun 800` also turns the melody's FM tone into a sine (upstream, kept).
16. **Quiet frames** zero the output and reset the filters (upstream, kept; 4.6), decided for
    every frame.
17. **Render path** (6.5): the live chain without input, mono `(L + R) / 2`, as the Zig port does;
    its length follows from the frames of n cycles (`timeline.md` 6) by the stop rule of
    `services.md` 2.3; the mp4 recording keeps its own loop (`services.md`).
18. **Bench input** (6.5): defined so every implementation's bench does the same work: a
    deterministic 82.4069 Hz sine at 0.5 on both input channels (into the NAM capture with
    `--nam`), with `sym on` and `reverb on` applied once as typed commands.
19. **The deadline at 64 frames** (6.6): upstream's reverb stutters at 64-frame buffers. Here the
    deadline is a hard requirement, and an implementation substitutes a cheaper comparable
    algorithm wherever a reference would miss it.
20. **Warm-up and timer slack** (6.4): the silent warm-up block now starts nothing, the bench
    skips it and reports `memory_locked` false on macOS, and lowering the timer slack when
    real-time scheduling is refused is allowed.

## 11. Conformance tests

`sr` = 48000 unless stated. Inputs are fed one sample per step from a freshly created stage.
Printed values are rounded to 6 decimals.

**Which checks are exact.** The settings and commands (C6, C7, C28), `n_pp` (C13, C28), the
backlog (C25), the channel mapping (C27), the underrun count (C30), the quiet frames (C26, C36),
the bench setup (C37, its samples to 1e-4) and the deadline (C38) are exact, and so are the
reverb's requirements (C31 to C35) and its lifecycle (C16), for every implementation. **Every
other value checks the reference algorithm**: an implementation that follows the reference meets
it within 1e-4; one that realizes a stage differently replaces those checks with the comparison
criteria of the registry's markdown section `comparison` (for the reverb: C31 to C35) and says so
in its `Implementation.lean`.

**C1 soft clip.** `softclip` of 0.1, 0.5, 1.0, 2.0, -2.0, 4.0 gives 0.084918, 0.413937,
0.749943, 0.990690, -0.990690, 1.000000.

**C2 ladder step.** Default ladder (1200 Hz, res 0.35, drive 1.5) after `set`, input 0.5 every
sample: outputs 0..7 are 0.000297, 0.001308, 0.003454, 0.007096, 0.012495, 0.019802, 0.029058,
0.040209; output 47 is 0.391818; outputs 479 and 4799 are 0.372487.

**C3 ladder impulse, 44.1 kHz.** Ladder at sr 44100 `set` to cutoff 900, res 0.65, drive 3.5;
input 1 then 0: outputs 0..7 are 0.000659, 0.002216, 0.004657, 0.007822, 0.011478, 0.015367,
0.019236, 0.022854; the maximum of outputs 0..2000 is 0.031536 at index 12, the minimum -0.025935
at index 30. After 3 s of zeros every output is below 0.001 in magnitude.

**C4 cutoff glide.** A fresh ladder `set` to cutoff 5000 (res 0.35, drive 1.5): `cs` after one
sample is 1215.800537, after 240 samples 3602.064453.

**C5 cutoff clamp.** `set` cutoff 22000 at sr 48000 gives `ct` = 21600; `as` = 0.995842.

**C6 bank exclusivity.** From the default bank: `vcf bass 500` then `vcf kanun 700` leaves bass and
kanun enabled and focus kanun; then `vcf off` leaves all six disabled; `vcf mic 800` after
`vcf 900` (all) leaves all disabled and mic enabled. `res 0.5` then changes the mic setting (the
focus).

**C7 VCF ticks.** `vcf bass 1200`, `vcf bass cut=+100t`, then 3 ticks: bass cutoff 1500.
`vcf bass cut=+0` then 3 ticks: 1500. `vcf bass 21950`, `vcf bass cut=+100t`, 1 tick: 22000. A
step and a value for the same parameter in one change: the later word wins (`vcf bass 900
cut=+100t` sets only the step, the cutoff stays). A disabled setting's steps do not move it.

**C8 cabinet response.** At 48 kHz every model has `N` = 288; the first six coefficients are
vintage 0.676958, -1.000000, 0.822135, -0.893225, 0.843134, -0.850058 (last -0.024736);
modern 0.646312, -1.000000, 0.830571, -0.882050, 0.843747, -0.839168 (last -0.010660);
open 0.626472, -1.000000, 0.843174, -0.889528, 0.860271, -0.857271 (last -0.043557). Index 1 is
the peak in each.

**C9 cabinet length.** Vintage at 44100: `N` = 265, first two 0.664331, -1.000000; at 8000 and at
4000: `N` = 64, first two 0.531272, -1.000000; at 96000: `N` = 384, first two 0.781046, -1.000000.

**C10 cabinet processing.** Vintage on, mix 1, input 1, 0, 0: output 0.676958, -1.000000,
0.822135. Mix 0.5: 0.838479, -0.500000, 0.411068. Modern, mix 1, input 0.5 constant: 0.323156,
-0.176844, 0.238442, -0.202583, 0.219290. Cabinet off: input 0.25 gives 0.25 and the history is
not written.

**C11 flanger impulse.** Flanger on with defaults, impulse 1 on both channels: left output 0.65 at
0, 0.073871 at 134, 0.277160 at 135, 0.027230 at 269, 0.107911 at 270, 0.023281 at 271, and 0 at
every other index below 400; right equals left.

**C12 chorus impulse.** Chorus on with defaults, impulse 1 on both: left 0.68 at 0, 0.278359 at
893, 0.052031 at 894; right 0.68 at 0, 0.315273 at 1150; all other samples below 1500 are 0.

**C13 ping-pong.** Ping-pong on with defaults: `n_pp` = 13440 (12348 at 44.1 kHz). Impulse 1 on
the left only: left 1 at 0, 0.22 at 13440, 0.038808 at 40320; right 0.0924 at 26880; all other
samples below 45000 are 0.

**C14 reverb constants.** At 48 kHz the delay lengths, `a`, `c`, `k` and `g_i` are those of the
table in 3.5. Decay 0: T60 0.25, `k` 1.200000, `g_0` 0.440048, `g_1` 0.358715. Decay 0.98: T60 4,
`k` 0.300000, `g_0` 0.949989, `g_1` 0.937933. Every `g_i` is below 1.

**C15 reverb impulse.** Reverb on alone (decay 0.65, mix 0.18), impulse 1 on both channels: output
0.82 on both at 0 and exactly 0 at 1..1425 (left) and 1..1780 (right); left 0.004560, 0.002227,
0.001019 at 1426, 1427, 1428; right 0.004414, 0.002156, 0.000986 at 1781, 1782, 1783; at 2000
(0.001398, 0.000142); at 3999 (-0.000170, -0.000055). After 10 s of zeros every state value is
exactly 0 (flush).

**C16 reverb restart** (every implementation). Run C15 for 2000 samples, `reverb off`,
`reverb on`, then the C15 impulse: the outputs equal those of a freshly created reverb from index
0 (C15's, for the reference). The same after ResetSessionState.

**C17 reverb linearity.** For the C15 setup with mix 1, the output for impulse 0.5 is exactly half
the output for impulse 1 at every index below 10000 (the input clamp never engages).

**C18 mic bus.** Engine with no voices, NAM off, cabinet off, every VCF and effect off, `vol` 1,
input frames (0.5, 0.5), route both: output (0.5, 0.5). With `vol` 2 and `vol mic` 0.75: (0.75,
0.75). Input (1.5, 1.5): (1.0, 1.0).

**C19 master and mic sum.** Dry pair (1.0, -0.5) from voices (inject the bus sums), live 0.5, `vol`
1: output (1.000000, 0.086063). With dry 25 %: (0.875000, 0.189547).

**C20 dry route.** Input (0.8, 0.2), route left, dry 100: output (0.8, 0.8); route right: (0.2,
0.2); route both: (0.5, 0.5).

**C21 vcf all.** `vcf 1200 0.35 1.5` (all, after `set`), live 0.5 constant, no voices, `vol` 1:
the live input joins dry, `softclip(0.5)` = 0.413937 enters the all filter, outputs 0.000258,
0.001138, 0.003008; after 1 s 0.320325. `vol mic` has no effect in this setup.

**C22 vcf mic.** Mic VCF on with defaults, live 0.5 constant, `vol` 1: outputs 0.000297, 0.001308,
0.003454 (C2's values: the mic bus bypasses the soft clip).

**C23 flanger through the soft clip.** Flanger on, dry pair impulse 1 on both, `vol` 1: left
output 0.527179 at 0, 0.062757 at 134, 0.233796 at 135.

**C24 bus volume.** `vcf bass 500`, `vol bass 0`: the bass bus contributes exactly 0 to the mix
(inject a bass pair of 1.0: the output equals that with a bass pair of 0). `vcf bass off`,
`vol bass 0`: the sub-bass voices go to dry and sound unscaled.

**C25 backlog.** Output block 64, last input chunk 256, queue holding 1000 frames at the start of a
callback: 680 oldest frames are dropped (`B` = 320). Block 64, chunk 32, queue 300: 108 dropped
(`B` = 192). Queue at 16384 with capture pushing: the pushed frame is dropped, never waited for.

**C26 quiet frames.** No input device, no voices, everything off: every output channel is exactly
0 and the filters' `z` are 0. Same with an input device present and zero input: the frame is
processed (not quiet) and still outputs 0.

**C27 mono and multichannel devices.** L = 0.5, R = -0.1: a 1-channel device gets 0.2; a
4-channel device gets 0.5, -0.1, 0, 0.

**C28 FX ticks.** `delay time=0.01`, `delay time=+0.5t`, then 5 ticks: time 2 (clamped), `n_pp` =
96000 at 48 kHz. `flanger feedback=0.9`, `flanger feedback=+0.1t`, 1 tick: 0.95. `cab mix=+0.1t`
is accepted and the mix never moves.

**C29 cabinet on a timeline row.** A session with the row `cab modern` reached by the sequencer
while the model is vintage: the next sample uses the modern response with cleared history (C10's
modern values for input 0.5).

**C30 underrun count.** A device double that reports one `-EPIPE` (or a sample-time jump of 256
frames) increments the counter to exactly 1, and the next block is still rendered.

The reverb's requirements (3.5), for every implementation. "Reverb alone" means every other effect,
VCF, voice and input off, the reverb fed directly; `T60 = 0.25 * 16^(decay / 0.98)` s; "the
level at t" is the RMS of one wet channel over [t, t + 50 ms); each check holds for the left and
the right channel and for decay 0, 0.65 and 0.98.

**C31 reverb tail.** Reverb alone, mix 1, impulse 1 on both channels at index 0, then zeros: the
level at 1.5 * T60 is at least 60 dB below the level over 30..80 ms after the impulse, and the
level at 0.5 * T60 is less than 60 dB below it.

**C32 reverb density and width.** Reverb alone, decay 0.65, mix 1, impulse 1 on both channels:
every left and right output sample at indices 4800..9599 (100..200 ms) is nonzero, and the
correlation coefficient of the left and right outputs over those indices has magnitude below 0.3.

**C33 reverb linearity.** Reverb alone, mix 1: the output for impulse 0.5 is within 1e-9 of half
the output for impulse 1 at every index below 10 * T60 * sr (exactly half for the reference,
C17). The implementation's `Implementation.lean` names each feedback loop of its reverb and its
gain, below 1 (the reference: C14's `g_i` with the orthogonal Householder matrix), and no two of
its delay lines share a buffer.

**C34 reverb low end.** Reverb alone, decay 0.65, mix 1, freshly created for each input: a sine of
amplitude 0.5 at 40 Hz for 3 s gives an RMS over the last second at least 12 dB below the RMS
over the last second for a sine of amplitude 0.5 at 1 kHz.

**C35 reverb denormals.** After C31's impulse, 10 s + 3 * T60 of zeros: every reverb state value
is exactly 0; at no point is a nonzero value of magnitude below 1e-15 written into reverb state.

**C36 per-frame quiet decision.** Engine with no input device, everything off and no voices (every
frame quiet), blocks of 64 frames; a kick event fires at frame 10 of a block: output frames 0..9
of that block are exactly 0 and frame 10 is not 0 (the kick's first sample, panned and
soft-clipped). The same with the event at frame 0 and at frame 63.

**C37 bench input.** At 48 kHz the bench's input frames 0..3 are 0.000000, 0.005393, 0.010786,
0.016178 on both channels and frame 12000 is -0.298260 (to 1e-4: the input may be computed in
any precision). After the session loads, the
command lines `sym on` and `reverb on` have run as typed (their rows follow the session's rows),
so the strings and the reverb are on at the first frame; with `--nam` the NAM status is `on`.

**C38 deadline.** For each session in `patches/`: `--bench <session> --seconds 60 --frames 64
--rate 48000 --nam patches/bench-a2.nam --period-log <path>` prints `deadline_misses` 0, and the
period log conforms to protocol `AudioPeriod` with no Skipped block.
