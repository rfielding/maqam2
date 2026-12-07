# The timeline (timeline.md): rows (1), the audio commands (commands.md 1.1), command heads
# (commands.md 3), the start settings (5.1), session files (7: V3 read and write, V2, V1) and one
# cycle (6). The App that executes commands is in app.mojo (re-exported here for older callers).

from num import (
    tokens, trim, trim_end, lower, nbytes, byte_at, substr, is_digit, is_alpha, all_digits,
    alpha_prefix_len, parse_uint, parse_int, parse_f64, parse_f32, short64, short32, fixed,
    round_half_away, find_byte, contains_byte, join, is_ws_cp,
)
from tuning import (
    Registry, Bar, Spec, ParsedPhrase, parse_phrase, build_bar, resolve_rhythms, parse_create,
    STARTUP_BASE, Jins,
)
from std.memory import ArcPointer
from std.collections import Optional
from nam import NamModel
from settings import (
    Change, parse_change, apply_change64, VcfBank, VcfChange, parse_vcf, apply_vcf, vcf_source,
    describe_vcf, FxSettings, FxChange, parse_fx, apply_fx, fx_source, describe_fx, SymChange,
    parse_sym, sym_plain_source, sym_message, sym_source, NamCmd, parse_nam, target_index,
    target_name, SYM_DRIVE, CH_TICK, CH_ADD, NAM_GAIN, NAM_INPUT, NAM_ON, NAM_OFF, wave_index,
    CAB_VINTAGE, CAB_MODERN, CAB_OPEN,
)

comptime K_PHRASE = 0
comptime K_JUMP = 1
comptime K_BPM = 2
comptime K_SUS = 3
comptime K_VCF = 4
comptime K_FX = 5
comptime K_VOL = 6
comptime K_DRY = 7
comptime K_NAM = 8
comptime K_SYM = 9
comptime K_STOP = 10

comptime MAX_ROWS = 4096
comptime MAX_ID: Int = 4294967295


def kind_letter(k: Int) -> String:
    var l: List[String] = ["P", "J", "B", "S", "V", "F", "L", "D", "N", "Y", "T"]
    return l[k]


struct Row(Copyable, Movable):
    var kind: Int
    var id: Int
    var src: String
    var repeat: Int
    var bar: Bar
    var target: Int
    var fail: Int          # -1: none
    var times: Int
    var num: Float64       # bpm or sustain
    var vcf: VcfChange
    var fx: FxChange
    var vol_bus: Int       # -1 master, else 0..5
    var vol: Float32
    var dry: Float32
    var nam: NamCmd
    var sym: SymChange
    var audition: Bool     # the audition row (commands.md 8.24): never evolves, not in the timeline

    def __init__(out self, kind: Int, id: Int, src: String):
        self.kind = kind
        self.id = id
        self.src = src
        self.repeat = 1
        self.bar = Bar()
        self.target = 0
        self.fail = -1
        self.times = 0
        self.num = 0.0
        self.vcf = VcfChange()
        self.fx = FxChange()
        self.vol_bus = -1
        self.vol = 1.0
        self.dry = 0.0
        self.nam = NamCmd()
        self.sym = SymChange()
        self.audition = False

    def is_control(self) -> Bool:
        return self.kind != K_PHRASE and self.kind != K_JUMP


# ---------------------------------------------------------------- audio commands (commands.md 1.1)

comptime A_ADD_PHRASE = 0
comptime A_SET_BPM = 1
comptime A_SET_SUSTAIN = 2
comptime A_SET_VCF = 3
comptime A_SET_FX = 4
comptime A_SET_SYMPATHETICS = 5
comptime A_SET_SYM_DECAY = 6
comptime A_SET_SYM_GAIN = 7
comptime A_SET_SYMPATHETIC = 8
comptime A_SET_NAM_ENABLED = 9
comptime A_SET_NAM_GAIN = 10
comptime A_SET_NAM_INPUT = 11
comptime A_CLEAR = 12
comptime A_INSERT_PHRASE = 13      # i = position, row
comptime A_REPLACE_PHRASE = 14     # row (matched by id)
comptime A_REMOVE_PHRASE = 15      # i = id
comptime A_ROTATE = 16
comptime A_MOVE_PHRASE = 17        # i = id, b = down
comptime A_SET_VCF_BANK = 18       # bank
comptime A_SET_FX_SETTINGS = 19    # fxs
comptime A_SET_VOL = 20            # f
comptime A_SET_BUS_VOL = 21        # i = bus (0..5: all mic bass kanun drums sym), f
comptime A_SET_DRY = 22            # f (percent)
comptime A_SET_PAUSED = 23         # b
comptime A_SET_CUR_PHRASE = 24     # i = position
comptime A_QUEUE_NEXT_PHRASE = 25  # i = id
comptime A_RESET_SESSION_STATE = 26
comptime A_SET_NAM_MODEL = 27      # model
comptime A_CLEAR_NAM_MODEL = 28
comptime A_NAM_LATENCY_PROBE = 29  # i = route


def audio_cmd_name(k: Int) -> String:
    """The kind's name (commands.md 1.1), the `kind` field of the event log's Phrase line."""
    var names: List[String] = [
        "AddPhrase", "SetBpm", "SetSustain", "SetVcf", "SetFx", "SetSympathetics",
        "SetSympatheticDecay", "SetSympatheticGain", "SetSympathetic", "SetNamEnabled", "SetNamGain",
        "SetNamInput", "Clear", "InsertPhrase", "ReplacePhrase", "RemovePhrase", "Rotate",
        "MovePhrase", "SetVcfBank", "SetFxSettings", "SetVol", "SetBusVol", "SetDry", "SetPaused",
        "SetCurPhrase", "QueueNextPhrase", "ResetSessionState", "SetNamModel", "ClearNamModel",
        "NamLatencyProbe",
    ]
    return names[k]


