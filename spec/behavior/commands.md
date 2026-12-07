# The command language

This document is normative. It fixes everything a performer can observe about the command language
of maqam-live: how a line is split and parsed, every command and alias, every value form, range,
default and rejection message, what each command does to the App's state, to the timeline and to
the audio, what text is shown, the canonical source text stored for timeline rows, tab completion,
and the help text. It was derived from the upstream Rust at revision 72c11f5 (`src/command.rs`,
`src/app.rs`); where this document deliberately differs from that code it says so in
**Gaps closed** (section 17).

Other documents own neighbouring behavior and are referred to, not repeated:
`tuning.md` (pitches, the jins registry and its ratio tables, how a phrase is built from its specs,
rhythm timing), `timeline.md` (playback of entries, jumps, controls, the session file format,
globals file), `signal-chain.md` (what VCF, effects, volumes and dry do to the audio),
`synthesis.md` (sympathetic strings), `nam.md` (the effect of every `nam` command),
`services.md` (recording, LLM requests and their allowlist, MIDI clock), `terminal.md` (keys,
layout, history, command-line arguments).

## 1. Conventions

### 1.1 Terms

- **Line**: the text the performer submits (Enter in the TUI; one argument group in CLI mode, see
  `terminal.md`).
- **Part**: one `;`-separated piece of a line (section 2).
- **Token**: a maximal run of non-whitespace characters. **Whitespace** is any character with the
  Unicode `White_Space` property (space, tab, newline, U+00A0, U+2003, ...). **Trim** removes
  leading and trailing whitespace.
- **Lowercase** means ASCII lowercase: only `A`..`Z` change. All case-insensitive comparisons in
  this document are ASCII case-insensitive.
- **Message**: the single status text the App shows (the TUI status area; stderr in CLI mode).
  Each command either sets the message to a given text, clears it ("message cleared": nothing is
  shown), or leaves it unchanged. A message beginning with `✗ ` (U+2717 followed by one space) is
  an error. Throughout this document, "rejects with `X`" means: the message becomes `✗ X`, and
  nothing else changes (no state, no timeline row, no id consumed, no audio command), unless the
  text explicitly says otherwise.
- **OS error text**: wherever any document of this specification writes `{os error}`,
  `<system error>`, `<system error text>`, or a `{reason}` or `{err}` that the operating system
  reports (a failed file, directory, device or process call), or says "the OS error text", the
  text is the platform's description of the error number as C's `strerror` gives it for that
  number (on Linux, ENOENT gives `No such file or directory`), with nothing added: no error
  number, no ` (os error 2)` or other language- or runtime-specific decoration. Conformance tests
  that quote such a text quote the `strerror` text. This is the one definition; the other
  documents point here.
- **Row** / **entry**: one element of the timeline. Every row has a stable **id** (non-negative
  integer) and a **source** text (`src`). A row is a *phrase*, a *jump* or a *control*.
- **AudioCmd**: a message from the App to the audio side. Kinds used here: `AddPhrase(row)`,
  `InsertPhrase(pos, row)`, `ReplacePhrase(row)` (matched by id), `RemovePhrase(id)`, `Rotate`,
  `MovePhrase(id, down)`, `SetBpm(x)`, `SetSustain(x)`, `SetVcf(change)`, `SetVcfBank(bank)`,
  `SetFx(change)`, `SetFxSettings(settings)`, `SetVol(x)`, `SetBusVol(target, x)`, `SetDry(x)`,
  `SetPaused(b)`, `SetCurPhrase(pos)`, `QueueNextPhrase(id)`, `SetSympathetics(b)`,
  `SetSympatheticDecay(x)`, `SetSympatheticGain(x)`, `SetSympathetic(change)`, `Clear`,
  `ResetSessionState`, and the NAM kinds, whose effects `nam.md` and `signal-chain.md` give:
  `SetNamModel(model)` (install a loaded model), `ClearNamModel` (unload the model),
  `SetNamEnabled(b)` (NAM on, or bypassed), `SetNamGain(g)`, `SetNamInput(route)` (left, right
  or stereo) and `NamLatencyProbe(route)` (the latency request of `nam latency`). The text before
  the parenthesis (all of it where there is none) is the kind's **name**, exactly as written
  here; it is the `kind` field of the event log's `Phrase` message (`eventlog.md`). How AudioCmds travel to the audio side (the
  512-command channel, and the App's own ordered pending queue when it is full: the App never
  blocks, and no command is dropped or reordered) is `timeline.md`, section "Sending audio
  commands"; "send" in this document means handing the command to that mechanism.
- **Timeline first, audio second**: whenever a command changes the timeline and sends AudioCmds,
  the App changes its own timeline before it sends the first of them.

### 1.2 Number formats used in shown and stored text

Four formatting functions are used. Implementations must reproduce them exactly.

- **SHORT64(x)** (64-bit float) and **SHORT32(x)** (32-bit float): the shortest decimal digit string
  that, parsed back into the same binary format with round-to-nearest, yields exactly `x`; written
  positionally, never with an exponent; no trailing zeros after the point and no trailing point,
  so integral values have no point (`120`, not `120.0`); `-` for negative values; negative zero is
  `-0`; infinities `inf` and `-inf`; NaN is `NaN`. Examples: SHORT64(130) = `130`, SHORT64(127.5) =
  `127.5`, SHORT64(120/7) = `17.142857142857142`, SHORT32(0.999) = `0.999`, SHORT32(1e-7) =
  `0.0000001`, SHORT64(1e20) = `100000000000000000000`.
- **FIXED(x, n)**: `x` rounded to exactly `n` digits after the point, rounding the exact binary
  value of `x` to nearest with ties to even (the result of C `printf("%.<n>f")` with a correctly
  rounding C library); `-` kept for negative values including `-0.00`; `inf`, `-inf`, `NaN` as
  above. A 32-bit value is formatted from its exact value (widening to 64 bits first is exact).
- **COMPACT(x)**: FIXED(x, 5), then remove trailing `0` characters while the text contains `.`,
  then remove a trailing `.`. COMPACT(22000) = `22000`, COMPACT(0.98) = `0.98`, COMPACT(0.99999) =
  `0.99999`.

Wherever this document writes `{x}` inside a message template, the value is formatted with SHORT32
or SHORT64 according to the stated width of `x`; `{x:.2}` means FIXED(x, 2), `{x:.1}` FIXED(x, 1),
`{x:.0}` FIXED(x, 0), `{x:.5}` FIXED(x, 5). Integers are plain decimal.

**Numbers in row sources.** A number written into a row's source (and so into a session file)
uses SHORT64 when the value is stored as a 64-bit float and SHORT32 when it is stored as a 32-bit
float; `timeline.md` (section 7.2) owns this rule and its per-field table, and every source
template of this document agrees with it: SHORT64 for bpm, sustain and every value-change token
of a VCF or effect change (VALSRC, section 5.4: Set, Add, Mul, Div and Tick carry 64-bit values,
although the settings they change are 32-bit); SHORT32 for master and bus volume, dry, the sym
decay, drive, amount and send values, and nam gain. Sym intervals and harmony weights are written
by name or with FIXED (section 9.3), not with SHORT.

### 1.3 Number grammars used when parsing

- **FLOAT** (accepted by every float conversion in this document):
  `sign? ( digits ( "." digits? )? | "." digits ) ( ("e"|"E") sign? digits )?`, or
  `sign? ( "inf" | "infinity" | "nan" )` with the words matched case-insensitively. `sign` is `+`
  or `-`; `digits` is one or more ASCII `0`..`9`. Nothing else is allowed (no whitespace, no `_`,
  no hex, no empty string). The value is the correctly rounded nearest value of the target width:
  **FLOAT64** for bpm, sustain and every *value change* (section 5), **FLOAT32** (rounded directly
  from the decimal text, not via 64 bits) for vol, dry, sym values and harmony weights.
- **NAM gain** is not a FLOAT: it is the plain decimal number of `nam.md` (section 1.1: optional
  sign, digits, optional fraction, optional exponent), rounded to 32 bits; `inf`, `infinity` and
  `nan` are not numbers there and give `bad NAM gain '{token}'; type a number from 0 to 100`.
- **UINT**: `"+"? digits`, value in 0..2^64-1; overflow fails.
- **INT**: `("+"|"-")? digits`, value in -2^63..2^63-1; overflow fails.
- **Ratio** (used by `create`, section 8.25): the grammar of `tuning.md` 3.3, `p/q` or `p`
  (meaning `p/1`), each of `p` and `q` an optional `+` followed by decimal digits with a value in
  1..4294967295; anything else, including a zero numerator or denominator, is not a ratio.

## 2. Lines and parts

Processing one submitted line:

1. Split the line on every `;` character. There is no escaping and no quoting: a `;` inside an LLM
   prompt or a path also splits.
2. For each part, in order:
   1. Trim it. If it is empty, skip it.
   2. **Clock commands** are taken before the parser. If the part begins with the exact,
      case-sensitive text `clockin ` (with one ASCII space), the device name is the rest trimmed;
      start receiving MIDI clock from it (`services.md` 4) and set the message to
      `clock ← {device}`. If it begins with `clockout ` the same with sending, and the message is
      `clock → {device}`. Then continue with the next part. If the part is exactly `clockin` or
      exactly `clockout` (a bare word, also when it was typed with trailing spaces, which the trim
      removed), reject with `usage: clockin <device>` or `usage: clockout <device>` and **stop
      processing the line**, as a parse error does. (`Clockin x` and `clockin<TAB>x` are not clock
      commands; they go to the parser and are rejected as phrases: `unknown pitch 'Clockin'`,
      `unknown pitch 'clockin'`.)
   3. Otherwise **parse** the part (section 3). On a parse error: set the message to
      `✗ {error}` and **stop processing the line**: the remaining parts are not looked at.
   4. Otherwise **execute** the parsed command (sections 7 and 8). An execution error sets the
      message to `✗ ...` but does **not** stop the line; the next part is processed.
3. The message left after the last processed part is what is shown. Parts before it that set the
   message are overwritten (in CLI mode only the final message of each argument line is printed).

Consequences: `bpm 100; bpm 999; bpm 110` adds two bpm rows and shows `BPM line → 110.00`
(the middle part fails at execution); `bpm 100; bpm; bpm 110` adds one row and shows
`✗ usage: bpm <tempo|*k|/k|+n|-n>` (the middle part fails to parse, the third is never run).

A line that is empty or consists only of `;` and whitespace changes nothing and leaves the
message unchanged. (In the TUI, Enter on an empty input line re-submits the most recent history
entry instead; see `terminal.md`.)

### 2.1 Leaving an audition

While an audition is playing (section 8.24), a part that is accepted and is not `create`,
`audition`, `help`/`?` or `ls` leaves it: once the command has passed every one of its checks,
and before it changes anything or sends its own AudioCmds, the App restores the timeline on the
audio side ("resync", `timeline.md` 5.2, which owns the list): it sends, in order, `Clear`,
`SetBpm(b)`, `SetSustain(s)`, `SetVcfBank(v)`, `SetFxSettings(f)` with the *sequence start
settings* of section 6.4, `SetVol(vol)`, one `SetBusVol(target, value)` per bus in the order all,
mic, bass, kanun, drums, sym (all six, whatever their values), `SetDry(dry)`, `SetPaused(paused)`,
one `AddPhrase` per timeline row in order, then `SetCurPhrase(0)` if the timeline is not empty,
and marks the audition finished. In the event log these are the interaction's first `Phrase`
lines (`eventlog.md`). An accepted part that changes nothing (`rot` with fewer than 2 rows, `up`
on the first row, `down` on the last) leaves the audition too, with the same resync.

A part that fails to parse or is rejected leaves the audition playing and sends nothing
(registry property "A rejected command changes nothing"). So do the clock commands (section 2,
taken before the parser) and `save`, `load`, `m`, an LLM prompt and `q`, whose event-log branches
(`eventlog.md` 4) carry no such audio commands. A successful `load` replaces the playing copy
with the loaded session anyway, which ends the audition (`timeline.md` 5.5); the commands an LLM
edit applies are executed as typed commands are (`services.md` 3.12).

## 3. Parsing a part

The parser receives a trimmed, non-empty part. It tries the following steps **in this order**;
the first that applies decides. Notation: `T0`, `T1`, ... are the part's tokens; the *first token*
`T0` is split into **alpha** (its leading run of ASCII letters `A`-`Z`, `a`-`z`) and **rest0**
(everything after that run, possibly empty, possibly containing letters again, e.g. `j3x` gives
alpha `j`, rest0 `3x`). `al` is the lowercase of alpha. "Digits" below means rest0.

1. **LLM prompt.** If the part contains `:`, let `head` be the text before the first `:`, trimmed
   and lowercased. If `head` is one of `chatgpt`, `gpt`, `openai` (provider ChatGPT) or `claude`,
   `anthropic` (provider Claude), this is an LLM prompt; the prompt is the text after the first
   `:`, trimmed. An empty prompt rejects with
   `type a question after the colon, like chatgpt: how do i set a vcf filter?`. Otherwise the
   command is `AskLlm(provider, prompt)` (section 8.27). (`Claude :hi` is a prompt; `vcf cut=100`
   has no colon; `d bayati: x` is not a prompt because `d bayati` is not a provider.)
2. **Exact keywords** (the whole part, case-sensitive, compared after the trim):

   | Part | Command |
   |---|---|
   | `q`, `quit` | Quit |
   | `?`, `help` | Help |
   | `clear` | Clear |
   | `rot` | Rotate |
   | `stop` | Stop |
   | `sym`, `sympathetics`, `tanbura`, `tambura` | Sympathetics(on) |
   | `sym on`, `sympathetics on`, `tanbura on`, `tambura on` (one ASCII space) | Sympathetics(on) |
   | `sym off`, `sympathetics off`, `tanbura off`, `tambura off` | Sympathetics(off) |
   | `start` | Queue(start) (section 8.6) |
   | `pause` | TogglePause |
   | `m` | Record(1) |

   Upper-case or padded variants that miss this table fall through to the later steps: `SYM`,
   `sym  on` still reach step 4 and mean the same; `Q` reaches step 13 (`q` is a VCF alias) and is
   rejected with the VCF usage; `QUIT`, `Stop`, `HELP`, `help me` reach the phrase step and are
   rejected as unknown pitches.
3. **Record.** If the lowercase of `T0` starts with `m` but not with `ma`: the repeat count is
   parsed from the lowercase `T0` after its first character if that is non-empty, otherwise from
   `T1` if present; either is parsed as UINT and a missing or failing count is 1; a count of 0
   becomes 1. The command is `Record(count)`. This step catches *every* first token beginning with
   `m`/`M` except `ma...`: `m3`, `M 2`, `mute`, `mic` all record (`mute` and `mic` record once).
4. **Sympathetics.** If `al` is `sym`, `sympathetics`, `tanbura` or `tambura` (digits may follow
   and are ignored): section 8.21.
5. **`z`** (al = `z`): section 8.6.
6. **`j`** (al = `j`): section 8.9.
7. **`edit`** (al = `edit`): section 8.11.
8. **`up`** / **`down`** (al = `up` / `down`): section 8.13.
9. **`i`** (al = `i`): section 8.10.
10. **`bpm`** (al = `bpm`): section 8.14.
11. **`tuneto`** (al = `tuneto`): section 8.16.
12. **Sustain**: al is `s` or `sus` **and digits are empty**: section 8.15.
13. **VCF**: al is one of `vcf`, `filter`, `filt`, `cut`, `cutoff`, `res`, `q`, `drive`, `drv`
    **and digits are empty**: section 8.19.
14. **Effects**: al is one of `fx`, `flanger`, `flange`, `chorus`, `choir`, `reverb`, `rev`,
    `delay`, `pingpong`, `cab`, `cabinet` **and digits are empty**: section 8.20.
15. **`nam`** (al = `nam`): section 8.22.
16. **`vol`** (al = `vol`): section 8.17.
17. **`dry`** (al = `dry`): section 8.18.
18. **`x`** (al = `x`): section 8.12.
19. **`ls`**: the whole part is exactly `ls` (case-sensitive): ListJins (section 8.23).
20. **`audition`** (al = `audition`): section 8.24.
21. **`create`** (al = `create`): section 8.25.
22. **`delete`** (al = `delete`): section 8.25.
23. **`save`** / **`load`** (al = `save` / `load`): section 8.26.
24. Otherwise the part is a **phrase** (section 8.8).

Matching on `al` makes these heads case-insensitive (`BPM 120`, `Vcf cut 800`, `X 3` work) and
means trailing characters on the first token change which step applies only as stated: e.g.
`bpm120` reaches step 10 and is rejected for its missing value; `cut100` skips step 13 (digits
non-empty) and is rejected as a phrase (`unknown pitch 'cut100'`); `x3` deletes id 3.

