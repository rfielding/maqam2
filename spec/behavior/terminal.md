# Terminal

This document fixes everything a performer sees and types outside the command language itself: the
command line of `maqam-live`, what happens at startup and shutdown, the full-screen terminal UI
(TUI) cell by cell, every key, Tab completion, the help and jins overlays, and the woven carpet
that recordings draw behind the terminal HUD. The command language (what a line does once Enter
is pressed) is `commands.md`; the timeline and its playback position are `timeline.md`; meters and
devices are `signal-chain.md`; recording, LLM and MIDI are `services.md`.

The UI is specified in terms of terminal cells, colors and escape sequences, so that an
implementation can draw it with nothing but a POSIX terminal. Wording such as "row", "column" and
"cell" refers to the terminal's character grid; row 0 is the top row and column 0 the leftmost.

Tiers (`README.md`). Exact: the command line, exit codes, stderr and stdout texts, the hooks'
outputs (`--render`, `--onsets`, `--bench`), the keys and what they do, Tab completion. The cells
of the TUI (their characters, colors and attributes) are normative; the escape sequences named
here are one way to produce them and are free. The carpet and the recording's HUD (section 5) are
free: this document gives the reference, compared by eye.

## 0. Conventions

- **Colors** are 24-bit RGB written `(r,g,b)`; they are emitted as SGR truecolor sequences
  `ESC[38;2;r;g;bm` (foreground) and `ESC[48;2;r;g;bm` (background). The UI always emits color:
  the environment variable `NO_COLOR` is ignored (upstream removes it from its environment before
  anything can read it), because color carries meaning here (which row plays, which is next).
- **Attributes**: *bold* is SGR 1, *underlined* is SGR 4. Nothing else (no italic, blink, reverse).
  The input cursor is drawn by swapping colors, not with SGR 7.
- **Cell width**: every glyph this document places is one cell wide: `▶ ▸ ▷ ◇ · • ● ┌ └ │ ─ ┐ ┘ ⏸ ✗
  ∞ → ↓ ◉ —` and ASCII. Text that comes from the performer, a file or a remote service is laid out
  by Unicode East-Asian width (a wide character takes two cells; a combining mark none); a control
  character (U+0000..U+001F, U+007F, and the C1 controls U+0080..U+009F, which valid UTF-8 can
  carry and which written raw would act on the terminal: U+009B is CSI) in such text is drawn as
  one space.
- **Clipping**: every region clips its content to its own rectangle. Text that does not fit is cut
  at the region's right edge; rows that do not fit are not drawn. Nothing wraps unless this
  document says it wraps.
- **Number formats**: `{:.N}` means the value rounded to N decimals from its exact binary value,
  ties to even (1.25 -> `1.2`, 0.125 -> `0.12`, 0.35 -> `0.3`); a negative value that rounds to
  zero keeps its sign (-0.4 with 0 decimals -> `-0`). `{}` of a float is the shortest decimal that
  reads back as the same double, without exponent and without a trailing `.0` (120.0 -> `120`,
  120.5 -> `120.5`). `{:>3}` right-aligns in 3 cells, `{:<N}` left-aligns padded with spaces to N
  cells (longer text is never cut by padding).
- `W` and `H` are the terminal's width and height in cells.

## 1. Command line

The program is `maqam-live`. Arguments are processed in this order:

1. **`--bufsize=<frames>`** arguments are taken out first, wherever they appear. Each value is
   trimmed of surrounding whitespace and parsed as an unsigned 32-bit decimal integer (a leading
   `+` is accepted). A value that parses replaces the buffer size (the last one wins); one that
   does not is reported on **stderr** as `Failed to parse: <reason>` and otherwise ignored, where
   `<reason>` is `cannot parse integer from empty string` (empty value), `invalid digit found in
   string` (any non-digit, including a leading `-`) or `number too large to fit in target type`
   (above 4294967295). The default is **64** frames. Only the exact prefix `--bufsize=` counts:
   `--bufsize 128` (with a space) is not this option and stays in the arguments.
2. If the first remaining argument is **`--render`** or **`--bench`**, the program runs that hook
   (1.1, 1.2) and exits; it never opens the TUI.
3. Otherwise, if any arguments remain, the program runs **command mode** (1.3).
4. With no arguments left, it runs the **TUI** (section 2 onward).

`--bufsize` applies to every mode that opens an audio device (TUI and command mode); the hooks
ignore it. The requested size is clamped to the range the output device supports and the result
is reported once on **stderr** as `Requested buffer size: Fixed(<n>)` when the device is opened
(upstream prints this line on stdout; see Gaps closed). A requested size of 0 is clamped like any
other value; when the device reports no supported range the request is passed as is. The input
device (if any) is asked for the same size, clamped to its own range (`signal-chain.md`).

### 1.1 `--render`

```
maqam-live --render <session.mq> --cycles <n> --rate <hz> --wav <out.wav> [--onsets <path>]
```

The argument after `--render` is the session path. The rest come in `<flag> <value>` pairs in any
order; the allowed flags are exactly `--cycles`, `--rate`, `--wav`, each required once, and
`--onsets`, optional (a repeated flag: the first occurrence wins). `--cycles` and `--rate` are
positive decimal integers, `--rate` at most 16 777 216 (2^24, the largest rate whose binary32
`sr_f` is exact, `signal-chain.md` 0.1; a larger rate is a usage error, 1.5), `--wav` and
`--onsets` non-empty paths. The render reads the session,
renders exactly the frames of n cycles as `timeline.md` 6.2 defines them, rounded up to whole
64-frame blocks and at most 600 s (`services.md` 2.3 owns the stop rule; there is no other), without
opening any audio device or the terminal, writes a 32-bit float mono WAV and exits 0. Within one
implementation it produces the same samples on every run; between implementations the frame count
is exact and the samples are comparable (`synthesis.md`, `signal-chain.md`). With
`MAQAM_EVENT_LOG` set, the render logs only its session load, as session 1 of the Session branch
(`eventlog.md`).

**`--onsets <path>`** writes, besides the WAV, the onset record: the exact-tier record of the
render's timing and pitch, one JSON line per voice spawned in the rendered frames, in spawn order.
`synthesis.md` 3.4 owns the record: which voices write a line, their order and the members
`frame`, `voice` (`kanun`, `bass`, `kick`, `snare`, `crash`, `phrase-change-tom`), `bus` (`bass`,
`kanun`, `drums` or `dry`) and `freq_hz` (six decimals, `{:.6}` of section 0; `0.000000` for a
snare). Example line, the first of a session that starts with a `d` phrase and turns nothing on:
`{"frame":"0","voice":"kanun","bus":"dry","freq_hz":"293.664800"}`. The file is created or
truncated before the first frame and holds nothing else; with no voice spawned it is empty.
Implementations compare it exactly: the same lines in the same order, `frame`, `voice` and `bus`
equal, `freq_hz` equal to 1e-6 relative (`0.000000` exactly). It cannot be written:
`maqam-live: could not write <path>: <reason>`, exit 1.

### 1.2 `--bench`

```
maqam-live --bench <session.mq> --seconds <s> --frames <n> --rate <hz> [--nam <capture.nam>] [--period-log <path>]
```

Same pairing rule; allowed flags `--seconds`, `--frames`, `--rate` (required) and `--nam`,
`--period-log` (optional). `--seconds` is a decimal number with 0 < s <= 600; `--frames` is a
positive integer at most 1 048 576 and `--rate` a positive integer at most 16 777 216 (as for
`--render`); a larger value of either is a usage error (1.5). The comparison between
implementations uses `--frames 64 --rate 48000`. The bench runs the live audio path against a
null device and prints one JSON line on stdout, then exits 0; its timing rules, the JSON fields
and the period log are defined in the registry's "Observable hooks" section (markdown
`comparison`) and in `signal-chain.md`, and their exact forms here.

**Blocks.** The bench runs `callbacks = max(1, ceil((seconds × rate) / frames))` blocks, computed
in binary64 (`--seconds 60 --frames 64 --rate 48000`: exactly 45 000).

**The JSON line.** The members, in this order: `frames`, `rate`, `callbacks`, `deadline_misses`
(JSON integers); `callback_p50_us`, `callback_p99_us`, `callback_max_us`,
`release_late_max_us`, `slack_min_us` (JSON numbers in microseconds written with exactly one
decimal, `{:.1}` of section 0: `12.3`, `-4.0`); `realtime` (a JSON string: `fifo`, `rtkit`, `mach`
or `none`); `memory_locked` (a JSON boolean). The percentiles are by nearest rank over the
`callbacks` block times sorted ascending, 0-based: p50 = `sorted[ceil(0.50 × n) − 1]`, p99 =
`sorted[ceil(0.99 × n) − 1]`, n = `callbacks`.

**The period log** (`--period-log <path>`), written after the run: the stream of protocol
`AudioPeriod` (`spec/AudioPeriod.leanfm`) in the event log's line format (`eventlog.md` 2), roles
`Device` and `Audio`, no `fields`. Block k (k = 0, 1, …, `callbacks` − 1), released at
t0 + k × P (P = frames / rate), is session `"k"` (decimal string): `Pull` (Device → Audio, `ts`
the release), `Block` (Audio → Device, cause `Pull`, `ts` the hand-over), then `Played` or
`Skipped` (Device → Audio, cause `Block`, `ts` = Block's `ts` + 1). All lines are written in time
order, so sessions interleave only around a late block (its `Block` follows the next block's
`Pull`); a `ts` not greater than the previous line's becomes the previous `ts` + 1 (ties keep the
earlier block's line first), and the verdict is computed from the `ts` as written: `Played` iff
(Block.ts − Pull.ts) × rate ≤ frames × 10^9.

**`--nam` failures.** Before the run (nothing is printed on stdout): a capture that cannot be
read gives `maqam-live: could not read <path>: <reason>` and one that does not build
(`nam.md` 6.11) gives `maqam-live: could not load <path>: <error>`, `<error>` the model error
text `{category}{detail}`; both exit 1 (1.5).

The bench's live input and what it applies once after loading the session are the bench input of `signal-chain.md` 6.5 (an
82.4069 Hz sine, through the `--nam` capture when one is given; then `sym on` and `reverb on`, as
typed commands). The JSON line is the only stdout output. With `MAQAM_EVENT_LOG` set, the
bench logs its session load as session 1 of the Session branch (`eventlog.md`).