struct ModelBox(Movable):
    """A built NAM model on its way to the audio side (SetNamModel): the receiver pops it."""
    var models: List[NamModel]

    def __init__(out self):
        self.models = List[NamModel]()

    def __init__(out self, var m: NamModel):
        self.models = List[NamModel]()
        self.models.append(m^)


struct AudioCmd(Copyable, Movable):
    var kind: Int
    var row: Row
    var f: Float64
    var i: Int
    var b: Bool
    var bank: VcfBank
    var fxs: FxSettings
    var model: Optional[ArcPointer[ModelBox]]
    var entry: Int         # the event log's entry_id: the row added, changed or removed; -1 none

    def __init__(out self, kind: Int):
        self.kind = kind
        self.row = Row(K_STOP, 0, "")
        self.f = 0.0
        self.i = 0
        self.b = False
        self.bank = VcfBank()
        self.fxs = FxSettings()
        self.model = None
        self.entry = -1

    def name(self) -> String:
        return audio_cmd_name(self.kind)


# ---------------------------------------------------------------- command heads (commands.md 3)

comptime H_LLM = 0
comptime H_KEYWORD = 1
comptime H_RECORD = 2
comptime H_SYM = 3
comptime H_Z = 4
comptime H_J = 5
comptime H_EDIT = 6
comptime H_UPDOWN = 7
comptime H_I = 8
comptime H_BPM = 9
comptime H_TUNETO = 10
comptime H_SUS = 11
comptime H_VCF = 12
comptime H_FX = 13
comptime H_NAM = 14
comptime H_VOL = 15
comptime H_DRY = 16
comptime H_X = 17
comptime H_LS = 18
comptime H_AUDITION = 19
comptime H_CREATE = 20
comptime H_DELETE = 21
comptime H_SAVELOAD = 22
comptime H_PHRASE = 23
comptime H_CLEAR = 24
comptime H_STOP = 25


def command_head(part: String) -> Int:
    """Which step of commands.md 3 decides a trimmed, non-empty part."""
    var colon = find_byte(part, 58)
    if colon >= 0:
        var head = lower(trim(substr(part, 0, colon)))
        if head == "chatgpt" or head == "gpt" or head == "openai" or head == "claude" or head == "anthropic":
            return H_LLM
    if part == "clear":
        return H_CLEAR
    if part == "stop":
        return H_STOP
    if part == "q" or part == "quit" or part == "?" or part == "help" or part == "rot" or part == "start" or part == "pause" or part == "m":
        return H_KEYWORD
    var t = tokens(part)
    var t0 = t[0]
    var l0 = lower(t0)
    if nbytes(l0) > 0 and byte_at(l0, 0) == 109 and not (nbytes(l0) >= 2 and byte_at(l0, 1) == 97):
        return H_RECORD
    var na = alpha_prefix_len(t0)
    var al = lower(substr(t0, 0, na))
    var digits_empty = na == nbytes(t0)
    if al == "sym" or al == "sympathetics" or al == "tanbura" or al == "tambura":
        return H_SYM
    if al == "z":
        return H_Z
    if al == "j":
        return H_J
    if al == "edit":
        return H_EDIT
    if al == "up" or al == "down":
        return H_UPDOWN
    if al == "i":
        return H_I
    if al == "bpm":
        return H_BPM
    if al == "tuneto":
        return H_TUNETO
    if (al == "s" or al == "sus") and digits_empty:
        return H_SUS
    if digits_empty and (al == "vcf" or al == "filter" or al == "filt" or al == "cut" or al == "cutoff" or al == "res" or al == "q" or al == "drive" or al == "drv"):
        return H_VCF
    if digits_empty and (al == "fx" or al == "flanger" or al == "flange" or al == "chorus" or al == "choir" or al == "reverb" or al == "rev" or al == "delay" or al == "pingpong" or al == "cab" or al == "cabinet"):
        return H_FX
    if al == "nam":
        return H_NAM
    if al == "vol":
        return H_VOL
    if al == "dry":
        return H_DRY
    if al == "x":
        return H_X
    if part == "ls":
        return H_LS
    if al == "audition":
        return H_AUDITION
    if al == "create":
        return H_CREATE
    if al == "delete":
        return H_DELETE
    if al == "save" or al == "load":
        return H_SAVELOAD
    return H_PHRASE


# ---------------------------------------------------------------- vol and dry values

struct VolValue(Copyable, Movable):
    var bus: Int
    var v: Float32

    def __init__(out self):
        self.bus = -1
        self.v = 1.0


def parse_vol(part: String, mut err: String) -> VolValue:
    """commands.md 8.17 values and rejections."""
    var r = VolValue()
    err = String()
    var t = tokens(part)
    var na = alpha_prefix_len(t[0])
    var digits = substr(t[0], na, nbytes(t[0]))
    if len(t) == 3:
        var b = target_index(t[1])
        if b < 0:
            err = "unknown volume target '" + t[1] + "'; use all, mic, bass, kanun, drums, or sym"
            return r^
        var ok = False
        var v = parse_f32(t[2], ok)
        if not ok:
            err = "bad volume '" + t[2] + "'"
            return r^
        if not (v >= 0.0 and v <= 2.0):
            err = "vol " + target_name(b) + " " + short32(v) + " out of range 0–2"
            return r^
        r.bus = b
        r.v = v
        return r^
    var v: Float32 = 1.0
    if nbytes(digits) > 0:
        var ok = False
        v = parse_f32(digits, ok)
        if not ok:
            v = 1.0
    elif len(t) == 1:
        v = 1.0
    elif len(t) == 2:
        var ok = False
        v = parse_f32(t[1], ok)
        if not ok:
            err = "bad volume '" + t[1] + "'"
            return r^
    else:
        err = String("usage: vol <0..2> | vol <all|mic|bass|kanun|drums|sym> <0..2>")
        return r^
    if not (v >= 0.0 and v <= 2.0):
        err = "vol " + short32(v) + " out of range 0–2"
        return r^
    r.v = v
    return r^


