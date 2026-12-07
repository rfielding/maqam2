# NAM: commands, cache, downloads, TONE3000, model format and inference

This document specifies everything about Neural Amp Modeler (NAM) captures on the live input:
the `nam` command family, the capture cache, HTTP downloads and searches, the TONE3000 login and
API, the `.nam` file format and its forward pass (exactly, so a NAM engine can be written from
this document alone), and how a model reaches the audio callback. Where the live input goes after
the model (cabinet, `vcf mic`, buses, dry mix) is `signal-chain.md`; generic timeline editing
(`i`, `edit`, ids, playback of control rows) is `timeline.md`; the LLM side of
`find_nam_captures` is `services.md`.

Conventions. `{x}` in a message is a substitution; everything else in a quoted message is
literal, including `✗`, `→`, `←`, `…`, the curly quotes `“ ”` and backticks. A number shown with
`{g}` uses the shortest decimal that reads back as the same 32-bit float, without a trailing
`.0` (`1`, `0.5`, `2.25`); `{g:.2}` means exactly two decimals. Inside a message written as
inline code, `` \` `` stands for one literal backtick (the message itself has no backslash).
"Cache dir" is defined in 2.1.

---

## 1. The `nam` command

### 1.1 Recognition and grammar

A part is a `nam` command when the leading run of ASCII letters of its first token, lowercased,
is `nam` (`commands.md` 3, step 15; anything after those letters in the token is ignored, as
upstream: `NAM`, `nam3 x` and `nam3x x` are `nam` commands, `namx` is not). `rest` is the text
after the first token, trimmed (`nam3 x` has `rest` = `x`, a load of `x`). The first token of
`rest` (the keyword) is compared case-insensitively; names, paths and URLs keep their case.

| Form | Meaning | Kind |
|---|---|---|
| `nam` (empty `rest`) | rejected: `usage: nam <cached-name\|FILENAME.nam\|URL> \| nam import <FILENAME.nam\|URL> [as name] \| nam ls \| nam off \| nam gain <0..100>` | |
| `nam login` | start TONE3000 OAuth login (4.2) | utility |
| `nam logout` | forget the TONE3000 credentials (4.4) | utility |
| `nam off` | bypass the model (keep it loaded) | state |
| `nam on` | enable the model | state |
| `nam ls` \| `nam list` | list captures (1.3) | utility |
| `nam search <query>` \| `nam find <query>` | search for captures (3.4) | utility |
| `nam import <src> [as <name>]` \| `nam pull …` | copy or download into the cache, do not load | utility |
| `nam pin <url> as <name>` \| `nam require …` | download (if not cached) and load a URL under a stable name | load |
| `nam tone3000 <id> as <name>` \| `nam t3k …` | download (if not cached) and load a TONE3000 tone | load |
| `nam gain <g>` \| `nam drive <g>` | input gain before the model, 0..100 | state |
| `nam input <route>` \| `nam in <route>` | which input channel feeds the model | state |
| `nam latency [left\|right]` | measure input-to-output latency | utility |
| `nam load <value>` | load a file path, cached name or URL | load |
| `nam <value>` (any other keyword) | same as `nam load <value>` with `value = rest` | load |

`on` is a keyword here (upstream read `nam on`, which appears in `patches/`, as a capture named
"on" that was never found, and its timeline row then enabled NAM; the keyword gives that same
playback effect directly).

Parsing details, with the exact rejection messages:

- `search`: query = text after the keyword, trimmed; empty →
  `usage: nam search <amp, artist, or tone>; describe the capture to find`.
- `import`: `r` = text after the keyword, trimmed; empty →
  `usage: nam import <FILENAME.nam|URL> [as name]; type a real .nam file name or URL after nam import`.
  If `r` contains the literal ` as ` (space, `as`, space), split at its **last** occurrence:
  `src` = left part trimmed, `name` = right part trimmed; an empty `name` →
  `usage: nam import <FILENAME.nam|URL> as name; type a cache name after as`; an empty `src` →
  the first usage message. Without ` as `, `src = r` and there is no name.
- `pin`: `r` as above; empty or without ` as ` → `usage: nam pin <direct-.nam-URL> as <name>`;
  split at the last ` as `; `url` = left part, which must start with `https://` or `http://`
  (else `nam pin requires a direct http(s) model URL`); `name` = right part trimmed, empty →
  `nam pin needs a stable name after \`as\``.
- `tone3000`: `rest` split on whitespace must have exactly 4 tokens with the third equal to `as`
  case-insensitively, else `usage: nam tone3000 <tone-id> as <name>`; the second token must parse
  as an unsigned 64-bit decimal integer, else `TONE3000 tone ID must be a number`.
- `gain`: the second token is required (`usage: nam gain <0..100>; type a number after nam gain`)
  and must be a plain decimal number, `[+-]?([0-9]+(\.[0-9]*)?|\.[0-9]+)([eE][+-]?[0-9]+)?`, else
  `bad NAM gain '{token}'; type a number from 0 to 100` (so `inf`, `nan`, `infinity`, `0x10` and
  `1,5` are bad gains). Its value is the nearest 32-bit float. A value outside 0..100 →
  `NAM gain {g} out of range 0..100; use nam gain <0..100>`; a token beyond the 32-bit range
  (`1e40`) is out of range and shown as `inf` (`-inf` when negative). Further tokens are ignored.
- `input`: second token `left|l|1` → left, `right|r|2` → right, `stereo|both|lr` → stereo (case-
  insensitive); anything else or missing → `usage: nam input <left|right|stereo>`.
- `latency`: second token `left|l|1` or `right|r|2`; missing → left; anything else →
  `usage: nam latency <left|right>`.
- `load`: value = text after the keyword, trimmed; empty →
  `usage: nam load <model.nam|cached-name|URL>; type a .nam path, cached name, or URL after nam load`.

A value is a URL when it starts with `https://` or `http://` (case-sensitive).

### 1.2 Live state and timeline rows

The audio thread holds the NAM state: `model` (none or one built model), `enabled` (bool),
`gain` (0..100) and `route` (left, right, stereo). At startup and on every session load it is
reset to: no model, `enabled = false`, `gain = 1`, `route = stereo`. Installing a model always
sets `enabled = true`.

Every accepted **state** or **load** command typed at the prompt also becomes a timeline control
row appended at the end of the timeline (sent as `AddPhrase`, `commands.md` 8.22; in playback it
costs what any control row costs, `timeline.md` 4.2), and
`i <id> nam …` / `edit <id> nam …` insert or replace such a row and then apply the command the
same way. A utility command given to `i` or `edit` is rejected with
`✗ this NAM utility command cannot be scheduled` and changes nothing. The row is added only once
the command has passed every synchronous check (parse, sanitization, model resolution and build
for a cached load, the one-fetch-at-a-time rule); a rejected command adds no row. A fetch that
fails later leaves its row in place: the row records the dependency.

The row's source text (`src`), which is also what the session saves, is canonical:

| Command | Row `src` | When playback reaches the row |
|---|---|---|
| load `v` | `nam {v}` (the value as typed) | `enabled = true` |
| pin | `nam pin {url} as {sanitized name}` | `enabled = true` |
| tone3000 | `nam tone3000 {id} as {sanitized name}` | `enabled = true` |
| on | `nam on` | `enabled = true` |
| off | `nam off` | `enabled = false` |
| gain | `nam gain {g}` | `gain = g` |
| input | `nam input left\|right\|stereo` | `route` set |

Playback never loads or switches models: a load row only enables NAM. The model in use is the one
most recently installed by a typed command, a finished fetch or a session load.

### 1.3 What each command does, and its messages

On success each command sets the message line as shown; `✗ {err}` messages are failures. Where
an `{err}` or `{e}` of this document reports a failed file or directory operation (listing,
creating, reading, writing, flushing, renaming or removing), it is the OS error text
(`commands.md` 1.1). The audio commands named here are those of 7.5; a typed state or load
command sends them after the `AddPhrase` of its row.

- **off**: `enabled = false` (`SetNamEnabled(false)`; the model stays loaded and keeps running,
  7.2). Message `NAM input amp off`.
- **on**: `enabled = true` (`SetNamEnabled(true)`). Message `NAM input amp on` when a model is
  loaded, otherwise `NAM input amp on (no model loaded; run \`nam <name>\`)`.
- **gain g**: `gain = g` (`SetNamGain(g)`). Message `NAM input gain {g:.2}`.
- **input r**: `route = r` (`SetNamInput(r)`). Message `NAM input → {left|right|stereo}`.
- **latency r**: asks the audio thread (`NamLatencyProbe(r)`) to report the capture-to-playback
  time of the next live input frame (device timestamps; both routes give the same measurement).
  Message
  `measuring capture-to-playback device timestamps for {left|right} input…`, then
  `NAM input round-trip latency: {ms:.1} ms`, or `✗ latency test: audio device timestamps use
  incompatible clocks`, or, when no input frame arrives within 2 s, `✗ latency test: no live
  input`.
- **ls**: creates the cache dir if it is missing, then lists (a) cached captures: regular files
  in the cache dir whose extension is exactly `nam`, by stem, and (b) regular files in the
  current directory with extension exactly `nam`, by full file name; each list sorted by byte
  order; names that are not valid UTF-8 are skipped. Message:
  - both empty: `no NAM captures found; {cache dir} is ready. Run \`nam import URL as name\` to download into it, or \`nam import FILENAME.nam as name\` to cache a local file`
  - otherwise the non-empty parts joined by ` | `: `cached: {a}  {b}…` and `files: {x}  {y}…`
    (names separated by two spaces; the `…` stands for the remaining names and is not printed:
    `cached: amp  bass | files: x.nam`).
  - cache unreadable: `✗ cannot list NAM cache {cache dir}: {err}; create ./.nam or set MAQAM_NAM_CACHE_DIR`;
    current directory unreadable: `✗ cannot list NAM files in current directory: {err}; check directory permissions`.
- **search q**: runs 3.4 on a worker (never on the UI thread); message
  `searching for NAM captures: {q}…`, then the result text, or `✗ {err}`.
- **import src [as name]**:
  - `src` a URL: start a fetch (2.4) with `load_after = false`; the cache name is
    `sanitize(name)` when given and non-empty, else derived from the URL (2.2); an empty result →
    `✗ cannot infer a NAM cache name from that URL; run \`nam import URL as name\``.
  - otherwise `src` must be an existing regular file, else
    `✗ NAM model file not found: {src}; run \`nam import URL as name\` to download into ./.nam, or \`nam import FILENAME.nam as name\` for a real local file`.
    The cache name is `sanitize(name)` when given and non-empty, else from the file's stem
    (2.2). The file must be at most 64 MiB (`✗ NAM model file is larger than 64 MiB: {src}`) and
    must build as a model (6.11; else `✗ NAM could not load {src}: {err}; use a supported A1/A2 .nam file`);
    it is then written into the cache (2.3). Cache dir creation failure →
    `✗ cannot create NAM cache {cache dir}: {err}; create ./.nam or set MAQAM_NAM_CACHE_DIR to a writable directory`;
    write failure → `✗ cannot import NAM model to {dest}: {err}; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR`.
    Success: `NAM capture imported: {name}`. Nothing is loaded.
- **load v** (`nam v`, `nam load v`):
  - `v` a URL: like `pin` with the name derived from the URL (2.2) (empty →
    `✗ cannot infer a NAM cache name from that URL; run \`nam import URL as name\``).
  - otherwise resolve `v` (2.5), build the model (section 6) and install it (`SetNamModel`).
    Success:
    `NAM input amp loaded ← {path} ({rate} Hz model; set your audio device to that rate if it sounds wrong)`
    where `path` is the cache file path as `{cache dir}/{name}.nam` and `rate` the model's
    expected sample rate (6.2) printed as the shortest decimal (`48000`, `44100`). Failures:
    the resolution message (2.5), or `✗ NAM could not load {path}: {err}; use a supported A1/A2 .nam file`.