### 1.3 Command mode

`services.md` 5 owns command mode; this section restates it, and where the two differ
`services.md` wins. The remaining arguments are split into commands on arguments that are exactly `--`: consecutive
non-`--` arguments are joined with single spaces into one command; empty groups (leading,
trailing or doubled `--`) produce no command. Example: `d bayati 4444 -- -- m --` gives the two
commands `d bayati 4444` and `m`. An argument such as `--foo` that is not exactly `--` is part of
a command.

Command mode then:

1. Opens the audio output (and input) like the TUI does. If that fails it writes to stderr
   `audio output unavailable (<reason>); continuing command mode without live playback` and
   `to hear live playback, run maqam-live in an environment with an audio device`, and continues
   with no device (commands meant for the audio engine are discarded).
2. Creates the App exactly as the TUI does (2.1, step 4), including loading the globals.
3. For each command in order: writes `> <command>` to stderr, executes it as if typed and Enter
   pressed (`commands.md`); if it started an LLM request, ticks every 100 ms until the request
   has completed and its result has been handled (`services.md` 5.3); runs one App tick (2.3);
   then writes the App's current message, if any, to stderr. The message is whatever the App
   holds after the command; a command that sets none leaves the previous one (initially
   `? for help`), which is printed again; a command that clears it prints nothing.
4. While a recording (`m`) is still running, ticks every 100 ms until it finishes; then one more
   tick. Command mode waits for nothing else: a NAM download, a TONE3000 login or a NAM search
   still in flight when the commands end is abandoned.
5. Writes to **stdout** the path of the last finished recording, if there is one, otherwise the
   App's current message, if any; then exits 0. `q`/`quit` in command mode sets the quit flag,
   which command mode ignores.

### 1.4 Environment