def parse_dry(part: String, mut err: String) -> Float32:
    """commands.md 8.18."""
    err = String()
    var t = tokens(part)
    if len(t) < 2:
        err = String("usage: dry <0..100>")
        return 0.0
    var s = t[1]
    var n = nbytes(s)
    while n > 0 and byte_at(s, n - 1) == 37:
        n -= 1
    var ok = False
    var p = parse_f32(substr(s, 0, n), ok)
    if not ok:
        err = "bad dry percentage '" + t[1] + "'"
        return 0.0
    if not (p >= 0.0 and p <= 100.0):
        err = "dry " + short32(p) + " out of range 0–100"
        return 0.0
    return p


# ---------------------------------------------------------------- jumps (commands.md 8.9)

struct JumpParse(Copyable, Movable):
    var to: String       # INT text or "start"
    var has_else: Bool
    var fail: Int64
    var times: Int

    def __init__(out self):
        self.to = String()
        self.has_else = False
        self.fail = 0
        self.times = 1


def parse_jump(part: String, mut err: String) -> JumpParse:
    var j = JumpParse()
    err = String()
    var t = tokens(part)
    var digits = substr(t[0], 1, nbytes(t[0]))
    var b = 1
    if nbytes(digits) > 0:
        j.to = digits
    else:
        if len(t) < 2:
            err = String("usage: j <pos> [times]")
            return j^
        j.to = t[1]
        b = 2
    var ok = False
    _ = parse_int(j.to, ok)
    if not ok and lower(j.to) != "start":
        err = String("usage: j <pos> [times]")
        return j^
    var ti = b
    if b < len(t) and lower(t[b]) == "else":
        if b + 1 >= len(t):
            err = String("usage: j <success> else <fail> [times]")
            return j^
        var o2 = False
        j.fail = parse_int(t[b + 1], o2)
        if not o2:
            err = String("bad jump failure address")
            return j^
        j.has_else = True
        ti = b + 2
    if ti < len(t):
        var w = lower(t[ti])
        if w == "always" or w == "forever" or w == "∞":
            j.times = 0
        else:
            var o3 = False
            var n = parse_uint(t[ti], o3)
            if not o3:
                err = String("jump times must be a number or `always`")
                return j^
            if n > 10000:
                err = "jump times " + String(n) + " is too many; use at most 10000, or always"
                return j^
            j.times = Int(n)
    return j^


def jump_source(to: Int, has_fail: Bool, fail: Int, times: Int) -> String:
    if times == 0:
        return "j " + String(to) + " always"
    if has_fail:
        return "j " + String(to) + " else " + String(fail) + " " + String(times)
    return "j " + String(to) + " " + String(times)


# ---------------------------------------------------------------- session record splitting (7.4)

def split_record(line: String) -> List[String]:
    """Split at every | not escaped by \\, unescaping \\n, \\| and \\\\."""
    var out = List[String]()
    var cur = List[UInt8]()
    var b = line.as_bytes()
    var i = 0
    var n = len(b)
    while i < n:
        var c = b[i]
        if c == 92 and i + 1 < n:
            var d = b[i + 1]
            if d == 110:
                cur.append(10)
                i += 2
                continue
            if d == 124:
                cur.append(124)
                i += 2
                continue
            if d == 92:
                cur.append(92)
                i += 2
                continue
            cur.append(c)
            i += 1
            continue
        if c == 124:
            out.append(_bytes_str(cur))
            cur.clear()
            i += 1
            continue
        cur.append(c)
        i += 1
    out.append(_bytes_str(cur))
    return out^


def _bytes_str(b: List[UInt8]) -> String:
    try:
        return String(from_utf8=Span(b))
    except:
        return String()


def escape_src(s: String) -> String:
    var out = List[UInt8]()
    for c in s.as_bytes():
        if c == 92:
            out.append(92)
            out.append(92)
        elif c == 124:
            out.append(92)
            out.append(124)
        elif c == 10:
            out.append(92)
            out.append(110)
        else:
            out.append(c)
    return _bytes_str(out)


def parse_id_field(s: String, mut ok: Bool) -> Int:
    """An integer 0..4294967295 with optional +."""
    var v = parse_uint(trim(s), ok)
    if not ok or v > UInt64(MAX_ID):
        ok = False
        return 0
    return Int(v)


# ---------------------------------------------------------------- start settings (5.1)

struct StartSettings(Copyable, Movable):
    var bpm: Float64
    var sus: Float64
    var bank: VcfBank
    var fx: FxSettings

    def __init__(out self):
        self.bpm = 120.0
        self.sus = 1.25
        self.bank = VcfBank()
        self.fx = FxSettings()


def start_settings(rows: List[Row]) -> StartSettings:
    var s = StartSettings()
    for r in rows:
        if r.kind == K_PHRASE:
            break
        var err = String()
        if r.kind == K_BPM:
            s.bpm = r.num
        elif r.kind == K_SUS:
            s.sus = r.num
        elif r.kind == K_VCF:
            var b = s.bank.copy()
            if apply_vcf(b, r.vcf, err) >= 0:
                s.bank = b^
        elif r.kind == K_FX:
            _ = apply_fx(s.fx, r.fx, err)
    return s^


# ---------------------------------------------------------------- one cycle (6)

@fieldwise_init
struct CycleWalk(Copyable, Movable):
    """6.1, 6.2: one cycle's walk: Lc and how the walk spent its steps."""
    var frames: Int      # Lc
    var steps: Int
    var visits: Int      # phrase-row visits
    var controls: Int    # control-row steps (bpm, s, vcf, fx, vol, nam, ...)
    var jumps: Int       # jump-row steps


def cycle_frames(rows: List[Row], sr: Float64) -> Int:
    """6.2: Lc, the frames live playback takes for the walk's steps of one cycle."""
    return cycle_walk(rows, sr).frames