- **pin url as name**: `n = sanitize(name)`; empty → `✗ NAM pin name is empty`. If
  `{cache dir}/{n}.nam` exists it is built and installed now (message as for load); otherwise a
  fetch of `url` under `n` with `load_after = true` starts (2.4).
- **tone3000 id as name**: `n = sanitize(name)`; empty → `✗ NAM tone3000 name is empty`. If
  `{cache dir}/{n}.nam` exists it is built and installed now; otherwise a TONE3000 fetch starts
  (4.5), first logging in if there is no usable token (4.3).
- **login**, **logout**: 4.2, 4.4.

A `pin` or `tone3000` command never writes the session file on disk; the timeline row it adds
is saved by `save` like any other row (upstream rewrote the loaded `.mq` file in place; see Gaps
closed).

### 1.4 Sessions

A `MAQAM_SESSION_V3` file stores each NAM row as `N|{id}|{src}` (escaping as in `timeline.md`).
A V3 file may also hold bare lines whose first token is `nam` (legacy): a bare state or load line
becomes a control row like an `N|` row, with an id assigned by the session loader's legacy-id rule
(`timeline.md`); a bare utility line fails the load with
`line {n}: NAM lines in .mq files can load, bypass, or set gain only; run import/search/list interactively`.
An `N|` row whose command does not parse fails the load with `line {n}: {parse error}`; an `N|`
row holding a utility command fails it with `line {n}: NAM command cannot be scheduled`. These
are load errors of `timeline.md` 7 (shown as `✗ load failed: line {n}: …`, nothing changes).

When a session loads, any fetch in flight and any login wait are abandoned (a late result is never
installed; a file may still land in the cache), the NAM state is reset (1.2), and then the NAM
rows are applied in file order:

1. `nam gain`, `nam input`, `nam on`, `nam off` set the state as their playback effect says.
2. Every load-type row (`nam v`, `pin`, `tone3000`) sets `enabled = true`; only the **last**
   load-type row in file order supplies a model:
   - `pin`/`tone3000` (or `nam <URL>`, treated as `pin <URL> as <name derived from the URL>`):
     if `{cache dir}/{sanitize(name)}.nam` exists it is built and installed; otherwise a fetch
     starts after the load completes (for `tone3000`, after a login when there is no usable
     token). The name is sanitized here exactly as for a typed command; when it is empty (or no
     cache name can be derived from the URL) nothing is fetched or installed and the load carries
     the typed command's rejection as a failure detail (table below).
   - `nam v` with `v` not a URL: resolved by 2.5 and installed; if it cannot be resolved the
     session still loads, with the "needs a NAM model" detail of the load message below (the
     unresolved name is kept for the LLM, `services.md`).
   - a model that fails to build: the session still loads, with the "could not load" detail.
3. The `enabled` flag after the scan is applied after the model is installed (installing sets it
   true; a later `nam off` row in the file leaves it false). A fetch that completes later installs
   its model and sets `enabled = true`.

The audio side receives the scan as part of the load's resync, after its session reset
(`timeline.md` 5.5): one audio command per NAM row, in file order: `nam gain g` → `SetNamGain(g)`,
`nam input r` → `SetNamInput(r)`, `nam on` → `SetNamEnabled(true)`, `nam off` →
`SetNamEnabled(false)`, a load-type row → `SetNamEnabled(true)`, except the last load-type row
when its model is installed from the cache, which sends `SetNamModel` (installing enables) in its
place. Applied in that order they give the state described above.

**Load message.** `timeline.md` 7.5 owns the message of a successful load: `loaded session ←
{path}`, then, for each NAM detail below in the order they are produced, `; ` and the detail
without a leading `✗ `; when a detail is a failure the whole message starts with `✗ `. The event
log ends the interaction with `Loaded` in every case (the session loaded). The NAM details (at
most one, since only the last load-type row supplies a model):

| The last load-type row | Detail |
|---|---|
| started a fetch (2.4) | `downloading NAM capture → {n}`, or for `tone3000` `downloading TONE3000 tone {id} → {n}` |
| started a login (4.2) | `TONE3000 login opened in your browser; maqam-live is still running` |
| `nam v` that does not resolve | `This score needs a NAM model for “{v}”. What amp or tone should it use?` |
| a model that does not build (a failure) | `✗ NAM could not load {path}: {err}; use a supported A1/A2 .nam file` |
| a `pin`/`tone3000` whose name sanitizes to empty, or a `nam <URL>` with no derivable cache name (a failure) | the typed command's rejection (1.3): `✗ NAM pin name is empty`, `✗ NAM tone3000 name is empty`, or `✗ cannot infer a NAM cache name from that URL; run \`nam import URL as name\`` |
| installed from the cache, or there is none | no detail |

Examples: `loaded session ← db.mq; downloading TONE3000 tone 45896 → mesaboogie`;
`✗ loaded session ← s.mq; NAM could not load .nam/bad.nam: weight count mismatch: config implies 8 weights, file has 7; use a supported A1/A2 .nam file`.
A fetch or login that ends later replaces the message with its own result (2.4, 4.2). With the
network seam offline (section 5), loading a session never opens a browser or reaches the
network.

`save` writes the rows; the live NAM state (model, flag, gain, route as set by typed commands) is
otherwise not saved anywhere (not in `.globals.ml`).

---

## 2. The capture cache

### 2.1 Location

The cache dir is the value of the environment variable `MAQAM_NAM_CACHE_DIR` when it is set
(used as given, relative to the current directory when relative), else `.nam` in the current
directory. It is created (with parents) on first use by `ls`, `import`, a fetch, or a load that
copies a file. A cached capture named `n` is the file `{cache dir}/{n}.nam`; a download in
progress is `{cache dir}/{n}.nam.part`.

### 2.2 Names and sanitization

`sanitize(s)`:

1. Remove leading and trailing whitespace (Unicode White_Space).
2. Map each remaining character: ASCII letters, ASCII digits, `-`, `_`, `.` are kept;
   whitespace becomes `-`; every other character (including `/`, `\`, NUL, `:` and all non-ASCII)
   is dropped.
3. Remove every leading and trailing character that is `.` or `-` (repeat until neither end is
   one of them).
4. Keep the first 64 characters, then apply step 3 again.

The result contains only `[A-Za-z0-9._-]`, never starts or ends with `.` or `-`, so it is never
`.`, `..`, a hidden file or a path; it may be empty. Every name that is joined to the cache dir
for writing or lookup is a `sanitize` result, whatever its origin (typed command, LLM command,
session row): this is the control for "Cache writes stay in the cache".

Derived names:

- From a URL: drop everything from the first `#`, then from the first `?`; remove trailing `/`;
  take the text after the last `/`; remove one trailing `.nam` (case-sensitive); `sanitize`.
  Percent-escapes are not decoded (`Mesa%20IIC.nam` → `Mesa20IIC`). May be empty.
- From a file path: the file's stem (file name without its last extension), `sanitize`d; if that
  is empty or not UTF-8, `model`.

### 2.3 Writing into the cache

Every write of a capture into the cache (import of a local file, copy of a loaded file, download)
goes through `{cache dir}/{n}.nam.part`: create or truncate it, write all bytes, flush, then
rename it to `{cache dir}/{n}.nam` (replacing an existing file). On any failure the `.part` file
is removed. No other file is ever written in or outside the cache by this feature.

Bounds (upstream had none):

- One capture is at most **64 MiB** (67 108 864 bytes). A download that exceeds it stops, its
  `.part` is removed and it fails with `NAM download from {url} exceeds 64 MiB; download the .nam file manually and run \`nam import FILENAME.nam as {n}\``.
- The cache holds at most **1 GiB** (1 073 741 824 bytes) of `.nam` files. Before a write
  starts, the sizes of the regular `*.nam` files in the cache dir other than `{n}.nam` are
  summed; if that sum plus the new file's size (64 MiB for every download, whose size is never
  known when the check is made: 2.4 step 2 checks before the GET, so a cache holding more than
  960 MiB refuses every download) exceeds 1 GiB, the write is refused with
  `NAM cache {cache dir} is full (1 GiB); delete captures you no longer need`. The app never
  deletes or evicts a cached capture by itself.

### 2.4 Fetch lifecycle (download into the cache)

A fetch downloads one URL into the cache under a sanitized name `n` and, when `load_after`,
installs the model. At most one fetch runs at a time, whatever started it (URL load, import,
pin, tone3000, session load); starting another while one runs is rejected with
`✗ NAM download already running; wait for it to finish, then run the command again` and changes
nothing.

Steps, all off the UI thread except the messages:

1. Message `downloading NAM capture → {n}` (TONE3000: `downloading TONE3000 tone {id} → {n}`);
   the progress line appears (7.4) and the NAM status becomes `downloading`.
2. Create the cache dir, check the cache bound, GET the URL (3.1), stream the body into
   `{n}.nam.part` in reads of at most 64 KiB, reporting `(downloaded bytes, Content-Length if it
   parsed as an integer)` after each read.
3. Build the model from the `.part` bytes (section 6). If it does not build, remove the `.part` and
   fail with `NAM could not load {url}: {err}; use a supported A1/A2 .nam file` (so a saved
   HTML error page never enters the cache).
4. Rename into `{n}.nam` (2.3).
5. If `load_after`: install the built model (the one built in step 3, i.e. the bytes now in the
   cache) and show the load message of 1.3 with `path = {cache dir}/{n}.nam`. Otherwise message
   `NAM capture downloaded: {n}`. A fetch started by an LLM edit that was then rolled back
   (`services.md` 3.12) installs nothing even with `load_after`: its capture stays in the cache
   and its message is `NAM capture downloaded: {n}`.

Any failure: the progress line disappears, the NAM status becomes `error`, the message is
`✗ {err}`. Error texts:

| Failure | `err` |
|---|---|
| cache dir cannot be created | `cannot create NAM cache {cache dir}: {e}; create ./.nam or set MAQAM_NAM_CACHE_DIR to a writable directory` |
| HTTP status or transport (3.1) | `NAM download failed from {url}: {http error}; check the URL, network connection, or download the .nam file manually and run \`nam import FILENAME.nam as {n}\`` |
| `.part` cannot be created or written | `cannot write NAM download {part path}: {e}; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR` |
| body read fails | `NAM download read failed from {url}: {e}; check your network connection and try again` |
| flush fails | `cannot finish NAM download {part path}: {e}; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR` |
| rename fails | `cannot move NAM download into {dest}: {e}; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR` |

A fetch worker that stops unexpectedly (a crash) fails like a transport failure, with
`{http error}` = `the download stopped unexpectedly`: NAM status `error`, the one-fetch rule
released, the Fetch interaction ending `DownloadFailed`, `NamFailed` (section 8).

In messages, a TONE3000 `model_url` is shown without its query and fragment (it may be a signed
URL).

### 2.5 Resolving a load value

For `nam v` / `nam load v` with `v` not a URL:

1. If `v` names an existing regular file (relative to the current directory): it must be at most
   64 MiB (else `✗ NAM model file is larger than 64 MiB: {v}`, as for `import`); it is copied into the cache under the name derived from its path (2.2) unless it
   already is that cache file (same path text after joining), and the cache copy is loaded.
2. Otherwise let `stem` be `v` without one trailing `.nam` and `n = sanitize(stem)`; if `n` is
   non-empty and `{cache dir}/{n}.nam` is a regular file, that file is loaded.
3. Otherwise fail with
   `✗ NAM model \`{v}\` not found as a file or cached capture in ./.nam; run \`nam search <amp or tone>\` to find one, then \`nam import URL as {n}\` to download into ./.nam, or \`nam import FILENAME.nam as {n}\` for a downloaded file`.

---

## 3. HTTP and search

### 3.1 Requests

All HTTP goes through the network seam (section 5). Every request:

- HTTP/1.1 over TCP, TLS with certificate verification for `https`; `User-Agent: maqam-live/1.1`.
- Follows redirects with status 301, 302, 303, 307 and 308 for GET (a POST follows only 303,
  which turns it into a GET; for a POST, 301, 302, 307 and 308 are a final status and so an HTTP
  error), at most 5 redirects, then fails with
  `too many redirects`. The `Authorization` header is sent only on the first request and is
  never forwarded to a redirect target.