| Variable | Effect |
|---|---|
| `NO_COLOR` | Ignored; the UI is always in color |
| `MAQAM_EVENT_LOG` | Path of the event log (`eventlog.md`); unset, nothing is written |
| `MAQAM_GLOBALS_PATH` | Path of the globals file; default `.globals.ml` in the working directory |
| `MAQAM_NAM_CACHE_DIR` | NAM capture cache (`nam.md`) |
| `MAQAM_OFFLINE`, `MAQAM_TONE3000_AUTH_FILE`, `TONE3000_ACCESS_TOKEN`, `TONE3000_CLIENT_ID`, `TONE3000_PUBLISHABLE_KEY` | The network seam and TONE3000 (`nam.md` 4, 5) |
| `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `CLAUDE_API_KEY`, `OPENAI_MODEL`, `ANTHROPIC_MODEL` | LLM providers (`services.md` 3.3) |
| `TMPDIR` | Where a recording stages its temporary files (`services.md` 1.6) |

### 1.5 Exit codes and messages

| Situation | Stream | Text | Exit |
|---|---|---|---|
| TUI ended by `q`, `quit`, Ctrl-C or Ctrl-Q | | | 0 |
| TUI ended by SIGTERM, SIGHUP, SIGINT or SIGQUIT from outside (the terminal restored first, 2.4; no Quit interaction is logged, `eventlog.md` 4) | | | 128 + the signal number (143, 129, 130, 131 on Linux) |
| TUI ended by the end of terminal input (end of file on stdin): as SIGHUP | | | 129 |
| TUI: no audio output device, or it cannot be opened | stderr | `Error: <reason>` (`<reason>` is `no audio output device` when there is none) | 1 |
| TUI: the terminal cannot be put in raw mode or drawn | stderr | `Error: <reason>` (after restoring the terminal) | 1 |
| Command mode, whatever the commands did | stdout / stderr | 1.3 | 0 |
| Hook usage wrong: unknown flag, flag without value, missing required flag, value not a positive number, `--seconds` not in (0, 600], `--rate` above 16 777 216, `--frames` above 1 048 576 | stderr | the usage line of the hook, exactly the synopsis above prefixed with `usage: ` and with `--frames 64 --rate 48000` written literally for the bench: `usage: maqam-live --render <session.mq> --cycles <n> --rate <hz> --wav <out.wav> [--onsets <path>]` / `usage: maqam-live --bench <session.mq> --seconds <s> --frames 64 --rate 48000 [--nam <capture.nam>] [--period-log <path>]` | 2 |
| Hook: session file cannot be opened or read | stderr | `maqam-live: could not read <path>: <reason>` | 1 |
| Hook: session read but does not load | stderr | `maqam-live: could not load <path>: <message>`, where `<message>` is `timeline.md`'s load error text without its `load failed: ` prefix (example: `maqam-live: could not load s.mq: line 3: duplicate id 0`) | 1 |
| Render: WAV or onsets file cannot be written | stderr | `maqam-live: could not write <path>: <reason>` (the path of the file that failed) | 1 |
| Bench: period log cannot be written | stderr | `maqam-live: cannot write <path>: <reason>` | 1 |
| Bench: `--nam` capture cannot be opened or read | stderr | `maqam-live: could not read <path>: <reason>` | 1 |
| Bench: `--nam` capture does not build | stderr | `maqam-live: could not load <path>: <error>`, `<error>` the model error text of `nam.md` 6.11 (`{category}{detail}`, example `maqam-live: could not load x.nam: failed to parse .nam JSON: …`) | 1 |

`<path>` is the path as given on the command line. A `<reason>` is the OS error text
(`commands.md` 1.1: C's `strerror` text, nothing added); a session that is not valid UTF-8 is a
load error with the fixed text of `timeline.md` 7.3 (`maqam-live: could not load <path>: stream did not contain valid UTF-8`).

## 2. Startup and shutdown

### 2.1 Startup (TUI)

In this order:

1. Ignore `NO_COLOR` (see 0).
2. Process the arguments (section 1); none remain.
3. **Open audio.** Default output device and its default configuration (sample rate, channels),
   buffer size per 1; then the default input device if it delivers 32-bit float samples, at the
   output's rate when it supports that rate (otherwise at its own, with the warning of
   `signal-chain.md` on stderr). Start the output stream (its callback runs on the audio thread)
   and the input stream (its callback runs on the input thread). If no output device exists or it
   cannot be opened, exit 1 (1.5) before touching the terminal. Before the output device starts,
   memory is locked and the audio thread asks for real-time scheduling as the registry requires.
4. **Create the App**: reset the tuning base (`tuning.md`); empty timeline (next id 0); bpm 120,
   sustain 1.25, VCF bank and effects at their defaults, vol 1, every bus vol 1, dry 0, tuneto
   `d`; not paused; empty input, cursor 0, empty history; no overlay; message `? for help`.
   Then **load the globals** (`MAQAM_GLOBALS_PATH` or `.globals.ml`, rules in `timeline.md`): a
   missing file is not an error; any other failure replaces the message with `✗ <error>`. Then
   send the audio engine the vol, every bus vol that is not 1 (order all, mic, bass, kanun, drums,
   sym) and the dry mix.
   **No session is loaded at startup**: not `default.mq`, nor any other file. The timeline starts
   empty and the title shows no session name.
5. **Enter the terminal**: raw mode, then the alternate screen (2.4).
6. Run the UI loop (2.2).

No other files are read and no network connection is made at startup. Threads at steady state:
the UI (main) thread, the audio output callback thread, the input callback thread (when an input
device opened). Further threads are started only by commands: a recording worker (`m`), an LLM
request (`chatgpt:` and friends), NAM downloads and the TONE3000 login listener (`nam.md`), the
NAM latency test, and the MIDI clock threads (`clockin`, `clockout`).

### 2.2 The UI loop

Repeat until the quit flag is set:

1. One App tick (2.3).
2. Read the terminal size and draw the whole screen for the current state (section 3). When
   the terminal reports no size (the window-size request fails on stdout, stdin and stderr, or
   gives 0 columns and 0 rows), the frame is drawn at W = 80, H = 24.
3. Wait up to **40 ms** for input. If input arrives, decode the **first** key from it and handle
   it (section 4); remaining bytes of the same read stay queued and are handled one key per loop
   iteration (so a paste is processed key by key, with a redraw between keys).
4. If the quit flag is set, leave the loop.

So the screen is redrawn at least every 40 ms plus drawing time (about 25 frames per second when
idle) and once after every key. A terminal resize is noticed on the next frame: the new size is
used and the whole screen is redrawn; no other resize handling exists.

### 2.3 App tick

A tick never blocks. In this order it polls, without waiting, the workers that may have finished:

1. LLM request: an answer sets the message to the answer text; an edit applies the returned
   commands (`services.md`); an error sets `✗ <error>`.
2. Recording worker: success sets the last recording to the path and the message to
   `saved → <path>`; failure sets `✗ <error>`.
3. NAM download progress and completion, TONE3000 login, NAM latency test: messages per
   `nam.md` (the latency result is `NAM input round-trip latency: <ms:.1> ms` or
   `✗ latency test: <error>`).

The tick does not change the input line, the cursor, the history or the message scroll.

### 2.4 Terminal modes

Entering: put the terminal (stdin) in raw mode as `cfmakeraw` does (no echo, no canonical line
editing, no signal characters, so Ctrl-C arrives as a byte; no CR/NL translation on input or
output; 8-bit characters), then write `ESC[?1049h` (alternate screen). The first frame clears the
screen. Mouse reporting, bracketed paste, focus events and keyboard enhancement are not enabled.

While running, the hardware cursor is shown and placed on the input cursor cell (3.5) after every
frame in which the main screen is drawn and the command box has an interior, and hidden
(`ESC[?25l`) during frames that show an overlay and frames whose command box has no interior row
(C shorter than 3 rows, 3.5) or column (W < 3).

Leaving, on **every** way out of the loop (quit, an error, a panic or fatal signal the program
can intercept, SIGTERM, SIGHUP, SIGINT, SIGQUIT, the end of terminal input): reset attributes
(`ESC[0m`), show the cursor (`ESC[?25h`), leave the alternate screen (`ESC[?1049l`), restore the
terminal settings saved at entry and point stderr back at the file it named at entry. Then the
audio streams stop and the process exits; worker threads still running (a recording, an LLM
request, a download) are abandoned, and a recording in progress leaves no finished file
(`services.md` encodes to a hidden staging name).

Nothing may be written to stdout or stderr while the TUI is active (it would corrupt the screen):
on entering, after raw mode, stderr (file descriptor 2) is pointed at the null device
(`/dev/null`) until leaving, so nothing, the audio system's own library messages included, reaches
the screen through it. Underruns are counted in the header (3.4); an audio stream that stops with
an error during the TUI sets the message to `✗ audio error: <text>` (`<text>` the device's error,
an OS error text, `commands.md` 1.1), see Gaps closed.

## 3. The screen

### 3.1 Colors

| Name | RGB | Used for |
|---|---|---|
| BG | (0,0,0) | background of every cell |
| BORDER / ACCENT / CMD | (0,255,0) | box borders, title text, input text, overlay text |
| DIM | (0,180,0) | box titles `cmd` and `response`, prompt `> `, status line, messages, meter, ratios |
| ERR | (255,80,80) | messages starting with `✗` |
| CURRENT_GREEN | (80,255,120) | the playing row |
| NEXT_BLUE | (70,150,255) | the row that plays next; a filled jump source `●` |
| NEXT_DIFFERENT_BLUE | (95,125,230) | the row reached when the current phrase is left; an active jump arrow head |
| INACTIVE_GRAY | (128,128,128) | every other row, inactive lanes, default text |
| ROW_GUARD | (0,0,0) | the guard cell `•` at the start of each row (black on black, invisible) |

Every frame first fills the whole screen with spaces in foreground INACTIVE_GRAY on BG; then the
regions are drawn over it. Text whose color is not stated is INACTIVE_GRAY on BG.

### 3.2 Layout

Without an overlay the screen is four regions stacked top to bottom, each the full width `W`:

| Region | Rows |
|---|---|
| T: timeline box | `H - 8` rows, at least 3 |
| C: command box | 3 |
| R: response box or status line | 4 |
| P: progress line | 1 |

For `H >= 11` this is exact (T = H-8, at rows 0..H-9; C at H-8..H-6; R at H-5..H-2; P at H-1).
For smaller terminals the heights are exactly (T, C, R, P):

| H | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 |
|---|---|---|---|---|---|---|---|---|---|---|---|
| T | 0 | 1 | 2 | 3 | 3 | 3 | 3 | 3 | 3 | 3 | 3 |
| C | 0 | 0 | 0 | 0 | 0 | 1 | 1 | 2 | 2 | 3 | 3 |
| R | 0 | 0 | 0 | 0 | 1 | 0 | 1 | 1 | 2 | 2 | 3 |
| P | 0 | 0 | 0 | 0 | 0 | 1 | 1 | 1 | 1 | 1 | 1 |

Regions follow each other in the order T, C, R, P with no gaps (a region of height 0 is not
drawn). These small-size values are what upstream's layout solver produces; they are normative so
that every implementation draws the same cells.

With an overlay (3.8) the overlay box covers the whole screen and nothing else is drawn.

### 3.3 Boxes

A box occupies a rectangle `x, y, w, h` and is drawn in its border color on BG:

- Top row: `┌` at column x, `─` from x+1 to x+w-2, `┐` at x+w-1. Bottom row (when h >= 2): `└`,
  `─`..., `┘`. Rows in between: `│` at x and at x+w-1. When h = 1 only the top row is drawn;
  when w = 1 only the left corner/side glyph is drawn in each drawn row.
- The **title** is written over the top border starting at column x+1 (directly after `┌`) and is
  clipped at column x+w-2, so it never covers `┐`. A title has its own colors.
- The **interior** is `x+1 .. x+w-2` by `y+1 .. y+h-2` (empty when w < 3 or h < 3); content is
  clipped to it.

### 3.4 T: the timeline box

A box in BORDER color with interior default INACTIVE_GRAY on BG.

**Title line (the header).** Two parts on row y, columns x+1 .. x+w-2 (`L = w - 2` cells):

- `title` = ` maqam-live <session> <globals> ` when a session file name is known, else
  ` maqam-live <globals> `, in ACCENT, bold. `<session>` is the final path component of the last
  path successfully loaded or saved (`timeline.md`); `<globals>` is the final path component of
  the globals path (`.globals.ml` by default).
- `meter` = ` <xrun>lat L:<l> R:<r>  in L:<il> R:<ir>dB post:<post>dB NAM:<nam> ` in DIM, not
  bold, where
  - `<xrun>` is empty while the underrun count is 0, and `xrun:<n>  ` (decimal count, two spaces)
    once the live output device has had n >= 1 underruns since startup (`signal-chain.md` defines
    an underrun and its detection; the count never resets while the program runs);
  - `<l>`, `<r>`: the smoothed input-to-output latency of the left and right input, each
    `--` while unknown, else `<ms:.1>ms` (both carry the same value upstream);
  - `<il>`, `<ir>`, `<post>`: peak levels of input left, input right, and the live input after
    NAM and cabinet, each `-∞` when the published raw value is 0, else
    `{:.0}` of `20 * log10(raw / 1000000)` (so `-6` for raw 500000, `0` for 1000000, `-0` for
    990000; at most `12`);
  - `<nam>`: `none`, `on`, `login`, `downloading`, `error` or `bypass` (3.10).

  The meter and levels are published by the audio thread at most every 10 s (3.10), so they
  change slowly.

Placement: the meter is right-aligned, ending at column x+w-2. If `len(title) + len(meter) <= L`
the title starts at x+1 and the cells between them are spaces (BG). Otherwise the meter keeps
priority: the title is cut to its first `max(0, L - len(meter))` cells, and if the meter alone
is longer than L its first L cells are drawn.

**Rows.** One row per timeline entry, in timeline order, starting at the first interior row. The
list never scrolls: entries beyond the interior height are not shown (upstream behavior). Each
row is the concatenation of these fields (cells counted from the first interior column):

| Field | Cells | Content | Style |
|---|---|---|---|
| guard | 1 | `•` | ROW_GUARD on BG |
| id | 5 | `{id:>3}: ` (ids above 999 widen the field) | state color |
| marker | 2 | see below | state color, bold |
| lanes | 4 per lane | see below | per lane |
| status | S+1 | `{status:<S} ` | per kind |
| body | rest | per kind | per kind |

*State color* of a row: CURRENT_GREEN if it is the playing row; else NEXT_BLUE if it is the
"next" row; else NEXT_DIFFERENT_BLUE if it is the "exit" row; else INACTIVE_GRAY (3.10 defines
playing, next and exit).

*Marker*: playing `▶ `; next `▸ `; exit `▷ ` when the current phrase is on its last repeat, else
`◇ `; otherwise `· `.

*Status width S* = the largest of 10 (the length of `[settings]`) and, over all entries, the
length of `[r/r]` for a phrase (r = max(repeat,1)), `[always]` for a jump with times 0, `[t/t]`
for any other jump (t = times).

*Phrase rows* (a musical phrase):
- status: `[p/r]` where r = max(repeat,1) and p = min(plays done + 1, r) if the row is playing,
  else 1; state color, bold only when playing.
- body: `{src:<28}` (the phrase's display source, `timeline.md`: its source text with ` r<N>`
  appended when the repeat is above 1 and the text does not already end in `r<digits>`; a
  trailing bare `r` is replaced by `r<N>`), state color, not bold; then one space (INACTIVE_GRAY);
  then the rhythm, one cell per subdivision, `X` for a kick and `.` for a snare (`tuning.md` 4.4:
  the first subdivision of a group of 2 or more is a kick; every other subdivision, and the only
  one of a group of 1, is a snare; `4444` -> `X...X...X...X...`, `332` -> `X..X..X.`, `211` ->
  `X...`), state color, the
  current subdivision of the playing row bold and underlined; then, if the phrase has ratios, two
  spaces and the ratios of each jins joined by ` | `, each jins written as its ratios `p/q`
  separated by single spaces (`tuning.md`), in DIM.

*Jump rows*: status `[always]` if times is 0, else `[c/t]` with c = min(counter + 1, t), counter
being the jump's live pass count (3.10, default 0), padded to S plus one space, bold; body the
source text (`j <id> <t>`, `j <id> always` or `j <id> else <fail> <t>`), bold. Colors: state color
for both, unless the target id or the fail id names no entry of the timeline: then status in
(255,120,120), body in (255,80,80), followed by `  [missing target]` in (255,100,100) bold.

*Control rows* (settings and stop entries): status `[stop]` for a stop entry, `[settings]`
otherwise, padded to S plus one space, state color, not bold; body the source text in state color,
bold.

**Jump lanes.** Lanes are built from every jump entry, in timeline order: for a jump at row s
whose target id is at row t != s, a *success lane* (t, s); then, if it has a fail id at row f != s,
a *fail lane* (f, s). Every row draws every lane, 4 cells each, in lane order:

- a row outside `min(t,s) .. max(t,s)`: four spaces;
- the target row t: `┌──>` if t < s (the jump goes up), else `└──>`; in NEXT_DIFFERENT_BLUE when
  the lane *will jump*, else INACTIVE_GRAY;
- the source row s, when the lane will jump and the current phrase is on its last repeat:
  `●   ` in NEXT_BLUE;
- any other row in range (including s otherwise): `│   ` in INACTIVE_GRAY.

A lane *will jump* when s is the *upcoming jump row* and the jump's branch is the one that will be
taken: success = (times = 0) or (counter + 1 < max(times,1)); a success lane will jump when success
holds, a fail lane when it does not. The *upcoming jump row* is found by scanning from row
`(cur + 1) mod n` (cur = playing row index, n = number of entries) forward, wrapping, at most n
rows: a jump row is the answer; a phrase row ends the scan with no answer; control rows are
skipped.

### 3.5 C: the command box

A box in BORDER color with title ` cmd ` in DIM. Its first interior row holds `> ` in DIM followed
by the input line in CMD on BG. The character at the cursor position is drawn inverted: CMD
background, BG foreground, bold. When the cursor is at the end of the input, one extra inverted
space follows the text. The input is not scrolled: it is clipped at the right border. The hardware
cursor is placed on the inverted cell: column `x + 3 + (width of the input text before the
cursor)`, row y+1, but never beyond the last interior column. With C shorter than 3 rows the box
is drawn per 3.3 and its content clipped (with C = 1 or 2 the input row is not visible); when the
box has no interior row or column, the hardware cursor is hidden (2.4).

### 3.6 R: the response box or the status line

**When the App holds a message**: a box in BORDER color titled ` response PgUp/PgDn ` in DIM. The
message is drawn in its interior in ERR if it starts with `✗`, else in DIM, word-wrapped to the
interior width, then scrolled up by the message scroll (that many wrapped lines are skipped; the
scroll has no upper limit, so it can scroll past the end into an empty box). Wrapping: each `\n`
starts a new line; a line wider than the interior is broken greedily at whitespace; a word longer
than the interior does not fill the rest of the current line: the line is broken at the whitespace
before it, and the word starts a line of its own and is cut greedily by cell width into pieces
that each fill a line (a wide character that does not fit goes to the next piece), the text after
it continuing on the line of its last piece; whitespace at a break is dropped from the start of the
continuation line, while leading whitespace at the start of a source line is kept. Example at
interior width 4: `ab cdefghij k` gives `ab`, `cdef`, `ghij`, `k`.

**When there is no message**: no box. The first row of R shows, in DIM, starting at column 0:

```
  <paused>BPM:<bpm> sus:<sus:.1>s vcf:<vcf> fx:<fx> vol:<vol:.2> phrases:<n>  [?] help  [z] sound  [z id] jump
```

clipped at the right edge (at W = 80 it ends with `[z id`). `<paused>` is `⏸ PAUSED  ` while paused,
else empty. `<bpm>` is `{}` of the App's bpm, `<sus>` its sustain, `<vol>` its master vol, `<n>` the
number of timeline entries. These are the App's own values (set by commands and loads,
`commands.md`); playback of control rows and tick steps do not change them.
`<vcf>` is, when `vcf all` is on, that filter's status; otherwise the statuses of the enabled
filters among mic, bass, kanun, drums, sym in that order joined by single spaces, or `off` when
none is on. A filter status is `<target>:<cutoff:.0>/<resonance:.2>/<drive:.1>/<wave>` with target
`all|mic|bass|kanun|drums|sym` and wave `sin|tri|squ|saw|mic`.
`<fx>` is the enabled effects in this order joined by single spaces, or `off`:
`flg:<rate:.2>/<feedback:.2>/<mix:.2>`, `chr:<rate:.2>/<depth:.2>/<mix:.2>`,
`rev:<mix:.2>/<decay:.2>`, `delay:<time:.2>/<feedback:.2>/<mix:.2>`, `cab:<model>/<mix:.2>` (model
`vintage|modern|open`).

### 3.7 P: the progress line

One row, background BG, starting at column 0, the first case that applies:

1. **A recording is rendering**: `  ◉ rendering [` in (200,80,80), the bar in (0,200,100), then
   `] {pct:>3}%` in (160,160,180). pct = min(100, floor(done * 100 / max(total,1))) from the
   recorder's progress (`services.md`). Bar width `B = max(4, W - 22)`; filled `F = floor(B * pct /
   100)`; the bar is F `=`, then `>` if F < B, then spaces up to B cells in all.
2. **A NAM download is in progress**: `  ↓ NAM [` in (120,170,255), the bar in (0,200,100), then
   the suffix in (160,160,180). `B = max(4, W - 36)`. When the total size is known and non-zero,
   pct = min(100, floor(downloaded * 100 / total)), F as above, suffix `] {pct:>3}% <action> <name>`;
   otherwise F = 0 and the suffix is `] <size> <action> <name>`, size `<x:.1> MiB` from 1048576
   bytes, `<x:.0> KiB` from 1024 bytes, else `<n> B`. `<action>` is `load` when the capture is
   loaded after download, else `cache`.
3. **A recording has finished in this run**: `  ◉ ` in (200,80,80) then the path in (160,160,180).
4. Otherwise: `  m → record cycle to ./maqam-<ts>.mp4` in (55,55,70), with `<ts>` written
   literally (it is a hint; no recording and so no time stamp exists yet).

### 3.8 Overlays

Both overlays are a box covering the whole screen, border ACCENT, interior text default ACCENT on
BG, not wrapped (lines are clipped at the right border), scrolled up by the overlay's own scroll
(no upper limit). The hardware cursor is hidden. While an overlay is open no other region is drawn.
The two-space prefix of an overlay line is plain ACCENT on BG (not bold, not underlined) whatever
the line's attributes: they start at the line's text, so an underlined heading has no underline
before it.

**Help** (opened by the command `?` or `help`). Lines, each prefixed by two spaces:

1. `maqam-live — README`, ACCENT bold underlined.
2. `Esc closes, Up/Down scroll`, DIM.
3. An empty line.
4. The help document `docs/help.md`, line by line, trailing whitespace removed: a line that is
   exactly three backticks is skipped; a line starting `![` is DIM; a line starting `### ` is shown
   without that prefix, ACCENT bold; a line starting `## ` or `# ` is shown with all leading `#`
   and surrounding whitespace removed, ACCENT bold underlined; a line starting `- ` is DIM; any
   other line is default (ACCENT, not bold).
5. An empty line.
6. The **language reference**, `commands.md` Appendix A (its single copy, also part of the LLM
   system prompt, `services.md` 3.4), line by line: a line ending in `:` is ACCENT bold
   underlined; a line starting with `- `, `  - ` or `  note:` is DIM; others default.

**Jins registry** (opened by the command `ls`). Lines:

1. `  maqam-live — jins registry`, ACCENT bold underlined.
2. `  Esc closes, Up/Down scroll`, DIM.
3. Empty.
4. `  audition <Name>|<root> <Name>[, ...]   create <Name> <p/q> …   delete <Name>   ls` in (0,160,0).
5. Empty.
6. One line per registered jins (built-in and created, `tuning.md`), sorted by name in byte order:
   `  {name:<14}` bold, followed by the ratios as `p/q` joined by two spaces, both in the jins
   color. The jins color: let `key` be the ratios as `p/q` joined by `|` (e.g. `1/1|9/8|32/27|4/3`);
   `h = 2166136261`; for each byte b of key: `h = (h * 16777619 mod 2^32) XOR b`; base =
   palette[h mod 8] with palette (188,72,84), (58,136,92), (72,116,184), (188,136,52),
   (120,86,188), (48,154,154), (196,92,44), (150,124,60); `bump = ((h >> 8) mod 23) - 11`; color =
   (round(base.r + bump), round(base.g - 0.4 bump), round(base.b + 0.2 bump)), each clamped to
   0..255 (rounding half away from zero).

### 3.9 Tiny terminals

The rules above are total: any W >= 0 and H >= 0 is drawn without error by applying 3.2 and 3.3
and clipping. In particular at H <= 3 only the timeline box is drawn (no input line, though keys
still work), at W < 3 boxes have no interior, and the title of every box shrinks with the box.

### 3.10 Position, meters and statuses the UI reads

The UI reads, every frame, the state the audio thread publishes (`timeline.md` is authoritative
where it says more):

- `cur`: index of the playing entry (`playing` is the row `cur mod n`); `sub`: index of the
  current subdivision of that phrase; `plays`: repeats already completed of that phrase (0-based).
  The current phrase is *on its last repeat* when `plays + 1 >= max(repeat,1)` (true when there is
  no entry).
- `exit`: the row reached after the current phrase completes all its repeats: scan from
  `(cur + 1) mod n`, at most n steps: at a jump whose branch succeeds (times 0 or counter + 1 <
  max(times,1)) continue at its target row (row 0 if the target is missing); at an exhausted jump
  continue at its fail row if it has one (or the next row if that is missing), else at the next
  row; skip control rows; stop at the first phrase row. A pending `z <id>` request replaces the
  scan with that id's row. If the result is the current row itself (or nothing), `exit = cur`.
- `next`: `exit` when the current phrase is on its last repeat, else `cur`.
  A row is drawn as next/exit only if it is not the playing row.
- the live pass count of every jump entry (by id): how many times that jump has already sent
  playback back (`timeline.md`); absent means 0.
- the underrun count (3.4).
- meters, published by the audio thread every 10 s: the latency (an exponential average, `new =
  0.9 old + 0.1 measured`, `signal-chain.md`) and three peaks over the past window, each published
  as `raw = floor(min(peak, 4) * 1000000)`, the peaks then restarting from 0.
- the NAM status: `none` with no model; `on` with a model enabled; `bypass` with a model and
  `nam off`; `login` while a TONE3000 login is needed or running; `downloading` during a
  download; `error` after a failed login or download (`nam.md`).

## 4. Keys

### 4.1 Decoding

Input bytes are decoded as follows (first match):

| Bytes | Key |
|---|---|
| `ESC` alone (no further byte available) | Esc |
| `ESC ESC` | Esc |
| `ESC [ A` / `ESC O A` (also with modifier parameters, e.g. `ESC [ 1 ; 5 A`) | Up |
| `ESC [ B`, `ESC O B` | Down |
| `ESC [ C`, `ESC O C` | Right |
| `ESC [ D`, `ESC O D` | Left |
| `ESC [ H`, `ESC O H`, `ESC [ 1 ~`, `ESC [ 7 ~` | Home |
| `ESC [ F`, `ESC O F`, `ESC [ 4 ~`, `ESC [ 8 ~` | End |
| `ESC [ 3 ~` | Delete |
| `ESC [ 5 ~` | PageUp |
| `ESC [ 6 ~` | PageDown |
| `ESC [ Z` | Shift-Tab (unbound) |
| other escape sequences (function keys, unknown CSI) | consumed whole, unbound |
| `ESC` followed by a character | that character (Alt is ignored) |
| `CR` (0x0D) | Enter |
| `TAB` (0x09) | Tab |
| `DEL` (0x7F), `BS` (0x08) | Backspace |
| `ETX` (0x03) | Ctrl-C |
| `DC1` (0x11) | Ctrl-Q |
| other bytes 0x00..0x1F | unbound (ignored) |
| a UTF-8 sequence of a character U+0020 or above | that character |

Modifiers on the arrow and editing keys are ignored (Ctrl-Up is Up).

### 4.2 Main screen

| Key | Effect |
|---|---|
| a character | insert it at the cursor; cursor +1; leave history browsing |
| Backspace | delete the character before the cursor, cursor -1 (nothing at 0); leave history browsing |
| Delete | delete the character at the cursor (nothing at the end); leave history browsing |
| Left / Right | cursor -1 / +1 within 0 .. length |
| Home / End | cursor to 0 / to the length |
| Up / Down | history (4.4) |
| PageUp / PageDown | message scroll -1 (not below 0) / +1 |
| Tab | completion (4.5) |
| Enter | submit (4.4) |
| Esc | clear the input, cursor 0, clear the message (the status line appears), leave history browsing |
| Ctrl-C, Ctrl-Q | set the quit flag (the program ends after this key) |
| anything else | nothing |

Positions and lengths count characters (Unicode scalar values), not bytes or cells. "Leave
history browsing" clears the browsing position (4.4) but keeps the saved input.

### 4.3 Overlays

While the help overlay is open: Up scrolls it up one line (not below 0), Down down one line,
Home to the top; **any other key** (Esc, `?`, a character, Enter, Ctrl-C, ...) closes it, resets
its scroll to 0 and does nothing else (Ctrl-C closes the overlay and does not quit). The jins
overlay behaves the same way. If both are open, the help overlay is the one shown and served.
Overlays are also closed, with their scroll reset, by a successful session load
(`timeline.md`).

### 4.4 Submitting and history

**Enter**: the line submitted is the input, or the last history entry if the input is empty or
only whitespace (empty history: the empty line). The line is pushed on the history; the input is
cleared, the cursor set to 0, the message scroll set to 0; then the line is executed
(`commands.md`). The message is not cleared by Enter: a command that sets no message leaves the
previous one displayed.

**History push**: the line is trimmed; it is appended unless it is empty or equal to the last
entry. Pushing always ends history browsing and clears the saved input. History lives only in
memory, unbounded, and is not saved between runs. A successful session load ends browsing and
clears the input, cursor, saved input and message scroll (the history itself is kept).

**Up**: with an empty history, nothing. Not browsing: save the input, start browsing at the last
entry. Browsing at entry 0: stay. Browsing at entry i > 0: go to i-1. Then the input is the entry
and the cursor goes to its end.

**Down**: not browsing: nothing. Browsing at the last entry: stop browsing, the input becomes the
saved input, cursor at its end. Browsing at i: go to i+1, input = that entry, cursor at the end.

Left, Right, Home, End and Tab do not end browsing.

### 4.5 Tab completion

Tab tries four completers in order; the first that *applies* acts, and the rest are not tried.
Byte offsets below are into the input; "words" are maximal runs of non-whitespace. After any
completer replaces the input, the cursor moves to the end of the input. `commands.md` 12 specifies
the same completers; where the two differ, `commands.md` wins.

**1. Edit row.** Applies when the input's words are exactly `edit` and one more word that parses
as a signed integer. The id is resolved (`timeline.md`: n >= 0 means id n; -k means the k-th row
from the bottom, k from 1 to the number of rows). If the resolution fails (-k out of range) the
message becomes `✗ no phrase id <word>`; if no row has that id, `✗ no phrase id <id>`; otherwise
the input becomes `edit <word> <display source of that row>` (the word as typed) and the message
is cleared.

**2. Command metadata** (vcf, sym, nam). First find the *body*: strip leading whitespace (its
length is kept as a prefix); with no words it does not apply. If the leading ASCII letters of the
first word, lowercased, are `edit`: a second word must exist and parse as an integer (else it
does not apply), and the body starts at the third word (or is empty). If they are `i`: when the
first word has characters after its letters (as `i3`), the body starts at the second word;
otherwise a second word must parse as an integer and the body starts at the third word. Otherwise
the body is the whole input after the leading whitespace.

The body's first word (case-insensitive) must be a command name or alias from the table below,
else it does not apply. Split the body (after its own leading whitespace, kept as a prefix) into
tokens; if there is only one token, or the body ends with whitespace, append an empty token. The
last token is *current*; the others are *before*. A token's *key* is its text before the first
`=` (all of it when there is none). Name matching of keys to targets and parameters is
case-insensitive against names and aliases. A parameter *takes a value* when it has values, a
lower or upper bound, or units.

*2a. Value completion* (tried first): skip if there are exactly two *before* tokens and the second
is a target. Let P be the parameter named by the key of the last *before* token; skip if none or
if P takes no value. If P has no listed values: the message becomes `<name> <P> <hint>` and the
input is unchanged, where hint is `<{range}{units}|+n|-n|+nt>` with range `lo..hi` (both bounds),
`>= lo` or `<= hi` (one bound) or `value` (none), bounds written with up to 5 decimals and
trailing zeros and point removed, and units ` <units>` when P has units. If P has values: the
first value (in table order) that starts with *current* (case-sensitive) is chosen (if none, go
to 2b); the replacement body is the *before* tokens with the first replaced by the canonical
command name, then the value, joined by single spaces, plus a trailing space.

*2b. Word completion*: start the new body with the canonical name; if the second *before* token
is a target, append its canonical name (call the next index i = 2, else i = 1).
- If *before* holds only the command word: if *current* is exactly a target, append it and the
  command's first parameter; else if *current* is empty, append the first parameter; else take the
  first target whose name or an alias starts with *current*, else the first parameter that takes a
  value whose name or alias starts with it, and append it (plus the first parameter if it was a
  target); if nothing matches the completer does not apply. Result: the words joined by spaces plus
  a trailing space.
- Otherwise walk the *before* tokens from index i: a token whose key names a parameter appends
  that parameter's canonical name, marks it used, and: when the token has an `=`, its `=value`
  part is kept (`name=value` is appended instead of the name: `cutoff=800` becomes `cut=800`);
  when it has none and the following token is neither a parameter nor a target, that following
  token is also appended verbatim and skipped. Any other token is appended verbatim. Then: if the key of
  *current* names a parameter, append its name; else append the first unused value-taking parameter
  whose name or alias starts with *current* (non-empty); else if *current* is empty, the first
  unused value-taking parameter; in these cases the result gets a trailing space. Otherwise, if the
  first word as typed differs from the canonical name (case-sensitive: an alias, or `VCF`), the
  result is the words joined without a trailing space; else the completer does not apply.

The input becomes the prefix (leading whitespace and anything before the body) + the body's own
leading whitespace + the replacement; the message is set to the completer's message (none in 2b,
so a word completion clears the message).

Metadata table (canonical names first, aliases in parentheses; bounds and units as used by the
hint; "first" is the first parameter):

- `vcf` (filter, filt, cut, cutoff, res, q, drive, drv); first `cut`.
  Targets: all (mix, master), mic (input, live), bass (sub, subbass), kanun (qanun, melody),
  drums (drum, kick, kicks), sym (tanbura, tambura, sympathetics).
  Parameters: cut (cutoff, freq, frequency) 10..22000 Hz; res (q, reso, resonance) 0..0.98;
  drive (drv) 0.1..12; wave (wav, shape) values sin, tri, squ, saw, mic; off (takes no value).
- `sym` (sympathetics, tanbura, tambura); first `decay`.
  Targets: all (mix, master), mic (input, live), kanun (qanun, melody), bass (sub, subbass),
  drums (drum, kick, kicks).
  Parameters: decay 0.9..0.99999; drive (gain) 0..512; amount (amt, level, send) 0..512;
  up (interval, transpose) values unison, second, third, fourth, fifth, sixth, seventh, octave,
  0.25..4 ratio; mic (input, live) 0..512; kanun (qanun, melody) 0..512; bass (sub, subbass)
  0..512; drums (drum, kick, kicks) 0..512; on, off (no value).
- `nam` (no aliases, no targets); first `load`.
  Parameters: load, units `name/path/url`; import (pull), units `path/url/name`; ls (list), no
  value; gain (drive) 0..100; off, no value.

Because `cut`, `res`, `q`, `drive`, `drv` are both aliases of `vcf` and names or aliases of its
parameters, a lone `q` followed by Tab is read as `vcf` with the parameter `res` already given: the
message becomes `vcf res <0..0.98|+n|-n|+nt>` and the input is unchanged (upstream behavior, kept).

**3. Phrase.** Applies when the input has exactly one word, it parses as a pitch (`tuning.md`),
the timeline has a phrase row (the bottom-most phrase row is the *current* one), a jins is
suggested, and the current phrase's source has a token made only of digits (the last such token
is the rhythm). Suggestions: with c = pitch class of the current phrase's root and t = pitch
class of the typed root (C=0, D=2, E=4, F=5, G=7, A=9, B=11, plus the accidental, mod 12) and
d = (t - c) mod 12: current jins `Bayati` and d = 10 suggests `rast`; current jins `Minor` or
`Aeolian` and d = 3 suggests `major`; nothing else is suggested (then the completer does not
apply). The input becomes `<leading whitespace><typed word> <jins> <rhythm>`, plus ` r<repeat>`
when the current phrase's repeat is above 1; the message is cleared.

**4. Session file.** Applies when the first word (after leading whitespace) is exactly `save` or
`load`. The partial name is the rest of the input after the command and the whitespace after it.
Candidates are regular files ending in `.mq`:
- `load` with a partial name that contains no `/`: every `.mq` file whose name starts with the
  partial, searched recursively from the working directory, skipping directories whose name
  starts with `.` and directories named `target`; each candidate is its path relative to the
  working directory with `/` separators.
- otherwise (`save`, or a partial containing `/`): the files directly in the partial's directory
  part (the working directory when there is none) whose name starts with the partial's last
  component; candidates are bare names in the working directory, else `<dir>/<name>`.

Candidates are sorted (byte order) and deduplicated. None: the message becomes
`✗ no .mq matches` and the input is unchanged. One: the partial is replaced by it and the message
cleared. Several: the common prefix is computed over the candidates' base names for a recursive
`load`, over the candidates themselves otherwise; the message becomes `<cmd>: ` followed by the
candidates joined by two spaces, and if the common prefix is longer than the partial, the partial
is replaced by the common prefix.

If no completer applies, Tab does nothing.

## 5. The carpet (recordings)

The carpet is not shown in the TUI. It is the background of every recording made with `m`
(`services.md` owns the recording: its audio, timing sequence, file names and the ffmpeg
invocation); this section is the reference for the pictures and the overlays drawn from the
score. All images are 1280 x 720 pixels, 8-bit RGB, written as binary PPM (`P6\n1280 720\n255\n`
then rows top to bottom); that format is exact. The pixels are free tier (`README.md`): an
implementation may draw them with its own primitives, and its pictures are compared with the
reference by eye, not by value (the video is lossy). The geometry, colors and drawing order below
are what the reference draws and what a viewer should recognize.

### 5.1 Score geometry

- The *weave score* takes the musical phrase rows of the timeline in order (jump and control
  rows contribute nothing). Each phrase contributes one tick per subdivision of its rhythm groups
  as entered (`4444` gives 16 ticks, `332332` gives 16; repeats and jumps add none). A tick is a
  *kick* when it is the first of its group (the carpet's own term: a group of 1 counts, unlike the
  drum kick of `tuning.md` 4.4). Ticks are numbered globally 0..N-1 in order.
- Angles are fractions of a turn, `t` in [0,1): `t = 0` is straight up from the centre
  C = (640, 360) and t grows clockwise. `point(r, t) = (640 + r cos a, 360 + r sin a)` with
  `a = (t - 0.25) * 2π`; `angle(x, y) = (atan2(y - 360, x - 640) / 2π + 1.25) mod 1`.
- Tick k spans `[k/N, (k+1)/N)` (one global grid, so every tick has the same arc whatever its
  phrase); its *position* is `point(214, (k + 0.5)/N)`. A phrase's *bounds* are the start of its
  first tick and the end of its last (a phrase with no ticks has none).
- *Jump routes*: walk the timeline rows in order remembering the last musical phrase row seen
  (control rows do not change it). At a jump row with a remembered phrase: the target phrase is the
  jump's target id if that is a musical phrase with bounds, else the first musical phrase whose id
  is numerically >= the target id, else the first musical phrase; the route goes from `source_t` =
  end of the remembered phrase's bounds to `target_t` = start of the target's bounds. Fail ids are
  not drawn. Routes are numbered k = 0, 1, ... in order. For drawing, `target_t` is reduced by 1
  while it is >= `source_t` (routes always run counter-clockwise, backwards in time).

Constants: inner radius R_I = 175, beat radius R_B = 214, label radius R_L = 328.

### 5.2 Drawing primitives

- *blend(x, y, rgb, a)*: skip pixels outside the image; a is clamped to [0,1]; each channel
  becomes `round(old * (1 - a) + new * a)`.
- *line*: Bresenham between integer endpoints, both inclusive, each pixel blended once.
- *thick line(t)*: with `h = floor(max(t,1)/2)`, for every offset o in -h..h draw the line shifted
  by (o, 0) and the line shifted by (0, o) (so the centre line is blended twice).
- *dot(cx, cy, r)*: r = max(r,1); every pixel with `d² = dx² + dy² <= r²` is blended with alpha
  `a * (0.35 + 0.65 * (1 - sqrt(d²/r²)))`.
- *arc(r, t0, t1, thick)* clockwise: end = t1 (+1 if t1 < t0); steps = max(8, ceil(180 |end - t0|));
  thick lines between consecutive points `point(r, t0 + (end - t0) i/steps)`, i = 0..steps
  (coordinates rounded to integers). *Counter-clockwise*: end = t1 reduced by 1 while >= t0;
  span = t0 - end; same with `t0 - span i/steps`.
- *chevrons(r, t0, t1, scale, ccw)*: end and span as for the arc; steps = max(3, ceil(70 span));
  a chevron at each `t = t0 ± span i/steps` for i = 1..steps-1. A chevron at t: p = point(r, t),
  `a = (t - 0.25) 2π`, direction d = (-sin a, cos a) clockwise or (sin a, -cos a) counter-clockwise,
  normal n = (-d.y, d.x); tip = p + d*scale; base = p - d*0.8*scale; two thick lines (t = 2) from
  base ± n*0.65*scale to the tip.
- *hash(x)* on 32-bit unsigned: x ^= x >> 16; x *= 0x7feb352d; x ^= x >> 15; x *= 0x846ca68b;
  x ^= x >> 16 (multiplications mod 2^32); `hash01(x) = hash(x) / 4294967295`.
- *phrase color(id)*: palette[id mod 8] of (88,44,122), (32,110,78), (30,104,132), (148,74,46),
  (132,105,42), (78,92,126), (118,70,112), (108,78,48). `dark(c, k) = round(c (1-k))`,
  `light(c, k) = min(255, round(c (1-k) + 255 k))`, per channel.
- *text(s, x, y, scale)*: a 5x7 font; each character advances 6*scale pixels; each set bit of a
  glyph row blends a scale x scale block. Glyph rows (top to bottom, 5 bits, the 16s bit is the
  leftmost column); lowercase letters use the uppercase glyph; any other character is blank:

  ```
  A 14 17 17 31 17 17 17   B 30 17 17 30 17 17 30   C 14 17 16 16 16 17 14   D 30 17 17 17 17 17 30
  E 31 16 16 30 16 16 31   F 31 16 16 30 16 16 16   G 14 17 16 23 17 17 14   H 17 17 17 31 17 17 17
  I 14 4 4 4 4 4 14        J 7 2 2 2 18 18 12       K 17 18 20 24 20 18 17   L 16 16 16 16 16 16 31
  M 17 27 21 21 17 17 17   N 17 25 21 19 17 17 17   O 14 17 17 17 17 17 14   P 30 17 17 30 16 16 16
  Q 14 17 17 17 21 18 13   R 30 17 17 30 20 18 17   S 15 16 16 14 1 1 30     T 31 4 4 4 4 4 4
  U 17 17 17 17 17 17 14   V 17 17 17 17 17 10 4    W 17 17 17 21 21 21 10   X 17 17 10 4 10 17 17
  Y 17 17 10 4 4 4 4       Z 31 1 2 4 8 16 31       0 14 17 19 21 25 17 14   1 4 12 4 4 4 4 14
  2 14 17 1 2 4 8 31       3 30 1 1 14 1 1 30       4 2 6 10 18 31 2 2       5 31 16 16 30 1 1 30
  6 14 16 16 30 17 17 14   7 31 1 2 4 8 8 8         8 14 17 17 14 17 17 14   9 14 17 17 15 1 1 14
  / 1 1 2 4 8 16 16        - 0 0 0 31 0 0 0         + 0 4 4 31 4 4 0
  ```

Integer conversions of computed coordinates round to nearest unless "trunc" is written (toward
zero).

### 5.3 The background image

Drawn in this order:

1. **Base weave**, every pixel: n = hash01((x * 73856093) XOR (y * 19349663)) (32-bit products),
   warp = 1.08 if x mod 4 < 2 else 0.92, weft = 1.04 if y mod 4 < 2 else 0.96, pixel =
   (trunc(6 warp weft + 3n), trunc(5 warp weft + 2.5n), trunc(4 warp weft + 2n)).
2. **Outer Hilbert curve**: the order-6 Hilbert curve (64 x 64 grid, 4096 points in curve order,
   standard d-to-(x,y) conversion) scaled uniformly and centred into the box (-640,-360)..(1920,1080)
   (scale = min(2560/63, 1440/63), so the curve spans x -80..1360, y -360..1080). For each segment,
   with midpoint m: skip it if m is outside x in [64, 1216], y in [50, 670], or within 248 of C;
   otherwise its phrase is the weave phrase number floor(angle(m) * P) (at most P-1; P = number of
   weave phrases, id 0 when there are none), c = dark(phrase color(id), 0.55); thick line t = 5 in
   dark(c, 0.75) alpha 0.24, then t = 3 in c alpha 0.42.
3. **Ring**: dot at C, r 189, black, alpha 0.78; dot r 171, (6,5,4), alpha 0.64. For each weave
   phrase with bounds (t0, t1) and lane = dark(phrase color, 0.34): clockwise arc at R_I, thick
   13, lane, alpha 0.84; arc at R_I - 16, thick 4, (22,17,12), alpha 0.68; clockwise chevrons at
   R_I, scale 6, light(lane, 0.18), alpha 0.54. Then for each tick at its position: dot r 4 (kick)
   or 3, (6,4,3), alpha 0.96; dot r 3 (kick) or 2 in (194,142,80) for a kick, else
   light(dark(phrase color, 0.20), 0.08), alpha 0.90.
4. **Labels**: for each weave phrase with bounds, at `point(R_L, (t0 + t1)/2 mod 1)` (rounded), a
   label box with a title and a ratio line (5.5).
5. **Frame**: for x = 24, 32, ... while x < 1256: len = 15 + trunc(18 hash01(x)); a line from
   (x, 28) to (x + trunc(12 hash01(x+7) - 6), 28 - len) and from (x, 692) to
   (x + trunc(12 hash01(x+13) - 6), 692 + len), both (84,70,52) alpha 0.58. For y = 36, 44, ...
   while y < 684: len = 12 + trunc(16 hash01(y+99)); lines from (38, y) to
   (38 - len, y + trunc(12 hash01(y+3) - 6)) and from (1242, y) to
   (1242 + len, y + trunc(12 hash01(y+5) - 6)), (84,70,52) alpha 0.50. Then four thick lines t = 8,
   (50,34,22) alpha 0.62: (52,40)-(1228,40), (52,680)-(1228,680), (52,40)-(52,680),
   (1228,40)-(1228,680).

### 5.4 The two overlay images

Both start black; black is made transparent when composited (5.6).

- **Centre Gosper**: thread color = light(dark(phrase color of the first weave phrase, 0.36), 0.18),
  or (122,84,42) with no phrase. The Gosper curve: axiom `A`, rules `A -> A-B--B+A++AA+B-`,
  `B -> +A-BB--B-A++A+B`, 4 rewrites; a turtle from (0,0) heading 0 draws a unit step for `A` and
  `B`, turns +60° for `+` and -60° for `-`. The points are scaled uniformly by
  `max(0.001, 2 (145 - 8) / max(width, height, 0.001))` of their bounding box and centred on C.
  Each segment whose midpoint lies within 153 of C is drawn as a thick line t = 9 black alpha 0.74,
  then t = 5 in the thread color alpha 0.82.
- **Jump arrows**: for each route k: r = max(58, 153 - 18k); color (170,126,72) for even k,
  (150,104,60) for odd; counter-clockwise arc from source_t to target_t thick 8 in (5,4,3) alpha
  0.76, then thick 4 in color alpha 0.66; counter-clockwise chevrons scale 7.5 in light(color,
  0.24) alpha 0.58; a dot r 5 in color alpha 0.88 at point(R_B, target_t mod 1).

### 5.5 Label boxes

Title: split the phrase source on `,`; in each part drop tokens made only of digits and tokens
starting with `r`; a part with two or more tokens gives `<FIRST> <SECOND>` uppercased, with one
token that token uppercased, with none nothing; join the parts with `+`. (Because of the `r` rule
a jins named `rast` is dropped: `d rast 4444` is titled `D`; upstream behavior, kept.) If that is
empty: the jins names joined by `+`, uppercased; if there are none, the first three non-digit
tokens of the source joined by spaces, uppercased. Ratio line: every ratio of every jins of the
phrase except `1/1`, in order, joined by single spaces.

Box: text width tw = max(6 * 2 * len(title), 6 * len(ratios), 48); bw = tw + 16; bh = 42;
x0 = (x - floor(bw/2)) clamped to [74, 1280 - bw - 74], y0 = (y - floor(bh/2)) clamped to
[58, 720 - bh - 58] (when a range is empty its lower bound is used). Fill the box with black at
alpha 0.96; its four edges as thick lines t = 2 in (48,36,18) alpha 0.82 (top and bottom from x0
to x0+bw, left and right from y0 to y0+bh); the title at (x0+8, y0+7) scale 2 in (150,112,54)
alpha 0.78; the ratio line at (x0+8, y0+26) scale 1 in (118,88,42) alpha 0.72.

### 5.6 Composition and the dynamic layers

Per video frame (30 frames per second, `services.md`): the background; over it the Gosper image
with black keyed out (similarity 0.02, blend 0.05), rotated about the image centre by the angle of
the current tick (below), the uncovered area transparent; over that the jump image with black
keyed out (similarity 0.003, blend 0.02); then the highlight boxes; then the audio waveform (below);
then the HUD text (5.7).

Times come from the render sequence of `services.md`: entries (row, bpm, sustain, play number,
jump snapshot, arrived-via-jump id), each lasting its bar length; a subdivision lasts
`60 / (2 bpm)` s; every interval below ends 0.0001 s before its nominal end. Subdivision i of a
phrase lights the tick `i mod (tick count)` of that phrase.

Highlight boxes are filled squares at the tick position (x, y rounded), outer size 6 for a kick
else 4, inner size 3 for a kick else 2, placed at (x - floor(size/2), y - floor(size/2)); colors
are RGB with alpha; drawn in layer order:

| Layer | Box | Color | When |
|---|---|---|---|
| 0 | outer, every tick | (0x66,0x66,0x66) @ 0.72 | whole video |
| 1 | inner, every tick | (0xA0,0xA0,0xA0) @ 0.88 | whole video |
| 2 | outer, ticks of the next different phrase | (0x80,0x80,0xFF) @ 0.42 | during each entry, for the first later entry whose row differs |
| 3 | inner, same | (0xD0,0xD0,0xFF) @ 0.88 | same |
| 4 | outer, current tick | (0x44,0xFF,0x88) @ 0.20 | during its subdivision |
| 5 | inner, current tick | (0xD8,0xFF,0xAA) @ 0.82 | same |
| 6 | square of size max(cell size + 3, 8) centred on every 7th jump-link cell (cell index mod 7 = 0) of the jump the entry arrived by | (0xD8,0xB0,0x60) @ 0.70 | during subdivision 0 of an entry that arrived via a jump |

*Jump-link cells* of route k: r = max(58, 153 - 18k); steps = max(12, ceil(130 |source_t -
target_t|)); cells at point(r, source_t + (target_t - source_t) step/steps) for step = 0..steps,
size 7 for the last and 5 for the others.

*Gosper rotation*: over the first cycle's entries (time taken modulo the cycle length when the
recording has more than one cycle), during each subdivision the rotation is `2π * (start + end)/2`
of the lit tick's span (radians, clockwise on screen); outside every subdivision it is 0.

*Waveform*: the audio drawn as a centred-line waveform 1280 x 360 at 30 fps in (0x20,0x14,0x0C),
placed in the lower half (y 360..719), black keyed out (similarity 0.04, blend 0.25), at alpha
0.16.

### 5.7 The HUD text

**Owner:** `services.md` 1.8 (`maqam-live.ass`) is the reference for the HUD (free tier, compared
by eye); this section is its summary in terms of what the viewer sees, and where the two differ
`services.md` wins.

The HUD is subtitle text at a 1280 x 720 canvas. Styles: *Line*, monospace (DejaVu Sans Mono),
24 px, bold, primary black, top-left aligned, margins 20 (left), 20 (right), 10 (vertical);
*URL*, Arial 20 px bold, (120,221,120), outline 3, shadow 1, bottom-left, vertical margin 38;
*JumpCounter*, monospace 18 px bold, (144,144,144), outline 3, shadow 1, centred on its position.
Spaces in row text are hard spaces (never collapsed).

For each render entry, for its duration:
- a header line `   bpm:{bpm rounded:<4} sus:{sus:.1}s` plus `  cycle <c>/<cycles>` when
  recording more than one cycle, in (112,255,160);
- the URL line `https://github.com/rfielding/maqam`;
- for each jump route's jump, `[c/t]` (c = min(pass + 1, max(t,1)) from the entry's jump snapshot)
  centred at point(max(46, 127 - 20k), source_t);
- one line per timeline row, the first at vertical offset 30 and each next 26 px lower, built like
  the TUI row (3.4) with these differences: the row color is (0,255,0) for the playing phrase row,
  (128,128,255) for the next different row, (144,144,144) otherwise, applied to the whole row after
  the guard `•` (which is black); the marker of the next row is `▸ ` when the current phrase is
  leaving (last repeat) else `▷ `, and `◇` is not used; lanes are success lanes only and carry the
  row color; the jump status is `[c/t]` also for times 0; the playing phrase row is re-issued per
  subdivision with the current rhythm character drawn black with a white 6 px outline (so it reads
  as an inverse block) and the rest green.
- when the sequence has no explicit stop row, after the last played row a virtual row
  `---: <marker><lanes>{[stop]:<S} stop` (marker `▸ ` and color (128,128,255) on the final entry,
  else `· ` and (144,144,144)).

After the last entry, until the end of the audio tail, a single stop row is shown in (0,255,0)
with marker `▶ `: the explicit stop row (`{id:>3}: ` and its source) or `---: ` and `stop`, at
vertical offset `30 + 26 floor(rows/2)`.

## 6. Gaps closed

Each line names what upstream (Rust, 72c11f5) or the earlier Zig port left open, and the rule
this document fixes.

1. **Underrun count in the header.** Upstream counts nothing and shows nothing; the registry
   requires the count in the header. Rule: 3.4 `xrun:<n>` (shown from the first underrun), with
   the meter given priority over the title so the count is never clipped.
2. **Header overflow.** Upstream draws title then meter and clips the meter's end when the title
   is long (at 80 columns with a session loaded the NAM status is lost). Rule: meter priority (3.4).
3. **Small terminals.** Upstream's layout comes from a constraint solver; 3.2 tabulates its result
   so implementations without that solver draw identical cells.
4. **Box title position.** The Zig port starts titles two columns in; upstream starts them right
   after the corner (3.3).
5. **Underline.** The Zig port cannot underline; the current rhythm subdivision and the overlay
   headings are underlined (SGR 4).
6. **Help text.** Upstream embeds its README at build time; the Zig port omits it. Rule: the help
   overlay shows `docs/help.md` (a shared document of this specification) and the language
   reference of `commands.md` Appendix A, in the format of 3.8.
7. **Terminal restoration.** Upstream restores the terminal only on a normal quit (an error or a
   panic leaves raw mode and the alternate screen). Rule: restore on every exit path (2.4).
8. **Output during the TUI.** Upstream prints `Requested buffer size: ...` on stdout and audio
   errors on stderr; the latter corrupt the screen during the TUI. Rule: the buffer-size line goes
   to stderr before the terminal is entered; nothing is printed while the TUI runs: stderr points
   at the null device until the terminal is left, and a stream error is the message
   `✗ audio error: <text>` (2.4).
9. **`--bufsize` parse failure.** Upstream prints `Failed to parse: ...` on stdout. Rule: stderr
   (command mode's stdout carries only its result).
10. **Control bytes.** Upstream (crossterm) turns Ctrl-<letter> into the plain letter and inserts
    it (Ctrl-A inserts `a`; a pasted LF inserts `j`; BS, 0x08, inserts `h`); the Zig port drops
    them. Rule: unbound control bytes are ignored and BS is Backspace (4.1).
11. **Ctrl-Q.** The Zig port read it specially; it is a normal binding here (4.1, 4.2).
12. **Pasted input.** The Zig port decodes only the first key of a read and loses the rest. Rule:
    all bytes are decoded, one key per loop iteration (2.2).
13. **Wide characters and cursor.** Upstream positions the cursor by character count and lets it
    run past the box. Rule: by display width, clamped to the interior (3.5).
14. **Tabs and control characters in messages** are drawn as spaces (0); upstream writes them raw.
15. **Label box clamp.** Upstream panics when a label is wider than 1132 px (its clamp bounds
    cross); rule: the lower bound wins (5.5).
16. **Hook usage and exit codes** (1.1, 1.2, 1.5) are not in upstream; they follow the registry's
    hooks and the earlier port's usage texts. `--onsets` (1.1) is new: it makes the timing and
    pitch of a render comparable exactly while its samples are only comparable. The load failure
    text is `timeline.md`'s without its `load failed: ` prefix, so a hook says it once.
17. **Unused upstream modules.** `renderer.rs` and `source_background.rs` are compiled but nothing
    calls them; `osc.rs`, `midi.rs`, `camera.rs` and `take.rs` are not even compiled into the
    binary (not declared as modules). They specify nothing. `record.rs` delegates to
    `record_old.rs`, which is the recorder; `carpet.rs` is used only by it.
18. **Documents vs code (carpet).** `docs/weaving-language.md` says every phrase gets the same
    border length, adjacent phrases are separated by a gap and repeated rhythm motifs are counted
    once; `docs/carpet-renderer.md` mentions a maqam legend in the lower border. The code (and so
    this specification) uses one global tick grid with no gaps, counts every entered group, and
    draws no legend; per-phrase label boxes stand in for it.
19. `book/screenshot1.png` shows an older row format (no guard, status after the source); it is
    illustrative only.

## 7. Conformance tests

Key sequences are written as key names separated by spaces; `"abc"` means typing those characters.
Unless stated, the App starts as at startup with an empty timeline, no globals file, W = 80, H = 24,
and nothing playing (cur = 0, plays = 0, next and exit = none).

1. **Layout 80x24**: T rows 0-15, C rows 16-18, R rows 19-22, P row 23.
2. **Layout small**: H = 8 gives T 0-2, C 3-4, R 5-6, P 7; H = 4 gives T 0-2, R 3; H = 3 gives
   only T 0-2; H = 11 gives T 0-2, C 3-5, R 6-9, P 10.
3. **Header at 80**: row 0 is exactly
   `┌ maqam-live .globals.ml      lat L:-- R:--  in L:-∞ R:-∞dB post:-∞dB NAM:none ┐`
   (title bold (0,255,0), meter (0,180,0)).
4. **Header with underruns**: same state, 3 underruns: row 0 is
   `┌ maqam-live .globals xrun:3  lat L:-- R:--  in L:-∞ R:-∞dB post:-∞dB NAM:none ┐`.
5. **Levels**: raw 500000 shows `-6`, raw 1000000 `0`, raw 990000 `-0`, raw 0 `-∞`; latency
   2.5 ms shows `2.5ms`.
6. **Status line at 80**: with no message (after Esc), row 19 is
   `  BPM:120 sus:1.2s vcf:off fx:off vol:1.00 phrases:0  [?] help  [z] sound  [z id` in (0,180,0);
   while paused it starts `  ⏸ PAUSED  BPM:120`.
7. **Initial message**: rows 19-22 are a box titled ` response PgUp/PgDn ` holding `? for help` in
   (0,180,0); a message `✗ bad` is drawn in (255,80,80).
8. **Editing**: `"abc" Left Left "X"` gives input `aXbc`, cursor 2; then `Home Delete` gives `Xbc`,
   cursor 0; `Backspace` at 0 changes nothing; `End Delete` changes nothing.
9. **History**: submit `bpm 100`, `bpm 100`, ` s 1 ` -> history `[bpm 100, s 1]`. Then `"x" Up`
   -> input `s 1`; `Up` -> `bpm 100`; `Up` -> `bpm 100`; `Down` -> `s 1`; `Down` -> `x` (cursor 1).
10. **Enter repeats**: after submitting `bpm 100`, `Enter` on an empty input executes `bpm 100`
    again and does not add a history entry.
11. **Esc**: `"abc" Esc` -> input empty, cursor 0, no message, row 19 shows the status line.
12. **Metadata completion**: `"vcf" Tab` -> `vcf cut `; then `Tab` -> input unchanged, message
    `vcf cut <10..22000 Hz|+n|-n|+nt>`; `"vcf k" Tab` -> `vcf kanun cut `; `"filter mic" Tab` ->
    `vcf mic cut `; `"vcf wave s" Tab` -> `vcf wave sin `; `"nam " Tab` -> `nam load `; then `Tab` ->
    message `nam load <value name/path/url|+n|-n|+nt>`; `"q" Tab` -> input unchanged, message
    `vcf res <0..0.98|+n|-n|+nt>`; `"sym de" Tab` -> `sym decay `; `"sym d" Tab` -> `sym drums decay `
    (targets are tried before parameters); `"vcf cut=800 res 0.5 " Tab` -> `vcf cut=800 res 0.5 drive `
    (the `=value` is kept); `"nam gain " Tab` -> input unchanged, message `nam gain <0..100|+n|-n|+nt>`.
13. **Edit completion**: timeline with row id 3 = phrase `d bayati 4444`, repeat 2: `"edit 3" Tab`
    -> `edit 3 d bayati 4444 r2`; `"edit 9" Tab` -> message `✗ no phrase id 9`; with 4 rows,
    `"edit -5" Tab` -> `✗ no phrase id -5`.
14. **Phrase completion**: bottom phrase `e minor 332`: `"g" Tab` -> `g major 332`; bottom phrase
    `d bayati 4444 r2` (repeat 2): `"c" Tab` -> `c rast 4444 r2`; `"f" Tab` -> unchanged.
15. **File completion**: working directory holds `a.mq`, `ab.mq`, `sub/abc.mq`, `.hid/x.mq`:
    `"load a" Tab` -> input unchanged, message `load: a.mq  ab.mq  sub/abc.mq`;
    `"load abc" Tab` -> `load sub/abc.mq`, no message; `"save a" Tab` -> message `save: a.mq  ab.mq`;
    `"load x" Tab` -> message `✗ no .mq matches`; `"load zz" Tab` -> `✗ no .mq matches`.
16. **Rows**: timeline `0: bpm 180` (control), `1: g hijaz 4444` (phrase), `2: j 1 4` (jump, counter
    0), playing row 1 with plays 0 and repeat 1, sub 2, upcoming jump row 2: S = 10; row 0 is
    `•  0: · ` + lane `    ` + `[settings] bpm 180`; row 1 starts `•  1: ▶ ┌──>[1/1]      g hijaz 4444`
    with `┌──>` in (95,125,230) and the `X...X...X...X...` third character bold underlined; row 2 is
    `•  2: · ●   [1/4]      j 1 4` with `●` in (70,150,255). A phrase row `d rast 211` shows the
    rhythm `X...` (the two groups of 1 are snares).
17. **Missing target**: a lone row `0: j 7 2` shows `•  0: ▶ [1/2]      j 7 2  [missing target]` with
    the source in (255,80,80).
18. **Progress bar**: W = 40, recording at 50 %: row P is `  ◉ rendering [=========>        ]  50%`;
    at 100 %: 18 `=` and `] 100%`.
19. **Download line**: W = 40, unknown total, 1572864 bytes, loading `amp`: `  ↓ NAM [>   ] 1.5 MiB load amp`.
20. **Overlay keys**: `?` command opens help; `Down Down` -> scroll 2; `Home` -> 0; Ctrl-C closes it
    and the program keeps running; `ls` command then `"x"` closes the jins overlay and inserts nothing.
21. **Quit**: Ctrl-Q, Ctrl-C (main screen) and the commands `q`/`quit` end the TUI with exit 0 and
    the terminal restored (alternate screen left, cursor shown, original termios).
22. **Command split**: arguments `d bayati 4444 -- -- m --` run exactly `d bayati 4444` then `m`.
23. **bufsize**: `--bufsize=abc` writes `Failed to parse: invalid digit found in string` to stderr
    and uses 64; `--bufsize= 128 ` uses 128; `--bufsize=-1` reports `invalid digit found in string`.
24. **Hook usage**: `maqam-live --render s.mq --cycles 0 --rate 48000 --wav o.wav`,
    `maqam-live --render s.mq --cycles 1`, `maqam-live --render s.mq --cycles 1 --rate 48000 --wav o.wav --onsets`
    and `maqam-live --bench s.mq --seconds 2 --speed 2` each print their usage line on stderr and
    exit 2 (the render's is
    `usage: maqam-live --render <session.mq> --cycles <n> --rate <hz> --wav <out.wav> [--onsets <path>]`);
    `--bench s.mq --seconds 601 --frames 64 --rate 48000` exits 2, and so do
    `--bench s.mq --seconds 1 --frames 1048577 --rate 48000`,
    `--bench s.mq --seconds 1 --frames 64 --rate 16777217` and
    `--render s.mq --cycles 1 --rate 16777217 --wav o.wav`.
25. **Jins color**: the key `1/1` gives h = (2166136261 * 16777619 mod 2^32) XOR 0x31, and so on per
    byte; the color is computed by 3.8 (an implementation's test checks its function against
    three keys computed by hand from that definition).
26. **Carpet geometry**: phrases with 2 and 4 ticks (N = 6): tick k spans [k/6, (k+1)/6); tick 0's
    position is point(214, 1/12) = (640 + 214 sin(30°), 360 - 214 cos(30°)) = (747.0, 174.7).
27. **Label title**: source `d bayati, a hijaz 332` gives `D BAYATI+A HIJAZ`; `d rast 4444` gives
    `D`; ratios of bayati `1/1 12/11 32/27 4/3 3/2` give the line `12/11 32/27 4/3 3/2`.
28. **Render load failure**: `s.mq` holding `MAQAM_SESSION_V3`, `P|0|1|d bayati 4444`,
    `P|0|1|d rast 332`: `maqam-live --render s.mq --cycles 1 --rate 48000 --wav o.wav` writes
    exactly `maqam-live: could not load s.mq: line 3: duplicate id 0` to stderr, writes no WAV and
    exits 1. A missing `s.mq` gives `maqam-live: could not read s.mq: No such file or directory`
    and exit 1.
29. **Onsets**: `s.mq` holding `MAQAM_SESSION_V3`, `P|0|1|d rast 22` (rhythm 2 2: kick, snare,
    kick, snare; one subdivision is 12 000 frames at bpm 120 and 48 kHz):
    `--render s.mq --cycles 1 --rate 48000 --wav o.wav --onsets o.jsonl` writes a WAV of 48 000
    frames and 26 onset lines: 14 with `"frame":"0"` (the two phrase-start melody voices, the six
    sub-bass ladder voices, the crash and the five kick-event voices, in the order of
    `synthesis.md` 3.3), 3 with `"frame":"12000"` (snare event), 5 with `"frame":"24000"` (kick
    event) and 4 with `"frame":"36000"` (the LoopWarning kick, then the snare event's three
    voices); every `bus` is `dry` (no VCF is on). The first line is
    `{"frame":"0","voice":"kanun","bus":"dry","freq_hz":"293.664800"}` (`.globals.ml` is not read,
    so the base is the startup 293.6648, `tuning.md` 2.5); each snare line has `"freq_hz":"0.000000"`.
    Two implementations give the same 26 lines.

## Appendix A. Language reference

The help overlay's last part (3.8, item 6) is the language reference of `commands.md` Appendix A,
exactly, line by line. That appendix is its single copy; the LLM system prompt (`services.md` 3.4)
uses the same text. Nothing in this document restates it.