def cycle_walk(rows: List[Row], sr: Float64) -> CycleWalk:
    """6.1, 6.2: the walk of one cycle with its Lc."""
    var n = len(rows)
    if n == 0:
        return CycleWalk(0, 0, 0, 0, 0)
    var st = start_settings(rows)
    var bpm = st.bpm
    var counters = List[Int](length=n, fill=0)
    var p = 0
    var visits = 0
    var steps = 0
    var total = 0
    var run = 0
    var controls = 0
    var jumps = 0
    while p < n and visits < 512 * n + 1 and steps < 10000000:
        steps += 1
        ref r = rows[p]
        if r.kind == K_JUMP:
            run += 1
            jumps += 1
            if r.times == 0:
                p = _index_of(rows, r.target, 0)
            else:
                var c = counters[p] + 1
                if c < r.times:
                    counters[p] = c
                    p = _index_of(rows, r.target, 0)
                else:
                    counters[p] = 0
                    var fi = _index_of(rows, r.fail, -1) if r.fail >= 0 else -1
                    p = fi if fi >= 0 else p + 1
            continue
        if r.kind == K_STOP:
            run = 0
            break
        total += run // (n + 1)
        run = 0
        if r.kind == K_PHRASE:
            var d = sr * 60.0 / (2.0 * bpm)
            var l = Int(round_half_away(d * Float64(r.bar.total)))
            total += r.repeat * max(l, 1)
            visits += 1
        else:
            if r.kind == K_BPM:
                bpm = r.num
            total += 1
            controls += 1
        p += 1
    return CycleWalk(total, steps, visits, controls, jumps)


def _index_of(rows: List[Row], id: Int, dflt: Int) -> Int:
    for i in range(len(rows)):
        if rows[i].id == id:
            return i
    return dflt


# ---------------------------------------------------------------- session files (7)

struct Loader:
    """Reads a session into a fresh state; nothing of the App changes unless it succeeds."""
    var rows: List[Row]
    var reg: Registry
    var rhythm: List[Int]
    var bpm: Float64
    var sus: Float64
    var bank: VcfBank
    var fx: FxSettings
    var base: Float64
    var reserved: List[Int]
    var taken: List[Int]
    var legacy: Int
    var err: String

    def __init__(out self, base: Float64, bpm: Float64, sus: Float64, var bank: VcfBank, var fx: FxSettings):
        self.rows = List[Row]()
        self.reg = Registry()
        self.rhythm = [3, 3, 2]
        self.bpm = bpm
        self.sus = sus
        self.bank = bank^
        self.fx = fx^
        self.base = base
        self.reserved = List[Int]()
        self.taken = List[Int]()
        self.legacy = 0
        self.err = String()

    def has(self, l: List[Int], v: Int) -> Bool:
        for x in l:
            if x == v:
                return True
        return False

    def next_legacy(mut self) -> Int:
        var v = self.legacy
        while self.has(self.reserved, v) or self.has(self.taken, v):
            v += 1
        self.legacy = v
        self.taken.append(v)
        return v

    def add(mut self, var row: Row, line_no: Int) -> Bool:
        if len(self.rows) >= MAX_ROWS:
            self.err = "line " + String(line_no) + ": the timeline holds at most 4096 entries"
            return False
        self.rows.append(row^)
        return True

    def fail(mut self, line_no: Int, msg: String) -> Bool:
        self.err = "line " + String(line_no) + ": " + msg
        return False

    def phrase_row(mut self, src: String, id: Int, repeat_override: Int, line_no: Int, mut ok: Bool) -> Row:
        """Parse src as a phrase (peak 4); repeat_override < 0 keeps the phrase's own repeat."""
        ok = False
        var row = Row(K_PHRASE, id, src)
        if command_head(trim(src)) != H_PHRASE or nbytes(trim(src)) == 0:
            _ = self.fail(line_no, "expected phrase command")
            return row^
        var err = String()
        var pp = parse_phrase(src, self.reg, err)
        if nbytes(err) > 0:
            _ = self.fail(line_no, err)
            return row^
        var specs = pp.specs.copy()
        var rh = resolve_rhythms(specs, self.rhythm)
        row.repeat = pp.repeat if repeat_override < 0 else repeat_override
        row.bar = build_bar(self.base, specs, rh, 4)
        self.rhythm = rh^
        ok = True
        return row^

    def control_line(mut self, line: String, id: Int, line_no: Int, v1: Bool, mut ok: Bool) -> Row:
        """A plain control line (bpm, s, vcf, fx, sym) as a row with canonical source."""
        ok = False
        var h = command_head(line)
        var err = String()
        var row = Row(K_STOP, id, "")
        if h == H_BPM or h == H_SUS:
            var t = tokens(line)
            var usage = String("usage: bpm <tempo|*k|/k|+n|-n>") if h == H_BPM else String("usage: s <secs|*k|/k|+n|-n>")
            if len(t) < 2:
                _ = self.fail(line_no, usage)
                return row^
            var o = False
            var ch = parse_change(t[1], o)
            if not o:
                _ = self.fail(line_no, usage)
                return row^
            var v = apply_change64(ch, self.bpm if h == H_BPM else self.sus, err)
            if nbytes(err) > 0:
                _ = self.fail(line_no, err)
                return row^
            if h == H_BPM:
                if not (v >= 20.0 and v <= 400.0):
                    _ = self.fail(line_no, "bpm " + short64(v) + " out of range")
                    return row^
                self.bpm = v
                row = Row(K_BPM, id, "bpm " + short64(v))
            else:
                if not (v >= 0.05 and v <= 10.0):
                    _ = self.fail(line_no, "sustain " + short64(v) + "s out of range")
                    return row^
                self.sus = v
                row = Row(K_SUS, id, "s " + short64(v))
            row.num = v
            ok = True
            return row^
        if h == H_VCF:
            var ch = parse_vcf(tokens(line), err)
            if nbytes(err) > 0:
                _ = self.fail(line_no, err)
                return row^
            if apply_vcf(self.bank, ch, err) < 0:
                _ = self.fail(line_no, err)
                return row^
            row = Row(K_VCF, id, vcf_source(ch))
            row.vcf = ch^
            ok = True
            return row^
        if h == H_FX:
            var ch = parse_fx(tokens(line), err)
            if nbytes(err) > 0:
                _ = self.fail(line_no, err)
                return row^
            if not apply_fx(self.fx, ch, err):
                _ = self.fail(line_no, err)
                return row^
            row = Row(K_FX, id, fx_source(ch))
            row.fx = ch^
            ok = True
            return row^
        if h == H_SYM and not v1:
            var ch = parse_sym(tokens(line), err)
            if nbytes(err) > 0:
                _ = self.fail(line_no, err)
                return row^
            row = Row(K_SYM, id, sym_plain_source(ch))
            row.sym = ch^
            ok = True
            return row^
        _ = self.fail(line_no, "expected control line")
        return row^