- Succeeds on a final status 200..299; any other final status is an HTTP error.
- Has an overall time limit (connect, headers and body): model download 120 s, TONE3000 API
  30 s (search 20 s), web search 20 s, search result page 10 s.
- API and HTML response bodies are read into memory up to 4 MiB; a longer body fails with
  `response larger than 4 MiB`. Model downloads stream to disk with the 64 MiB bound of 2.3.

`{http error}`: for a status, `HTTP {code}: {detail}` where `detail` is the body's JSON string
at `/error/message`, else at `/error/error/message`, else the body text trimmed; then whitespace
inside each line collapsed to single spaces, empty lines dropped, and cut to 200 characters. For
a transport failure (DNS, connect, TLS, timeout, too many redirects, offline seam):
`request failed: {reason}; check your network connection and try again`. For an API or HTML body
over 4 MiB: `response larger than 4 MiB`.

### 3.2 Encoding helpers

- `query_encode(s)`: over the UTF-8 bytes of `s`: ASCII letters, digits and `-_.~` unchanged;
  space → `+`; every other byte → `%XX` with uppercase hex.
- `percent_decode(s)`: over bytes: `%` followed by two hex digits (either case) → that byte;
  `+` → space; any other byte unchanged (a `%` not followed by two hex digits stays); then the
  bytes are decoded as UTF-8 with each invalid sequence replaced by U+FFFD. Never fails.
- `entity_decode(s)`: replace, in this order, every `&amp;` → `&`, `&quot;` → `"`, `&#39;` →
  `'`, `&lt;` → `<`, `&gt;` → `>` (each pass over the result of the previous one).
- `strip_tags(s)`: drop every character from `<` through the next `>` (inclusive; a `<` with no
  later `>` drops the rest of the text); then
  `entity_decode`; then collapse whitespace inside each line to single spaces and drop empty
  lines.

### 3.3 Search terms for TONE3000

`terms(q)`: lowercase `q` (ASCII); `flavor` = the first of `distorted`, `distortion`,
`overdrive`, `fuzz`, `crunch`, `high gain`, `clean` that occurs as a substring; `instrument` =
the first of `bass`, `guitar` that occurs. Result: `{flavor} {instrument}`, or `flavor`, or
`instrument`, or else `q` trimmed (original case).

### 3.4 `find_nam_captures(q)`

Used by `nam search` and by the LLM tool of the same name (3.5). Returns a text or an error.

1. **TONE3000 first.** If a usable token exists (4.3; a refresh may happen), GET
   `https://www.tone3000.com/api/v1/tones/search?query={query_encode(terms(q))}&page=1&page_size=5&sort=best-match&format=nam&architecture=2`
   with `Authorization: Bearer {token}` and `Content-Type: application/json`. Parse the JSON:
   for each element of the array at `data`, in order, skip it unless `id` is a non-negative
   integer; `title` = the string at `title`, or `TONE3000 tone` when absent or not a string,
   trimmed; `name` = `title` with every ASCII letter or digit lowercased and every other
   character replaced by `_`, runs of `_` collapsed to one, leading and trailing `_` removed, then
   the first 40 characters; if that is empty, `tone_{id}`. If at least one result came back, the
   answer is:
   ```
   TONE3000 NAM A2 results for `{q}` (portable commands ready to apply):
   - {title} — `nam tone3000 {id} as {name}`
   ```
   (one `- ` line per result). Any failure here (no token, refresh failure, HTTP, JSON) or zero
   results silently falls through to step 2.
2. **Web search.** GET `https://duckduckgo.com/html/?q={query_encode(q + " Neural Amp Modeler NAM capture download")}`.
   Failure → error `NAM search HTTP {code} for \`{q}\`: {detail}; try a different query, or paste a direct .nam URL and run \`nam import URL as name\``
   (status) or `NAM search failed for \`{q}\`: {reason}; check your network connection, or paste a direct .nam URL and run \`nam import URL as name\``
   (transport).
3. **Extract results** from the HTML, at most 8: scan for each occurrence of the literal
   `href="`; the raw href runs to the next `"` (none → stop). `entity_decode` it; if it then
   starts with `//duckduckgo.com/l/?`, `https://duckduckgo.com/l/?`, `http://duckduckgo.com/l/?`
   or `/l/?`, split the rest on `&` and, for the first part starting `uddg=`, the URL is
   `percent_decode` of what follows; otherwise the URL is the decoded href. Skip it unless it
   starts with `https://` or `http://`, or if an earlier result has the same URL. Title: after
   the closing `"`, find the next `>`, then the next `</a>` after it; the title is `strip_tags`
   of the text between; if there is no such pair or the title is empty, the URL. Keep the result
   only if `lowercase(url + " " + title)` contains `.nam`, `neural amp modeler`, `tonehunt` or
   `nam capture`.
4. **Direct links.** `direct` = the results whose lowercased URL contains `.nam`. For each of
   the first 4 results whose URL does not contain `.nam`, while `direct` has fewer than 8
   entries: GET the page (failures are ignored) and extract at most 4 links from it: scan
   `href="` as above, `entity_decode`, resolve (`https://…`/`http://…` as is; `//…` →
   `https:` + href; `/…` → `{scheme}://{host}` of the page URL + href; anything else skipped),
   keep it if its lowercased form contains `.nam` and it is not already among this page's links;
   its title is `percent_decode` of the text after the last `/`, or `NAM download` when empty.
   Append each page link to `direct` unless `direct` already has that URL.
5. **Answer.** The list is `direct` followed by the results, keeping only the first occurrence
   of each URL. Empty →
   ``No NAM capture links were found for `{q}`. Try a more specific query such as `Mesa Mark IIC+ NAM`, `5150 NAM`, or paste a direct .nam URL and run `nam import URL as name`.``
   Otherwise:
   ```
   Real search results for `{q}`:
   Use a direct .nam URL with `nam import URL as name`; if a result is a page, open it and copy the .nam download URL.
   1. {title} — {url}
   2. …
   ```

No HTML or JSON input, however malformed, may make this panic or fail other than with the
messages above. A search worker that stops unexpectedly (a crash) fails with
`NAM search failed for \`{q}\`: the search stopped unexpectedly; check your network connection, or paste a direct .nam URL and run \`nam import URL as name\``.

### 3.5 The LLM tool and automatic research

The LLM requests (`services.md`) offer one tool, `find_nam_captures`, with description
`Search the web for real Neural Amp Modeler (.nam) capture pages or direct .nam download links. Use this when the user asks for an amp model, NAM capture, or a style such as Metallica. Return only real links from the tool result; never invent local paths or URLs.`
and input schema: an object with no additional properties and one required string property
`query` (description ``Amp, artist, tone, or capture search terms, for example `Metallica Mesa Mark IIC+ NAM`.``).
Its result is `find_nam_captures(query)` (the query trimmed; empty →
`find_nam_captures needs a non-empty query; ask for a specific amp, artist, or tone`; another
tool name → ``unknown LLM tool `{name}`; ask again using maqam-live tools only``).

Before an LLM request, the prompt to send (for an edit, the edit prompt of `services.md` 3.7) is
researched automatically when `needs_research(q)` holds for the **research query** `q`: the
prompt's text between a leading `User wants this edit:\n` and the next blank line when that
prefix is present (the performer's own words of an edit), else the whole prompt (a question).
`needs_research` never looks at the rest of the edit prompt, whose fixed text contains ` nam `
and `use`. With `l` = ASCII-lowercased `q`, `mentions` = `l` contains `.nam`, ` nam `,
`neural amp`, `amp model` or `amp capture`, or starts with `nam `, or (contains `tone` and any of
`distort`, `overdrive`, `fuzz`, `crunch`, `high gain`, `clean`, `bass`, `guitar`); `asks` = `l`
contains any of `find`, `search`, `browse`, `download`, `add`, `use`, `common`, `get me`,
`look up`, `lookup`, `where can i get`, `where do i get`, `metallica`, `mesa`, `marshall`,
`5150`, `soldano`, `rectifier`. When both hold, the prompt sent becomes
`{prompt}\n\nmaqam-live already performed NAM capture research for this request:\n{find_nam_captures(q)}\n\nUse a researched result directly. Prefer an exact \`nam tone3000 ID as name\` command when one is listed. Otherwise, if there is a direct .nam URL, use \`nam pin URL as name\`. Do not tell the user to browse or research amp models.`
An error from the research fails the LLM request with that error.

---

## 4. TONE3000

TONE3000 (`https://www.tone3000.com`) hosts NAM captures. "A2" in this document is TONE3000's
`architecture=2` filter: captures exported in the NAM A2 format (6.8).

### 4.1 Credentials file

Path: `MAQAM_TONE3000_AUTH_FILE` when set, else `.tone3000-auth.json` in the current directory.
Content: one JSON object `{"access_token": string, "refresh_token": string or null,
"expires_at": unsigned integer (Unix seconds), "client_id": string}`. On Unix it is created with
mode `0600` and its mode is set to `0600` on every write (so an existing file with wider
permissions is narrowed); the whole file is rewritten on each save. Reading fails (and counts as
"no credentials") when the file is missing, is not JSON, or lacks a string `access_token` or
`client_id`; a missing or non-integer `expires_at` reads as 0.

The file, the access token, the refresh token, the PKCE verifier and the authorization code
never appear in a message, the TUI, a session, `.globals.ml`, the LLM context, a recording or the
event log.

### 4.2 Login (OAuth 2.0 authorization code with PKCE)

`nam login`, or a TONE3000 fetch without a usable token. If a login is already waiting, message
`TONE3000 login is already waiting in the browser` and nothing else happens (a `tone3000`
command then remembers no fetch, 4.5 step 1). Otherwise message
`TONE3000 login opened in your browser; maqam-live is still running`, the NAM status becomes
`login`, and a worker runs these steps:

1. `client_id` = env `TONE3000_CLIENT_ID`, else env `TONE3000_PUBLISHABLE_KEY`, else the
   `client_id` of the stored credentials, else the built-in public client id
   `t3k_pub__1tkc-W6fWSyBUgGJdHj-bqpnPtFesDA` (a publishable PKCE client id, not a secret).
2. Bind a TCP listener on `localhost`, port 0 (the system chooses); `redirect_uri` =
   `http://localhost:{port}/callback`.
3. `verifier` = base64url without padding of 64 random bytes from the system's secure random
   source (86 characters); `state` = the same of 32 random bytes (43 characters);
   `challenge` = base64url without padding of SHA-256 of the ASCII bytes of `verifier`.
4. Open, with the system browser opener (`open` on macOS, `xdg-open` on Linux,
   `cmd /C start "" {url}` on Windows), the URL
   `https://www.tone3000.com/api/v1/oauth/authorize?client_id=…&redirect_uri=…&response_type=code&code_challenge=…&code_challenge_method=S256&state=…`
   with parameters in this order, each value form-urlencoded (`query_encode`). If the opener
   cannot be run or exits unsuccessfully, fail with `could not open browser; visit {url}`.
5. Accept connections for at most 300 s in all (then fail with
   `OAuth callback timed out after 300 s`). For each: read up to 8192 bytes with a 10 s read
   timeout; the request target is the second space-separated word of the first line. If its path
   is not `/callback`, answer `HTTP/1.1 404 Not Found` with an empty body, close, and keep
   waiting. Otherwise parse its query (`&`-separated `key=value`, both `percent_decode`d):
   `state` missing → `OAuth callback omitted state`; different from `state` →
   `OAuth state did not match`; `code` missing → the `error` parameter's value, or
   `OAuth callback omitted code`. On these failures answer `HTTP/1.1 400 Bad Request` with
   `Content-Type: text/plain; charset=utf-8` and body `TONE3000 login failed. You can return to maqam-live.`
   On success answer `HTTP/1.1 200 OK`, `Content-Type: text/plain; charset=utf-8`,
   `Content-Length: {n}`, `Connection: close`, body `TONE3000 login complete. You can return to maqam-live.`
6. POST `https://www.tone3000.com/api/v1/oauth/token` with an
   `application/x-www-form-urlencoded` body of, in order, `grant_type=authorization_code`,
   `code`, `redirect_uri`, `client_id`, `code_verifier={verifier}`. From the JSON answer:
   `access_token` (string, required: else `TONE3000 returned no access token`), `refresh_token`
   (string or absent), `expires_in` (integer seconds, default 3600). `expires_at` = now +
   `expires_in`.

Back on the App: success → save the credentials (failure:
`✗ TONE3000 login succeeded but credentials could not be saved: {err}`), message
`TONE3000 login complete`, and a TONE3000 fetch waiting for this login starts (its message then
replaces this one). Failure → NAM status `error`, message `✗ TONE3000 login failed: {err}` (the
waiting fetch is dropped); a login worker that stops unexpectedly (a crash) is a failure with
`{err}` = `the login stopped unexpectedly`.

### 4.3 Access token

`token()`: env `TONE3000_ACCESS_TOKEN` when set (used as is, never saved); else read the
credentials; if `expires_at > now + 60`, its `access_token`; else, with a `refresh_token`, POST
`https://www.tone3000.com/api/v1/oauth/token` form `grant_type=refresh_token`,
`refresh_token={…}`, `client_id={stored client_id}`; take `access_token` (required: else
`TONE3000 refresh returned no access token`), `refresh_token` (keep the old one when absent),
`expires_at` = now + `expires_in` (default 3600); save and return it (a failed save is
ignored: the refreshed token is returned and used all the same). Without a refresh token:
`TONE3000 login expired; run \`nam login\``. Any failure means "no usable token".

### 4.4 Logout

Drops a TONE3000 fetch waiting for login, then deletes the credentials file. Messages:
`TONE3000 logged out`; when the file did not exist `TONE3000 was not logged in`; otherwise
`✗ could not remove TONE3000 credentials: {err}`.

### 4.5 TONE3000 fetch

For `tone3000 id as n` when `{cache dir}/{n}.nam` is not cached:

1. If another fetch runs: rejected (2.4). The App decides whether there is a usable token from
   local state, without the network: there is one when `TONE3000_ACCESS_TOKEN` is set, or the
   stored credentials' `expires_at > now + 60`, or they hold a `refresh_token` (the refresh
   itself happens on the worker, step 2). If there is no usable token: when a login is already
   waiting, message `TONE3000 login is already waiting in the browser` and nothing else (no
   fetch is remembered, the row is added like any accepted load, and a fetch already waiting
   keeps its place and is answered by that login); otherwise remember `(id, n)` as the fetch
   waiting for login and start a login (4.2). Stop here.