### 3.1 Nesting

`edit` and `i` parse the remainder of their part as a command (sections 8.10, 8.11); that inner
parse follows this whole section, so its own errors are reported as they are. An inner command
that is itself `edit` or `i` is not allowed ("unsupported command after edit/insert"). An
implementation must not recurse without bound: when the inner text begins another `edit`/`i`
more than 64 levels deep, it rejects with the outer command's "unsupported command after ..."
message without parsing further.

## 4. Grammar summary

Informal EBNF over tokens; `|` alternatives, `[ ]` optional, `{ }` repetition, `"..."` literal
(case-insensitive where the head is matched on `al`, see section 3). Sections 8.x are normative
where they add detail.

```
part        = llm | keyword | record | sym | z | jump | edit | move | insert | bpm | tuneto
            | sustain | vcf | fx | nam | vol | dry | delete-rows | "ls" | audition | create
            | delete-jins | save | load | phrase ;
llm         = provider ":" text ;          provider = chatgpt|gpt|openai|claude|anthropic
keyword     = "q"|"quit"|"?"|"help"|"clear"|"rot"|"stop"|"start"|"pause"|"m"
            | symword [ " on" | " off" ] ;  symword = sym|sympathetics|tanbura|tambura
record      = "m"<UINT> | "m" [ UINT ] ;    (any first token m..., not ma...)
z           = "z"[<idref>] | "z" [ idref ] ;
jump        = "j"<idref> tail | "j" idref tail ;
tail        = [ "else" INT ] [ times ] ;   times = UINT | "always" | "forever" | "∞"
edit        = "edit" WS1 INT WS1 command ;  (WS1: exactly one whitespace character)
insert      = "i"<idref> command | "i" WS1 INT WS1 command ;
move        = ("up" | "down") INT ;
delete-rows = "x"<idref> { INT } | "x" INT { INT } ;
bpm         = "bpm" change ;
sustain     = ("s" | "sus") change ;
tuneto      = "tuneto" pitch ;
vol         = "vol" [ FLOAT ] | "vol"<FLOAT> | "vol" bus FLOAT ;
bus         = all|mix|master | mic|input|live | bass|sub|subbass | kanun|qanun|melody
            | drums|drum|kick|kicks | sym|tanbura|tambura|sympathetics ;
dry         = "dry" FLOAT{"%"} ;
vcf         = ("cut"|"cutoff"|"filt"|"filter") change | ("res"|"q") change
            | ("drive"|"drv") change | "vcf" [ vcftarget ] vcfbody ;
vcfbody     = (empty, only without target) | "off" | change [ change [ change ] ]
            | [ change [ change [ change ] ] ] named { named } ;
named       = vcfkey "=" value | vcfkey value ;
vcfkey      = cut|cutoff|freq|frequency | res|q|reso|resonance | drive|drv | wave|wav|shape ;
fx          = "fx" "off" | effect [ "on" | "off" ] | effect { fxparam }
            | ("cab"|"cabinet") [ cabmodel ] { fxparam } ;
effect      = flanger|flange | chorus|choir | reverb|rev | delay|pingpong | cab|cabinet ;
fxparam     = name "=" change | name change ;
sym         = symword [ symtarget ] { symitem } ;
nam         = "nam" namrest ;               (see nam.md; summary in 8.22)
audition    = "audition" ( jinsname | jinsspec { "," jinsspec } ) ;
create      = "create" NAME RATIO { RATIO } ;
delete-jins = "delete" NAME ;
save        = "save" [ path ] ;   load = "load" path ;
phrase      = jinsspec { "," jinsspec } [ repeat ] ;
jinsspec    = pitch jinsname [ rhythm ] { ignored-token } ;
repeat      = "r"<UINT> | <UINT not above 20> ;   (last token only)
change      = FLOAT | "+"FLOAT | "-"FLOAT | "*"FLOAT | "/"FLOAT | FLOAT"t" ;  (section 5)
idref       = INT | "start" ;
```

## 5. Value changes

Commands `bpm`, `s`/`sus`, every VCF value (cut, res, drive) and every effect value (flanger,
chorus, reverb, delay parameters and cab mix) take a **value change**. No other command takes
one: vol, dry, sym and nam values are plain numbers.

### 5.1 Parsing a value-change token

Given a token `t` (already a single token; trimmed):

1. If `t` ends with `t`: remove that one final `t`; the remainder must be a FLOAT64, else reject
   with the command's usage message. Result **Tick(n)**. (`+2t` and `2t` are Tick(2); `-0.5t` is
   Tick(-0.5); `t` alone is rejected.)
2. Otherwise, if `t` is at least two characters long: let `op` be its first character and `r` the
   rest. If the first character is not ASCII, reject with the usage message. If `r` is not a
   FLOAT64, reject with the usage message, **whatever `op` is**. Then:
   `+` gives **Add(r)**; `-` gives **Add(-r)**; `*` gives **Mul(r)**; `/` gives **Div(r)**; any
   other first character gives **Set(t)** where the whole `t` must be a FLOAT64 (else usage).
3. Otherwise (one character) `t` must be a FLOAT64: **Set(t)**.

Because step 2 requires the text after the first character to be a number on its own, some
FLOAT64 spellings are rejected: `1e2` (`e2` is not a number), `1.` (`.`), `nan`, `inf`. Accepted:
`120`, `.5`, `1.5`, `12e3` (Set 12000), `+inf` (Add(inf)), `--5` (Add(5)), `+-5` (Add(-5)),
`*-2` (Mul(-2)), `/0` (Div(0), which fails when applied).

### 5.2 Applying a value change

To a current value `c`: Set(n) gives `n`; Add(n) gives `c + n`; Mul(n) gives `c * n`; Div(n) gives
`c / n`, except that `n == 0` (either zero) fails with the error `division by zero`; Tick(n) gives
`c` (unchanged). Arithmetic is in 64-bit floating point.

### 5.3 Per-tick steps

VCF and effect values carry a **step per tick** next to each value (initially 0). For those
values only:

- **Tick(n)** leaves the value unchanged and sets its step to `n`.
- **Add(n) with n equal to 0** (`+0`, `-0`, `+0.0`, ...) leaves the value unchanged and sets its
  step to 0: this is how a running tick is stopped.
- Any other change sets the value (after applying) and leaves the step as it was.

A **tick** happens on the audio side at each sounding subdivision event while playback is not
paused: after that event's voices are started, every *enabled* VCF partition and every *enabled*
effect adds each of its steps to its value and clamps the value to the parameter's range
(section 8.19 and 8.20 ranges): the 32-bit value is widened to 64 bits, the 64-bit step added
in 64-bit floating point, the sum rounded to the nearest 32-bit value, and that clamped (as
every other value change is applied, 5.2 and 8.19 step 2). Disabled partitions/effects do not move. The cabinet mix has no
step: a tick change of `cab mix` is accepted and has no effect at all.

For bpm and sustain there are no steps: Tick(n) and Add(0) simply produce the current value, so
`bpm +2t` adds a row `bpm 120` when the current tempo is 120.

### 5.4 Canonical text of a value change (VALSRC)

Used whenever a value change is written into a row's source. A value change carries a 64-bit
value, so its number is SHORT64 even where the setting it changes is 32-bit (section 1.2; the
per-field table of `timeline.md` 7.2 says the same):

| Change | Text |
|---|---|
| Set(n) | SHORT64(n) |
| Add(n), n < 0 | SHORT64(n) (e.g. `-0.1`) |
| Add(n), otherwise | `+` SHORT64(n) (e.g. `+100`), with negative zero written as `+0` |
| Mul(n) | `*` SHORT64(n) |
| Div(n) | `/` SHORT64(n) |
| Tick(n), n < 0 | SHORT64(n) `t` (e.g. `-5t`) |
| Tick(n), otherwise | `+` SHORT64(n) `t` (e.g. `+2t`), with negative zero written as `+0t` |

## 6. App state, defaults and ids

### 6.1 State touched by commands

| State | Initial value |
|---|---|
| timeline | empty |
| next id | 0 |
| bpm (App copy) | 120 (64-bit) |
| sustain (App copy) | 1.25 s (64-bit) |
| VCF bank | focus `all`; six partitions all, mic, bass, kanun, drums, sym; each disabled, cutoff 1200 Hz, resonance 0.35, drive 1.5, steps 0, wave `sin` except mic whose wave is `mic` |
| effects | flanger off, rate 0.22 Hz, depth 0.75, delay 2.8 ms, feedback 0.45, mix 0.35; chorus off, rate 0.7 Hz, depth 0.55, delay 18 ms, mix 0.32; reverb off, mix 0.18, decay 0.65; delay off, time 0.28 s, feedback 0.42, mix 0.22; cabinet off, model vintage, mix 1.0; all steps 0 (32-bit values) |
| vol | 1.0 (32-bit) |
| bus vol | 1.0 for each of all, mic, bass, kanun, drums, sym |
| dry | 0 % |
| tuneto | `d` |
| paused | false |
| last rhythm | `[3, 3, 2]` |
| session path | none |
| message | `? for help` |

vol, bus vols, dry and tuneto are then read from the globals file (`timeline.md`); a globals
error sets the message to `✗ {error}`. At startup the App sends `SetVol(vol)`, then
`SetBusVol(target, value)` for each bus whose value is not 1 (order all, mic, bass, kanun, drums,
sym), then `SetDry(dry)`.

The App's bpm, sustain, VCF bank and effects copies are used to validate and describe commands.
They are changed only by the plain (non-`i`, non-`edit`) bpm, s, vcf and effect commands and by
`load`; they do not follow ticks or timeline playback.

### 6.2 Ids

- A new row takes the current **next id**, and next id increases by 1. Ids are never renumbered:
  insert, edit, delete, move and rotate keep every existing row's id. Deleting a row does not
  free its id for reuse.
- `clear` sets next id to 0. `load` sets it to one more than the largest id in the loaded file
  (0 for an empty timeline).
- `edit` keeps the edited row's id.
- A rejected command consumes no id.
- **Bound**: the timeline holds at most 4096 rows. A command that would add a row (append or
  insert) to a timeline that already holds 4096 rows, after its own validation has passed,
  rejects with `the timeline holds at most 4096 entries; delete some with x <id> first`.

### 6.3 Id references

An **id reference** names a row. Where a command accepts one, it is resolved against the current
timeline as follows:

| Reference | Resolves to |
|---|---|
| `start` (case-insensitive; only where a command accepts it) | the id of the first row; fails if the timeline is empty |
| `n >= 0` | the id `n` itself, **whether or not a row with that id exists** |
| `-k` (k >= 1) | the id of the k-th row from the end (`-1` is the last row); fails if k exceeds the number of rows |

Each command then decides what a resolved id that matches no row means: most reject with
`no phrase id {id}`, but inserting *before* a non-existent non-negative id appends at the end
(section 8.10). When resolution itself fails, the message shows the reference as typed
(`no phrase id -9`; for `start`, `no phrase id start`).

Which commands accept `start`: `z start`, `start`, `j start ...`, and as the target of `j`
inside `i`/`edit`. Not accepted: the `else` address of `j`, `edit`, `i` with a separate id
token, `up`, `down`, the additional ids of `x`.

### 6.4 Sequence start settings

Used by resync (2.1), recording and load: walk the timeline from the first row; for every control
row apply it to a working copy that starts from the defaults (bpm 120, sustain 1.25, default VCF
bank, default effects): bpm and sustain rows set the value, VCF rows apply as in 8.19 (a change
that fails validation is skipped), effect rows apply as in 8.20 (failures skipped); all other
control kinds are skipped; jump rows are skipped; stop at the first phrase row.

## 7. Execution outline

Each parsed command is executed with the following general pattern. The specific steps, their
order (which determines which error is reported first), the messages and the AudioCmds are given
per command in section 8.

- **Append commands** (plain phrase, `j`, `stop`, bpm, s, vcf, effects, sym, schedulable nam):
  validate; append a new row at the end; send `AddPhrase(row)`; possibly send the matching live
  `Set...` command and update the App copy; set the message.
- **Insert** (`i <ref> <command>`): validate the inner command's values; resolve the reference to
  a position; insert the new row there; send `InsertPhrase(pos, row)`.
- **Edit** (`edit <ref> <command>`): resolve the reference to an existing row; validate; replace
  the row keeping its id; send `ReplacePhrase(row)`.
- **Live commands** (vol, vol bus, dry, tuneto, z, pause, start, help, ls, audition, create,
  delete, save, load, record, quit, LLM, clock): change live state only, never add a row.

## 8. Commands

Each subsection gives syntax and aliases, parse-time rejections (these are parse errors: they stop
the line), execution steps and execution-time rejections, the timeline effect, AudioCmds, the
shown message, and the row's canonical source.

### 8.1 `q`, `quit`

Exact keyword. Sets the quit flag; the App exits after the current line has been processed
completely (later parts of the same line still run). No message change, no row.

### 8.2 `?`, `help`

Exact keyword. Opens the help overlay (section 14); the message is unchanged; an audition keeps
playing.

### 8.3 `clear`

Exact keyword. Removes every row, sets next id to 0, sends `Clear`, message `cleared`. It does
not change bpm, sustain, VCF, effects, vol, dry, tuneto, the jins registry or the last rhythm.

### 8.4 `rot`

Exact keyword. With fewer than 2 rows: message `nothing to rotate` (not an error; nothing
changes). Otherwise the first row moves to the end (ids unchanged), send `Rotate`, message
cleared.

### 8.5 `stop`

Exact keyword (also cannot be used inside `i`/`edit`). Appends a control row of kind Stop with
source `stop`, sends `AddPhrase`, message `stop line added`.

### 8.6 `z`, `pause`, `start`

Syntax: `z`, `pause`, `z<ref>`, `z <ref>`, `start`. `<ref>` is an id reference with `start`
allowed: taken from the digits of the first token if non-empty, else from `T1` if present (any
further tokens are ignored). A reference that is neither `start` nor an INT rejects with
`usage: z [phrase-id]`. `start` is the same as `z start`; `pause` is the same as `z`.

**Toggle** (`z` or `pause`, no reference): paused becomes not paused. If now playing, send
`SetCurPhrase(0)` first (playback restarts from the first row); then send `SetPaused(paused)`.
Message `⏸ paused` or `▶ playing`.

**Queue** (`z <ref>`, `start`): resolve the reference; on failure reject with
`no phrase id {ref as typed}`; if no row has the resolved id reject with `no phrase id {id}`.
Otherwise send `QueueNextPhrase(id)` (the audio goes to that row when the current phrase ends;
`timeline.md`) and set the message `next → phrase {id}`. Paused state is not changed.

### 8.7 `m` (record)

Syntax per section 3 step 3: `m`, `m<N>`, `m <N>`. The preconditions of `services.md` 1.2 are
checked in its order, and the first that fails rejects the line: a recording is rendering, or a
finished recording's result has not yet been collected (`already rendering`); the timeline has no
rows (`nothing to record; add a phrase first, then run m again`); then the musical-content,
length and ffmpeg checks with their messages there. Otherwise start
an offline render of the timeline repeated N times with the sequence start settings
(`services.md`), message `◉ rendering {N}×…` (U+25C9, U+00D7, U+2026). When the render finishes the
message becomes `saved → {path}` or `✗ {error}`. No row.

### 8.8 Phrases

A part that reached step 24.

**Repeat suffix** (`tuning.md` 4.2 owns it; restated). Look at the last token `L` of the part
(lowercased): split it into its leading ASCII-letter run `La` and the rest `Ld`.
- If `La` is `r` and `Ld` is non-empty: candidate repeat `Ld`, explicit.
- If `La` is empty and `Ld` is non-empty: candidate repeat `Ld`, bare.
- Otherwise there is no repeat suffix (repeat 1).
The candidate must consist of ASCII digits only (no sign) and fit in 0..2^64-1, else there is no
suffix (and `L` stays part of the phrase). A
bare candidate greater than 20 is not a suffix (it stays in the phrase, normally as a rhythm). A
suffix is removed from the end of the part (with the whitespace before it); repeat is the
number, with 0 meaning 1. So `d bayati 44` has rhythm 44 and repeat 1, but **`d bayati 4` means
repeat 4 with the default rhythm**, `d bayati 12` repeat 12, `d bayati 21` rhythm 21, `d bayati
44 r3` rhythm 44 and repeat 3, `d bayati r12` repeat 12. A repeat above 20 is rejected with
`repeat <n> is too many; a phrase repeats at most r20 (use a jump for longer loops)` (`tuning.md` 4.2).

If nothing remains after removing the suffix (the part was only `r3` or `5`), reject with
`empty phrase`. The repeat bound is checked first: a part that is only `r25` is rejected with the
repeat message above, not `empty phrase`.