def _is_plain_control(line: String) -> Bool:
    """commands.md 13."""
    if line.startswith("bpm ") or line.startswith("s ") or line.startswith("sus "):
        return True
    var t = tokens(line)
    if len(t) == 0:
        return False
    var w = lower(t[0])
    if (w == "vcf" or w == "filter" or w == "filt" or w == "cut" or w == "cutoff" or w == "res" or w == "q" or w == "drive" or w == "drv"
        or w == "fx" or w == "flanger" or w == "flange" or w == "chorus" or w == "choir" or w == "reverb" or w == "rev"
        or w == "delay" or w == "pingpong" or w == "cab" or w == "cabinet" or w == "sym"):
        return True
    return False


struct LoadResult(Movable):
    var ok: Bool
    var err: String
    var rows: List[Row]
    var reg: Registry
    var rhythm: List[Int]
    var bpm: Float64
    var sus: Float64
    var bank: VcfBank
    var fx: FxSettings

    def __init__(out self):
        self.ok = False
        self.err = String()
        self.rows = List[Row]()
        self.reg = Registry()
        self.rhythm = [3, 3, 2]
        self.bpm = 120.0
        self.sus = 1.25
        self.bank = VcfBank()
        self.fx = FxSettings()


def _strip_cr(s: String) -> String:
    var n = nbytes(s)
    if n > 0 and byte_at(s, n - 1) == 13:
        return substr(s, 0, n - 1)
    return s


def load_session_text(data: List[UInt8], app_bpm: Float64, app_sus: Float64, app_bank: VcfBank, app_fx: FxSettings, base: Float64) -> LoadResult:
    """timeline.md 7.3-7.7; err is the reason after `load failed: `."""
    var res = LoadResult()
    var text: String
    try:
        text = String(from_utf8=Span(data))
    except:
        res.err = String("stream did not contain valid UTF-8")
        return res^
    var lines = List[String]()
    if len(data) > 0:
        for l in text.split("\n"):
            lines.append(_strip_cr(String(l)))
        if len(data) > 0 and data[len(data) - 1] == 10:
            _ = lines.pop()
    if len(lines) == 0:
        res.err = String("empty file")
        return res^
    var header = trim(lines[0])
    var version = 0
    if header == "MAQAM_SESSION_V3":
        version = 3
    elif header == "MAQAM_SESSION_V2":
        version = 2
    elif header == "MAQAM_SESSION_V1":
        version = 1
    else:
        res.err = String("bad header (expected MAQAM_SESSION_V3, MAQAM_SESSION_V2, or MAQAM_SESSION_V1)")
        return res^
    var ld: Loader
    if version == 1:
        ld = Loader(base, app_bpm, app_sus, app_bank.copy(), app_fx.copy())
    else:
        ld = Loader(base, 120.0, 1.25, VcfBank(), FxSettings())
    var ok = True
    if version == 3:
        ok = _read_v3(ld, lines)
    elif version == 2:
        ok = _read_v2(ld, lines)
    else:
        ok = _read_v1(ld, lines)
    if not ok:
        res.err = ld.err
        return res^
    res.ok = True
    res.rows = ld.rows.copy()
    res.reg = ld.reg.copy()
    res.rhythm = ld.rhythm.copy()
    # App bpm and sustain: the last tempo and sustain the file set; vcf and fx every row applied
    res.bpm = app_bpm if version == 1 else 120.0
    res.sus = app_sus if version == 1 else 1.25
    res.bank = app_bank.copy() if version == 1 else VcfBank()
    res.fx = app_fx.copy() if version == 1 else FxSettings()
    for r in res.rows:
        var e = String()
        if r.kind == K_BPM:
            res.bpm = r.num
        elif r.kind == K_SUS:
            res.sus = r.num
        elif r.kind == K_VCF:
            _ = apply_vcf(res.bank, r.vcf, e)
        elif r.kind == K_FX:
            _ = apply_fx(res.fx, r.fx, e)
    if version == 2:
        # 7.5 "the last tempo and sustain values the file set, in file order": a V2 `clear`
        # empties the rows but not what the file set before it (test 21); the running values
        # of 7.6 are exactly those
        res.bpm = ld.bpm
        res.sus = ld.sus
    return res^