2. Start the fetch (2.4 step 1, NAM status `downloading`). On the worker, first `token()` (4.3).
   If it fails, the fetch stops running (the progress line disappears) and becomes the fetch
   waiting for login, and a login starts (4.2); when a login is already waiting, it fails
   instead with `TONE3000 login expired; run \`nam login\``. Otherwise GET
   `https://www.tone3000.com/api/v1/models?tone_id={id}&page=1&page_size=1&architecture=2` with
   `Authorization: Bearer {token}` and `Content-Type: application/json`. The model URL is the
   string at JSON pointer `/data/0/model_url`; missing → fail with
   `TONE3000 tone {id} has no downloadable A2 NAM model`; an HTTP failure fails with
   `{http error}`; unparsable JSON with `TONE3000 response could not be read: {e}`.
3. Download the model URL as in 2.4 steps 2..5 with `load_after = true`. The request carries
   `Authorization: Bearer {token}` only when the model URL is `https` and its host is
   `tone3000.com` or ends with `.tone3000.com`; otherwise it carries no `Authorization` header.

---

## 5. The network seam ("Tests do not reach out")

Positive invariant: the app reaches the network or the desktop only through one network seam.
Negative requirement: an implementation's tests never make a network request, bind a socket, or
open a browser.

- **NET-1 (one seam).** Every HTTP request (3.1), the OAuth loopback listener (4.2 step 2) and
  every browser launch (4.2 step 4) goes through one injectable interface; no other code opens
  sockets, resolves host names or spawns the browser opener.
- **NET-2 (offline mode).** The seam has an offline variant. It is used when the environment
  variable `MAQAM_OFFLINE` is set to a non-empty value other than `0`, and always when the app is
  constructed by a test. Offline, every operation fails immediately, before any name
  resolution, socket or process, with the reason `network disabled (MAQAM_OFFLINE)`, and counts
  the attempt (tests read the count).
- **NET-3 (tests).** `make check` constructs every app under test with the offline seam and runs
  any spawned binary with `MAQAM_OFFLINE=1`, `MAQAM_NAM_CACHE_DIR` and `MAQAM_TONE3000_AUTH_FILE`
  pointing into a fresh temporary directory, and `TONE3000_ACCESS_TOKEN` unset.

Resulting messages offline: a login ends with
`✗ TONE3000 login failed: network disabled (MAQAM_OFFLINE)` without starting a browser; a
download with `✗ NAM download failed from {url}: request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again; check the URL, network connection, or download the .nam file manually and run \`nam import FILENAME.nam as {n}\``;
a search with the transport form of 3.4 step 2. Cached captures load offline as usual.

---

## 6. The `.nam` model format and inference

Two tiers (`README.md`). The file format is exact: which members are read, the weight order and
count, every validation and bound, and the error texts (6.2 to 6.5, 6.7 to 6.9, 6.11); every
implementation accepts and rejects the same files with the same messages. The forward pass
(6.6, 6.7, 6.9) is a reference algorithm, comparable tier: an implementation keeps its structure
and meaning (the layers, their order, activations, gating, FiLM, heads) and may realize it with any
precision, summation order, vectorization or block processing whose output on real captures stays
within the registry's comparison criterion for NAM (error below −60 dB against the reference,
NeuralAmpModelerCore / nam-rs 0.4.0). The vectors of section 11 check the reference algorithm.

### 6.1 Numbers and arithmetic

Validation (exact): a JSON number is parsed to the nearest binary64 and then rounded to the
nearest binary32; a weight that is then not finite is rejected (`failed to parse .nam JSON: weight
out of range`), whatever precision the implementation computes in.

The reference computes in IEEE-754 binary32 (f32): weights and states are f32; a dot product is
accumulated starting from the bias (or 0 without bias), adding one product at a time in the order
the formulas give; `tanh` and `exp` are the f32 library functions. That order is how the vectors
of section 11 were computed, not a requirement (section 6 intro). `sigmoid(x) = 1 / (1 + exp(-x))`.
Activations:

| Name (exact case) | f(x) |
|---|---|
| `Tanh` | tanh x |
| `ReLU` | max(x, 0) |
| `Sigmoid` | sigmoid x |
| `LeakyReLU` | x if x > 0, else `slope·x`; `slope` from `negative_slope`, default 0.01 |

An activation in JSON is a string (the name) or an object `{"type": name}` with an optional
numeric `negative_slope`; other keys of the object are ignored. A non-string `type` or an object
without one, a non-numeric `negative_slope` (`null` included), or a value that is neither a string
nor an object is unsupported:
`unsupported model feature: activation: {json}`. Another name →
`unsupported activation function: "{name}"`.

### 6.2 Top level

A `.nam` file is UTF-8 JSON, one object. Members (others ignored):

| Member | Type | Required | Use |
|---|---|---|---|
| `version` | string | yes | not interpreted (e.g. `"0.5.4"`) |
| `architecture` | string | yes | `"WaveNet"`, `"LSTM"` or `"SlimmableContainer"`; else `unsupported model architecture: "{a}"` |
| `config` | object | yes | per architecture |
| `weights` | array of numbers | yes | flat weight list, consumed in the order below |
| `sample_rate` | number or null | no | expected input rate; absent or null → 48000; any number is accepted without validation (0, negative, fractional or huge) and kept as a binary64, printed with SHORT64 (`commands.md` 1.2) |
| `metadata` | any | no | descriptive only (`loudness`, `input_level_dbu`, `output_level_dbu`, `gain`, `name`, `modeled_by`, `gear_make`, `gear_model`, `gear_type`, `tone_type`, `trainer`, `date`, `training`); never affects processing |