**Specs.** Split the remainder on `,` into specs; trim each. Each spec is parsed:
1. Its first token must be a pitch (`tuning.md` 2.1 owns the rule: a letter `a`-`g` in either
   case, an optional `+` or `#` (sharp) or `-` (flat), an optional single octave digit, default
   octave 4; characters after the octave digit are ignored, so `c4x` is c4, while any other
   character where the octave would be makes the token not a pitch: `dx`, `d++`, `clockin`).
   Missing: reject `missing pitch` (e.g. a trailing comma). Not a pitch: reject
   `unknown pitch '{token}'`.
2. Its second token must name a jins: missing rejects `missing maqam`; otherwise it is looked up
   in the live jins registry by the rule of `tuning.md` 3.2, which owns it and is restated here:
   fewer than 2 bytes never match; a registry name equal to the token exactly (case-sensitive)
   wins; else, among names equal to it ignoring ASCII case, the byte-wise smallest; else, among
   names that begin with it ignoring ASCII case, the shortest (ties: byte-wise smallest). The
   token is not lowercased first: with a custom `minor` and the built-in `Minor`, `minor` names
   the custom entry and `Minor` and `MINOR` the built-in. No match rejects with
   `unknown maqam '{token}'  (nah bay hij rast kurd saba ajam major minor modes)` (two spaces
   before the parenthesis).
3. An optional third token is the rhythm: its characters `1`-`9` in order are the group lengths;
   every other character (including `0` and letters) is dropped. If none remain reject with
   `rhythm '{token}' must be non-zero digits`; more than 64 groups reject with
   `rhythm '{token}' has more than 64 groups` (`tuning.md` 4.3).
4. Any further tokens of the spec are ignored (`d bayati 44 foo` is accepted).

A phrase stacks at most 8 specs: when the split gives more than 8 pieces the part is rejected
with `a phrase stacks at most 8 ajnas` (`tuning.md` 4.3) before any spec is parsed. These spec
rejections, and the repeat rejection above, are parse errors.

Source of each spec: the spec text trimmed. Source of the phrase: the whole part trimmed,
**including** the repeat suffix and exactly as typed (interior spacing kept:
`d nah 332,   a hij 44 r3` is stored as typed).

**Rhythm resolution.** A spec without a rhythm takes the rhythm of the nearest following spec
that has one; specs after the last spec with a rhythm take the App's **last rhythm**. After a
successful phrase add, insert or edit the last rhythm becomes the resolved rhythm of the phrase's
last spec.

**Execution (append).** Build the phrase (`tuning.md`) from its resolved specs with
*peak degree* `p` and the repeat count: `p = 4` if the timeline is empty, otherwise
`p = clamp(floor(floor(S / R) / 2), 2, 4)` where `S` is the sum of the subdivision counts of all
rows (jumps and controls count 0) and `R` the number of rows. If building fails (a combined scale
of fewer than 3 notes) reject with
`a phrase needs at least 3 notes in its scale, but this one has {n}; give the jins more ratios (create {Name} 1/1 9/8 5/4) or stack another jins after a comma`
where `{Name}` is the registry name of the first spec's jins. (This rejection is never reached: `tuning.md` 5 builds scales of one and two notes, so a
one-note jins plays its root on every subdivision; the text is kept for an implementation whose
build fails for another reason.) Otherwise update the last rhythm,
take a new id, append the row, send `AddPhrase(row)`, and clear the message.

### 8.9 `j` (jump)

Syntax: `j <to> [else <fail>] [times]` or `j<to> ...` with `<to>` in the digits of the first
token. Parse:
1. `to`: from the digits if non-empty, else `T1`; must be an INT or `start`, else reject
   `usage: j <pos> [times]`; missing rejects the same.
2. Let `b` be the index of the first token after `to` (1 when `to` came from the digits, else 2).
   If token `b` exists and equals `else` case-insensitively: token `b+1` must exist (else reject
   `usage: j <success> else <fail> [times]`) and be an INT (else reject
   `bad jump failure address`; `start` is not accepted here); the times token is `b+2`.
   Otherwise the times token is `b`.
3. times: absent means 1; `always`, `forever`, `∞` (case-insensitive) mean 0; otherwise UINT,
   else reject ``jump times must be a number or `always` `` (exact text:
   `jump times must be a number or ` + backquote + `always` + backquote). Times 0 means
   "always" (never exhausts). Times above 10000 reject with
   `jump times <n> is too many; use at most 10000, or always` (`timeline.md` 8). Tokens after the times token are ignored.

Execution (append), in this order:
1. If times is 1 reject `jump ×1 is a no-op; use j <id> 2 or omit the jump`. (So
   `j 3 else 5` without a count is rejected this way.)
2. Resolve `to`; failure rejects `no phrase id {ref}`; if no row has that id reject
   `no phrase id {id}`.
3. If `else` was given: resolve it; if resolution fails or no row has that id reject
   `no failure phrase id {ref as typed}`.
4. New id; append a jump row with the **resolved** ids; send `AddPhrase`; clear the message.

Source: `j {to} always` when times is 0 (the failure address, if any, is kept in the row but not
in the source); `j {to} else {fail} {times}` when a failure address was given; else
`j {to} {times}`. Ids are the resolved absolute ids (`j -1 2` stores e.g. `j 7 2`). Jump
playback semantics are in `timeline.md`.

### 8.10 `i` (insert)

Syntax: `i<ref> <command>` (reference in the digits of the first token; INT only in practice) or
`i <ref> <command>` where the part is split at single whitespace characters into at most three
pieces: `i`, the reference, and the rest. **Exactly one whitespace character** must separate `i`
from the reference: with two spaces the reference piece is empty and the part is rejected with the
usage. The reference must be an INT (`start` is not accepted). The rest is trimmed and must be
non-empty. Rejections: `usage: i<pos> <phrase|j target times|bpm n|s n>` for a bad reference in
the digits form; `usage: i <pos> <phrase|j target times|bpm n|s n>` for a bad or missing
reference or an empty rest.

The rest is parsed as a command (section 3; its errors are reported as they are). Accepted inner
commands and what they insert are listed below; any other inner command (`stop`, `tuneto`, `m`,
`x`, `z`, `rot`, `clear`, `help`, `ls`, `save`, `edit`, `i`, an LLM prompt, ...) rejects with
`unsupported command after insert`.

**Position.** Resolve the reference (section 6.3); failure rejects with
`no phrase id {ref as typed}`. The position is that of the row with the resolved id; **if no row
has that id the position is the end of the timeline** (the row is appended).

| Inner command | Order of checks | Row source | Message |
|---|---|---|---|
| phrase | build (8.8, peak degree 4), position | phrase source | `inserted at {pos}` |
| `j` | times==1 (`jump ×1 is a no-op; insert a phrase/control line or use j <id> 2`), to, else, position | as 8.9 | cleared |
| bpm | value (8.14), position | `bpm {SHORT64(bpm)}` | `inserted bpm at {pos}` |
| s/sus | value (8.15), position | `s {SHORT64(secs)}` | `inserted sustain at {pos}` |
| vcf | value (8.19 against the App bank), position | VCFSRC | `inserted vcf at {pos}` |
| effects | value (8.20 against the App effects), position | FXSRC | `inserted {DESCRIBE_FX(result)}` |
| `vol <v>` | position | `vol {SHORT32(v)}` | `inserted control at {pos}` |
| `vol <bus> <v>` | position | `vol {bus} {SHORT32(v)}` | `inserted control at {pos}` |
| `dry <p>` | position | `dry {SHORT32(p)}` | `inserted control at {pos}` |
| sym on/off | position | `sym on` / `sym off` | `inserted control at {pos}` |
| sym decay only | position | `sym decay {SHORT32(d)}` | `inserted control at {pos}` |
| sym drive/gain only | position | `sym drive {SHORT32(g)}` | `inserted control at {pos}` |
| other sym | position | SYMSRC | `inserted control at {pos}` |
| schedulable nam | schedulable, position, the nam command's synchronous checks (`nam.md` 1.2) | the nam row source (8.22) | as `nam.md` |

`{pos}` is the 0-based position the row now occupies. Then: new id, insert, send
`InsertPhrase(pos, row)`. An inserted row does **not** change the App's live copies (bpm,
sustain, VCF, effects, vol, dry) and sends no live `Set...` command; it takes effect when
playback reaches it. Exception: an inserted nam row's command also takes effect immediately
(`nam.md`), right after the insert; its synchronous checks (parse, name sanitization, model
resolution and build for a cached load, the one-fetch-at-a-time rule) have all passed before the
row is inserted, so a nam command that fails them is rejected with its `nam.md` message and
inserts no row. A non-schedulable nam command (login, logout, latency, import, search, ls)
rejects with `this NAM utility command cannot be scheduled`. A phrase insert updates the last
rhythm.

### 8.11 `edit`

Syntax: `edit <id> <command>`, split like `i` into `edit`, the id, and the rest at single
whitespace characters (**exactly one whitespace character** between `edit` and the id). The id
must be an INT (`start` not accepted; negative references allowed). Missing/bad id or an empty
rest rejects with `usage: edit <id> <phrase|j target [times]|bpm n|s n>`. The rest is parsed as a
command; accepted inner commands are the same as for `i`; anything else rejects with
`unsupported command after edit`. (`al` = `edit` also matches a first token like `edit3`; the
split still treats `edit3` as the head and takes the id from the next piece.)

Common steps: resolve the id (failure: `no phrase id {ref as typed}`); find the row (absent:
`no phrase id {id}`); replace it with the new row, **keeping its id** (the kind may change: a
phrase may become a control or a jump and vice versa); send `ReplacePhrase(row)`.

| Inner command | Order of checks | Row source | Message |
|---|---|---|---|
| phrase | id, row, build (peak degree 4) | phrase source | `edited {id}` |
| `j` | times==1 (`jump ×1 is a no-op; edit the row to a phrase/control line or use j <id> 2`), id, to, else, row | as 8.9 | `edited {id} → jump to {to} ×{times}` |
| bpm | id, row, value | `bpm {SHORT64(bpm)}` | `edited {id} → bpm {bpm:.2}` |
| s/sus | id, row, value | `s {SHORT64(secs)}` | `edited {id} → s {secs:.2}s` |
| vcf | id, row, value | VCFSRC | `edited {id} → {DESCRIBE_VCF(result)}` |
| effects | id, row, value | FXSRC | `edited {id} → {DESCRIBE_FX(result)}` |
| vol, vol bus, dry, sym on/off, sym decay only, other sym | id, row | as for `i` | `edited {id} → control` |
| sym drive/gain only | id, row | `sym gain {SHORT32(g)}` | `edited {id} → control` |
| schedulable nam | schedulable, id, row, the nam command's synchronous checks (`nam.md` 1.2) | the nam row source (8.22) | as `nam.md` (the nam command also takes effect immediately, after the replace, as for `i`) |

`{times}` in the jump message is the number (0 for always). Relative bpm/sustain/VCF/effect
values are computed against the App's live copies, which an edit does not change.

**Editing a phrase moves playback**: after replacing a phrase row at position `pos`, the App sets
the displayed playback position to that row (subdivision 0, play count 0, no predicted next or
exit row) and sends `SetCurPhrase(pos)`; the edited phrase starts sounding immediately. Edits to
other kinds do not move playback.

### 8.12 `x` (delete rows)

Syntax: `x<ref> [id ...]` (first reference in the digits of the first token: INT or `start`) or
`x <id> [id ...]`. Every further token must be an INT, else reject `bad id '{token}'`. No ids at
all rejects `usage: x<N>`; a bad digits reference rejects `usage: x<N> [N …]`.

Execution: process the references in order against a working copy of the timeline, each resolved
against the copy as it stands at that moment (so `x -1 -1` deletes the last two rows). A
reference that fails to resolve, or resolves to an id no row has, is collected (as typed), except
a non-negative id that an earlier reference of the same command already deleted from the copy:
it is skipped, not collected, so a row named twice is deleted once (`x 3 3` deletes row 3 and
sends one `RemovePhrase(3)`). If
any reference was collected, reject with `no id {refs}` (the collected references separated by
single spaces, e.g. `no id 9 12`) and delete nothing. Otherwise apply the deletions, send one
`RemovePhrase(id)` per deleted row in order, and clear the message. Jumps that target a deleted
id are handled by `timeline.md`.

### 8.13 `up`, `down`

Syntax: `up <id>`, `down <id>`; `T1` must be an INT, else reject `usage: up <id>` /
`usage: down <id>` (further tokens ignored). Resolve (failure: `no phrase id {ref}`); find the row
(absent: `no phrase id {id}`). `up`: if the row is first, message `id {id} is already at top`
(not an error; nothing changes); else swap it with the previous row, send
`MovePhrase(id, down=false)`, message `moved {id} up`. `down`: if last, message
`id {id} is already at bottom`; else swap with the next row, send `MovePhrase(id, down=true)`,
message `moved {id} down`.

### 8.14 `bpm`

Syntax: `bpm <change>`; `T1` required (`bpm120` has no `T1`), further tokens ignored. Missing or
unparseable: reject `usage: bpm <tempo|*k|/k|+n|-n>`.

Value: apply the change to the App's bpm (section 5.2); a division by zero rejects
`division by zero`; a result outside 20..400 inclusive (or NaN) rejects
`bpm {SHORT64(result)} out of range`.

Plain `bpm`: new id; append a control row `bpm {SHORT64(bpm)}`; set the App bpm; send
`AddPhrase(row)` then `SetBpm(bpm)`; if a MIDI clock output is running, send it the new tempo
(`services.md`); message `BPM line → {bpm:.2}`. The source holds the resolved absolute value
(`bpm +10` from 120 stores `bpm 130`).

### 8.15 `s`, `sus` (sustain)

As `bpm` with: usage `usage: s <secs|*k|/k|+n|-n>`; range 0.05..10 inclusive, rejection
`sustain {SHORT64(result)}s out of range`; row source `s {SHORT64(secs)}`; sends `AddPhrase`
then `SetSustain(secs)`; message `s line → {secs:.2}s`. (`s1` is not sustain: digits are
non-empty, so it falls through to a phrase and is rejected `unknown pitch 's1'`.)

### 8.16 `tuneto`

Syntax: `tuneto <pitch>`; `T1` required, else reject
`type a pitch after tuneto, like tuneto c or tuneto b-`; `T1` must be a pitch, else reject
`unknown pitch '{token}'; type a pitch like c, d, a, or b- after tuneto`. Further tokens ignored.

Execution (live, no row, no AudioCmd), in this order: **first write the globals file**
(`timeline.md` 9) with this pitch as its tuneto line and every other live value unchanged; if the
write fails, reject with
`could not write {path}; check directory permissions, then try the command again: {os error}`
(`{os error}` the OS error text, 1.1) and change nothing (the lattice and the stored tuneto setting stay as they were). Otherwise rebase
the oud lattice so that this pitch sounds at its 12-TET frequency (`tuning.md`; affects phrases
built afterwards, existing rows keep their frequencies) and store it as the tuneto setting.
Message `tuneto {tok} → standard MIDI {tok}` where `{tok}` is the pitch's canonical token:
lowercase letter, `+` for sharp (also when typed `#`), `-` for flat, and the octave digit only
when it is not 4 (`tuneto A4` shows `tuneto a → standard MIDI a`; `tuneto c#3` shows
`tuneto c+3 → standard MIDI c+3`).

Not accepted inside `i`/`edit`.

### 8.17 `vol`

Let `A` be the tokens after the first.

- If `A` has exactly two tokens: **bus volume**. `A[0]` must be a bus name (case-insensitive):
  `all`/`mix`/`master`, `mic`/`input`/`live`, `bass`/`sub`/`subbass`, `kanun`/`qanun`/`melody`,
  `drums`/`drum`/`kick`/`kicks`, `sym`/`tanbura`/`tambura`/`sympathetics`, else reject
  `unknown volume target '{A[0]}'; use all, mic, bass, kanun, drums, or sym`. `A[1]` must be a
  FLOAT32, else reject `bad volume '{A[1]}'`. Outside 0..2 inclusive (or NaN): reject
  `vol {bus} {SHORT32(v)} out of range 0–2` (U+2013 en dash) where `{bus}` is the canonical bus
  name (`all`, `mic`, `bass`, `kanun`, `drums`, `sym`).
- Otherwise **master volume**: if the digits of the first token are non-empty (`vol0.5`) the value
  is those digits as FLOAT32, and **1.0 if they do not parse** (`vol0.5.5` is 1.0); else with no
  `A` the value is 1.0 (`vol` alone resets to 1); with one token it must be a FLOAT32 (else reject
  `bad volume '{token}'`); with three or more tokens reject
  `usage: vol <0..2> | vol <all|mic|bass|kanun|drums|sym> <0..2>`. Outside 0..2: reject
  `vol {SHORT32(v)} out of range 0–2`.