def _read_v3(mut ld: Loader, lines: List[String]) -> Bool:
    for i in range(1, len(lines)):
        var f = split_record(trim(lines[i]))
        if len(f) >= 2:
            var ok = False
            var id = parse_id_field(f[1], ok)
            if ok:
                ld.reserved.append(id)
    var used = List[Int]()
    for i in range(1, len(lines)):
        var ln = i + 1
        var line = trim(lines[i])
        if nbytes(line) == 0 or byte_at(line, 0) == 35:
            continue
        if line.startswith("create "):
            if command_head(line) != H_CREATE:
                return ld.fail(ln, "expected create line")
            var err = String()
            var j = parse_create(line, err)
            if nbytes(err) > 0:
                return ld.fail(ln, err)
            var e = ld.reg.create(j)
            if nbytes(e) > 0:
                return ld.fail(ln, e)
            continue
        if line.startswith("vol "):
            continue
        var t = tokens(line)
        if lower(t[0]) == "nam":
            var err = String()
            var nc = parse_nam(line, err)
            if nbytes(err) > 0:
                return ld.fail(ln, err)
            if not nc.schedulable():
                return ld.fail(ln, "NAM lines in .mq files can load, bypass, or set gain only; run import/search/list interactively")
            var id = ld.next_legacy()
            used.append(id)
            var row = Row(K_NAM, id, nc.src)
            row.nam = nc^
            if not ld.add(row^, ln):
                return False
            continue
        if _is_plain_control(line):
            var id = ld.next_legacy()
            used.append(id)
            var ok = False
            var row = ld.control_line(line, id, ln, False, ok)
            if not ok:
                return False
            if not ld.add(row^, ln):
                return False
            continue
        var f = split_record(line)
        if len(f) < 2:
            return ld.fail(ln, "missing id")
        var okid = False
        var id = parse_id_field(f[1], okid)
        if not okid:
            return ld.fail(ln, "bad id")
        for u in used:
            if u == id:
                return ld.fail(ln, "duplicate id " + String(id))
        var kind = trim(f[0])
        var nf = len(f)
        var err = String()
        if kind == "T" and nf == 3 and trim(f[2]) == "stop":
            used.append(id)
            if not ld.add(Row(K_STOP, id, "stop"), ln):
                return False
            continue
        if (kind == "B" or kind == "S") and nf == 3:
            var o = False
            var v = parse_f64(trim(f[2]), o)
            if kind == "B":
                if not o:
                    return ld.fail(ln, "bad bpm")
                if not (v >= 20.0 and v <= 400.0):
                    return ld.fail(ln, "bpm out of range")
                ld.bpm = v
                var row = Row(K_BPM, id, "bpm " + short64(v))
                row.num = v
                used.append(id)
                if not ld.add(row^, ln):
                    return False
            else:
                if not o:
                    return ld.fail(ln, "bad sustain")
                if not (v >= 0.05 and v <= 10.0):
                    return ld.fail(ln, "sustain out of range")
                ld.sus = v
                var row = Row(K_SUS, id, "s " + short64(v))
                row.num = v
                used.append(id)
                if not ld.add(row^, ln):
                    return False
            continue
        if kind == "V" and nf == 3:
            var s = trim(f[2])
            var h = command_head(s) if nbytes(s) > 0 else H_PHRASE
            if h != H_VCF:
                if h == H_PHRASE and nbytes(s) > 0:
                    _ = parse_phrase(s, ld.reg, err)
                    if nbytes(err) > 0:
                        return ld.fail(ln, err)
                return ld.fail(ln, "expected vcf line")
            var ch = parse_vcf(tokens(s), err)
            if nbytes(err) > 0:
                return ld.fail(ln, err)
            if apply_vcf(ld.bank, ch, err) < 0:
                return ld.fail(ln, err)
            var row = Row(K_VCF, id, vcf_source(ch))
            row.vcf = ch^
            used.append(id)
            if not ld.add(row^, ln):
                return False
            continue
        if kind == "F" and nf == 3:
            var s = trim(f[2])
            var h = command_head(s) if nbytes(s) > 0 else H_PHRASE
            if h != H_FX:
                if h == H_PHRASE and nbytes(s) > 0:
                    _ = parse_phrase(s, ld.reg, err)
                    if nbytes(err) > 0:
                        return ld.fail(ln, err)
                return ld.fail(ln, "expected fx line")
            var ch = parse_fx(tokens(s), err)
            if nbytes(err) > 0:
                return ld.fail(ln, err)
            if not apply_fx(ld.fx, ch, err):
                return ld.fail(ln, err)
            var row = Row(K_FX, id, fx_source(ch))
            row.fx = ch^
            used.append(id)
            if not ld.add(row^, ln):
                return False
            continue
        if kind == "L" and nf == 3:
            var s = trim(f[2])
            var h = command_head(s) if nbytes(s) > 0 else H_PHRASE
            if h != H_VOL:
                return ld.fail(ln, "expected vol line")
            var vv = parse_vol(s, err)
            if nbytes(err) > 0:
                return ld.fail(ln, err)
            var row = Row(K_VOL, id, f[2])
            row.vol_bus = vv.bus
            row.vol = vv.v
            used.append(id)
            if not ld.add(row^, ln):
                return False
            continue
        if kind == "D" and nf == 3:
            var s = trim(f[2])
            var h = command_head(s) if nbytes(s) > 0 else H_PHRASE
            if h != H_DRY:
                return ld.fail(ln, "expected dry line")
            var p = parse_dry(s, err)
            if nbytes(err) > 0:
                return ld.fail(ln, "invalid dry control: " + err)
            var row = Row(K_DRY, id, f[2])
            row.dry = p
            used.append(id)
            if not ld.add(row^, ln):
                return False
            continue
        if kind == "N" and nf == 3:
            var s = trim(f[2])
            var h = command_head(s) if nbytes(s) > 0 else H_PHRASE
            if h != H_NAM:
                return ld.fail(ln, "expected nam line")
            var nc = parse_nam(s, err)
            if nbytes(err) > 0:
                return ld.fail(ln, err)
            if not nc.schedulable():
                return ld.fail(ln, "NAM command cannot be scheduled")
            var row = Row(K_NAM, id, nc.src)
            row.nam = nc^
            used.append(id)
            if not ld.add(row^, ln):
                return False
            continue
        if kind == "Y" and nf == 3:
            var s = trim(f[2])
            var h = command_head(s) if nbytes(s) > 0 else H_PHRASE
            if h != H_SYM:
                return ld.fail(ln, "expected sym line")
            var ch = parse_sym(tokens(s), err)
            if nbytes(err) > 0:
                return ld.fail(ln, err)
            var src = sym_plain_source(ch)
            if ch.kind() == SYM_DRIVE:
                src = "sym " + ch.drive_key + " " + short32(ch.drive)
            var row = Row(K_SYM, id, src)
            row.sym = ch^
            used.append(id)
            if not ld.add(row^, ln):
                return False
            continue
        if kind == "V" and nf >= 5 and nf <= 8:
            var ch = VcfChange()
            var k = 2
            if nf >= 6:
                var ti = target_index(trim(f[2]))
                if ti < 0:
                    return ld.fail(ln, "bad vcf target")
                ch.target = ti
                k = 3
            else:
                ch.target = ld.bank.focus
            var o1 = False
            var o2 = False
            var o3 = False
            var cut = parse_f64(trim(f[k]), o1)
            if not o1:
                return ld.fail(ln, "bad vcf cutoff")
            var res = parse_f64(trim(f[k + 1]), o2)
            if not o2:
                return ld.fail(ln, "bad vcf resonance")
            var drv = parse_f64(trim(f[k + 2]), o3)
            if not o3:
                return ld.fail(ln, "bad vcf drive")
            ch.cut = Change(1, cut)
            ch.res = Change(1, res)
            ch.drive = Change(1, drv)
            ch.has_enabled = True
            ch.enabled = True
            if nf >= 7:
                var e = lower(trim(f[6]))
                if e == "on" or e == "true" or e == "1":
                    ch.enabled = True
                elif e == "off" or e == "false" or e == "0":
                    ch.enabled = False
                else:
                    return ld.fail(ln, "bad vcf enabled flag")
            if nf == 8:
                var w = wave_index(trim(f[7]))
                if w < 0:
                    return ld.fail(ln, "bad vcf wave")
                ch.wave = w
            if apply_vcf(ld.bank, ch, err) < 0:
                return ld.fail(ln, err)
            var row = Row(K_VCF, id, vcf_source(ch))
            row.vcf = ch^
            used.append(id)
            if not ld.add(row^, ln):
                return False
            continue
        if kind == "J" and (nf == 4 or nf == 5):
            var o = False
            var tgt = parse_id_field(f[2], o)
            if not o:
                return ld.fail(ln, "bad jump target")
            var fail = -1
            if nf == 5:
                var o2 = False
                fail = parse_id_field(f[3], o2)
                if not o2:
                    return ld.fail(ln, "bad jump failure target")
            var o3 = False
            var times = parse_uint(trim(f[nf - 1]), o3)
            if not o3:
                return ld.fail(ln, "bad jump times")
            if times > 10000:
                return ld.fail(ln, "jump times " + String(times) + " is too many; use at most 10000, or always")
            var row = Row(K_JUMP, id, jump_source(tgt, fail >= 0, fail, Int(times)))
            row.target = tgt
            row.fail = fail
            row.times = Int(times)
            used.append(id)
            if not ld.add(row^, ln):
                return False
            continue
        if kind == "P" and nf == 4:
            var o = False
            var rep = parse_uint(trim(f[2]), o)
            if not o:
                return ld.fail(ln, "bad repeat")
            if rep > 20:
                return ld.fail(ln, "repeat " + String(rep) + " is too many; a phrase repeats at most r20 (use a jump for longer loops)")
            var r = 1 if rep == 0 else Int(rep)
            var okp = False
            var row = ld.phrase_row(f[3], id, r, ln, okp)
            if not okp:
                return False
            used.append(id)
            if not ld.add(row^, ln):
                return False
            continue
        return ld.fail(ln, "malformed V3 record")
    return True