maqam does not resample: the model runs at the device's sample rate whatever `sample_rate` says
(the load message names the model's rate). No DC blocker, loudness normalization or calibration
from metadata is applied.

A missing required member, a wrong type, or invalid JSON fails with
`failed to parse .nam JSON: {detail}`. The JSON is strict RFC 8259: a leading byte order mark is
invalid JSON; the text must be valid UTF-8, and a `\u` escape of a lone surrogate is invalid JSON; when an object repeats a key, the last occurrence wins. The nesting limit is 128
levels: a file in which arrays and objects nest to level 128 anywhere (the top-level object is
level 1; ignored members such as `metadata` count) fails with
`failed to parse .nam JSON: … nesting too deep`, so at most 127 levels load. A field that 6.4 to
6.8 use as a count, width, size, kernel, dilation or group (`channels`, `bottleneck`, `dilations`
entries, `kernel_size`/`kernel_sizes` entries, `groups_input`, `groups_input_mixin` and every
`groups`, `head_size`, `out_channels`, `input_size`, `condition_size`, `in_channels`,
`hidden_size`, `num_layers`, post-head `channels`) must be a JSON integer literal (an optional `-`
and digits, no fraction and no exponent: `16.0` and `1.6e1` are not integers) with a non-negative
value; anything else is a wrong type.

### 6.3 Convolution primitive

`Conv(in, out, K, d, groups, bias?)`: a causal dilated 1-D convolution over channel vectors.
Requires `groups ≥ 1`, `in % groups = 0`, `out % groups = 0`; `ipg = in/groups`,
`opg = out/groups`. Weights: `out·ipg·K` values, then `out` bias values when it has a bias.
Weight for output `o`, local input `j` (0 ≤ j < ipg), tap `k` (0 ≤ k < K) is at index
`o·ipg·K + j·K + k` (PyTorch `[out][in/groups][K]` row-major). With input frames `x[t]` (vectors
of length `in`, `x[t] = 0` for t before the first frame or after a reset):

`y[t][o] = b[o] + Σ_{k=0..K-1} Σ_{j=0..ipg-1} w[o][j][k] · x[t − (K−1−k)·d][g·ipg + j]`, `g = ⌊o/opg⌋`,

accumulated over k ascending, then j ascending. A "1×1" is `K = 1, d = 1` (no memory). Each Conv
keeps the last `(K−1)·d` input frames.

### 6.4 WaveNet configuration

`config`: `layers` (array of layer-array objects, at least one), `head` (null/absent, or a
post-stack head object), `head_scale` (number, required, its value unused: the scale is the last
weight), `in_channels` (optional, must be 1: else `unsupported model feature: in_channels != 1`),
`condition_dsp` (null/absent, or a complete nested `.nam` object with its own `weights`).

Each layer-array (A1 fields, then the A2 additions; `n = len(dilations)` layers):

| Field | Default | Meaning |
|---|---|---|
| `input_size` | required | input rows (array 0: must be 1; array i>0: must equal array i−1's `channels`; else `unsupported model feature: input_size of layer-array {i} ({n}) != {expected}`) |
| `condition_size` | required | conditioning rows: 1 without `condition_dsp` (else `unsupported model feature: condition_size of layer-array {i} ({n}) != 1`), else that model's output channels |
| `channels` | required, ≥ 1 | residual width `C` |
| `bottleneck` | `channels`, ≥ 1 | per-layer width `B` |
| `dilations` | required, non-empty, entries ≥ 1 | one layer per entry |
| `kernel_size` / `kernel_sizes` | exactly one of the two (both or neither → `failed to parse .nam JSON: …`) | either key holds a scalar for all layers or a list of length `n`; entries ≥ 1 |
| `activation` | required | one activation for all layers, or a list of length `n` |
| `gating_mode` | — | `"none"`, `"gated"` or `"blended"`, or a list of length `n`; all entries must be equal (else `unsupported model feature: mixed gating modes`); another string `x` → `unsupported model feature: gating_mode "{x}"`; a non-string value or entry → `failed to parse .nam JSON: …` |
| `gated` | false | A1: `true` means `"gated"`; when `gating_mode` is present it is not read at all (not even type-checked); `gating_mode: null` is a non-string value and fails |
| `secondary_activation` | `Sigmoid` | one activation, or a list of length `n` whose `null` entries mean `Sigmoid`; parsed and checked even when unused |
| `groups_input` | 1 | groups of the dilated conv |
| `groups_input_mixin` | 1 | groups of the input mixer |
| `head` | — | object `{out_channels, kernel_size, bias}`: layer-head width `H` (required), kernel `KH ≥ 1` (required), bias (default true); a missing required field → `failed to parse .nam JSON: …` |
| `head_size`, `head_bias` | —, false | used when `head` is absent/null: `H = head_size` (required then), `KH = 1`, bias = `head_bias` |
| `layer1x1` | `{active: true, groups: 1}` | residual 1×1 |
| `head1x1` | `{active: false, groups: 1}` | head 1×1; `out_channels` default `C` |
| 8 FiLM sites | inactive | see below |

For `layer1x1` and `head1x1`, absent and `null` are the same; a given object takes the default
above for each field it omits (an object without `active` is active for `layer1x1`, inactive for
`head1x1`); any other value, `false` included, → `failed to parse .nam JSON: …`.

FiLM site objects (`conv_pre_film`, `conv_post_film`, `input_mixin_pre_film`,
`input_mixin_post_film`, `activation_pre_film`, `activation_post_film`, `layer1x1_post_film`,
`head1x1_post_film`): absent, null or `false` → inactive; an object → `active` (default true),
`shift` (default true), `groups` (default 1); any other value, `true` included, →
`failed to parse .nam JSON: …`. The group counts of active convs must be ≥ 1 and divide both
dimensions of their conv (else `unsupported model feature: grouped conv: out ({o}) and in ({i}) must both be divisible by groups ({g})`;
a group count of 0 gets this message with `(0)`: it is not a zero dimension of 6.11). The group
count of an inactive `layer1x1`, `head1x1` or FiLM site is parsed and type-checked but not checked
against dimensions. `groups` and `input_size` have no upper bound of their own: a value too large
fails divisibility or its equality.

Derived per array: `M = B` for `"none"`, `2B` for `"gated"`/`"blended"`; `HO` = `head1x1`
`out_channels` (default `C`); head-contribution width `HC = HO` when `head1x1` is active, else
`B`. The FiLM site dimensions `D[0..7]` are `C, M, cond, M, M, B, C, HO` in the site order above.

Further checks: a top-level model (one not nested in a `condition_dsp`; the submodels of a
top-level container are top-level too) must have output one channel (`H` of the last array is 1, or
a post-stack head is present), else `unsupported model feature: top-level WaveNet must be mono-output, but produces {H} channels (a multi-channel WaveNet is only valid as a nested condition_dsp)`;
for arrays i > 0, `HC` of array i must equal `H` of array i−1 (the head carry), else
`unsupported model feature: layer-array head-carry width mismatch: …`.

### 6.5 WaveNet weight order

Weights are consumed front to back:

For each layer-array, in order:
1. rechannel: `C·input_size` (1×1, no bias).
2. For each layer `l` (kernel `K_l`, dilation `d_l`), in order:
   1. dilated conv `Conv(C, M, K_l, d_l, groups_input, bias)`: `M·C·K_l/groups_input` weights, then `M` biases;
   2. input mixer `Conv(cond, M, 1, 1, groups_input_mixin, no bias)`: `M·cond/groups_input_mixin`;
   3. if `layer1x1` active: `Conv(B, C, 1, 1, layer1x1.groups, bias)`: `C·B/groups`, then `C`;
   4. if `head1x1` active: `Conv(B, HO, 1, 1, head1x1.groups, bias)`: `HO·B/groups`, then `HO`;
   5. for each active FiLM site s in the order 0..7, with `R = 2·D[s]` if shift else `D[s]`:
      `Conv(cond, R, 1, 1, groups_s, bias)`: `R·cond/groups_s`, then `R`.
3. layer head `Conv(HC, H, KH, 1, 1, bias?)`: `H·HC·KH`, then `H` when it has a bias.

Then, if a post-stack head `{channels, out_channels, kernel_sizes, activation}` is present
(`out_channels` must be 1, else `unsupported model feature: post-stack head out_channels ({n}) != 1`;
at least one kernel, each ≥ 1, else `failed to parse .nam JSON: …` as a zero dimension): for each kernel `k_i`, with
`cin` = last array's `H` for the first conv, else `channels`, and `cout = out_channels` for the
last conv, else `channels`: `cout·cin·k_i` weights, then `cout` biases.

Last: one weight, `head_scale`.

The total must equal `len(weights)` exactly, else
`weight count mismatch: config implies {expected} weights, file has {found}`. A nested
`condition_dsp` takes its weights from its own `weights` member.

### 6.6 WaveNet forward pass (one sample)

State: every Conv's history; nothing else. For input sample `x`:

1. Conditioning `c`: the nested model's output vector for input `x` when there is a
   `condition_dsp` (6.9), else `[x]`.
2. `h` = zero vector of array 0's width `HC`; `s = [x]`.
3. For each array in order: `(h, s) = Array(s, c, h)`.
4. `y = head_scale · h` (elementwise).
5. With a post-stack head: for each conv in order, `y = conv(f(y))` with the head's activation
   `f` applied elementwise before **each** conv (dilation 1, bias). The output is `y[0]` (for a
   nested model, the whole vector `y`).

`Array(s, c, hprev)`:
1. `u = rechannel(s)`; `acc = hprev`.
2. For each layer: `(u, acc) = Layer(u, c, acc)`.
3. Return `(head(acc), u)`, `head` being the layer-head conv (kernel `KH`, dilation 1).

`Layer(u, c, acc)`, with `F_s(v)` the FiLM of site s when active (identity when inactive):
`F_s(v)_i = v_i · r_i (+ r_{D[s]+i} when shift)`, where `r` = its 1×1 conv applied to `c`.

1. `p = conv(F_0(u))`, then `p = F_1(p)` (M rows).
2. `q = mixin(F_2(c))`, then `q = F_3(q)` (M rows; site 2 modulates `c` by `c`).
3. `z = F_4(p + q)` (elementwise sum).
4. Activation into `a` (B rows), `f` primary, `g` secondary of this layer:
   `"none"`: `a_i = f(z_i)`; `"gated"`: `a_i = f(z_i) · g(z_{i+B})`;
   `"blended"`: `α = g(z_{i+B})`, `a_i = α·f(z_i) + (1−α)·z_i`. Then `a = F_5(a)`.
5. Head contribution `e = F_7(head1x1(a))` when `head1x1` is active, else `e = a`;
   `acc = acc + e`.
6. Residual: when `layer1x1` is active, `r = layer1x1(a)`, then `r = F_6(r)` **only in
   `"blended"` mode** (in other modes site 6's weights are consumed but not applied), and the
   output is `u + r`; when inactive the output is `u` unchanged.

In the reference, processing a buffer sample by sample or in blocks of any size gives the same
output (the summation order does not change). Within one implementation the output does not depend
on the block size beyond the tolerance of section 11.

### 6.7 LSTM

`config`: `input_size` (must be 1, else `unsupported model feature: LSTM input_size != 1`),
`hidden_size` `N`, `num_layers` `L`. Weights, per layer `l` with `in = 1` for l = 0 else `N`:
`W` (`4N·(in+N)`, row-major, row `r` = gate row, column = index into `[x; h_prev]`), `b` (`4N`,
the exporter's pre-summed biases), `h0` (`N`), `c0` (`N`); then the head `hw` (`N`) and `hb`
(1). Count must match exactly (same mismatch message). State `h, c` per layer starts at, and is
reset to, `h0, c0`.

Per sample `x`: `v = [x]`; for each layer: `γ_r = b_r + Σ_k W[r][k]·[v; h]_k` (k ascending) for
r = 0..4N−1; for j = 0..N−1: `i = sigmoid(γ_j)`, `f = sigmoid(γ_{N+j})`,
`gg = tanh(γ_{2N+j})`, `o = sigmoid(γ_{3N+j})`, `c_j = f·c_j + i·gg`, `h_j = o·tanh(c_j)`;
then `v = h`. Output `y = hb + Σ_j hw_j·v_j` (j ascending). There is no `head_scale`.

### 6.8 SlimmableContainer (NAM A2)

`config.submodels`: a non-empty array (else `unsupported model feature: empty SlimmableContainer`)
of `{max_value: number, model: complete .nam object}`, in ascending `max_value` (the order is not
checked: only that each `max_value` is a number). The container's
own `weights` is present (normally empty) and unused; its `sample_rate` is the expected rate (the
submodels' are ignored). Each submodel is built and validated. maqam always runs the **last**
submodel (the full-width model; the width dial `set_slim_size(v)`, which selects the first
submodel with `max_value > v`, else the last, is not exposed). An A2 capture from TONE3000 is
such a container of WaveNet submodels using the A2 fields of 6.4.

### 6.9 Nested condition_dsp

A `condition_dsp` is built like a top-level model of any architecture, except that a WaveNet
there may output several channels (its last array's `H` > 1, no post-stack head); an LSTM
outputs 1 channel, a container its last submodel's channels. Every array's `condition_size` of
the outer model must equal that channel count, else
`unsupported model feature: condition_size of layer-array {i} ({n}) != condition_dsp output channels ({m})`.
It runs once per sample on the raw input `x`, before the outer arrays; its output vector is `c`
for every outer array (the outer array 0 still takes `[x]` as its input `s`).

### 6.10 Receptive field (informative)

WaveNet: `1` (or the nested model's receptive field) `+ Σ_arrays (Σ_layers (K_l−1)·d_l + KH−1)
+ Σ_post-head (k_i−1)`, with the nested model's receptive field taken literally (an LSTM
`condition_dsp` gives `0 + …`); LSTM: 0; SlimmableContainer: its last submodel's. The first that
many output samples after a reset are a warm-up
transient. Nothing in maqam depends on it.

### 6.11 Validation and bounds

Building a model (load, import, fetch) validates everything above before anything is installed,
and also rejects (category `model config dimensions are too large to be valid` unless noted):
a file over 64 MiB; more than 8 388 608 weights; any channel-like dimension (channels,
bottleneck, head sizes, `condition_size`, `hidden_size`, post-head channels) over 4096; a kernel
over 4096; a dilation over 65 536; more than 1024 layers in an array, arrays, LSTM layers, post-
head convs or submodels; nesting (`condition_dsp`/submodels) deeper than 4 (the top-level model
is depth 0 and each `condition_dsp` or submodel adds 1: four nested levels load, five do not); a
built model whose weights, histories and scratch exceed 67 108 864 floats; a zero dimension
(category `failed to parse .nam JSON: …`). No `.nam` input may crash the app: every malformed or
hostile file fails with one of the categories of this section. The error text shown is
`{category}{detail}` as in the messages above; the category prefix is exact, the detail free.
The category `model config dimensions are too large to be valid` is followed by `: ` and its
detail, like the others. Reading the file is not part of building: a file that cannot be opened or
read fails with its caller's text (`terminal.md` 1.5 for the bench, 1.3 above for `nam` commands), the
OS error text of `commands.md` 1.1.

**Floats of a built model.** The sum, over every model in its tree (the top-level model, every
`condition_dsp` and every submodel of a container, the unused ones included), of: its weights
(the count its config implies, 6.5 and 6.7; a container has no weights of its own); its histories (Σ over every Conv of `(K−1)·d·in`);
and its scratch (per layer-array `input_size + C + 2M + B + HO + HC + H` plus `R` of each active
FiLM site, counted once per layer-array since its layers share the scratch; per post-stack head conv its `cout`; per LSTM `2N` per layer plus `4N`). A model's
total (its own plus that of the models nested in it) is checked once its config has passed every
other check, before its weight count (6.5).

**Order of checks.** A file with several faults gets the message of the first failing check, in
this order: the file size; the JSON syntax (including 6.2's BOM and nesting rules); the top-level
members in the order `version`, `architecture` (type), `config` (type), `weights` (type, then the
8 388 608 bound, then each weight's finiteness, 6.1), `sample_rate`; the architecture name; the
config's fields in the order 6.4 to 6.8 list them (layer-array fields in the order of the table,
post-stack head fields as 6.5 lists them; a nested model, when its field is reached, first meets
the depth bound and is then checked completely in this same order), for each field its presence
and type, then its zero and too-large checks, then its value checks (unknown names, mixed gating
modes, and the equalities of `input_size`, `condition_size`, `in_channels`, LSTM `input_size`
and post-stack head `out_channels`); after all fields the derived checks (the `condition_dsp`
channel match of 6.9, the head carry, the group counts, the mono output); then the floats bound;
then the weight count. A list field is checked phase by phase over all its entries (the types of
all entries, then its length, then the zero and too-large checks of each entry in order, then
value checks such as activation names); each member of a sub-object (a layer `head`, `layer1x1`,
`head1x1`, a FiLM site) is a field of its own, in the order written. A layer-array or LSTM
`input_size` of 0 is a zero dimension (`failed to parse .nam JSON: …`); `in_channels` 0 and a
post-stack head `out_channels` 0 fail their equality to 1 (`unsupported model feature: …`).

---

### 6.12 The bench capture

`patches/bench-a2.nam` is the capture the bench and the requirement "No missed audio deadline"
run (7.2): a synthetic model in the A2 format, the size of the standard NAM WaveNet, shared by
every implementation so they all meet the same workload. It holds no recorded amplifier. It is a
`SlimmableContainer` (`sample_rate` 48000, `weights` empty) with one submodel (`max_value` 1.0),
a WaveNet with `head` null, `head_scale` 1.0 and two layer-arrays, each with `condition_size` 1,
`dilations` 1, 2, 4, …, 512 (ten layers), `kernel_sizes` ten 3s, `activation` `"Tanh"`,
`gating_mode` `"none"`, `bottleneck` equal to `channels`, and `layer1x1` and `head1x1` absent:

| array | `input_size` | `channels` | `head` |
|---|---|---|---|
| 0 | 1 | 16 | `{out_channels: 8, kernel_size: 1, bias: false}` |
| 1 | 16 | 8 | `{out_channels: 1, kernel_size: 1, bias: true}` |

That is 13 802 weights (6.5). The last is `head_scale`, 1.0. Weight `i` (from 0) of the others is
drawn from the generator of `synthesis.md` §2 started at `s0`: advance `s` once, then
`w = (2u − 1) · 0.1` with `u = (s >> 11) / 2^53`, written with six significant digits. The file is
that JSON on one line (with `version` `"0.5.4"` on both objects and a descriptive `metadata.name`);
implementations load the file and never regenerate it. On a 82.4069 Hz sine of amplitude 0.5 its
output peaks near 0.1.

## 7. Real-time integration

### 7.1 Building and installing a model

- A model is parsed and built (all memory allocated) on a non-real-time thread: the App thread
  for cached loads, the fetch worker for downloads. Before it is handed over, the builder runs it
  once over 1024 zero samples and then resets it, so every buffer the callback will touch has
  already been written (no page fault in the callback).
- It reaches the audio thread through the audio command channel (`signal-chain.md`), as one
  `SetNamModel` command (7.5) carrying the whole model. The callback receives it with a
  non-blocking receive and installs it by replacing the current model in O(1).
- The callback never frees memory: the replaced model (or the model dropped by a session reset)
  is passed back to a non-real-time thread over a bounded, non-blocking channel and freed there.
  The App does not send another model while a replaced one has not come back; a model waiting
  for that is installed as soon as it has.
- Installing sets `enabled = true` (1.2). For a download, `SetNamModel` is sent only after the
  cache rename (logged with the protocol label `NamModel`, "A download is cached before it is
  loaded").

### 7.2 Per frame in the callback

For each output frame, with the live input pair `(L, R)` (zeros when no input frame is
available, `signal-chain.md`):

1. `dry = L` (route left), `R` (right) or `(L + R)·0.5` (stereo).
2. When a model is loaded it always runs, enabled or not, so its state stays current:
   `m = clamp(model(dry · gain), −1, 1)`.
3. The live input continuing down the chain is `m` when `enabled` and a model is loaded, else
   `dry` (there is no parallel clean signal; `signal-chain.md` continues with the cabinet).

An implementation may run the model over each block at once instead of frame by frame (6.6:
the output stays within the tolerance of section 11). Gain changes and route changes take effect at the next frame. The
model's cost counts against the audio deadline: the bench (`--nam`) and the requirement "No
missed audio deadline" use the bench capture `patches/bench-a2.nam` (6.12) with the sympathetic
strings and the reverb on.

### 7.3 Status and meters

The NAM status shown in the header (`terminal.md`) as `NAM:{word}`:

| Word | When |
|---|---|
| `none` | no model loaded (startup, after a session reset) |
| `on` | a model is loaded and `enabled` |
| `bypass` | a model is loaded and not `enabled` |
| `login` | a TONE3000 fetch is waiting for login |
| `downloading` | a fetch is running |
| `error` | the last fetch or login failed (until the next model change, enable change or fetch) |

The header's `post:` level is the peak of the live input after the cabinet stage
(`signal-chain.md`).

### 7.4 Progress line

While a fetch runs, the status line below the input shows `  ↓ NAM [` + bar + suffix. With
`w = max(4, width − 36)` cells and `pct = min(100, downloaded·100/total)` (integer division)
when the total is known and positive: `filled = ⌊w·pct/100⌋`; the bar is `filled` `=`, then one
`>` when `filled < w`, then spaces to `w` cells. Suffix `] {pct:>3}% {load|cache} {n}`
(`load` when `load_after`), or without a total `] {size} {load|cache} {n}` with `size` = `{b} B`
below 1024, `{b/1024:.0} KiB` below 1 MiB, else `{b/1048576:.1} MiB`.

### 7.5 Audio commands

The NAM kinds of the audio command channel (`commands.md` 1.1, `signal-chain.md` 7). In the
event log a typed command's NAM audio commands are `Phrase` lines with these names as `kind`; the
session scan's are `Resync` lines, and a download's `SetNamModel` is the `NamModel` line (section
8).

| Command | Effect on the audio side | Sent by |
|---|---|---|
| `SetNamModel(model)` | install the built model in O(1) (7.1); `enabled = true` | a load that installs a cached or local capture (1.3), a fetch with `load_after` once its capture is in the cache (2.4 step 5), the session scan (1.4) |
| `ClearNamModel` | remove the model (handed back to be freed, 7.1); `enabled = false` | reserved: no command of this specification sends it (bypass is `SetNamEnabled(false)`; a load's session reset, `ResetSessionState` of `timeline.md` 5.5, removes the model), so it never appears in an event log |
| `SetNamEnabled(b)` | `enabled = b` | `nam on`, `nam off`, the session scan (1.4) |
| `SetNamGain(g)` | `gain = g` (0..100) | `nam gain`, the session scan |
| `SetNamInput(route)` | `route` = left, right or stereo | `nam input`, the session scan |
| `NamLatencyProbe(route)` | report the capture-to-playback time of the next live input frame of `route` (1.3), with a non-blocking send | `nam latency` |

Timeline rows reached in playback change `enabled`, `gain` and `route` directly (1.2,
`timeline.md` 4.4); they send no command.

---

## 8. Event log

The event log is `eventlog.md`; this section says only which branch each NAM interaction takes and
when its lines are written.

**Fetch branch** (`eventlog.md` 4): a `nam` part, typed or given in command mode, alone or inside
`i`/`edit`, that downloads: `nam <URL>` / `nam load <URL>`, `nam import <URL>`, and a `pin` or
`tone3000` whose capture is not cached (except a `tone3000` without a usable token while a login
is already waiting, 4.5 step 1: a Command interaction).

1. `Fetch` once the command has passed its synchronous checks (1.2): `url` = the URL as typed, or
   `tone3000:{id}`; `name` = the sanitized name.
2. One `Phrase` per audio command for the row the command adds or replaces (`AddPhrase`,
   `InsertPhrase` or `ReplacePhrase` with its `entry_id`; `nam import` adds no row).
3. `Download` when the worker starts; for a `tone3000` without a usable token, when the login
   starts (4.2). A fetch whose token refresh fails on the worker (4.5 step 2) has already written
   its `Download` and writes no second one when its login starts.
4. `Model` once the body is complete and has built as a model (2.4 step 3). Every failure before
   that point (login, token refresh, TONE3000 model lookup, cache dir, cache bound, HTTP, transport, `.part`
   write or flush, body read, the 64 MiB bound, a body that does not build) is `DownloadFailed`,
   then `NamFailed`.
5. `CacheWrite` at the rename (2.4 step 4); a failed rename is `CacheFailed`, then `NamFailed`.
6. `Cached`, then with `load_after` `NamModel` (the `SetNamModel` command) and `NamLoaded`;
   without it (`nam import`) `NamCached`.

A failed fetch keeps the row of step 2 (1.2).

**Command branch**: every other `nam` part: a load from the cache or from a local file (its
`Phrase` lines are the row's `AddPhrase` and then `SetNamModel`), `nam import` of a local file,
every state command (`AddPhrase`, then its command of 1.3), every utility command (`nam login`,
`nam search` and `nam latency` end with `Shown` when they start; their later results are messages,
not log lines), a `tone3000` without a usable token while a login is already waiting (its row's
`AddPhrase`, then `Shown`), and every command rejected by its synchronous checks, among them a
fetch refused by the one-fetch rule (`Rejected`, no `Phrase`).

**No lines of their own**: a fetch or login that a session load starts belongs to the load's
Session interaction, which ends at `Loaded`; a fetch started by a `nam pin`/`nam tone3000` of an
LLM edit (`services.md` 3.12) belongs to that Prompt interaction. Neither logs Fetch-branch lines.

No field ever holds a token, code, verifier, credentials content or signed query string; `url` is
logged without query and fragment (`eventlog.md` 2).

---

## 9. Requirements map (feature invariants and negative requirements)

| Feature | Positive invariant | Negative requirement | Control | Negative test |
|---|---|---|---|---|
| Cache writes | every capture written lands at `{cache dir}/{sanitize(n)}.nam` via `.part` + rename | a capture or `.part` written outside the cache dir | `sanitize` on every name at the join (2.2), `.part` + rename (2.3) | C15, C16, C17 |
| Fetch then load | `SetNamModel` (logged `NamModel`) only after the rename | a model installed from bytes not in the cache; junk renamed into the cache | 2.4 steps 3..5 | C19 |
| Offline tests | tests run fully offline | a test that opens a socket, resolves a name or spawns a browser | NET-1..3 | C18 |
| Secrets | tokens stay in the credentials file | a token in a message, log, session, TUI or LLM context | 4.1, 8, 2.4 (no signed query in messages) | C16, C18 |
| Real time | the callback swaps models in O(1) without blocking | a lock, allocation, free or page fault in the callback for NAM | 7.1 | C20 |
| Model loading | valid A1/A2/LSTM files run like the reference | a malformed `.nam` crashing the app | 6.11 | C13, C14 |
| Bounded resources | one capture ≤ 64 MiB, cache ≤ 1 GiB, one fetch at a time | unbounded download, cache growth or concurrent fetches | 2.3, 2.4 | C19, C21 |
| Rejection | a rejected `nam` command changes nothing | a timeline row from a failed command | 1.2 | C22 |

---

## 10. Gaps closed

Upstream (`~/code/maqam`) behavior that this specification fixes, each so that no input can
escape, crash or block, tests stay offline, or the behavior is defined:

1. A `nam tone3000 … as NAME` from a loaded session was joined to the cache dir unsanitized
   (path escape); the row text was saved unsanitized. Every cache name is sanitized at the join
   and rows carry the sanitized name.
2. `sanitize` could return a name starting with `.` (`-.x` → `.x`) and was unbounded; it now
   strips `.`/`-` from both ends to a fixed point and keeps 64 characters.
3. Cache lookups joined the raw value (`nam foo bar` looked for `foo bar.nam`, which `import`
   never writes); lookups now use the sanitized stem.
4. Local imports wrote the cache file directly; every cache write now goes through `.part`.
5. A downloaded HTML error page was renamed into the cache and then failed to load; the bytes
   are now built first and only a valid model is renamed in.
6. After a download, the name was resolved again (a same-named file in the current directory
   would have been loaded instead); the installed model is the downloaded one.
7. The one-fetch rule did not cover TONE3000 fetches, and a session with both a `pin` and a
   `tone3000` row started two fetches whose results raced; one fetch at a time everywhere, and a
   session load fetches only for its last load-type row.
8. A session `nam off` row unloaded the model (so a score that turns NAM off at its end lost its
   model); it now only clears `enabled`, like the typed command.
9. A session `nam <URL>` row never downloaded; it is treated as a pin.
10. `nam on` was a load of a capture named `on`; it is a keyword.
11. A typed load that failed still appended its timeline row; rejected commands add no row.
12. `nam pin`/`nam tone3000` rewrote the loaded `.mq` file on disk (adding a bare legacy line);
    sessions are written only by `save`.
13. `nam search` blocked the UI thread for up to 60 s; it runs on a worker.
14. The OAuth listener waited forever and took the first request (a browser's `/favicon.ico`
    ended the login); it waits at most 300 s and ignores other paths. Failure responses are
    sent to the browser.
15. Download and TONE3000 errors were labeled `LLM HTTP …`; they read `HTTP {code}: …`.
16. The TONE3000 bearer token was sent to whatever host `model_url` named and could appear in
    messages through a signed URL; it is sent only to TONE3000 hosts, and URLs are shown without
    their query.
17. `percent_decode` sliced a string at a byte offset and could panic on `%` before a multi-byte
    character; it works on bytes.
18. Search results could list the same URL twice; duplicates are removed.
19. Downloads, the cache and response bodies were unbounded (registry "Bounds"); 64 MiB, 1 GiB
    and 4 MiB bounds apply.
20. The audio thread freed the replaced model inside the callback; it is freed elsewhere, and a
    new model is pre-touched before handover.
21. nam-rs panics on some malformed files (LSTM `input_size != 1`, array input or conditioning
    widths that do not match, zero post-head kernels; the Zig port found these); they are rejected,
    with size bounds (6.11).
22. Tests could start a TONE3000 login and run `xdg-open` (loading `patches/nama2.mq`); the
    network seam is offline in tests (section 5).
23. The `nam gain` parse error said "0 to 8" while the range is 0..100.
24. `nam latency` never answered without live input; it times out after 2 s.
25. The `downloading` status covered only TONE3000 fetches; it covers every fetch.
26. A bare NAM utility line in a session (`nam ls`) was skipped with a warning; it is a load error
    with its line number, like every other bad line (1.4), and a load has one message rule
    (`timeline.md` 7.5).
27. `nam gain inf` and `nam gain nan` parsed as numbers (and `nan` slipped past the range check as
    `NAM gain NaN out of range`); only plain decimal numbers are gains (1.1).

Not changed, and required: NAM is not resampled; the model keeps running while bypassed; a
timeline load row only enables NAM; typed `nam` commands append a row at the end of the timeline.

---
28. The .nam reading left open: extra keys of an activation object, `gated` beside `gating_mode`,
    a FiLM site written `true`, group checks of inactive convs, the bound on `groups` and
    `input_size`, which models must be mono, how FiLM scratch and a container count toward the
    floats bound, the separator after the dimensions category, invalid UTF-8 and lone surrogates,
    and the text for an unreadable file. Each is now stated in 6.1, 6.2, 6.4 and 6.11.

## 11. Conformance tests

Model tests use the input `X` (16 samples):
`0.5 -0.25 0.75 0.1 -0.6 0.3 0 -0.9 0.2 0.4 -0.1 0.65 -0.35 0.05 0.8 -0.5`.
Unless a test lists its weights, a model's `weights` (and a nested model's own `weights`) are
`W(i) = (2·(i mod 18) − 17) / 40` for i = 0, 1, …, count−1 (−0.425, −0.375, …, 0.425, repeating),
`head_scale` included. Every model has `"version": "0.5.4"`; the top-level shape is
`{"version", "architecture", "config", "weights"}`. Outputs are printed to 9 decimals. C1 to C12
check the reference algorithm (section 6 intro, `README.md`): an implementation that follows 6.6
to 6.9 in f32, in any summation order, with or without fused multiply-add, activations in f32 or
f64, meets each output within 1e-6 absolute, both when the 16 samples are processed one at a time
and as one buffer (tighter than the general 1e-4 of `README.md` because these outputs are of order
1e-4 to 1 and such evaluation stays within 1e-6). An implementation that realizes inference
otherwise replaces C1 to C12 with the NAM comparison criterion of the registry's markdown section
`comparison` and says so in its `Implementation.lean`. C13 onward (formats, rejections, messages,
files, the network) are exact for every implementation.
`A1(…)` abbreviates a layer-array with `"input_size": 1, "condition_size": 1, "gated": false,
"head_bias": false` plus the fields given.

**C1. Minimal WaveNet, hand-checkable.** WaveNet, config
`{"layers":[A1("channels":1,"head_size":1,"kernel_size":1,"dilations":[1],"activation":"ReLU")],"head":null,"head_scale":1.0}`,
weights `[1, 2, 0, 0, 1, 0, 1, 1]` (rechannel 1; conv 2, bias 0; mixer 0; layer1x1 1, bias 0;
head 1; head_scale 1), so `y = relu(2x)`. Expected:
`1 0 1.5 0.2 0 0.6 0 0 0.4 0.8 0 1.3 0 0.1 1.6 0`. Expected rate 48000.

**C2. A1 dilated, head bias.** `{"layers":[A1("channels":2,"head_size":1,"kernel_size":2,"dilations":[1,2],"activation":"Tanh","head_bias":true)],"head":null,"head_scale":1.0}`; 42 weights. Expected:
`0.097398974 0.061252210 0.120894581 0.093166254 0.054788325 0.088213287 0.080550000 0.034007687 0.079226404 0.099583805 0.085039623 0.116735190 0.067886725 0.083975248 0.120433979 0.064833641`.

**C3. A1 gated.** `{"layers":[A1("channels":1,"head_size":1,"kernel_size":2,"dilations":[1],"activation":"Tanh","gated":true)],"head":null,"head_scale":1.0}`; 13 weights. Expected:
`-0.001488348 -0.001159187 -0.001723278 -0.000529081 -0.001961375 -0.002462250 -0.001321481 -0.002256828 -0.002895182 -0.001236259 -0.001225384 -0.001553608 -0.000982103 -0.002249249 -0.001229086 -0.000834131`.

**C4. Two layer-arrays, sample rate.** Config
`{"layers":[A1("channels":2,"head_size":1,"kernel_size":3,"dilations":[1,2],"activation":"Tanh"), A1("input_size":2,"channels":1,"head_size":1,"kernel_size":2,"dilations":[4],"activation":"Tanh","head_bias":true)],"head":null,"head_scale":1.0}`
and top-level `"sample_rate": 44100`; 59 weights; expected rate 44100, receptive field 11. Expected:
`0.093363337 0.077059075 0.097650670 0.084117226 0.060813267 0.087281890 0.076266862 0.056129985 0.086828709 0.088265710 0.076945476 0.097302079 0.070040941 0.078699052 0.097637378 0.063230917`.

**C5. LSTM, one layer.** `"architecture":"LSTM"`, config `{"input_size":1,"hidden_size":2,"num_layers":1}`; 39 weights. Expected:
`-0.451379180 -0.430867791 -0.420955777 -0.416893482 -0.384370774 -0.390304685 -0.389696032 -0.344820082 -0.364789456 -0.383875936 -0.382372081 -0.397061139 -0.384106129 -0.384309858 -0.400133967 -0.381166279`.
After a reset, the same input gives the same output (state restored to `h0, c0`).

**C6. LSTM, two layers.** Config `{"input_size":1,"hidden_size":1,"num_layers":2}`; 30 weights. Expected:
`0.123320065 0.122013159 0.121873625 0.121753469 0.121333234 0.121423215 0.121448465 0.120980866 0.121145003 0.121443510 0.121453315 0.121694982 0.121496961 0.121461965 0.121740445 0.121461980`.

**C7. A2 blended, bottleneck, grouped, head1x1, conv head.** Layer-array
`{"input_size":1,"condition_size":1,"channels":2,"bottleneck":2,"kernel_sizes":[2,3],"dilations":[1,2],"activation":{"type":"LeakyReLU","negative_slope":0.1},"gating_mode":"blended","secondary_activation":null,"head":{"out_channels":1,"kernel_size":2,"bias":true},"head1x1":{"active":true,"out_channels":2,"groups":1},"layer1x1":{"active":true,"groups":2},"groups_input":2,"groups_input_mixin":1}`,
`"head":null,"head_scale":1.0`; 64 weights. Expected:
`0.002375771 0.005760283 0.005883237 0.006572877 0.005543292 0.005230036 0.005750107 0.005037217 0.004650101 0.005744434 0.006029890 0.006113111 0.006104315 0.005376512 0.006284300 0.006281924`.

**C8. FiLM sites.** Layer-array
`{"input_size":1,"condition_size":1,"channels":2,"bottleneck":1,"kernel_size":2,"dilations":[1],"activation":"ReLU","gating_mode":"gated","head_size":1,"head1x1":{"active":true,"out_channels":1},"conv_pre_film":{"shift":true},"activation_pre_film":{"active":true,"shift":false},"activation_post_film":{},"layer1x1_post_film":{},"head1x1_post_film":{"shift":true},"input_mixin_pre_film":false}`;
50 weights (site 6 is active in the weights but not applied, the mode being gated). Expected:
`0.003865696 0.003007313 0.004186317 0.003388724 0.002655942 0.003626574 0.003276841 0.002380102 0.003511167 0.003741836 0.003167033 0.004055512 0.002904056 0.003335257 0.004250109 0.002753327`.

**C9. Post-stack head.** `{"layers":[A1("channels":2,"head_size":2,"kernel_size":2,"dilations":[1],"activation":"Tanh")],"head":{"channels":3,"out_channels":1,"kernel_sizes":[2,1],"activation":"Tanh"},"head_scale":1.0}`; 44 weights. Expected:
`0.119380742 0.119332969 0.118775949 0.118316352 0.120404914 0.120577082 0.119635597 0.121425636 0.121456340 0.119295396 0.119145475 0.118700132 0.119267702 0.120184094 0.118581429 0.119164795`.

**C10. Nested condition_dsp (two channels).** Outer `{"layers":[A1("condition_size":2,"channels":1,"head_size":1,"kernel_size":2,"dilations":[1],"activation":"Tanh")],"head":null,"head_scale":1.0,"condition_dsp":D}`
with 10 outer weights, and `D` a WaveNet with config
`{"layers":[A1("channels":2,"head_size":2,"kernel_size":2,"dilations":[1],"activation":"Tanh")],"head":null,"head_scale":1.0}` and its own 25 weights `W(0..24)`. Expected:
`0.000130699 0.000142625 0.000134430 0.000091652 0.000204727 0.000200045 0.000141753 0.000234674 0.000232864 0.000119853 0.000140257 0.000128284 0.000136507 0.000196497 0.000102307 0.000134249`.
The same `D` as a top-level model is rejected (`unsupported model feature: top-level WaveNet must be mono-output, …`).

**C11. SlimmableContainer runs its last submodel.** `"architecture":"SlimmableContainer"`,
`"weights":[]`, `"sample_rate":48000`, config `{"submodels":[{"max_value":0.5,"model":C1},{"max_value":1.0,"model":C3}]}`
(C1 and C3 complete). Output equals C3's expected output.

**C12. Residual 1×1 inactive.** Layer-array `{"input_size":1,"condition_size":1,"channels":1,"kernel_size":2,"dilations":[1,1],"activation":"Tanh","head_size":1,"layer1x1":{"active":false}}`; 11 weights. Expected:
`-0.000691792 -0.000406283 -0.000815776 -0.000335817 -0.000540508 -0.000914705 -0.000517494 -0.000551789 -0.001023079 -0.000599575 -0.000464742 -0.000746516 -0.000331044 -0.000792028 -0.000699599 -0.000249830`.

**C13. Rejections (category prefix exact).** Starting from C1:
weights cut to 7 → `weight count mismatch: config implies 8 weights, file has 7`;
`"architecture":"ConvNet"` → `unsupported model architecture: "ConvNet"`;
activation `"Swish"` → `unsupported activation function: "Swish"`;
both `kernel_size` and `kernel_sizes` → `failed to parse .nam JSON: `…;
`"dilations":[]` → `failed to parse .nam JSON: `…;
`"dilations":[1,1]` with `"gating_mode":["none","gated"]` → `unsupported model feature: mixed gating modes`;
`version` removed → `failed to parse .nam JSON: `…;
a weight `"a"` → `failed to parse .nam JSON: `…;
LSTM with `"input_size":2` → `unsupported model feature: LSTM input_size != 1`;
a weight `1e40` → `failed to parse .nam JSON: weight out of range`.
In the app: `nam bad` with `bad.nam` the count-mismatch file in the cache shows
`✗ NAM could not load {cache dir}/bad.nam: weight count mismatch: config implies 8 weights, file has 7; use a supported A1/A2 .nam file`
and adds no timeline row.

**C14. Hostile files never crash.** Each of: an empty file, `[]`, `{"weights":{}}`, a config with
`"channels": 100000`, a `condition_dsp` nested 6 deep, 1 000 000 nested `[`, a 65 MiB file:
loading fails with a §6.11 category message; the app keeps running. The nested `[` give
`failed to parse .nam JSON: … nesting too deep` (6.2). C1 with a `metadata` of nested arrays
reaching level 128 (the top-level object is level 1) fails the same way; reaching level 127, it
loads.

**C15. Sanitization.**

| Input | `sanitize` |
|---|---|
| `Mesa Boogie` | `Mesa-Boogie` |
| `../../etc/passwd` | `etcpasswd` |
| `..` | (empty) |
| `  amp  ` | `amp` |
| `.hidden` | `hidden` |
| `-.x` | `x` |
| `a..b` | `a..b` |
| `My Amp (clean) v2` | `My-Amp-clean-v2` |
| `Ünïcødé amp` | `ncd-amp` |
| `a/b\c` | `abc` |
| `tone 3000<TAB>test` | `tone-3000-test` |
| `...---...` | (empty) |
| 70 × `x` | 64 × `x` |

URL-derived names: `https://example.com/caps/Mesa%20IIC.nam?dl=1#x` → `Mesa20IIC`;
`https://h/x/amp.nam/` → `amp`; `https://h/` → `h`; `https://h/a/b.NAM` → `b.NAM`;
`https://h/dl?id=3` → `dl`; `http://h/a/.nam` → (empty: `nam import http://h/a/.nam` shows
`✗ cannot infer a NAM cache name from that URL; run \`nam import URL as name\``).
Path-derived: `./x/Amp One.nam` → `Amp-One`; `./x/....nam` → `model`.

**C16. Session rows and the escape counterexample.** With an empty temporary cache, offline
seam, a credentials file whose `expires_at` is far in the future, load a V3 file whose rows are
`N|0|nam tone3000 41179 as ../../evil`, `N|1|nam gain 0.5`, `N|2|nam input right`. Afterwards no
file has been created anywhere (the fetch fails at the TONE3000 API call, before any `.part`);
the target it would use is `{cache dir}/evil.nam`; the message is
`✗ request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again`;
the token text appears in no message; the state is gain 0.5, route right, `enabled = true`, no
model. `save` writes `N|0|nam tone3000 41179 as evil`, `N|1|nam gain 0.5`,
`N|2|nam input right`.

**C17. Pin and cache path.** Typed `nam pin https://x.test/a.nam as ../up` (offline): the fetch
targets `{cache dir}/up.nam.part`; the row is `nam pin https://x.test/a.nam as up`; the message
ends in `request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again; check the URL, network connection, or download the .nam file manually and run \`nam import FILENAME.nam as up\``.
With `{cache dir}/up.nam` holding C1, the same command installs C1 without any network attempt
(the offline seam's attempt count stays 0) and shows
`NAM input amp loaded ← {cache dir}/up.nam (48000 Hz model; set your audio device to that rate if it sounds wrong)`.

**C18. Tests do not reach out.** With the offline seam, an empty cache and no credentials file,
load `patches/nama2.mq`: the session loads (timeline rows N 13, 14, 15 present), a login is
attempted through the seam and fails with `✗ TONE3000 login failed: network disabled (MAQAM_OFFLINE)`,
NAM status `error`, gain 0.5, route right; the seam records the attempts and no process is
spawned, no socket bound and no name resolved. `nam login` and `nam search Fender clean` likewise fail
through the seam (search message starts ``✗ NAM search failed for `Fender clean`: network disabled (MAQAM_OFFLINE)``).

**C19. Fetch with a fake transport.** An injected test transport serving
`https://x.test/c1.nam` with C1's bytes in three chunks and `Content-Length`: `nam import https://x.test/c1.nam`
reports progress 3 times, leaves exactly `{cache dir}/c1.nam` (no `.part`), shows
`NAM capture downloaded: c1`, installs nothing. Serving `<html>not found</html>` with status 200
for `nam https://x.test/bad.nam`: message `✗ NAM could not load https://x.test/bad.nam: failed to parse .nam JSON: …`,
no `bad.nam` and no `bad.nam.part` in the cache. Serving status 404 with body
`{"error":{"message":"no such file"}}`: the message contains `HTTP 404: no such file`. A redirect
from `https://www.tone3000.com/…` to `https://cdn.test/…` carries no `Authorization` header on the
second request. A body of 64 MiB + 1 byte fails with the 64 MiB message and leaves no `.part`.

**C20. Callback does not free.** Install C2, then install C4 while the audio callback runs under
an allocation tracker: no allocation or free happens on the audio thread; C2 is freed on another
thread; the first output after the swap is C4's output for a fresh state.

**C21. One fetch at a time.** With a test transport that holds a download open, a second
`nam pin https://x.test/b.nam as b` and a `nam tone3000 5 as t` are rejected with
`✗ NAM download already running; wait for it to finish, then run the command again` and add no
timeline rows.

**C22. Typed commands and rows.** On an empty timeline: `nam gain 2.25` → message
`NAM input gain 2.25`, row `nam gain 2.25`; `nam gain 101` → `NAM gain 101 out of range 0..100; use nam gain <0..100>`,
no row; `nam gain x` → `bad NAM gain 'x'; type a number from 0 to 100`; `nam input L` →
`NAM input → left`, row `nam input left`; `nam off` → `NAM input amp off`, row `nam off`;
`nam nothere` (not cached) → the not-found message of 2.5 with `{n} = nothere`, no row;
`i 0 nam ls` → `✗ this NAM utility command cannot be scheduled`; `nam` → the usage message;
`nam tone3000 12 as` → `usage: nam tone3000 <tone-id> as <name>`; `nam tone3000 x as y` →
`TONE3000 tone ID must be a number`; `nam pin ftp://a as b` →
`nam pin requires a direct http(s) model URL`; `nam import missing.nam as m` (no such file) →
`✗ NAM model file not found: missing.nam; run \`nam import URL as name\` to download into ./.nam, or \`nam import FILENAME.nam as name\` for a real local file`;
`nam gain inf` and `nam gain nan` → `bad NAM gain 'inf'; type a number from 0 to 100` (resp. `'nan'`),
no row; `nam gain 1e40` → `NAM gain inf out of range 0..100; use nam gain <0..100>`; `nam3 off` →
`NAM input amp off`, row `nam off` (the leading letters are `nam`); `nam on` with no model →
`NAM input amp on (no model loaded; run \`nam <name>\`)`, row `nam on`, and the audio side
receives `AddPhrase` then `SetNamEnabled(true)`.

**C23. Session NAM order.** With C1 cached as `a` and C3 as `b`: loading rows `nam a`, `nam b`,
`nam off` installs `b` only (C3's output on `X`), leaves `enabled = false` and status `bypass`;
playing from the first row sets `enabled = true` at row 0 without switching the model.

**C24. TONE3000 parsing.** `terms("heavy distorted guitar tone")` = `distorted guitar`;
`terms("Mesa clean")` = `clean`; `terms("JCM800")` = `JCM800`. A search answer
`{"data":[{"id":41179,"title":"  Marshall JCM800 2203x (Lead!) "},{"id":"7"},{"id":9,"title":"!!!"},{"id":10}]}`
gives, in order: id 41179, title `Marshall JCM800 2203x (Lead!)`, name
`marshall_jcm800_2203x_lead`; id 9, title `!!!`, name `tone_9`; id 10, title `TONE3000 tone`, name
`tone3000_tone`; the `"7"` entry is skipped. A models answer without `data[0].model_url` for
tone 5 fails with `TONE3000 tone 5 has no downloadable A2 NAM model`.

**C25. HTML extraction.** From
`<a href="//duckduckgo.com/l/?kh=-1&amp;uddg=https%3A%2F%2Ftonehunt.org%2Fm%2F1">Tone<b>Hunt</b> &amp; NAM</a><a href="https://example.com/x">Cooking</a><a href="https://a.test/amp.nam">Amp</a>`,
step 3 gives exactly two results: (1) title `ToneHunt & NAM`, URL
`https://tonehunt.org/m/1`; (2) title `Amp`, URL `https://a.test/amp.nam` (the cooking link is
filtered out). From a page `https://p.test/dir/page` containing `href="/files/My%20Amp.nam"` and
`href="//cdn.test/b.NAM"` and `href="rel.nam"`, the direct links are
`https://p.test/files/My%20Amp.nam` (title `My Amp.nam`) and `https://cdn.test/b.NAM`
(title `b.NAM`); `rel.nam` is skipped. `percent_decode("%E2%82%AC+%zz%é")` = `€ %zz%é`.

**C26. PKCE values.** For verifier `dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk` the challenge
is `E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM` (RFC 7636 appendix B). A generated verifier is
86 characters and a state 43, both from `[A-Za-z0-9_-]`. The authorization URL's parameters
appear in the order `client_id, redirect_uri, response_type, code_challenge,
code_challenge_method, state`. A callback request to `/favicon.ico` is answered 404 and the
login keeps waiting; a callback with a wrong `state` ends it with
`✗ TONE3000 login failed: OAuth state did not match`.

**C27. Session NAM lines and the load message.** A V3 file holding `MAQAM_SESSION_V3` and the bare
line `nam ls` fails to load with
`✗ load failed: line 2: NAM lines in .mq files can load, bypass, or set gain only; run import/search/list interactively`
and changes nothing. With C1 cached as `a`, rows `N|0|nam a`, `N|1|nam gain 0.5` load with the
message `loaded session ← {path}` (a cached install adds no detail), and after the session reset
the audio side receives `SetNamModel` then `SetNamGain(0.5)` (two `Resync` lines among the
load's). With C13's count-mismatch file cached as `bad`, the row `N|0|nam bad` gives
`✗ loaded session ← {path}; NAM could not load {cache dir}/bad.nam: weight count mismatch: config implies 8 weights, file has 7; use a supported A1/A2 .nam file`,
the rows are loaded and the event log still ends the interaction with `Loaded`. With an empty cache,
the row `N|0|nam nothere` gives
`loaded session ← {path}; This score needs a NAM model for “nothere”. What amp or tone should it use?`.