Plain execution is **live** (no row), in this order: first write the globals file with the new
value in place of the old (every other live value unchanged); if the write fails, reject with the
`could not write ...` message of 8.16 and change nothing (the value stays as it was and no
AudioCmd is sent). Otherwise set the value and send `SetVol(v)` or `SetBusVol(bus, v)`; message
`vol → {v:.2}` or `vol {bus} → {v:.2}`. Inside `i`/`edit` the same values become timeline rows
(8.10, 8.11), which change nothing live when created and write no globals file.

### 8.18 `dry`

Syntax: `dry <percent>`; `T1` required, else reject `usage: dry <0..100>`. Every trailing `%` of
`T1` is removed and the rest must be a FLOAT32, else reject `bad dry percentage '{T1}'` (as typed,
with the `%`). Outside 0..100 inclusive: reject `dry {SHORT32(p)} out of range 0–100`. Further
tokens ignored.

Plain execution is live, in the order of 8.17: first write the globals file with the new dry (on
failure reject with the `could not write ...` message of 8.16 and change nothing, no AudioCmd);
then set dry and send `SetDry(p)`; message `dry → {p:.0}%  processed → {(100-p):.0}%` (two spaces
before `processed`). Inside `i`/`edit` it is a row `dry {SHORT32(p)}`.

### 8.19 VCF

Heads: `vcf`, and the shorthands `cut`, `cutoff`, `filt`, `filter`, `res`, `q`, `drive`, `drv`
(first token alphabetic only). The usage message (written USAGE_VCF below) is exactly:

`usage: vcf [all|mic|bass|kanun|drums|kick|sym] <cutoff> [res] [drive] | vcf [target] off | vcf <target> cut=<hz|+n|-n|+nt> res=<0..1|+n|-n|+nt> drive=<n|+n|-n|+nt> wave=<sin|tri|squ|saw|mic> | cut <hz> | res <0..1> | drive <n>`

Every value-change parse error in this section rejects with USAGE_VCF.

**Parse** (producing a *VCF change*: optional enabled, optional target, optional cutoff/resonance/
drive value changes, optional wave):

1. Head `cut`, `cutoff`, `filt` or `filter`: `T1` required (else USAGE_VCF); enabled = on;
   cutoff = change(`T1`). Further tokens ignored. Done. (`filter mic 800` is rejected: `mic` is
   not a value.)
2. Head `res` or `q`: the same for resonance. Head `drive` or `drv`: the same for drive.
3. Head `vcf`: let `R` be the remaining tokens.
   1. `R` empty: enabled = on. Done.
   2. If `R[0]` is a target name (case-insensitive): `all`/`mix`/`master`, `mic`/`input`/`live`,
      `bass`/`sub`/`subbass`, `kanun`/`qanun`/`melody`, `drums`/`drum`/`kick`/`kicks`,
      `sym`/`tanbura`/`tambura`/`sympathetics`: target = it; remove it. If `R` is now empty,
      reject USAGE_VCF (`vcf bass` alone is an error).
   3. If `R` is exactly one token equal to `off` (case-insensitive): enabled = off; target
      defaults to `all`. Done.
   4. *Named mode* applies if any token of `R` contains `=` or is (case-insensitively) a key:
      `cut`, `cutoff`, `freq`, `frequency`, `res`, `q`, `reso`, `resonance`, `drive`, `drv`,
      `wave`, `wav`, `shape`.
   5. Not named mode: enabled = on; cutoff = change(`R[0]`), resonance = change(`R[1]`) if present,
      drive = change(`R[2]`) if present (each parse error rejects); then if `R` has more than 3
      tokens reject USAGE_VCF. (`vcf on`, `vcf mic on` are rejected: `on` is not a value.)
   6. Named mode: the leading tokens of `R` before the first key-or-`=` token are positional; a
      4th positional token rejects USAGE_VCF; if there are positional tokens: enabled = on and
      they set cutoff, resonance, drive in that order. Then walk the remaining tokens with an
      index `i`; for each step set enabled = on and:
      - if the token contains `=`: name = lowercase of the text before the first `=`, value = the
        text after it (possibly empty, which then fails to parse);
      - else name = lowercase token; advance `i`; if there is no next token: if name is `drive` or
        `drv` stop the walk (a trailing bare `drive` is ignored), else reject USAGE_VCF; if name is
        `drive`/`drv` and the next token is itself a key or contains `=`, skip this `drive`
        (continue the walk at that next token); otherwise the value is the next token.
      - name `cut`/`cutoff`/`freq`/`frequency` sets cutoff; `res`/`q`/`reso`/`resonance` sets
        resonance; `drive`/`drv` sets drive; `wave`/`wav`/`shape` sets wave, which must be one of
        `sin`/`sine`, `tri`/`triangle`, `squ`/`square`/`sq`, `saw`/`sawtooth`, `mic`/`input`/`live`
        (case-insensitive), else USAGE_VCF; any other name rejects
        `unknown vcf parameter '{name}'`. Advance `i`.
      A later setting of the same parameter replaces an earlier one.

**Apply** (to a bank; used for validation, the App copy, and on the audio side):

1. The target is the change's target, or the bank's **focus** when the change names none.
2. Starting from that partition's current settings, cutoff, resonance and drive each take the
   change per sections 5.2 and 5.3 (Tick sets the step; Add(0) zeroes the step; else the value is
   computed in 64 bits and then rounded to 32 bits). Division by zero fails with
   `division by zero`.
3. Validate in this order, each on the 32-bit value:
   cutoff in 10..22000 else fail `vcf cutoff {SHORT32(c)} Hz out of range 10..22000`;
   resonance in 0..0.98 else fail `vcf resonance {SHORT32(r)} out of range 0..0.98`;
   drive in 0.1..12 else fail `vcf drive {SHORT32(d)} out of range 0.1..12`.
4. enabled = the change's enabled if given, else the partition's current enabled.
5. wave: for target `all`, the partition's current wave (a `wave` in the change is ignored); for
   `mic`, always `mic`; otherwise the change's wave if given, else the current wave.
6. Store into the bank: the focus becomes the target. Target `all`: the all partition takes the
   new settings and every other partition is disabled. Any other target: the all partition is
   disabled and that partition takes the new settings.