def _read_v2(mut ld: Loader, lines: List[String]) -> Bool:
    var next = 0
    for i in range(1, len(lines)):
        var ln = i + 1
        var line = trim(lines[i])
        if nbytes(line) == 0 or byte_at(line, 0) == 35:
            continue
        var h = command_head(line)
        var err = String()
        if h == H_VOL:
            var vv = parse_vol(line, err)
            if nbytes(err) > 0:
                return ld.fail(ln, err)
            if vv.bus < 0:
                continue
            return ld.fail(ln, "unsupported command in session")
        if h == H_BPM or h == H_SUS or h == H_VCF or h == H_FX:
            var ok = False
            var row = ld.control_line(line, next, ln, True, ok)
            if not ok:
                return False
            next += 1
            if not ld.add(row^, ln):
                return False
            continue
        if h == H_PHRASE:
            var ok = False
            var row = ld.phrase_row(line, next, -1, ln, ok)
            if not ok:
                return False
            next += 1
            if not ld.add(row^, ln):
                return False
            continue
        if h == H_J:
            var jp = parse_jump(line, err)
            if nbytes(err) > 0:
                return ld.fail(ln, err)
            var o = False
            var tv = parse_int(jp.to, o)
            if not o or tv < 0:
                return ld.fail(ln, "negative ids are only supported in interactive commands")
            if jp.has_else and jp.fail < 0:
                return ld.fail(ln, "negative failure ids are only supported in interactive commands")
            var times = 1 if jp.times == 0 else jp.times
            var fail = Int(jp.fail) if jp.has_else else -1
            var row = Row(K_JUMP, next, jump_source(Int(tv), jp.has_else, fail, times))
            row.target = Int(tv)
            row.fail = fail
            row.times = times
            next += 1
            if not ld.add(row^, ln):
                return False
            continue
        if h == H_CLEAR:
            ld.rows.clear()
            next = 0
            ld.rhythm = [3, 3, 2]
            continue
        if h == H_CREATE:
            var j = parse_create(line, err)
            if nbytes(err) > 0:
                return ld.fail(ln, err)
            var e = ld.reg.create(j)
            if nbytes(e) > 0:
                return ld.fail(ln, e)
            continue
        if h == H_DELETE:
            var t = tokens(line)
            if len(t) < 2:
                return ld.fail(ln, "usage: delete <Name>")
            _ = ld.reg.delete(t[1])
            continue
        return ld.fail(ln, "unsupported command in session")
    return True