**Plain execution**: apply to the App bank (on failure reject with the failure text); new id;
append a control row with source VCFSRC (section 9.1); update the App bank; send `AddPhrase(row)`
then `SetVcf(change)` (the audio applies the same change to its own bank, relative values
included); message `VCF line → {DESCRIBE_VCF(result)}` (section 10.1). The row stores the change
as parsed (relative values stay relative, and a change without a target applies to the audio
bank's focus when played).

### 8.20 Effects: `flanger`, `chorus`, `reverb`, `delay`, `cab`, `fx off`

The usage message (USAGE_FX) is exactly:
`usage: flanger ... | chorus ... | reverb ... | delay ... | cab <vintage|modern|open> [mix=<0..1>] | cab off | fx off`.
Every value-change parse error in this section rejects with USAGE_FX.

**Parse** (producing an *effects change*: optional enabled flag per effect, optional cabinet
model, optional value changes):

1. Head `fx`: the rest must be exactly one token `off` (case-insensitive): all five enabled flags
   (flanger, chorus, reverb, delay, cabinet) off. Anything else rejects USAGE_FX.
2. Effect heads (case-insensitive): flanger = `flanger`/`flange`; chorus = `chorus`/`choir`;
   reverb = `reverb`/`rev`; delay = `delay`/`pingpong`; cabinet = `cab`/`cabinet`. Let `R` be the
   remaining tokens.
3. `R` is exactly one token `off` (case-insensitive, as in step 1: `reverb OFF`): that effect
   off. Done.
4. `R` empty or exactly one token `on` (case-insensitive): that effect on. Done.
5. Otherwise that effect on, and:
   1. For the cabinet only: if `R[0]` contains no `=` and is not exactly `mix` (case-sensitive), it
      must be a model: `vintage`/`4x12`, `modern`/`tight`, `open`/`1x12`/`open-back`
      (case-insensitive), else reject `unknown cabinet '{R[0]}'; use vintage, modern, or open`;
      remove it. (So `cab MIX 0.5` is rejected as an unknown cabinet.)
   2. Walk the rest in pairs: a token containing `=` gives name (lowercase, before the first `=`)
      and value (after it); otherwise the token is the name (lowercased) and the next token the
      value (missing: reject USAGE_FX). The value is parsed as a value change **before** the name
      is checked. Names per effect:

      | Effect | Parameter: names |
      |---|---|
      | flanger | rate: `rate`,`hz`,`speed`; depth: `depth`,`width`; delay: `delay`,`time`,`ms`; feedback: `feedback`,`fb`,`regen`; mix: `mix` |
      | chorus | rate: `rate`,`hz`,`speed`; depth: `depth`,`width`; delay: `delay`,`time`,`ms`; mix: `mix` |
      | reverb | mix: `mix`; decay: `decay`,`room`,`feedback` |
      | delay | time: `time`,`t`,`secs`,`seconds`; feedback: `feedback`,`fb`; mix: `mix` |
      | cabinet | mix: `mix` |

      Any other name rejects `unknown fx parameter '{name}'`. Later settings replace earlier ones.
      (`flanger on rate 0.5` is rejected: `on` is taken as a name and `rate` fails as its value.)

**Apply** (to effect settings): set the given enabled flags and the cabinet model; then apply each
given value change per sections 5.2/5.3 in the order flanger rate, depth, delay, feedback, mix;
chorus rate, depth, delay, mix; reverb mix, decay; delay time, feedback, mix; cabinet mix (no
step); values are 32-bit (computed in 64 bits, then rounded); division by zero fails
`division by zero`. Then validate **all** values in this order (first failure wins):

| Check | Range (inclusive) | Failure text |
|---|---|---|
| flanger rate | 0.01..8 | `flanger rate {v}Hz out of range 0.01..8` |
| flanger depth | 0..1 | `flanger depth {v} out of range 0..1` |
| flanger delay | 0.1..10 | `flanger delay {v}ms out of range 0.1..10` |
| flanger feedback | -0.95..0.95 | `flanger feedback {v} out of range -0.95..0.95` |
| flanger mix | 0..1 | `flanger mix {v} out of range 0..1` |
| chorus rate | 0.01..8 | `chorus rate {v}Hz out of range 0.01..8` |
| chorus depth | 0..1 | `chorus depth {v} out of range 0..1` |
| chorus delay | 5..35 | `chorus delay {v}ms out of range 5..35` |
| chorus mix | 0..1 | `chorus mix {v} out of range 0..1` |
| reverb mix | 0..1 | `reverb mix {v} out of range 0..1` |
| reverb decay | 0..0.98 | `reverb decay {v} out of range 0..0.98` |
| delay time | 0.01..2 | `delay time {v}s out of range 0.01..2` |
| delay feedback | 0..0.95 | `delay feedback {v} out of range 0..0.95` |
| delay mix | 0..1 | `delay mix {v} out of range 0..1` |
| cabinet mix | 0..1 | `cabinet mix {v} out of range 0..1` |

`{v}` is SHORT32 of the offending value.

**Plain execution**: apply to the App effects (failure rejects with the failure text); new id;
append a control row with source FXSRC (section 9.2); update the App effects; send
`AddPhrase(row)` then `SetFx(change)`; message `FX line → {DESCRIBE_FX(result)}`
(section 10.2). `fx off` turns the cabinet off as well as the four effects.

### 8.21 `sym` (sympathetic strings)

Heads (first token alpha, case-insensitive; digits after it ignored): `sym`, `sympathetics`,
`tanbura`, `tambura`. USAGE_SYM is exactly:

`usage: sym [all|mic|kanun|bass|drums] [on|off] [decay <0.9..0.99999>] [drive <0..512>] [up|down <interval>] [interval <ratio>] [amount <0..512>] [mic <0..512>] [kanun <0..512>] [bass <0..512>] [drums <0..512>]`

**Setting tokens** (case-insensitive): `on`, `off`, `decay`, `gain`, `drive`, `amount`, `amt`,
`level`, `send`, `up`, `down`, `interval`, `transpose`, `harmony`, `harm`, `chord`.
**Sym targets**: `all`/`mix`/`master`, `mic`/`input`/`live`, `kanun`/`qanun`/`melody`,
`bass`/`sub`/`subbass`, `drums`/`drum`/`kick`/`kicks` (no `sym` target). The target `all` names
all four partitions: the change is applied to mic, kanun, bass and drums as if each were named, so
its `on`/`off` sets each partition's `enabled` and leaves the master enable unchanged
(`synthesis.md` 7.1). A line without a target is different: its `on`/`off` sets the master enable.

**Parse** (producing a *sym change*). Let `R` be the tokens after the first.
1. `R` empty: enabled = on.
2. If `R` has at least 2 tokens, `R[1]` is a setting token and `R[0]` is a sym target: target =
   `R[0]`; remove it. (So `sym mic decay 0.99` targets the mic partition, while `sym mic 0.5`
   sets the mic *send* of the global line.)
3. Walk `R` (keys case-insensitive; a missing or non-FLOAT32 value rejects USAGE_SYM):

   | Key | Effect |
   |---|---|
   | `on` / `off` | enabled = on / off |
   | `decay` v | v in 0.9..0.99999 (32-bit comparison) else reject `sym decay out of range 0.9..0.99999` |
   | `gain`, `drive` v | drive = v; v in 0..512 else reject `sym gain out of range 0..512` |
   | `amount`, `amt`, `level`, `send` v | amount = v; 0..512 as above |
   | `mic`, `input`, `live` v | mic send; 0..512 as above |
   | `kanun`, `qanun`, `melody` v | kanun send; 0..512 |
   | `bass`, `sub`, `subbass` v | bass send; 0..512 |
   | `drums`, `drum`, `kick`, `kicks` v | drums send; 0..512 |
   | `up` I | interval = ratio(I) |
   | `down` I | interval = 1 / ratio(I) (I itself is validated) |
   | `interval`, `transpose` I | interval = ratio(I) |
   | `harmony`, `harm`, `chord` ... | harmony (below) |
   | `sym`, `sympathetics`, `tanbura`, `tambura` | ignored |
   | anything else | reject USAGE_SYM |

   **ratio(I)**: lowercase `I`. If it contains `/`: numerator and denominator (split at the first
   `/`) must be FLOAT64 (else USAGE_SYM); a zero denominator rejects
   `sym interval ratio cannot divide by zero`; ratio = num / den. Else if it is a FLOAT64, that
   number. Else remove every `-`, `_` and space and look it up:

   | Names | Ratio |
   |---|---|
   | `unison`, `root`, `fundamental`, `f0` | 1 |
   | `minorsecond`, `minor2`, `m2`, `b2`, `semitone`, `halfstep` | 16/15 |
   | `second`, `majorsecond`, `major2`, `wholestep`, `whole` | 9/8 |
   | `third`, `minorthird`, `minor3`, `min3`, `m3`, `b3` | 6/5 |
   | `majorthird`, `major3`, `maj3` | 5/4 |
   | `fourth`, `perfectfourth`, `p4` | 4/3 |
   | `tritone`, `flatfifth`, `sharpfourth`, `b5`, `#4` | 45/32 |
   | `fifth`, `perfectfifth`, `p5` | 3/2 |
   | `sixth`, `minorsixth`, `minor6`, `min6`, `m6`, `b6` | 8/5 |
   | `majorsixth`, `major6`, `maj6` | 5/3 |
   | `minorseventh`, `m7`, `b7` | 9/5 |
   | `seventh`, `majorseventh`, `major7` | 15/8 |
   | `octave`, `oct`, `8ve` | 2 |

   Unknown names reject USAGE_SYM. The ratio must be in 0.25..4 inclusive, else reject
   `sym interval ratio out of range 1/4..4/1`.

   **Harmony**: starting after the key, repeatedly: if the next token is a setting token and at
   least one component has been read, stop (the walk continues with that token); otherwise the
   token is an interval, ratio(token) (errors as above); then if a following token exists, is not
   a setting token and is a FLOAT32, it is the weight (in 0..512 else reject
   `sym harmony weight out of range 0..512`) and is consumed; otherwise the weight is 1. At most 8
   components: a 9th rejects `sym harmony can contain at most 8 intervals`. No component at all
   rejects USAGE_SYM. Because a non-setting token is always read as an interval, a send name after
   a harmony (`sym harmony root mic 1`) is rejected.

**Classify** the change (the *sends* are amount, mic, kanun, bass, drums):
- enabled = on, and no target, decay, drive or send: **Sympathetics(on)**;
- enabled = off, and no target, decay, drive or send: **Sympathetics(off)**;
- decay given, and no target, enabled, drive or send: **SymDecay(decay)**;
- drive given, and no target, enabled, decay or send: **SymDrive(drive)**;
- otherwise: **SymChange(change)**.
Interval and harmony do not take part in this classification: in the first four cases a given
interval or harmony is **discarded** (`sym on up fifth` is Sympathetics(on); `sym decay 0.999 up
fifth` is SymDecay(0.999)). Implementations reproduce this.

**Plain execution** (always append; values are already validated):

| Kind | Row source | AudioCmds after `AddPhrase` | Message |
|---|---|---|---|
| Sympathetics(b) | `sym on` / `sym off` | `SetSympathetics(b)` | `sympathetic strings on` / `sympathetic strings off` |
| SymDecay(d) | `sym decay {SHORT32(d)}` | `SetSympatheticDecay(d)` | `sym decay {d:.5}` |
| SymDrive(g) | `sym gain {SHORT32(g)}` | `SetSympatheticGain(g)` | `sym gain {g:.2}` |
| SymChange(c) | SYMSRC(c) (section 9.3) | `SetSympathetic(c)` | SYMSRC(c) |

Note the three spellings for a lone drive: plain gives `sym gain g`, `i` gives `sym drive g`,
`edit` gives `sym gain g`. A session load keeps the key a lone-drive Y record was written with
(`timeline.md` 7.4), so each spelling round-trips. What the strings do is in `synthesis.md`.

### 8.22 `nam`

Summary only; `nam.md` owns the `nam` behavior: its grammar details, effects, messages and
downloads. Head: step 15 of section 3 (`al` = `nam`), so digits after the letters are ignored:
`nam3 x` is a nam command whose text is `x`. Parse: the text after the first whitespace, trimmed,
is required, else reject
`usage: nam <cached-name|FILENAME.nam|URL> | nam import <FILENAME.nam|URL> [as name] | nam ls | nam off | nam gain <0..100>`.
Its first token (case-insensitive) selects:

| Form | Command | Schedulable | Row source |
|---|---|---|---|
| `login` | Login | no | |
| `logout` | Logout | no | |
| `off` | Off | yes | `nam off` |
| `on` | On (enables NAM, `nam.md` 1.3) | yes | `nam on` |
| `ls`, `list` | List | no | |
| `search`/`find` `<query>` | Search (query required: `usage: nam search <amp, artist, or tone>; describe the capture to find`) | no | |
| `import`/`pull` `<path> [as <name>]` | Import (`usage: nam import <FILENAME.nam|URL> [as name]; type a real .nam file name or URL after nam import`; empty name after ` as `: `usage: nam import <FILENAME.nam|URL> as name; type a cache name after as`) | no | |
| `pin`/`require` `<url> as <name>` | Pin (`usage: nam pin <direct-.nam-URL> as <name>`; non-http(s) URL: `nam pin requires a direct http(s) model URL`; empty name: ``nam pin needs a stable name after `as` ``) | yes | `nam pin {url} as {sanitized name}` |
| `tone3000`/`t3k` `<id> as <name>` | Tone3000 (exactly 4 tokens with `as` third, else `usage: nam tone3000 <tone-id> as <name>`; id UINT else `TONE3000 tone ID must be a number`) | yes | `nam tone3000 {id} as {sanitized name}` |
| `gain`/`drive` `<v>` | Gain (missing: `usage: nam gain <0..100>; type a number after nam gain`; not a plain decimal number (section 1.3; `inf` and `nan` included): `bad NAM gain '{v}'; type a number from 0 to 100`; outside 0..100: `NAM gain {SHORT32(v)} out of range 0..100; use nam gain <0..100>`) | yes | `nam gain {SHORT32(v)}` |
| `input`/`in` `left|l|1` / `right|r|2` / `stereo|both|lr` | Input (else `usage: nam input <left|right|stereo>`) | yes | `nam input left|right|stereo` |
| `latency` `[left|l|1|right|r|2]` (default left) | Latency (else `usage: nam latency <left|right>`) | no | |
| `load <x>` | Load (x required: `usage: nam load <model.nam|cached-name|URL>; type a .nam path, cached name, or URL after nam load`) | yes | `nam {x}` |
| anything else | Load of the whole remaining text (case kept) | yes | `nam {text}` |

`{sanitized name}` is the name after the sanitization of `nam.md` 2.2 (the name the cache uses),
not the name as typed. These are the **nam row sources** referred to by 8.10 and 8.11.

Plain execution (`nam.md` 1.2): a schedulable form first passes every synchronous check of its
nam command (parse, name sanitization, model resolution and build for a cached load, the
one-fetch-at-a-time rule); one that fails is rejected with its `nam.md` message and adds no row.
Then it appends a control row (source as in the table; the 4096-row bound of 6.2 applies), sends
`AddPhrase`, and the nam command takes effect (its NAM AudioCmds, its message, and for a fetch
the download, `nam.md`). A fetch that fails later leaves its row in place. A non-schedulable form
only runs. Inside `i`/`edit` see 8.10/8.11.

### 8.23 `ls`

The part exactly `ls`. Opens the jins registry overlay (`terminal.md` draws it: every registry
name and its ratios, sorted by name); the message is unchanged; an audition keeps playing.

### 8.24 `audition`

Syntax: `audition <Name>` or `audition <root> <Name> [rhythm] [, <root> <Name> ...]`. The text
after the first whitespace, trimmed, is required, else reject
`usage: audition <Name> | audition <root> <Name> [, <root> <Name> ...]`.
- If its first token is a pitch: split it on `,` and parse each piece as a phrase spec (8.8, same
  rejections, the stacking bound included: more than 8 pieces reject
  `a phrase stacks at most 8 ajnas` before any piece is parsed).
- Otherwise the **whole text** is matched as one jins name (8.8 step 2), else reject
  `unknown maqam '{text}'`; the single spec is root `d` (octave 4) with that jins, source
  `d {RegistryName}`.

Execution (live; the timeline is untouched): resolve rhythms with default `[1]`; build a preview
phrase (`tuning.md`, peak degree 4, repeat 1, source `[preview] {spec sources joined by ", "}`);
if building fails reject with the 8.8 build message. Replace its melody with a walk over the
scale degrees `0..n-1` (n = number of scale notes, at least 1): each degree twice going up, then,
if n > 1, degrees n-2 down to 0 each twice; every group has length 1 (`tuning.md` 8 owns the walk:
`2n` events, plus `2(n-1)` when n > 1, so 18 for a five-note scale). Set paused = false and send
(`timeline.md` 5.4) `Clear`, `SetBpm(app bpm)`, `SetSustain(app sustain)`,
`SetVcfBank(app bank)`, `SetFxSettings(app effects)`, `SetVol(vol)`, `SetDry(dry)`,
`SetPaused(false)`, `AddPhrase(preview)`, `SetCurPhrase(0)`; no `SetBusVol` is sent. The audition
is now playing (2.1).
Message `auditioning {spec sources joined by ", "}` (e.g. `auditioning d Hijaz`).

### 8.25 `create`, `delete` (jins registry)

`create <Name> <ratio> [<ratio> ...]`. `tuning.md` 3.3 owns the name rules, the ratio grammar and
the bounds; this section fixes which checks are parse errors and their order. Parse, in this
order (each failure is a parse error and stops the line):
1. `T1` is the name (case kept), required, else reject `usage: create <Name> <ratios…>` (U+2026).
2. The name must be 2 to 32 characters from `A`-`Z`, `a`-`z`, `0`-`9`, `_`, `-`, the first a
   letter, else reject
   `jins name '{Name}' must be 2 to 32 letters, digits, - or _, starting with a letter`.
3. Each further token, in order, must be a ratio (section 1.3: `p/q` or `p`, each in
   1..4294967295; so `3` is 3/1, while `3/`, `3/x`, `1/2/3`, `0/1` and `1/0` are not ratios); the
   first that is not rejects `bad ratio '{token}'`.
4. No ratios: reject `need at least one ratio`.
5. More than 64 ratios: reject `a jins has at most 64 ratios`.

Execution, in this order: some ratio must have p = q (e.g. `1/1`, `2/2`), else reject
`scale must include 1/1`; the ratios' 64-bit values p/q must be strictly ascending in the order
given, else reject `scale ratios must be strictly ascending`; creating a new name when the
registry already holds 256 names rejects `too many jins (256); delete one first` (replacing an
existing name is always allowed). Then create or overwrite (built-ins included) the registry
entry under exactly that name; message `created jins {Name}`. Existing rows keep their
frequencies; the name is available to phrases immediately (matching per 8.8). An audition keeps
playing.

`delete <Name>`: `T1` required, else reject `usage: delete <Name>`. Removes the registry entry
whose name equals `T1` exactly (case-sensitive); message `deleted jins {Name}`; if there is none,
reject `no jins '{Name}'`.

### 8.26 `save`, `load`

`save [path]`: the path is everything after the first whitespace, trimmed (may contain spaces).
Without a path the current session path is used; with neither, reject `usage: save <path>`
(execution-time). Write the session file (`timeline.md`); on success the session path becomes
this path and the message is `saved session → {path}`; on failure `✗ save failed: {os error}`
(the OS error text, 1.1).

`load <path>`: the path is required, else reject `usage: load <path>` (parse-time). Read and load
the session (`timeline.md`). On failure: `✗ load failed: {reason}` (reasons in `timeline.md`,
e.g. `empty file`, `bad header (expected MAQAM_SESSION_V3, MAQAM_SESSION_V2, or MAQAM_SESSION_V1)`,
`line {n}: ...`). On success the session path becomes this path. The success message is owned
by `timeline.md` (section 7.5), and the NAM detail texts by `nam.md` (section 1.4); the rule,
restated: the message is `loaded session ← {path}` followed, for each NAM detail the load
produced, in the order `nam.md` produces them, by `; ` and the detail's text without a leading
`✗ `; when any of those details is a failure (one beginning `✗ `, such as
`✗ NAM could not load {path}: {err}; use a supported A1/A2 .nam file`), the whole message begins
with `✗ ` (`✗ loaded session ← {path}; NAM could not load …`). The session itself loaded, so the
event log still ends the interaction with `Loaded` (`eventlog.md`). Without NAM details the
message is `loaded session ← {path}`.

### 8.27 LLM prompts

`AskLlm(provider, prompt)` (section 3 step 1). Whether the prompt is an edit request, the request,
the allowlist that checks returned commands and the messages are in `services.md`, which owns the
rejections of a prompt (`services.md` 3.3) and the order they are checked in. If a request is
already in flight the App rejects with `already asking LLM` for a question and with
`already asking LLM; wait for the current answer, then try again` for an edit request; a missing
API key rejects with the texts of `services.md` 3.3.

### 8.28 `clockin`, `clockout`

Section 2 step 2.2 (including the bare `clockin` / `clockout` usage rejections). Device handling
and the effect on tempo are in `services.md` 4.

## 9. Canonical sources

### 9.1 VCFSRC(change)

1. If enabled is off: `vcf off` when the target is `all` or absent, else `vcf {target} off`. Done.
2. Otherwise start with `vcf`; append the canonical target (`all`, `mic`, `bass`, `kanun`,
   `drums`, `sym`) if given; then `cut {VALSRC}` if a cutoff change is given; `res {VALSRC}`;
   `drive {VALSRC}`; then `wave {w}` (`sin`, `tri`, `squ`, `saw`, `mic`) if a wave is given and the
   target is neither `all` nor `mic` (an absent target keeps the wave). Join with single spaces.
   No `on` is ever written: plain `vcf` stores `vcf`.

Examples: `vcf bass 900 0.65 3.5` stores `vcf bass cut 900 res 0.65 drive 3.5`;
`vcf kanun cut=+100 wave=SAW` stores `vcf kanun cut +100 wave saw`; `res 0.5` stores
`vcf res 0.5`; `vcf mic cut 800 wave saw` stores `vcf mic cut 800`; `vcf mix off` stores
`vcf off`.

### 9.2 FXSRC(change)

1. If all five enabled flags are given as off: `fx off`.
2. Otherwise the first effect, in the order flanger, chorus, reverb, delay, cabinet, that has any
   field given decides (a parsed change only ever has one):
   - Written head `flanger`, `chorus`, `reverb`, `delay` or `cab` (aliases are canonicalized:
     `rev` stores `reverb`, `pingpong` stores `delay`, `cabinet` stores `cab`).
   - If that effect's enabled flag is off: head + ` off`. Done.
   - Then the given parameters in fixed order, each `name VALSRC`: flanger `rate`, `depth`,
     `delay`, `feedback`, `mix`; chorus `rate`, `depth`, `delay`, `mix`; reverb `mix`, `decay`;
     delay `time`, `feedback`, `mix`; cabinet: the model name (`vintage`, `modern`, `open`) if
     given, then `mix VALSRC`.
   - No `on` is written: `reverb on` and `reverb` both store `reverb`.

Examples: `rev mix=0.3 room 0.5` stores `reverb mix 0.3 decay 0.5`; `cab 4x12 mix 0.5` stores
`cab vintage mix 0.5`; `pingpong t 0.5` stores `delay time 0.5`; `flanger rate +0.1t` stores
`flanger rate +0.1t`.

### 9.3 SYMSRC(change)

Tokens joined by single spaces: `sym`; the canonical target (`all`, `mic`, `kanun`, `bass`,
`drums`) if given; `on`/`off` if enabled is given; `decay {SHORT32}`; `drive {SHORT32}` (for the
drive/gain value); the interval if given: if the ratio is below 1, `down {NAME(1/ratio)}`, else
`up {NAME(ratio)}`; the harmony if given: `harmony` then for each component
`{HNAME(ratio)} {weight:.2}`; then `amount`, `mic`, `kanun`, `bass`, `drums` each with SHORT32 of
its value, in that order.

NAME(r): the first entry of this table within 0.000001 of r, else FIXED(r, 5):
1 `unison`, 16/15 `minor-second`, 9/8 `second`, 6/5 `third`, 5/4 `major-third`, 4/3 `fourth`,
45/32 `tritone`, 3/2 `fifth`, 8/5 `sixth`, 5/3 `major-sixth`, 9/5 `minor-seventh`, 15/8 `seventh`,
2 `octave`. HNAME(r) is `root` when r is within 0.000001 of 1, else NAME(r).

Examples: `sym interval 3/2` stores `sym up fifth`; `sym down fifth` stores `sym down fifth`;
`sym interval 7/4` stores `sym up 1.75000`; `sym harmony root third fourth octave` stores
`sym harmony root 1.00 third 1.00 fourth 1.00 octave 1.00`; `sym MIC decay 0.9999 gain 8 amt 1.5`
stores `sym mic decay 0.9999 drive 8 amount 1.5`.

### 9.4 Other row sources

`bpm {SHORT64}`, `s {SHORT64}`, `stop`, `vol {SHORT32}`, `vol {bus} {SHORT32}`, `dry {SHORT32}`,
`sym on`, `sym off`, `sym decay {SHORT32}`, `sym gain {SHORT32}` / `sym drive {SHORT32}`
(8.21), jump sources (8.9), nam row sources (8.22), phrase sources (8.8, as typed). Which of
SHORT64 and SHORT32 a number takes is the rule of section 1.2 (`timeline.md` 7.2).

### 9.5 Display source of a row (DISPLAYSRC)

Used by `edit` completion (section 12.2) and the timeline view: for a jump, a control, or a phrase
with repeat 1, the source as stored. For a phrase with repeat > 1: take the stored source with
trailing whitespace removed and look at its last token (lowercase): if it is `r` followed by one
or more ASCII digits, the source unchanged; if it is exactly `r`, the source without that token
(and the whitespace before it) plus ` r{repeat}`; otherwise the source plus ` r{repeat}`. So a
phrase typed `d bayati 4` (repeat 4) displays as `d bayati 4 r4` (which, if re-entered, would mean
rhythm 4 and repeat 4).

## 10. Descriptions shown after VCF and effect commands

### 10.1 DESCRIBE_VCF(settings of the applied partition)

If disabled: `vcf off` for target `all`, else `vcf {target} off`. If enabled:
`vcf {target} cut {cutoff:.1} Hz  res {resonance:.2}  drive {drive:.2}  {wave}` (two spaces
before `res`, `drive` and the wave). Example: `vcf all cut 1200.0 Hz  res 0.35  drive 1.50  sin`.

### 10.2 DESCRIBE_FX(all effect settings)

Five parts joined by single spaces:
- flanger: `flanger {rate:.2}Hz/{depth:.2}/{delay:.1}ms/{feedback:.2}/{mix:.2}` or `flanger off`;
- chorus: `chorus {rate:.2}Hz/{depth:.2}/{delay:.1}ms/{mix:.2}` or `chorus off`;
- reverb: `rev {mix:.2}/{decay:.2}` or `rev off`;
- delay: `delay {time:.2}s/{feedback:.2}/{mix:.2}` or `delay off`;
- cabinet: `cab {model} {mix:.2}` or `cab off`.

Example after `reverb mix 0.3` from defaults:
`flanger off chorus off rev 0.30/0.65 delay off cab off`.

## 11. Message catalogue

Every shown text of this document, for reference (templates per section 1.2; `✗ ` is prefixed to
rejections when shown).

Rejections from parsing (stop the line):
`usage: clockin <device>`, `usage: clockout <device>` (section 2, before the parser),
`empty phrase`, `missing pitch`, `missing maqam`, `unknown pitch '{t}'`,
`unknown maqam '{t}'  (nah bay hij rast kurd saba ajam major minor modes)`,
`rhythm '{t}' must be non-zero digits`, `rhythm '{t}' has more than 64 groups`,
`a phrase stacks at most 8 ajnas`,
`repeat {n} is too many; a phrase repeats at most r20 (use a jump for longer loops)`,
`type a question after the colon, like chatgpt: how do i set a vcf filter?`,
`usage: z [phrase-id]`, `usage: j <pos> [times]`, `usage: j <success> else <fail> [times]`,
`bad jump failure address`, ``jump times must be a number or `always` ``,
`jump times {n} is too many; use at most 10000, or always`,
`usage: edit <id> <phrase|j target [times]|bpm n|s n>`, `unsupported command after edit`,
`usage: up <id>`, `usage: down <id>`, `usage: i<pos> <phrase|j target times|bpm n|s n>`,
`usage: i <pos> <phrase|j target times|bpm n|s n>`, `unsupported command after insert`,
`usage: bpm <tempo|*k|/k|+n|-n>`, `type a pitch after tuneto, like tuneto c or tuneto b-`,
`unknown pitch '{t}'; type a pitch like c, d, a, or b- after tuneto`,
`usage: s <secs|*k|/k|+n|-n>`, USAGE_VCF, `unknown vcf parameter '{name}'`, USAGE_FX,
`unknown cabinet '{t}'; use vintage, modern, or open`, `unknown fx parameter '{name}'`,
USAGE_SYM, `sym decay out of range 0.9..0.99999`, `sym gain out of range 0..512`,
`sym interval ratio cannot divide by zero`, `sym interval ratio out of range 1/4..4/1`,
`sym harmony weight out of range 0..512`, `sym harmony can contain at most 8 intervals`,
the nam parse messages of 8.22,
`unknown volume target '{t}'; use all, mic, bass, kanun, drums, or sym`, `bad volume '{t}'`,
`vol {bus} {v} out of range 0–2`, `vol {v} out of range 0–2`,
`usage: vol <0..2> | vol <all|mic|bass|kanun|drums|sym> <0..2>`, `usage: dry <0..100>`,
`bad dry percentage '{t}'`, `dry {p} out of range 0–100`, `usage: x<N> [N …]`, `bad id '{t}'`,
`usage: x<N>`, `usage: audition <Name> | audition <root> <Name> [, <root> <Name> ...]`,
`unknown maqam '{text}'`, `usage: create <Name> <ratios…>`,
`jins name '{Name}' must be 2 to 32 letters, digits, - or _, starting with a letter`,
`bad ratio '{t}'`, `need at least one ratio`, `a jins has at most 64 ratios`,
`usage: delete <Name>`, `usage: load <path>`.

Rejections at execution (the line continues):
`jump ×1 is a no-op; use j <id> 2 or omit the jump`,
`jump ×1 is a no-op; insert a phrase/control line or use j <id> 2`,
`jump ×1 is a no-op; edit the row to a phrase/control line or use j <id> 2`,
`no phrase id {ref}`, `no failure phrase id {ref}`, `no id {refs}`, `division by zero`,
`bpm {v} out of range`, `sustain {v}s out of range`, the VCF and effects range texts of 8.19 and
8.20, `this NAM utility command cannot be scheduled`, the synchronous nam failures of `nam.md`
(8.22),
`the timeline holds at most 4096 entries; delete some with x <id> first`,
`a phrase needs at least 3 notes in its scale, but this one has {n}; give the jins more ratios (create {Name} 1/1 9/8 5/4) or stack another jins after a comma`,
`already rendering`, `already asking LLM` (a question),
`already asking LLM; wait for the current answer, then try again` (an edit request), the
missing-API-key texts of `services.md` 3.3, `scale must include 1/1`,
`scale ratios must be strictly ascending`, `too many jins (256); delete one first`,
`no jins '{Name}'`, `usage: save <path>`, `save failed: {e}`, `load failed: {e}`,
`could not write {path}; check directory permissions, then try the command again: {e}` (vol,
dry, tuneto: nothing changed).

Shown on success: `cleared`, `nothing to rotate`, `stop line added`, `⏸ paused`, `▶ playing`,
`next → phrase {id}`, `◉ rendering {n}×…`, `inserted at {pos}`, `inserted bpm at {pos}`,
`inserted sustain at {pos}`, `inserted vcf at {pos}`, `inserted {fx}`, `inserted control at {pos}`,
`edited {id}`, `edited {id} → jump to {to} ×{times}`, `edited {id} → bpm {b:.2}`,
`edited {id} → s {s:.2}s`, `edited {id} → {vcf}`, `edited {id} → {fx}`, `edited {id} → control`,
`id {id} is already at top`, `id {id} is already at bottom`, `moved {id} up`, `moved {id} down`,
`BPM line → {b:.2}`, `s line → {s:.2}s`, `tuneto {t} → standard MIDI {t}`, `vol → {v:.2}`,
`vol {bus} → {v:.2}`, `dry → {p:.0}%  processed → {q:.0}%`, `VCF line → {vcf}`,
`FX line → {fx}`, `sympathetic strings on`, `sympathetic strings off`, `sym decay {d:.5}`,
`sym gain {g:.2}`, SYMSRC, `auditioning {specs}`, `created jins {Name}`, `deleted jins {Name}`,
`saved session → {path}`, `loaded session ← {path}` (with its NAM details, 8.26, and then
beginning `✗ ` when one of them is a failure), `clock ← {dev}`, `clock → {dev}`,
`? for help` (initial). Message cleared: plain phrase, `j` and inserted jump, `rot`, `x`.

## 12. Tab completion

Tab completes the command input in place. The steps are tried in order; the first that applies
decides. "Set the input to X" also puts the cursor at the end of the input.

### 12.1 Order

1. `edit` row completion (12.2).
2. Metadata completion for `vcf`, `sym` and `nam` lines (12.3).
3. Phrase completion (12.4).
4. Session path completion for `save` and `load` (12.5).
5. Otherwise nothing happens (the message is unchanged).

### 12.2 `edit` row completion

Applies when the input, trimmed, has exactly two tokens, the first exactly `edit` (case-sensitive)
and the second an INT. Resolve it as an id reference: if resolution fails, set the message to
`✗ no phrase id {ref}`; if no row has the id, `✗ no phrase id {id}`; the input is unchanged in
both cases. Otherwise set the input to `edit {second token as typed} {DISPLAYSRC(row)}` (leading
whitespace of the input is dropped) and clear the message.

### 12.3 Metadata completion

**Command body.** Trim the start of the input; let `W` be its tokens with their positions; let the
first token's alpha prefix (lowercase) be `f`.
- `f` = `edit`: `W[1]` must exist and be an INT, else this step does not apply. The body starts at
  `W[2]` (or is empty at the end of the input).
- `f` = `i`: if the first token has characters after its letters (`i3`), the body starts at `W[1]`;
  otherwise `W[1]` must exist and be an INT (else the step does not apply) and the body starts at
  `W[2]`.
- Otherwise the body is the whole start-trimmed input.

**Metadata.** The body's first token (case-insensitive) selects a noun: VCF for `vcf`, `filter`,
`filt`, `cut`, `cutoff`, `res`, `q`, `drive`, `drv`; SYM for `sym`, `sympathetics`, `tanbura`,
`tambura`; NAM for `nam`. An empty body or another first token: the step does not apply. Each noun
has an ordered target list, an ordered parameter list and a first parameter:

| Noun | Targets (name: aliases) | Parameters (name: aliases; value kind) | First |
|---|---|---|---|
| VCF (`vcf`) | all: mix, master; mic: input, live; bass: sub, subbass; kanun: qanun, melody; drums: drum, kick, kicks; sym: tanbura, tambura, sympathetics | cut: cutoff, freq, frequency; 10..22000 Hz. res: q, reso, resonance; 0..0.98. drive: drv; 0.1..12. wave: wav, shape; values sin, tri, squ, saw, mic. off: none (no value) | `cut` |
| SYM (`sym`) | all: mix, master; mic: input, live; kanun: qanun, melody; bass: sub, subbass; drums: drum, kick, kicks | decay; 0.9..0.99999. drive: gain; 0..512. amount: amt, level, send; 0..512. up: interval, transpose; values unison, second, third, fourth, fifth, sixth, seventh, octave; 0.25..4 ratio. mic: input, live; 0..512. kanun: qanun, melody; 0..512. bass: sub, subbass; 0..512. drums: drum, kick, kicks; 0..512. on (no value). off (no value) | `decay` |
| NAM (`nam`) | none | load; unit name/path/url. import: pull; unit path/url/name. ls: list (no value). gain: drive; 0..100. off (no value) | `load` |

A parameter **expects a value** when it has a value list, a bound or a unit (all except `off`,
`on` and NAM `ls`). Lookups of a target or parameter by token are case-insensitive over name and
aliases; a token's **key** is its text before the first `=` (the whole token if none).
**Prefix matching** (`m(partial)`) is case-sensitive: a name or alias starts with the non-empty
partial.

**Tokens.** Split the body into tokens. If there is only one token, or the body ends in
whitespace, append an empty token. The last token is **current**; the others are **before**
(`before[0]` is the head).

**(a) Value completion** (tried first):
- If `before` has exactly 2 tokens and `before[1]`'s key is a target: skip to (b).
- If the key of the last `before` token is a parameter that expects a value:
  - with no value list: set the message to `{noun} {param} {HINT}` and leave the input unchanged,
    where HINT is `<{lo}..{hi}{ unit}|+n|-n|+nt>` with COMPACT bounds (or `<value{ unit}|+n|-n|+nt>`
    when there are no bounds; ` unit` only when the parameter has one), e.g.
    `vcf cut <10..22000 Hz|+n|-n|+nt>`, `sym decay <0.9..0.99999|+n|-n|+nt>`,
    `nam gain <0..100|+n|-n|+nt>`, `nam load <value name/path/url|+n|-n|+nt>`. Done.
  - with a value list: the first listed value that starts with current (case-sensitive; every value
    starts with the empty string). If there is one, replace the body with `before` (head replaced
    by the noun name) + that value, joined by single spaces, plus a trailing space; clear the
    message. Done. If none matches, go to (b).
- Otherwise go to (b). (Because the head itself is a `before` token, a body that is just a VCF
  parameter alias, like `cut` or `res`, gets the hint for that parameter.)

**(b) Replacement.** Build `body = [noun name]`; `k = 1`. If `before[1]`'s key is a target, append
its canonical name and set `k = 2`.
- If `k = 1` and `before` has exactly one token (completing the second token):
  - current's key is exactly a target: append it and the first parameter;
  - current is empty: append the first parameter;
  - else the first target (in list order) with a name or alias prefix-matching current's key;
    failing that the first value-expecting parameter prefix-matching it: append its name, and if
    it is a target also the first parameter;
  - nothing matched: this step does not apply.
  The result is body joined by spaces plus a trailing space.
- Otherwise scan `before[k..]`: a token whose key is a parameter appends the parameter's canonical
  name, records it as used, and: if the token contains `=` the token's `=value` part is kept
  (append `name=value` instead of `name`); else if the next `before` token exists and its key is
  neither a parameter nor a target, that token is appended verbatim and skipped. A token that is
  not a parameter is appended verbatim. Then:
  - current's key is exactly a parameter: append its canonical name;
  - else the first unused value-expecting parameter prefix-matching current's key: append it;
  - else if current is empty: the first unused value-expecting parameter: append it;
  - in these three cases the result is body joined by spaces plus a trailing space;
  - otherwise, if the head is not the noun name itself (an alias), the result is body joined by
    spaces with no trailing space (the current token is dropped); if the head is the noun name, the
    step does not apply.

On a replacement the body (from its start to the end of the input) is replaced and the message is
cleared.

Examples: `vcf` gives `vcf cut `; `vcf m` gives `vcf all cut ` (alias `mix`); `vcf s` gives
`vcf bass cut ` (alias `sub`); `vcf mic` gives `vcf mic cut `; `vcf w` gives `vcf wave `;
`vcf kanun wave ` gives `vcf kanun wave sin `; `vcf kanun cut ` shows the hint
`vcf cut <10..22000 Hz|+n|-n|+nt>`; `filter` gives `vcf cut `; `sym` and `tanbura` give
`sym decay `; `sym m` gives `sym all decay `; `sym mic ` gives `sym mic decay `;
`sym decay 0.999 ` gives `sym decay 0.999 drive `; `sym decay 0.999 drive 2 amount 1 ` gives
`... amount 1 up `, and Tab again gives `... up unison `; `nam ` gives `nam load `; `nam g` gives
`nam gain `; `i 3 tanbura` gives `i 3 sym decay `; `edit 2 vcf k` gives `edit 2 vcf kanun cut `.

### 12.4 Phrase completion

Applies when the start-trimmed input is exactly one token (trailing whitespace allowed) that is a
pitch, and the timeline has a phrase row. Let `P` be the **last** phrase row in timeline order
(jumps and controls skipped). A jins suggestion exists only for these cases, with
`delta = (pc(typed) - pc(P's first root)) mod 12`, `pc` = natural pitch class (c 0, d 2, e 4, f 5,
g 7, a 9, b 11) plus the accidental (+1/-1), mod 12, ignoring octaves:
- `P`'s first jins is `Bayati` and delta = 10: `rast`;
- `P`'s first jins is `Minor` or `Aeolian` and delta = 3: `major`.
A rhythm token must also exist: the last token of `P`'s stored source consisting only of ASCII
digits (note that a bare repeat like the `4` of `d bayati 4` counts). Otherwise this step does not
apply. The input becomes: its original leading whitespace, the typed token as typed, a space, the
jins word, a space, the rhythm token, and ` r{repeat}` if `P`'s repeat is above 1; the message is
cleared. Example: after `d bayati 332`, Tab on `c` gives `c rast 332`.

### 12.5 Session path completion

Applies when the start-trimmed input's first whitespace-delimited word is exactly `save` or `load`
(case-sensitive). The **partial** is the rest after the word with leading whitespace removed
(trailing whitespace kept).

Candidates: split the partial at its last `/` into a directory part and a file-name prefix (no `/`:
directory `.` and the whole partial as prefix; a partial ending in `/` has an empty file name and
therefore never matches anything).
- For `load` with a partial without `/`: search `.` recursively. In each directory, list
  non-directory entries whose name has the extension `mq` exactly (case-sensitive, after the last
  `.`, and a name that is only `.mq` has no extension) and whose name starts with the prefix; then
  descend into subdirectories except those whose name starts with `.` or is `target`. Candidates
  are paths relative to `.`, `/`-separated, without a `./` prefix (`patches/bayati.mq`).
- Otherwise (`save`, or `load` with `/`): list that one directory (non-directories, extension
  `mq`, name starting with the prefix). Candidates are the bare names when the directory is `.`
  (also when the partial began `./`), else `{directory}/{name}`.
Sort candidates byte-wise and remove duplicates.

Result:
- none: set the message to `✗ no .mq matches`; input unchanged;
- exactly one: replace the partial with it and clear the message;
- several: the common prefix is the longest common prefix of the candidates (for `load` without
  `/`: of their file names only). If it is longer than the partial, replace the partial with it;
  in either case set the message to `{word}: {candidates joined by two spaces}` (`load: a.mq  b.mq`).
When the input has no whitespace after the word (`load`), a single space is inserted between the
word and the replacement.

## 13. Plain control lines

Used by the session loader for unnumbered legacy lines (`timeline.md`): a line is a *plain control
line* if it starts with `bpm `, `s ` or `sus ` (case-sensitive), or its first token is
(case-insensitively) a VCF head (`vcf`, `filter`, `filt`, `cut`, `cutoff`, `res`, `q`, `drive`,
`drv`) or an effect head (`fx`, `flanger`, `flange`, `chorus`, `choir`, `reverb`, `rev`, `delay`,
`pingpong`, `cab`, `cabinet`), or is `sym` (case-insensitive; not its aliases).

## 14. Help

`?` or `help` opens a full-screen help overlay; `terminal.md` gives its keys (Esc closes, Up/Down
scroll) and colors. Its lines are, in order, each indented by two spaces:

1. `maqam-live — README` (heading), `Esc closes, Up/Down scroll`, an empty line;
2. the user guide text (its source text and its line transformation are specified in
   `terminal.md`);
3. an empty line;
4. the **language reference**, Appendix A, line by line (lines ending in `:` are headings).

The language reference is also the command-language part of the LLM system prompt
(`services.md`). Its text is generated from the tables of this document in the format below and
must be reproduced exactly; Appendix A is the normative result.

Format: line `maqam-live command language reference`, empty line, `Core rule: use only this
command language; do not invent English aliases.`, empty line, `Patterns:`, one line per pattern
`` - `{syntax}`: {description}`` followed, if it has notes, by `; ` and the notes joined by `; `;
then an empty line, `Nouns:`, and for each noun (vcf, sym, nam): `` - `{name}`: {description}``
plus ` (aliases: a, b, ...)` if any; `  targets: ` and each target `name (aliases: ...)` joined by
`, ` (omitted for nam); `` first parameter for completion: `{first}` `` (two-space indent); `  parameters:`;
per parameter `` - `{name}` `` with aliases as above, `: {description}`, then `; values a|b|...` if it
has values, `; range {COMPACT lo}..{COMPACT hi}` if both bounds, ` {unit}` if it has a unit,
`; typical {text}` if any, `; {notes joined by "; "}` if any (four-space indent `  - `); then per
noun note `  note: {note}`.

## 15. Event log classification

`eventlog.md` owns the event log (protocol `MaqamLive`, `spec/Maqam.leanfm`): which interactions
there are, which branch each takes and which lines it writes. What this document adds to it:

- Each processed part (section 2) is one interaction. Empty parts, and the parts after a part
  that failed to parse (which are never looked at), are not interactions.
- The `kind` of a `Phrase` line is the AudioCmd name of section 1.1.
- A Command interaction ends in `Shown` or `Rejected` by the message the part itself leaves: a
  message beginning with `✗ ` gives `Rejected`; any other message, a cleared message, or a part
  that leaves the message unchanged (`help`, `ls`) gives `Shown`.
- A rejected part (a parse error included) changes nothing and sends no AudioCmd (section 1.1,
  "rejects with"); this includes vol, dry and tuneto, which write the globals file before they
  change anything (8.16 to 8.18), and the resync that leaves an audition, which only an accepted
  part sends (2.1).

## 16. Things this document deliberately leaves to other documents

The phrase builder (scale stacking, melody, peak degree use), jump and control playback, the
session and globals file formats, LLM edit detection and allowlist, the NAM command bodies, MIDI
clock, recording, and key handling.

**Precedence.** This document owns the command-line syntax, the messages and the row sources, and
defers to the owners named in `README.md` for what they own: `tuning.md` for phrase parsing, the
jins lookup, ratios and scales; `timeline.md` for rows, playback, cycles, sessions, the globals
file, the audio command channel and the bounds; `nam.md` for the `nam` behavior; `services.md`
for recording, LLM requests and MIDI clock; `eventlog.md` for the event log. Where this document
restates an owner's rule (as in 2.1, 8.8, 8.22, 8.24, 8.25, 8.26), the owner's text is
normative, and a disagreement between the two is a defect of the specification, fixed in both
before any implementation follows either.

## 17. Gaps closed

Places where the older specification was silent or the Zig port had to guess, and the decision
taken (Rust 72c11f5 behavior unless stated otherwise):

1. **Value-change token with a non-ASCII first character** (`bpm é`): Rust panics. Decision:
   reject with the command's usage message (as Zig).
2. **Unbounded `edit`/`i` nesting**: Rust overflows its stack on long nests. Decision: nesting is
   never valid; beyond 64 levels reject with the outer "unsupported command after ..." (as Zig).
3. **NAM gain range text**: the Rust parser accepts 0..100 but its non-number message says "0 to 8"
   and its help metadata says range 0..8. Decision: 0..100 everywhere (`bad NAM gain '{v}'; type a
   number from 0 to 100`, help `range 0..100`, completion hint `<0..100|+n|-n|+nt>`), per the
   registry's ranges. The value is the plain decimal number of `nam.md` 1.1, so `inf` and `nan`
   give `bad NAM gain ...` (Rust parsed them as floats and then reported them out of range).
4. **A phrase whose combined scale has fewer than 3 notes** (`create Zz 1/1` then `d zz 4`): Rust
   panics. Decision: it plays (`tuning.md` 5 and its "Gaps closed" 1): a one-note scale has peak 0
   and plays its root on every subdivision.
5. **Repeat bounds**: unbounded upstream. Decision (shared with `tuning.md` 4.2 and
   `timeline.md` 8): a phrase repeats at most r20 and a jump passes at most 10000 times (0 =
   always); a bare trailing number above 20 is still a rhythm, not a rejected repeat. The bounds
   keep every recording and render finite in memory.
6. **Timeline length**: unbounded upstream. Decision: at most 4096 rows, with Zig's message
   (section 6.2). `timeline.md` must use the same bound for loading.
7. **Rejected commands consume nothing**: Rust's phrase insert takes an id and updates the last
   rhythm before resolving the insertion point, so a failed insert such as `i -9 d bayati 44`
   leaves a gap in the ids and changes the default rhythm. Decision: a rejected command consumes no id and leaves the last rhythm
   unchanged (registry property "A rejected command changes nothing").
8. **`x` with some unknown ids**: Rust deletes the known ones and still shows `✗ no id ...`.
   Decision: all-or-nothing (8.12), so that a rejection changes nothing.
9. **Timeline first**: Rust sends the AudioCmd before changing its own timeline for plain phrases
   and `j`. Decision: always timeline first (registry property; as Zig).
10. **`start` in messages**: Rust prints the internal sentinel (`no phrase id
    -9223372036854775808`) when `start` names nothing. Decision: `no phrase id start`.
11. **Negative zero in VALSRC**: Rust writes Add(-0) as `+-0` and Tick(-0) as `+-0t`, and the
    latter does not parse back, breaking the session round trip. Decision: `+0` and `+0t`.
12. **`m` while a result is pending**: Rust only refuses while rendering. Decision: also refuse
    while a finished result has not been collected (as Zig), same message.
13. **Jins name ties**: Rust picks among equally long prefix matches (and among case-insensitive
    exact matches) in hash order. Decision: the lookup of `tuning.md` 3.2 (8.8 step 2): an exact,
    case-sensitive match first, then the byte-wise smallest case-insensitive match, then the
    shortest prefix match with the byte-wise smallest among equally short ones.
14. **Completion keeps `name=value`**: Rust's replacement drops the `=value` of a `cut=100`-style
    token. Decision: keep it (12.3 (b)).
15. **`load`/`save` completion without a space**: Rust produces `loadbayati.mq`. Decision: insert
    one space (12.5).
16. **Number grammars**: the Zig port had to reverse-engineer Rust's `parse` grammars and Unicode
    whitespace; they are stated in sections 1.1 and 1.3.
17. **Clock commands**: kept as pre-parser commands with the messages of section 2; whether MIDI is
    available is `services.md`'s concern (Zig answers that MIDI is not available). A bare
    `clockin` or `clockout` reached Rust's parser and was rejected as `unknown pitch 'clockin'`.
    Decision: `usage: clockin <device>` / `usage: clockout <device>` (`services.md` 4.1), still
    stopping the line.
18. **Globals write failures**: Rust set the value, sent it to the audio and then reported that the
    globals file could not be written, so a rejected-looking command had changed the sound.
    Decision: vol, dry and tuneto write the globals file first and, if that fails, are rejected
    and change nothing (8.16 to 8.18).
19. **Leaving an audition**: Rust resynced before executing any command but `create`, `audition`,
    `help` and `ls`, even one then rejected, and even `save`, `m` or a failed `load`, whose
    event-log branches have no audio messages. Decision: only an accepted part with a branch that
    can carry them leaves the audition (2.1), so a rejected command sends no AudioCmd (registry
    property "A rejected command changes nothing") and a save never touches the audio.
20. **Resync volumes**: Rust's resync sent `SetVol` and `SetDry` but no bus volumes, so a bus
    volume set by a played row was not restored to the live value. Decision: all six `SetBusVol`
    (2.1; `timeline.md` 5.2).
21. **`nam on`**: Rust read it as a load of a capture named `on`. Decision: a keyword that enables
    NAM (8.22, `nam.md` 1.1), with the row source `nam on`.
22. **A failing nam command added its row**: Rust appended or inserted the row and then ran the
    command, so a load that failed at once left a row behind. Decision: every synchronous check
    first, the row only after them (8.10, 8.22, `nam.md` 1.2); a fetch that fails later still
    leaves its row.
23. **nam row names**: Rust stored the name of `nam pin` / `nam tone3000` as typed although the
    cache uses the sanitized name. Decision: the sanitized name (8.22, `nam.md` 2.2).
24. **`create` grammar and bounds**: Rust read an unparseable denominator as 1 (`3/x` was 3/1),
    accepted a zero numerator, and bounded neither names, ratios nor the registry. Decision: the
    rules of `tuning.md` 3.3: `3/`, `3/x`, `1/2/3` and `0/1` are bad ratios; names of 2 to 32
    letters, digits, `-` or `_` starting with a letter; at most 64 ratios and 256 names (8.25).
25. **Phrase bounds**: unbounded upstream. Decision (`tuning.md` 4.3): at most 64 rhythm groups
    and at most 8 stacked specs (8.8). A repeat candidate is ASCII digits only (`tuning.md` 4.2),
    so `r+3` is not a repeat (Rust's integer parser accepted the `+`).

Behavior kept although it looks accidental (implementations must reproduce it): exact keywords
are case-sensitive while heads are not (2, 3); every first token starting with `m` but not `ma`
records; `d bayati 4` is a repeat, not a rhythm; extra spec tokens are ignored; `1e2` and `1.` are
not value changes; `vol` alone resets volume to 1 and `vol0.5.5` is 1; `edit  3 ...` with two
spaces is a usage error; inserting before a non-existent id appends; sym interval/harmony are
discarded in the four special classifications; the three spellings of a lone sym drive row;
`cab MIX 0.5` is an unknown cabinet; `nam3 x` is a nam command with the text `x` (8.22);
`id {id} is already at top` and `nothing to rotate` are not errors.
26. **`sym all`**: upstream applies a change targeted at `all` to each of the four partitions
    (their `enabled` included) and leaves the master enable alone; the specification did not say
    whether `all` named every partition or none. Now stated with the sym targets.

## 18. Conformance tests

Unless stated, each test starts from a fresh App (section 6.1, no globals file, globals writes
succeed, the built-in jins registry), runs the given line(s) in order, and checks the final
message ("cleared" = no message), the timeline (as `id:source` in order) and, where listed, App
state and AudioCmds. "Rejected X" means the message is `✗ X` and nothing else changed.

1. `bpm 140` → rows `0:bpm 140`; bpm 140; AudioCmds `AddPhrase(0)`, `SetBpm(140)`; message
   `BPM line → 140.00`.
2. `bpm 140`, `bpm +10` → rows `0:bpm 140`, `1:bpm 150`; message `BPM line → 150.00`.
3. `bpm *1.5` → `0:bpm 180`; `BPM line → 180.00`.
4. `bpm /7` → rejected `bpm 17.142857142857142 out of range`.
5. `bpm /0` → rejected `division by zero`.
6. `bpm 401` → rejected `bpm 401 out of range`.
7. `bpm 1e2` → rejected `usage: bpm <tempo|*k|/k|+n|-n>`.
8. `bpm120` → rejected `usage: bpm <tempo|*k|/k|+n|-n>`.
9. `bpm +2t` → `0:bpm 120`; `BPM line → 120.00`.
10. `s 2` → `0:s 2`; `s line → 2.00s`; AudioCmds `AddPhrase`, `SetSustain(2)`.
11. `sus 0.01` → rejected `sustain 0.01s out of range`.
12. `vol 0.7` → no rows; vol 0.7; AudioCmd `SetVol(0.7)`; globals written; `vol → 0.70`.
13. `vol 3` → rejected `vol 3 out of range 0–2`.
14. `vol mic 0.25` → `vol mic → 0.25`; AudioCmd `SetBusVol(mic, 0.25)`.
15. `vol kick 2` → `vol drums → 2.00`.
16. `vol foo 1` → rejected `unknown volume target 'foo'; use all, mic, bass, kanun, drums, or sym`.
17. `vol 1 2 3` → rejected `usage: vol <0..2> | vol <all|mic|bass|kanun|drums|sym> <0..2>`.
18. `vol 0.5`, `vol` → vol 1.0; `vol → 1.00`.
19. `vol nan` → rejected `vol NaN out of range 0–2`.
20. `dry 25%` → `dry → 25%  processed → 75%`; AudioCmd `SetDry(25)`; no row.
21. `dry 101` → rejected `dry 101 out of range 0–100`.
22. `dry abc%` → rejected `bad dry percentage 'abc%'`.
23. `vcf` → `0:vcf`; `VCF line → vcf all cut 1200.0 Hz  res 0.35  drive 1.50  sin`.
24. `vcf bass 900 0.65 3.5` → `0:vcf bass cut 900 res 0.65 drive 3.5`;
    `VCF line → vcf bass cut 900.0 Hz  res 0.65  drive 3.50  sin`; bank focus bass, all disabled.
25. `vcf bass` → rejected USAGE_VCF (full text of 8.19).
26. `vcf off` → `0:vcf off`; `VCF line → vcf off`.
27. `vcf mic off` → `0:vcf mic off`; `VCF line → vcf mic off`.
28. `vcf cut 25000` → rejected `vcf cutoff 25000 Hz out of range 10..22000`.
29. `vcf kanun cut 800 wave saw`, `vcf kanun cut=+100` → rows `0:vcf kanun cut 800 wave saw`,
    `1:vcf kanun cut +100`; `VCF line → vcf kanun cut 900.0 Hz  res 0.35  drive 1.50  saw`.
30. `vcf mic cut 800 wave saw` → `0:vcf mic cut 800`;
    `VCF line → vcf mic cut 800.0 Hz  res 0.35  drive 1.50  mic`.
31. `vcf kanun foo=3` → rejected `unknown vcf parameter 'foo'`.
32. `vcf kanun cut 800 res` → rejected USAGE_VCF.
33. `vcf kanun cut 800 drive` → `0:vcf kanun cut 800` (trailing `drive` ignored).
34. `Q` → rejected USAGE_VCF. `q` → quits.
35. `res 0.5` → `0:vcf res 0.5`; `VCF line → vcf all cut 1200.0 Hz  res 0.50  drive 1.50  sin`.
36. `vcf cut +2t` → `0:vcf cut +2t`; cutoff stays 1200, all-partition cutoff step 2.
37. `vcf cut -0` → `0:vcf cut +0`.
38. `reverb mix 0.3` → `0:reverb mix 0.3`;
    `FX line → flanger off chorus off rev 0.30/0.65 delay off cab off`.
39. `rev on` → `0:reverb`.
40. `reverb decay 0.99` → rejected `reverb decay 0.99 out of range 0..0.98`.
41. `fx off` → `0:fx off`; `FX line → flanger off chorus off rev off delay off cab off`.
42. `fx on` → rejected USAGE_FX.
43. `cab 4x12 mix 0.5` → `0:cab vintage mix 0.5`;
    `FX line → flanger off chorus off rev off delay off cab vintage 0.50`.
44. `cab bogus` → rejected `unknown cabinet 'bogus'; use vintage, modern, or open`.
45. `cab MIX 0.5` → rejected `unknown cabinet 'MIX'; use vintage, modern, or open`.
46. `flanger speed 9` → rejected `flanger rate 9Hz out of range 0.01..8`.
47. `pingpong t=0.5` → `0:delay time 0.5`;
    `FX line → flanger off chorus off rev off delay 0.50s/0.42/0.22 cab off`.
48. `chorus wobble 1` → rejected `unknown fx parameter 'wobble'`.
49. `chorus wobble x` → rejected USAGE_FX (value checked first).
50. `sym` → `0:sym on`; AudioCmds `AddPhrase(0)`, `SetSympathetics(true)`;
    `sympathetic strings on`.
51. `SYM off` → `0:sym off`; `sympathetic strings off`.
52. `sym decay 0.999` → `0:sym decay 0.999`; `sym decay 0.99900`.
53. `sym drive 4` → `0:sym gain 4`; `sym gain 4.00`.
54. `sym decay 0.5` → rejected `sym decay out of range 0.9..0.99999`.
55. `sym mic decay 0.9999 gain 8 amt 1.5` → `0:sym mic decay 0.9999 drive 8 amount 1.5`, same
    message.
56. `sym mic 0.5` → `0:sym mic 0.5` (a mic send, no target).
57. `sym interval 7/4` → `0:sym up 1.75000`.
58. `sym down fifth` → `0:sym down fifth`.
59. `sym interval 5` → rejected `sym interval ratio out of range 1/4..4/1`.
60. `sym harmony root third fourth octave` →
    `0:sym harmony root 1.00 third 1.00 fourth 1.00 octave 1.00`.
61. `sym harmony root root root root root root root root root` → rejected
    `sym harmony can contain at most 8 intervals`.
62. `sym on up fifth` → `0:sym on` (interval discarded).
63. `d bayati 332` → `0:d bayati 332`; message cleared; last rhythm [3,3,2].
64. `d bayati 4` → `0:d bayati 4` with repeat 4 and rhythm [3,3,2]; Tab on `edit 0` gives
    `edit 0 d bayati 4 r4`.
65. `d nah 332,   a hij 44 r3` → `0:d nah 332,   a hij 44 r3`, repeat 3, last rhythm [4,4].
66. `d mi 44` → phrase with jins Minor (shortest prefix match over Minor, Mixolydian).
67. `d foo` → rejected `unknown maqam 'foo'  (nah bay hij rast kurd saba ajam major minor modes)`.
68. `h bayati` → rejected `unknown pitch 'h'`.
69. `d` → rejected `missing maqam`.
70. `d bayati,` → rejected `missing pitch`.
71. `d bayati abc` → rejected `rhythm 'abc' must be non-zero digits`.
72. `r3` → rejected `empty phrase`.
73. `stop` → `0:stop`; `stop line added`.
74. `d bayati 44`, `d hijaz 44`, `j 0 2` → third row `2:j 0 2`; message cleared.
75. `d bayati 44`, `j 0` → rejected `jump ×1 is a no-op; use j <id> 2 or omit the jump`.
76. `d bayati 44`, `j 9 2` → rejected `no phrase id 9`.
77. `d bayati 44`, `j 0 else 9 3` → rejected `no failure phrase id 9`.
78. `d bayati 44`, `j -1 always` → `1:j 0 always`.
79. `d bayati 44`, `j 0 x` → rejected ``jump times must be a number or `always` ``.
80. `d bayati 44`, `d hijaz 44`, `i 1 bpm 100` → rows `0:d bayati 44`, `2:bpm 100`,
    `1:d hijaz 44`; `inserted bpm at 1`; AudioCmd `InsertPhrase(1, row 2)`; App bpm still 120.
81. `d bayati 44`, `i 99 d hijaz 44` → `1:d hijaz 44` appended; `inserted at 1`.
82. `d bayati 44`, `i -5 bpm 100` → rejected `no phrase id -5`; next id still 1.
83. `d bayati 44`, `i 0 stop` → rejected `unsupported command after insert`.
84. `d bayati 44`, `i  0 bpm 100` (two spaces) → rejected
    `usage: i <pos> <phrase|j target times|bpm n|s n>`.
85. `d bayati 44`, `i0 vol mic 0.25` → `1:vol mic 0.25` at position 0;
    `inserted control at 0`; no `SetBusVol` sent.
86. `d bayati 4` ×5, `i 4 sym drive 64` → row id 5 at position 4 with source `sym drive 64`.
87. `d bayati 44`, `edit 0 d hijaz 44` → `0:d hijaz 44`; `edited 0`; AudioCmds
    `ReplacePhrase(0)`, `SetCurPhrase(0)`.
88. `d bayati 44`, `edit 0 bpm 90` → `0:bpm 90`; `edited 0 → bpm 90.00`.
89. `d bayati 44`, `edit 9 bpm 900` → rejected `no phrase id 9` (id checked before value).
90. `d bayati 44`, `i 9 bpm 900` → rejected `bpm 900 out of range` (value checked first).
91. `d bayati 44`, `edit 0 sym gain 96` → `0:sym gain 96`; `edited 0 → control`.
92. `d bayati 44`, `edit 0 tuneto a` → rejected `unsupported command after edit`.
93. `d bayati 44`, `edit 0` → rejected `usage: edit <id> <phrase|j target [times]|bpm n|s n>`.
94. `d bayati 44`, `d hijaz 44`, `x 0 9` → rejected `no id 9`; both rows remain.
95. `d bayati 44`, `d hijaz 44`, `d rast 44`, `x -1 -1` → rows `0:d bayati 44`; cleared;
    AudioCmds `RemovePhrase(2)`, `RemovePhrase(1)`.
96. `x bayati` → rejected `bad id 'bayati'`.
97. `d bayati 44`, `up 0` → `id 0 is already at top`; `d hijaz 44`, `down 0` → rows
    `1:d hijaz 44`, `0:d bayati 44`; `moved 0 down`.
98. `rot` → `nothing to rotate`.
99. `z` → `⏸ paused`; `z` again → `▶ playing` with AudioCmds `SetCurPhrase(0)`, `SetPaused(false)`.
100. `start` (empty timeline) → rejected `no phrase id start`.
101. `d bayati 44`, `d hijaz 44`, `z 1` → `next → phrase 1`; AudioCmd `QueueNextPhrase(1)`.
102. With `ffmpeg` on `PATH`: `d bayati 44`, `m3` → `◉ rendering 3×…`; from another fresh App,
     `d bayati 44`, `mic` → `◉ rendering 1×…`; `m3` while that render runs → rejected
     `already rendering`. On a fresh App (empty timeline) `m3` → rejected
     `nothing to record; add a phrase first, then run m again` (`services.md` 1.2).
103. `tuneto a4` → `tuneto a → standard MIDI a`; no row.
104. `tuneto h` → rejected `unknown pitch 'h'; type a pitch like c, d, a, or b- after tuneto`.
105. `create Zz 1/1 9/8 5/4` → `created jins Zz`; `d zz 44` then builds with jins Zz.
106. `create Zz 9/8 5/4` → rejected `scale must include 1/1`.
107. `create Zz 1/1 5/4 9/8` → rejected `scale ratios must be strictly ascending`.
108. `create Zz 1/0` → rejected `bad ratio '1/0'`. `create Zz` → rejected `need at least one ratio`.
109. `create Zz 1/1`, `d zz 4` → accepted: one phrase row (id 0) whose every subdivision plays
     the root (`tuning.md` conformance test 27); `d bayati r21` → rejected
     `repeat 21 is too many; a phrase repeats at most r20 (use a jump for longer loops)`, next id
     unchanged.
110. `delete Hijaz` → `deleted jins Hijaz`; again → rejected `no jins 'Hijaz'`.
111. `save` → rejected `usage: save <path>`. `load` → rejected `usage: load <path>`.
112. `claude:` → rejected
     `type a question after the colon, like chatgpt: how do i set a vcf filter?`.
113. `clockin foo` → `clock ← foo` (MIDI per `services.md`).
114. `clear` after any rows → no rows; next id 0; `cleared`; AudioCmd `Clear`.
115. `bpm 100; bpm 999; bpm 110` → rows `0:bpm 100`, `1:bpm 110`; `BPM line → 110.00`.
116. `bpm 100; bpm; bpm 110` → rows `0:bpm 100`; rejected text `usage: bpm <tempo|*k|/k|+n|-n>`.
117. `QUIT` → rejected `unknown pitch 'QUIT'`.
118. `nam gain x` → rejected `bad NAM gain 'x'; type a number from 0 to 100`.
119. `nam gain 150` → rejected `NAM gain 150 out of range 0..100; use nam gain <0..100>`.
120. `d bayati 44`, `i 0 nam ls` → rejected `this NAM utility command cannot be scheduled`.

Tab completion (input before → after; message):

121. `vcf` → `vcf cut `. 122. `vcf m` → `vcf all cut `. 123. `vcf mic` → `vcf mic cut `.
124. `vcf kanun wave ` → `vcf kanun wave sin `.
125. `vcf kanun cut ` → unchanged; message `vcf cut <10..22000 Hz|+n|-n|+nt>`.
126. `sym mic ` → `sym mic decay `. 127. `sym decay 0.999 ` → `sym decay 0.999 drive `.
128. `nam ` → `nam load `. 129. `nam gain ` → unchanged; message `nam gain <0..100|+n|-n|+nt>`.
130. `i 3 tanbura` → `i 3 sym decay `.
131. After `d bayati 332`: `c` → `c rast 332`.
132. `edit 9` on an empty timeline → unchanged; message `✗ no phrase id 9`.
133. In an empty directory: `load x` → unchanged; message `✗ no .mq matches`.
134. In a directory with `a1.mq`, `a2.mq`: `save a` → `save a`; message `save: a1.mq  a2.mq`;
     with only `abc.mq`: `load a` → `load abc.mq`; message cleared.

Commands (continued):

135. `clockin` → rejected `usage: clockin <device>`; `clockout   ` → rejected
     `usage: clockout <device>`; `clockin; bpm 100` → rejected `usage: clockin <device>` and no
     rows (the line stops); `Clockin x` → rejected `unknown pitch 'Clockin'`.
136. With `MAQAM_GLOBALS_PATH` naming a file in a directory that does not exist: `vol 0.7` → the
     message begins `✗ could not write ` and ends with `: No such file or directory` (the OS error
     text, 1.1); vol stays 1.0; no
     AudioCmd; the event log has `Command`, `Rejected` and no `Phrase`. Likewise `vol mic 0.5`
     (bus volume stays 1), `dry 25` (dry stays 0) and `tuneto a` (the stored tuneto stays `d`,
     and `d bayati 44` then builds the same frequencies as before).
137. `nam on` (no model loaded) → `0:nam on`; AudioCmds `AddPhrase(0)`, `SetNamEnabled(true)`;
     message ``NAM input amp on (no model loaded; run `nam <name>`)``.
138. With an empty NAM cache and no file `nosuch` in the working directory: `nam nosuch` →
     rejected with the not-found message of `nam.md` 2.5 (with `{v}` and `{n}` both `nosuch`);
     no rows; next id 0. `nam3 nosuch` → the same rejection (a nam command with the text
     `nosuch`). `d bayati 44`, `i 0 nam nosuch` → the same rejection; one row.
139. With the network seam offline (`nam.md` 5) and an empty cache:
     `nam pin https://example.com/amp.nam as My Amp!` → `0:nam pin https://example.com/amp.nam as My-Amp`
     (the sanitized name); when the fetch then fails, the row stays.
140. `nam gain inf` → rejected `bad NAM gain 'inf'; type a number from 0 to 100`; `nam gain 1e1`
     → `0:nam gain 10`; AudioCmds `AddPhrase(0)`, `SetNamGain(10)`.
141. `create Zz 1/1 3/x` → rejected `bad ratio '3/x'`; `create Zz 0/1 1/1` → rejected
     `bad ratio '0/1'`; `create Zz 1/1 3/` → rejected `bad ratio '3/'`; `create 9z 1/1` →
     rejected `jins name '9z' must be 2 to 32 letters, digits, - or _, starting with a letter`;
     `create Zz` followed by the 65 ratios `1/1 2/1 3/1 … 65/1` → rejected
     `a jins has at most 64 ratios`; `create Zz 1/1 3` → `created jins Zz` (3 is 3/1).
142. `create minor 1/1 9/8 6/5 4/3 3/2 8/5 9/5` → `created jins minor`; then `d minor 44` builds
     with the custom `minor`, while `d Minor 44` and `d MINOR 44` build with the built-in `Minor`.
143. `d bayati r+3` → `0:d bayati r+3` with repeat 1 and rhythm [3] (`r+3` is not a repeat; as the
     third token it is the rhythm).
144. A phrase of 9 specs `d ba, d ba, d ba, d ba, d ba, d ba, d ba, d ba, d ba` → rejected
     `a phrase stacks at most 8 ajnas`; `d bayati` followed by a rhythm token of 65 `1`
     characters → rejected `rhythm '{token}' has more than 64 groups`.
145. `audition bayati` → `auditioning d Bayati`; AudioCmds `Clear`, `SetBpm(120)`,
     `SetSustain(1.25)`, `SetVcfBank(default bank)`, `SetFxSettings(default effects)`,
     `SetVol(1)`, `SetDry(0)`, `SetPaused(false)`, `AddPhrase(preview)`, `SetCurPhrase(0)`; the
     preview has 18 subdivisions. Then `bpm 999` → rejected `bpm 999 out of range`, no AudioCmd,
     the audition still playing. Then `save a.mq` → `saved session → a.mq`, no AudioCmd, the
     audition still playing. Then `bpm 140` → AudioCmds `Clear`, `SetBpm(120)`,
     `SetSustain(1.25)`, `SetVcfBank(default bank)`, `SetFxSettings(default effects)`,
     `SetVol(1)`, `SetBusVol(all, 1)`, `SetBusVol(mic, 1)`, `SetBusVol(bass, 1)`,
     `SetBusVol(kanun, 1)`, `SetBusVol(drums, 1)`, `SetBusVol(sym, 1)`, `SetDry(0)`,
     `SetPaused(false)` (an empty timeline: no `AddPhrase`, no `SetCurPhrase`), then
     `AddPhrase(0)`, `SetBpm(140)`; rows `0:bpm 140`; the audition is finished.
146. A file `s.mq` holding the lines `MAQAM_SESSION_V3` and `P|0|1|d bayati 44`: `load s.mq` →
     `loaded session ← s.mq`. The same file with a third line `N|1|nam bad`, no file `bad` in the
     working directory, and `{cache dir}/bad.nam` a file that does not build as a model: the
     message begins
     `✗ loaded session ← s.mq; NAM could not load `, both rows are loaded, and the event log ends
     the interaction with `Loaded`.
147. While an LLM edit request is in flight: `claude: what is a jins?` → rejected
     `already asking LLM`; `claude: add d rast 44` → rejected
     `already asking LLM; wait for the current answer, then try again`.
148. `res 0.123456789012` → `0:vcf res 0.123456789012` (VALSRC, SHORT64);
     `d bayati 44`, `i0 vol 0.123456789012` → a row with source `vol 0.12345679` (SHORT32).
149. `sym all off` → every partition's `enabled` is false and the master enable is unchanged
     (still on after `sym on`); `sym off` → the master enable is false and each partition's
     `enabled` is unchanged; `sym all decay 0.99` sets the decay of all four partitions.

## Appendix A. Language reference (normative text)

The exact text of the language reference shown in the help overlay and given to the LLM. Each
line below is one line (some are long); the final line ends with a newline.

```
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
- `nam login | nam logout | nam tone3000 ID as name | nam pin URL as name | nam import FILENAME.nam [as name] | nam input left|right|stereo | nam latency left|right | nam search <query> | nam <name|FILENAME.nam|URL> | nam load <name|FILENAME.nam|URL> | nam ls | nam off | nam gain <0..100>`: cache, load, list, or bypass Neural Amp Modeler A1/A2 captures on live mic input; `nam pin URL as name` adds a timeline row that records an unambiguous downloadable dependency, which `save` writes into the .mq file like any other row; `nam login` opens TONE3000 OAuth in a browser while the TUI keeps running; `nam logout` forgets it; do not invent fake NAM paths; use a real local .nam file or URL; import a capture once, then load it later by cached name; `nam ls` browses cached captures plus .nam files in the current directory; `nam search Fender clean A2` searches for real capture pages and direct .nam links; use `vcf mic` to filter the modeled input bus or `vcf all` to filter the final mix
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
  - `gain` (aliases: drive): input gain before the NAM model; range 0..100; typical 0.5..2; use this to control how hard the amp model is driven
  - `off`: bypass the live input NAM model
  note: the loaded NAM model is live input state and is not saved in .mq files; nam timeline rows are saved like other rows
  note: the chain is mic input -> NAM -> cabinet IR -> vcf mic or vcf all -> output
  note: cached captures live under ./.nam unless MAQAM_NAM_CACHE_DIR is set
  note: NAM models have an expected sample rate; set the audio device to that rate if the model sounds wrong
```

This appendix is the **only** copy of the language reference: the help overlay (`terminal.md`)
and the LLM system prompt (`services.md` 3.4) refer to it and do not repeat it. It differs from
the Rust 72c11f5 text in three places, each to agree with this specification: `range 0..100`
(Rust: `range 0..8`) in the nam `gain` line (section 17, item 3); the `nam pin` note of the nam
pattern line (Rust: "`nam pin URL as name` writes an unambiguous downloadable dependency into the
loaded .mq file"; here a pin adds a timeline row and only `save` writes the file, `nam.md` 1.3);
and the nam noun's first note (Rust: "NAM is live input state and is not saved in .mq files";
nam rows are saved, `timeline.md` 7.2).