def _read_v1(mut ld: Loader, lines: List[String]) -> Bool:
    for i in range(1, len(lines)):
        var line = trim(lines[i])
        if line.startswith("P|") or line.startswith("J|"):
            var f = split_record(line)
            if len(f) >= 2:
                var ok = False
                var id = parse_id_field(f[1], ok)
                if ok:
                    ld.reserved.append(id)
    var used = List[Int]()
    for i in range(1, len(lines)):
        var ln = i + 1
        var line = trim(lines[i])
        if nbytes(line) == 0 or byte_at(line, 0) == 35:
            continue
        var err = String()
        if line.startswith("create "):
            var j = parse_create(line, err)
            if nbytes(err) > 0:
                return ld.fail(ln, err)
            var e = ld.reg.create(j)
            if nbytes(e) > 0:
                return ld.fail(ln, e)
            continue
        if line.startswith("vol "):
            continue
        var t = tokens(line)
        var w = lower(t[0])
        var vcfh = w == "vcf" or w == "filter" or w == "filt" or w == "cut" or w == "cutoff" or w == "res" or w == "q" or w == "drive" or w == "drv"
        var fxh = w == "fx" or w == "flanger" or w == "flange" or w == "chorus" or w == "choir" or w == "reverb" or w == "rev" or w == "delay" or w == "pingpong" or w == "cab" or w == "cabinet"
        if line.startswith("bpm ") or line.startswith("s ") or line.startswith("sus ") or vcfh or fxh:
            var h = command_head(line)
            var want = H_BPM if line.startswith("bpm ") else (H_SUS if (line.startswith("s ") or line.startswith("sus ")) else (H_VCF if vcfh else H_FX))
            if h != want:
                var m = String("expected bpm line") if want == H_BPM else (String("expected sustain line") if want == H_SUS else (String("expected vcf line") if want == H_VCF else String("expected fx line")))
                return ld.fail(ln, m)
            var id = ld.next_legacy()
            used.append(id)
            var ok = False
            var row = ld.control_line(line, id, ln, True, ok)
            if not ok:
                return False
            if not ld.add(row^, ln):
                return False
            continue
        if line.startswith("J|"):
            var rest = substr(line, 2, nbytes(line))
            var parts = _splitn(rest, 3)
            if len(parts) < 1 or nbytes(trim(parts[0])) == 0:
                return ld.fail(ln, "missing jump id")
            var o = False
            var id = parse_id_field(parts[0], o)
            if not o:
                return ld.fail(ln, "bad jump id")
            if len(parts) < 2:
                return ld.fail(ln, "missing jump target")
            var o2 = False
            var tgt = parse_id_field(parts[1], o2)
            if not o2:
                return ld.fail(ln, "bad jump target")
            if len(parts) < 3:
                return ld.fail(ln, "missing jump times")
            var o3 = False
            var times = parse_uint(trim(parts[2]), o3)
            if not o3:
                return ld.fail(ln, "bad jump times")
            for u in used:
                if u == id:
                    return ld.fail(ln, "duplicate id " + String(id))
            var tm = 1 if times == 0 else Int(times)
            var row = Row(K_JUMP, id, jump_source(tgt, False, -1, tm))
            row.target = tgt
            row.times = tm
            used.append(id)
            if not ld.add(row^, ln):
                return False
            continue
        if line.startswith("P|"):
            var rest = substr(line, 2, nbytes(line))
            var parts = _splitn(rest, 3)
            if len(parts) < 1 or nbytes(trim(parts[0])) == 0:
                return ld.fail(ln, "missing phrase id")
            var o = False
            var id = parse_id_field(parts[0], o)
            if not o:
                return ld.fail(ln, "bad phrase id")
            if len(parts) < 2:
                return ld.fail(ln, "missing repeat")
            var o2 = False
            var rep = parse_uint(trim(parts[1]), o2)
            if not o2:
                return ld.fail(ln, "bad repeat")
            if len(parts) < 3:
                return ld.fail(ln, "missing phrase source")
            for u in used:
                if u == id:
                    return ld.fail(ln, "duplicate id " + String(id))
            var okp = False
            var row = ld.phrase_row(parts[2], id, Int(rep) if rep > 1 else -1, ln, okp)
            if not okp:
                return False
            used.append(id)
            if not ld.add(row^, ln):
                return False
            continue
        return ld.fail(ln, "unrecognized line")
    return True


def _splitn(s: String, n: Int) -> List[String]:
    """Split at | into at most n parts (no escaping)."""
    var out = List[String]()
    var b = s.as_bytes()
    var start = 0
    for i in range(len(b)):
        if b[i] == 124 and len(out) < n - 1:
            out.append(substr(s, start, i))
            start = i + 1
    out.append(substr(s, start, len(b)))
    return out^


def save_session_text(rows: List[Row], reg: Registry) -> String:
    """timeline.md 7.2 (exact)."""
    var out = String("MAQAM_SESSION_V3\n")
    for i in reg.customs_sorted():
        var j = reg.entries[i].copy()
        var parts = List[String]()
        for k in range(len(j.p)):
            parts.append(String(j.p[k]) + "/" + String(j.q[k]))
        out += "create " + j.name + " " + join(parts, " ") + "\n"
    for r in rows:
        if r.kind == K_JUMP:
            if r.fail >= 0:
                out += "J|" + String(r.id) + "|" + String(r.target) + "|" + String(r.fail) + "|" + String(r.times) + "\n"
            else:
                out += "J|" + String(r.id) + "|" + String(r.target) + "|" + String(r.times) + "\n"
        elif r.kind == K_STOP:
            out += "T|" + String(r.id) + "|stop\n"
        elif r.kind == K_BPM:
            out += "B|" + String(r.id) + "|" + short64(r.num) + "\n"
        elif r.kind == K_SUS:
            out += "S|" + String(r.id) + "|" + short64(r.num) + "\n"
        elif r.kind == K_PHRASE:
            out += "P|" + String(r.id) + "|" + String(r.repeat) + "|" + escape_src(r.src) + "\n"
        else:
            out += kind_letter(r.kind) + "|" + String(r.id) + "|" + escape_src(r.src) + "\n"
    return out^


# The App lives in app.mojo; older callers import it from here.
from app import App
