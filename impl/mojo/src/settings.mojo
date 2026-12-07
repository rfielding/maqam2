# Settings changed by commands and control rows: value changes (commands.md 5), the VCF bank
# (commands.md 8.19, signal-chain.md 1.1), the effects (commands.md 8.20, signal-chain.md 2), the
# sympathetic strings (commands.md 8.21), nam rows (commands.md 8.22, nam.md 1.1-1.2), their
# canonical sources (commands.md 9) and descriptions (commands.md 10).

from num import (
    parse_f64, parse_f32, parse_plain_decimal_f32, parse_uint, short32, short64, fixed, lower,
    tokens, trim, nbytes, byte_at, substr, find_byte, contains_byte, join, is_ws_cp,
)
from std.math import isnan

comptime CH_NONE = 0
comptime CH_SET = 1
comptime CH_ADD = 2
comptime CH_MUL = 3
comptime CH_DIV = 4
comptime CH_TICK = 5

comptime USAGE_VCF = "usage: vcf [all|mic|bass|kanun|drums|kick|sym] <cutoff> [res] [drive] | vcf [target] off | vcf <target> cut=<hz|+n|-n|+nt> res=<0..1|+n|-n|+nt> drive=<n|+n|-n|+nt> wave=<sin|tri|squ|saw|mic> | cut <hz> | res <0..1> | drive <n>"
comptime USAGE_FX = "usage: flanger ... | chorus ... | reverb ... | delay ... | cab <vintage|modern|open> [mix=<0..1>] | cab off | fx off"
comptime USAGE_SYM = "usage: sym [all|mic|kanun|bass|drums] [on|off] [decay <0.9..0.99999>] [drive <0..512>] [up|down <interval>] [interval <ratio>] [amount <0..512>] [mic <0..512>] [kanun <0..512>] [bass <0..512>] [drums <0..512>]"
comptime USAGE_NAM = "usage: nam <cached-name|FILENAME.nam|URL> | nam import <FILENAME.nam|URL> [as name] | nam ls | nam off | nam gain <0..100>"


# ---------------------------------------------------------------- value changes (commands.md 5)

struct Change(Copyable, Movable):
    var kind: Int
    var v: Float64

    def __init__(out self):
        self.kind = CH_NONE
        self.v = 0.0

    def __init__(out self, kind: Int, v: Float64):
        self.kind = kind
        self.v = v

    def given(self) -> Bool:
        return self.kind != CH_NONE

    def is_add_zero(self) -> Bool:
        return self.kind == CH_ADD and self.v == 0.0


def parse_change(t: String, mut ok: Bool) -> Change:
    """5.1."""
    ok = False
    var n = nbytes(t)
    if n == 0:
        return Change()
    if byte_at(t, n - 1) == 116:
        var o = False
        var v = parse_f64(substr(t, 0, n - 1), o)
        if not o:
            return Change()
        ok = True
        return Change(CH_TICK, v)
    if n >= 2:
        var op = byte_at(t, 0)
        if op >= 128:
            return Change()
        var o = False
        var r = parse_f64(substr(t, 1, n), o)
        if not o:
            return Change()
        ok = True
        if op == 43:
            return Change(CH_ADD, r)
        if op == 45:
            return Change(CH_ADD, -r)
        if op == 42:
            return Change(CH_MUL, r)
        if op == 47:
            return Change(CH_DIV, r)
        var o2 = False
        var whole = parse_f64(t, o2)
        if not o2:
            ok = False
            return Change()
        return Change(CH_SET, whole)
    var o3 = False
    var v3 = parse_f64(t, o3)
    if not o3:
        return Change()
    ok = True
    return Change(CH_SET, v3)


def apply_change64(c: Change, cur: Float64, mut err: String) -> Float64:
    """5.2 for bpm and sustain (no steps: Tick and Add(0) give the current value)."""
    err = String()
    if c.kind == CH_SET:
        return c.v
    if c.kind == CH_ADD:
        return cur + c.v
    if c.kind == CH_MUL:
        return cur * c.v
    if c.kind == CH_DIV:
        if c.v == 0.0:
            err = String("division by zero")
            return cur
        return cur / c.v
    return cur


def apply_change32(c: Change, cur: Float32, mut step: Float32, mut err: String) -> Float32:
    """5.2/5.3 for a 32-bit setting with a step: computed in 64 bits, rounded to 32."""
    err = String()
    if c.kind == CH_NONE:
        return cur
    if c.kind == CH_TICK:
        step = Float32(c.v)
        return cur
    if c.is_add_zero():
        step = 0.0
        return cur
    var r = apply_change64(c, Float64(cur), err)
    if nbytes(err) > 0:
        return cur
    return Float32(r)


def valsrc(c: Change) -> String:
    """5.4 VALSRC."""
    var neg = (UInt64(c.v.to_bits()) >> 63) == 1
    if c.kind == CH_SET:
        return short64(c.v)
    if c.kind == CH_ADD:
        if c.v < 0.0:
            return short64(c.v)
        if neg:
            return String("+0")
        return "+" + short64(c.v)
    if c.kind == CH_MUL:
        return "*" + short64(c.v)
    if c.kind == CH_DIV:
        return "/" + short64(c.v)
    if c.kind == CH_TICK:
        if c.v < 0.0:
            return short64(c.v) + "t"
        if neg:
            return String("+0t")
        return "+" + short64(c.v) + "t"
    return String()


# ---------------------------------------------------------------- targets

def target_index(w: String) -> Int:
    """VCF / volume targets: 0 all, 1 mic, 2 bass, 3 kanun, 4 drums, 5 sym; -1 none."""
    var l = lower(w)
    if l == "all" or l == "mix" or l == "master":
        return 0
    if l == "mic" or l == "input" or l == "live":
        return 1
    if l == "bass" or l == "sub" or l == "subbass":
        return 2
    if l == "kanun" or l == "qanun" or l == "melody":
        return 3
    if l == "drums" or l == "drum" or l == "kick" or l == "kicks":
        return 4
    if l == "sym" or l == "tanbura" or l == "tambura" or l == "sympathetics":
        return 5
    return -1


def target_name(i: Int) -> String:
    if i == 0:
        return String("all")
    if i == 1:
        return String("mic")
    if i == 2:
        return String("bass")
    if i == 3:
        return String("kanun")
    if i == 4:
        return String("drums")
    return String("sym")


comptime WAVE_SIN = 0
comptime WAVE_TRI = 1
comptime WAVE_SQU = 2
comptime WAVE_SAW = 3
comptime WAVE_MIC = 4


def wave_index(w: String) -> Int:
    var l = lower(w)
    if l == "sin" or l == "sine":
        return WAVE_SIN
    if l == "tri" or l == "triangle":
        return WAVE_TRI
    if l == "squ" or l == "square" or l == "sq":
        return WAVE_SQU
    if l == "saw" or l == "sawtooth":
        return WAVE_SAW
    if l == "mic" or l == "input" or l == "live":
        return WAVE_MIC
    return -1


def wave_name(i: Int) -> String:
    if i == WAVE_SIN:
        return String("sin")
    if i == WAVE_TRI:
        return String("tri")
    if i == WAVE_SQU:
        return String("squ")
    if i == WAVE_SAW:
        return String("saw")
    return String("mic")


# ---------------------------------------------------------------- VCF

struct VcfSetting(Copyable, Movable):
    var enabled: Bool
    var cutoff: Float32
    var res: Float32
    var drive: Float32
    var cut_step: Float32
    var res_step: Float32
    var drive_step: Float32
    var wave: Int

    def __init__(out self, wave: Int):
        self.enabled = False
        self.cutoff = 1200.0
        self.res = 0.35
        self.drive = 1.5
        self.cut_step = 0.0
        self.res_step = 0.0
        self.drive_step = 0.0
        self.wave = wave


struct VcfBank(Copyable, Movable):
    var s: List[VcfSetting]
    var focus: Int

    def __init__(out self):
        self.s = List[VcfSetting]()
        for i in range(6):
            self.s.append(VcfSetting(WAVE_MIC if i == 1 else WAVE_SIN))
        self.focus = 0

    def tick(mut self):
        """signal-chain.md 1.1 per tick: enabled settings step, clamped (64-bit sum, 32-bit store)."""
        for i in range(6):
            if self.s[i].enabled:
                self.s[i].cutoff = _clamp32(Float32(Float64(self.s[i].cutoff) + Float64(self.s[i].cut_step)), 10.0, 22000.0)
                self.s[i].res = _clamp32(Float32(Float64(self.s[i].res) + Float64(self.s[i].res_step)), 0.0, 0.98)
                self.s[i].drive = _clamp32(Float32(Float64(self.s[i].drive) + Float64(self.s[i].drive_step)), 0.1, 12.0)


def _clamp32(x: Float32, lo: Float32, hi: Float32) -> Float32:
    if x < lo:
        return lo
    if x > hi:
        return hi
    return x


struct VcfChange(Copyable, Movable):
    var has_enabled: Bool
    var enabled: Bool
    var target: Int
    var cut: Change
    var res: Change
    var drive: Change
    var wave: Int

    def __init__(out self):
        self.has_enabled = False
        self.enabled = False
        self.target = -1
        self.cut = Change()
        self.res = Change()
        self.drive = Change()
        self.wave = -1


def _vcf_key(t: String) -> Int:
    """0 cut, 1 res, 2 drive, 3 wave, -1 not a key."""
    var l = lower(t)
    if l == "cut" or l == "cutoff" or l == "freq" or l == "frequency":
        return 0
    if l == "res" or l == "q" or l == "reso" or l == "resonance":
        return 1
    if l == "drive" or l == "drv":
        return 2
    if l == "wave" or l == "wav" or l == "shape":
        return 3
    return -1


def parse_vcf(t: List[String], mut err: String) -> VcfChange:
    """commands.md 8.19 parse; t[0] is the head."""
    var c = VcfChange()
    err = String()
    var head = lower(substr(t[0], 0, _alpha_len(t[0])))
    if head == "cut" or head == "cutoff" or head == "filt" or head == "filter" or head == "res" or head == "q" or head == "drive" or head == "drv":
        if len(t) < 2:
            err = String(USAGE_VCF)
            return c^
        var ok = False
        var ch = parse_change(t[1], ok)
        if not ok:
            err = String(USAGE_VCF)
            return c^
        c.has_enabled = True
        c.enabled = True
        if head == "res" or head == "q":
            c.res = ch^
        elif head == "drive" or head == "drv":
            c.drive = ch^
        else:
            c.cut = ch^
        return c^
    var r = List[String]()
    for i in range(1, len(t)):
        r.append(t[i])
    if len(r) == 0:
        c.has_enabled = True
        c.enabled = True
        return c^
    var ti = target_index(r[0])
    if ti >= 0:
        c.target = ti
        _ = r.pop(0)
        if len(r) == 0:
            err = String(USAGE_VCF)
            return c^
    if len(r) == 1 and lower(r[0]) == "off":
        c.has_enabled = True
        c.enabled = False
        if c.target < 0:
            c.target = 0
        return c^
    var named = False
    for x in r:
        if contains_byte(x, 61) or _vcf_key(x) >= 0:
            named = True
    if not named:
        c.has_enabled = True
        c.enabled = True
        for i in range(min(len(r), 3)):
            var ok = False
            var ch = parse_change(r[i], ok)
            if not ok:
                err = String(USAGE_VCF)
                return c^
            if i == 0:
                c.cut = ch^
            elif i == 1:
                c.res = ch^
            else:
                c.drive = ch^
        if len(r) > 3:
            err = String(USAGE_VCF)
        return c^
    var i = 0
    var npos = 0
    while i < len(r) and not (contains_byte(r[i], 61) or _vcf_key(r[i]) >= 0):
        npos += 1
        i += 1
    if npos > 3:
        err = String(USAGE_VCF)
        return c^
    if npos > 0:
        c.has_enabled = True
        c.enabled = True
        for k in range(npos):
            var ok = False
            var ch = parse_change(r[k], ok)
            if not ok:
                err = String(USAGE_VCF)
                return c^
            if k == 0:
                c.cut = ch^
            elif k == 1:
                c.res = ch^
            else:
                c.drive = ch^
    while i < len(r):
        c.has_enabled = True
        c.enabled = True
        var name: String
        var value: String
        var tok = r[i]
        var eq = find_byte(tok, 61)
        if eq >= 0:
            name = lower(substr(tok, 0, eq))
            value = substr(tok, eq + 1, nbytes(tok))
        else:
            name = lower(tok)
            i += 1
            if i >= len(r):
                if name == "drive" or name == "drv":
                    break
                err = String(USAGE_VCF)
                return c^
            if (name == "drive" or name == "drv") and (_vcf_key(r[i]) >= 0 or contains_byte(r[i], 61)):
                continue
            value = r[i]
        var k = _vcf_key(name)
        if k == 3:
            var w = wave_index(value)
            if w < 0:
                err = String(USAGE_VCF)
                return c^
            c.wave = w
        elif k >= 0:
            var ok = False
            var ch = parse_change(value, ok)
            if not ok:
                err = String(USAGE_VCF)
                return c^
            if k == 0:
                c.cut = ch^
            elif k == 1:
                c.res = ch^
            else:
                c.drive = ch^
        else:
            err = "unknown vcf parameter '" + name + "'"
            return c^
        i += 1
    return c^


def _alpha_len(s: String) -> Int:
    var n = 0
    for b in s.as_bytes():
        if (b >= 65 and b <= 90) or (b >= 97 and b <= 122):
            n += 1
        else:
            break
    return n


def apply_vcf(mut bank: VcfBank, c: VcfChange, mut err: String, quiet: Bool = False) -> Int:
    """commands.md 8.19 apply; returns the target, or -1 with err set (bank unchanged)."""
    var t = c.target if c.target >= 0 else bank.focus
    var cur = bank.s[t].copy()
    var ns = cur.copy()
    ns.cutoff = apply_change32(c.cut, cur.cutoff, ns.cut_step, err)
    if nbytes(err) > 0:
        return -1
    ns.res = apply_change32(c.res, cur.res, ns.res_step, err)
    if nbytes(err) > 0:
        return -1
    ns.drive = apply_change32(c.drive, cur.drive, ns.drive_step, err)
    if nbytes(err) > 0:
        return -1
    if not (ns.cutoff >= 10.0 and ns.cutoff <= 22000.0):
        if not quiet:
            err = "vcf cutoff " + short32(ns.cutoff) + " Hz out of range 10..22000"
        return -1
    if not (ns.res >= 0.0 and ns.res <= Float32(0.98)):
        if not quiet:
            err = "vcf resonance " + short32(ns.res) + " out of range 0..0.98"
        return -1
    if not (ns.drive >= Float32(0.1) and ns.drive <= 12.0):
        if not quiet:
            err = "vcf drive " + short32(ns.drive) + " out of range 0.1..12"
        return -1
    ns.enabled = c.enabled if c.has_enabled else cur.enabled
    if t == 0:
        ns.wave = cur.wave
    elif t == 1:
        ns.wave = WAVE_MIC
    elif c.wave >= 0:
        ns.wave = c.wave
    bank.focus = t
    if t == 0:
        bank.s[0] = ns^
        for i in range(1, 6):
            bank.s[i].enabled = False
    else:
        bank.s[0].enabled = False
        bank.s[t] = ns^
    return t


def vcf_source(c: VcfChange) -> String:
    """commands.md 9.1 VCFSRC."""
    if c.has_enabled and not c.enabled:
        if c.target < 0 or c.target == 0:
            return String("vcf off")
        return "vcf " + target_name(c.target) + " off"
    var parts = List[String]()
    parts.append(String("vcf"))
    if c.target >= 0:
        parts.append(target_name(c.target))
    if c.cut.given():
        parts.append("cut " + valsrc(c.cut))
    if c.res.given():
        parts.append("res " + valsrc(c.res))
    if c.drive.given():
        parts.append("drive " + valsrc(c.drive))
    if c.wave >= 0 and c.target != 0 and c.target != 1:
        parts.append("wave " + wave_name(c.wave))
    return join(parts, " ")


def describe_vcf(bank: VcfBank, t: Int) -> String:
    """commands.md 10.1."""
    var s = bank.s[t].copy()
    if not s.enabled:
        if t == 0:
            return String("vcf off")
        return "vcf " + target_name(t) + " off"
    return ("vcf " + target_name(t) + " cut " + fixed(Float64(s.cutoff), 1) + " Hz  res " + fixed(Float64(s.res), 2)
        + "  drive " + fixed(Float64(s.drive), 2) + "  " + wave_name(s.wave))


# ---------------------------------------------------------------- effects

comptime FX_FLANGER = 0
comptime FX_CHORUS = 1
comptime FX_REVERB = 2
comptime FX_DELAY = 3
comptime FX_CAB = 4
comptime NPARAM = 15

comptime P_FL_RATE = 0
comptime P_FL_DEPTH = 1
comptime P_FL_DELAY = 2
comptime P_FL_FB = 3
comptime P_FL_MIX = 4
comptime P_CH_RATE = 5
comptime P_CH_DEPTH = 6
comptime P_CH_DELAY = 7
comptime P_CH_MIX = 8
comptime P_RV_MIX = 9
comptime P_RV_DECAY = 10
comptime P_DL_TIME = 11
comptime P_DL_FB = 12
comptime P_DL_MIX = 13
comptime P_CAB_MIX = 14


def param_effect(p: Int) -> Int:
    if p <= 4:
        return FX_FLANGER
    if p <= 8:
        return FX_CHORUS
    if p <= 10:
        return FX_REVERB
    if p <= 13:
        return FX_DELAY
    return FX_CAB


def param_lo() -> List[Float32]:
    return [0.01, 0.0, 0.1, -0.95, 0.0, 0.01, 0.0, 5.0, 0.0, 0.0, 0.0, 0.01, 0.0, 0.0, 0.0]


def param_hi() -> List[Float32]:
    return [8.0, 1.0, 10.0, 0.95, 1.0, 8.0, 1.0, 35.0, 1.0, 1.0, 0.98, 2.0, 0.95, 1.0, 1.0]


comptime LO16 = SIMD[DType.float32, 16](0.01, 0.0, 0.1, -0.95, 0.0, 0.01, 0.0, 5.0, 0.0, 0.0, 0.0, 0.01, 0.0, 0.0, 0.0, 0.0)
comptime HI16 = SIMD[DType.float32, 16](8.0, 1.0, 10.0, 0.95, 1.0, 8.0, 1.0, 35.0, 1.0, 1.0, 0.98, 2.0, 0.95, 1.0, 1.0, 0.0)


def lo_at(p: Int) -> Float32:
    """param_lo()[p] without allocating."""
    return LO16[p]


def hi_at(p: Int) -> Float32:
    return HI16[p]


def param_default() -> List[Float32]:
    return [0.22, 0.75, 2.8, 0.45, 0.35, 0.7, 0.55, 18.0, 0.32, 0.18, 0.65, 0.28, 0.42, 0.22, 1.0]


def param_label(p: Int, v: Float32) -> String:
    var s = short32(v)
    if p == P_FL_RATE:
        return "flanger rate " + s + "Hz out of range 0.01..8"
    if p == P_FL_DEPTH:
        return "flanger depth " + s + " out of range 0..1"
    if p == P_FL_DELAY:
        return "flanger delay " + s + "ms out of range 0.1..10"
    if p == P_FL_FB:
        return "flanger feedback " + s + " out of range -0.95..0.95"
    if p == P_FL_MIX:
        return "flanger mix " + s + " out of range 0..1"
    if p == P_CH_RATE:
        return "chorus rate " + s + "Hz out of range 0.01..8"
    if p == P_CH_DEPTH:
        return "chorus depth " + s + " out of range 0..1"
    if p == P_CH_DELAY:
        return "chorus delay " + s + "ms out of range 5..35"
    if p == P_CH_MIX:
        return "chorus mix " + s + " out of range 0..1"
    if p == P_RV_MIX:
        return "reverb mix " + s + " out of range 0..1"
    if p == P_RV_DECAY:
        return "reverb decay " + s + " out of range 0..0.98"
    if p == P_DL_TIME:
        return "delay time " + s + "s out of range 0.01..2"
    if p == P_DL_FB:
        return "delay feedback " + s + " out of range 0..0.95"
    if p == P_DL_MIX:
        return "delay mix " + s + " out of range 0..1"
    return "cabinet mix " + s + " out of range 0..1"


comptime CAB_VINTAGE = 0
comptime CAB_MODERN = 1
comptime CAB_OPEN = 2


def cab_name(m: Int) -> String:
    if m == CAB_VINTAGE:
        return String("vintage")
    if m == CAB_MODERN:
        return String("modern")
    return String("open")


struct FxSettings(Copyable, Movable):
    var on: List[Bool]
    var v: List[Float32]
    var step: List[Float32]
    var model: Int

    def __init__(out self):
        self.on = [False, False, False, False, False]
        self.v = param_default()
        self.step = List[Float32](length=NPARAM, fill=0.0)
        self.model = CAB_VINTAGE

    def active(self) -> Bool:
        """signal-chain.md 2: flanger, chorus, reverb or ping-pong on (not the cabinet)."""
        return self.on[0] or self.on[1] or self.on[2] or self.on[3]

    def tick(mut self):
        """signal-chain.md 2 per tick: stepped parameters of effects that are on (cab mix never)."""
        for p in range(NPARAM - 1):
            if self.on[param_effect(p)]:
                self.v[p] = _clamp32(Float32(Float64(self.v[p]) + Float64(self.step[p])), lo_at(p), hi_at(p))

    def copy_into(self, mut dst: FxSettings):
        """dst := self element by element (no allocation once dst exists)."""
        for e in range(5):
            dst.on[e] = self.on[e]
        for p in range(NPARAM):
            dst.v[p] = self.v[p]
            dst.step[p] = self.step[p]
        dst.model = self.model


struct FxChange(Copyable, Movable):
    var has_on: List[Bool]
    var on: List[Bool]
    var model: Int
    var ch: List[Change]

    def __init__(out self):
        self.has_on = [False, False, False, False, False]
        self.on = [False, False, False, False, False]
        self.model = -1
        self.ch = List[Change]()
        for _ in range(NPARAM):
            self.ch.append(Change())


def fx_head(w: String) -> Int:
    var l = lower(w)
    if l == "flanger" or l == "flange":
        return FX_FLANGER
    if l == "chorus" or l == "choir":
        return FX_CHORUS
    if l == "reverb" or l == "rev":
        return FX_REVERB
    if l == "delay" or l == "pingpong":
        return FX_DELAY
    if l == "cab" or l == "cabinet":
        return FX_CAB
    return -1


def _fx_param(effect: Int, name: String) -> Int:
    if effect == FX_FLANGER:
        if name == "rate" or name == "hz" or name == "speed":
            return P_FL_RATE
        if name == "depth" or name == "width":
            return P_FL_DEPTH
        if name == "delay" or name == "time" or name == "ms":
            return P_FL_DELAY
        if name == "feedback" or name == "fb" or name == "regen":
            return P_FL_FB
        if name == "mix":
            return P_FL_MIX
    elif effect == FX_CHORUS:
        if name == "rate" or name == "hz" or name == "speed":
            return P_CH_RATE
        if name == "depth" or name == "width":
            return P_CH_DEPTH
        if name == "delay" or name == "time" or name == "ms":
            return P_CH_DELAY
        if name == "mix":
            return P_CH_MIX
    elif effect == FX_REVERB:
        if name == "mix":
            return P_RV_MIX
        if name == "decay" or name == "room" or name == "feedback":
            return P_RV_DECAY
    elif effect == FX_DELAY:
        if name == "time" or name == "t" or name == "secs" or name == "seconds":
            return P_DL_TIME
        if name == "feedback" or name == "fb":
            return P_DL_FB
        if name == "mix":
            return P_DL_MIX
    else:
        if name == "mix":
            return P_CAB_MIX
    return -1


def parse_fx(t: List[String], mut err: String) -> FxChange:
    """commands.md 8.20 parse; t[0] is the head."""
    var c = FxChange()
    err = String()
    var head = lower(substr(t[0], 0, _alpha_len(t[0])))
    if head == "fx":
        if len(t) == 2 and lower(t[1]) == "off":
            for i in range(5):
                c.has_on[i] = True
                c.on[i] = False
            return c^
        err = String(USAGE_FX)
        return c^
    var e = fx_head(head)
    var r = List[String]()
    for i in range(1, len(t)):
        r.append(t[i])
    if len(r) == 1 and lower(r[0]) == "off":
        c.has_on[e] = True
        c.on[e] = False
        return c^
    if len(r) == 0 or (len(r) == 1 and lower(r[0]) == "on"):
        c.has_on[e] = True
        c.on[e] = True
        return c^
    c.has_on[e] = True
    c.on[e] = True
    var i = 0
    if e == FX_CAB and not contains_byte(r[0], 61) and r[0] != "mix":
        var m = lower(r[0])
        if m == "vintage" or m == "4x12":
            c.model = CAB_VINTAGE
        elif m == "modern" or m == "tight":
            c.model = CAB_MODERN
        elif m == "open" or m == "1x12" or m == "open-back":
            c.model = CAB_OPEN
        else:
            err = "unknown cabinet '" + r[0] + "'; use vintage, modern, or open"
            return c^
        i = 1
    while i < len(r):
        var name: String
        var value: String
        var eq = find_byte(r[i], 61)
        if eq >= 0:
            name = lower(substr(r[i], 0, eq))
            value = substr(r[i], eq + 1, nbytes(r[i]))
            i += 1
        else:
            name = lower(r[i])
            if i + 1 >= len(r):
                err = String(USAGE_FX)
                return c^
            value = r[i + 1]
            i += 2
        var ok = False
        var ch = parse_change(value, ok)
        if not ok:
            err = String(USAGE_FX)
            return c^
        var p = _fx_param(e, name)
        if p < 0:
            err = "unknown fx parameter '" + name + "'"
            return c^
        c.ch[p] = ch^
    return c^


def apply_fx(mut fx: FxSettings, c: FxChange, mut err: String) -> Bool:
    """commands.md 8.20 apply; on failure err is set and fx is unchanged."""
    var n = fx.copy()
    if not apply_fx_into(n, fx, c, err, False):
        return False
    fx = n^
    return True


def apply_fx_into(mut n: FxSettings, fx: FxSettings, c: FxChange, mut err: String, quiet: Bool) -> Bool:
    """n := fx with the change applied; False when invalid. With quiet no message is built and
    nothing is allocated (the audio path: a rejected F row is ignored silently)."""
    fx.copy_into(n)
    for e in range(5):
        if c.has_on[e]:
            n.on[e] = c.on[e]
    if c.model >= 0:
        n.model = c.model
    for p in range(NPARAM):
        if p == P_CAB_MIX:
            var dummy: Float32 = 0.0
            if c.ch[p].kind != CH_TICK and not c.ch[p].is_add_zero():
                n.v[p] = apply_change32(c.ch[p], n.v[p], dummy, err)
        else:
            n.v[p] = apply_change32(c.ch[p], n.v[p], n.step[p], err)
        if nbytes(err) > 0:
            return False
    for p in range(NPARAM):
        if not (n.v[p] >= lo_at(p) and n.v[p] <= hi_at(p)):
            if not quiet:
                err = param_label(p, n.v[p])
            else:
                err = String("x")
            return False
    return True


def fx_source(c: FxChange) -> String:
    """commands.md 9.2 FXSRC."""
    var all_off = True
    for e in range(5):
        if not (c.has_on[e] and not c.on[e]):
            all_off = False
    if all_off:
        return String("fx off")
    var heads: List[String] = ["flanger", "chorus", "reverb", "delay", "cab"]
    var pnames: List[String] = ["rate", "depth", "delay", "feedback", "mix", "rate", "depth", "delay", "mix", "mix", "decay", "time", "feedback", "mix", "mix"]
    for e in range(5):
        var any = c.has_on[e] or (e == FX_CAB and c.model >= 0)
        for p in range(NPARAM):
            if param_effect(p) == e and c.ch[p].given():
                any = True
        if not any:
            continue
        if c.has_on[e] and not c.on[e]:
            return heads[e] + " off"
        var parts = List[String]()
        parts.append(heads[e])
        if e == FX_CAB and c.model >= 0:
            parts.append(cab_name(c.model))
        for p in range(NPARAM):
            if param_effect(p) == e and c.ch[p].given():
                parts.append(pnames[p] + " " + valsrc(c.ch[p]))
        return join(parts, " ")
    return String("fx off")


def describe_fx(f: FxSettings) -> String:
    """commands.md 10.2."""
    var parts = List[String]()
    if f.on[0]:
        parts.append("flanger " + fixed(Float64(f.v[0]), 2) + "Hz/" + fixed(Float64(f.v[1]), 2) + "/" + fixed(Float64(f.v[2]), 1) + "ms/" + fixed(Float64(f.v[3]), 2) + "/" + fixed(Float64(f.v[4]), 2))
    else:
        parts.append(String("flanger off"))
    if f.on[1]:
        parts.append("chorus " + fixed(Float64(f.v[5]), 2) + "Hz/" + fixed(Float64(f.v[6]), 2) + "/" + fixed(Float64(f.v[7]), 1) + "ms/" + fixed(Float64(f.v[8]), 2))
    else:
        parts.append(String("chorus off"))
    if f.on[2]:
        parts.append("rev " + fixed(Float64(f.v[9]), 2) + "/" + fixed(Float64(f.v[10]), 2))
    else:
        parts.append(String("rev off"))
    if f.on[3]:
        parts.append("delay " + fixed(Float64(f.v[11]), 2) + "s/" + fixed(Float64(f.v[12]), 2) + "/" + fixed(Float64(f.v[13]), 2))
    else:
        parts.append(String("delay off"))
    if f.on[4]:
        parts.append("cab " + cab_name(f.model) + " " + fixed(Float64(f.v[14]), 2))
    else:
        parts.append(String("cab off"))
    return join(parts, " ")


# ---------------------------------------------------------------- sympathetic strings

comptime SYM_ON = 0
comptime SYM_OFF = 1
comptime SYM_DECAY = 2
comptime SYM_DRIVE = 3
comptime SYM_CHANGE = 4

# sym targets: 0 all, 1 mic, 2 kanun, 3 bass, 4 drums (partitions are 1..4 minus 1). SymChange.target
# is SYM_TARGET_NONE when the line names no target (its on/off sets the master enable) and
# SYM_TARGET_ALL for `all`/`mix`/`master`, which names all four partitions as if each were named
# (its on/off sets each partition's enabled; the master enable is unchanged; commands.md 8.21).
comptime SYM_TARGET_NONE = -1
comptime SYM_TARGET_ALL = 0


def sym_target(w: String) -> Int:
    var l = lower(w)
    if l == "all" or l == "mix" or l == "master":
        return 0
    if l == "mic" or l == "input" or l == "live":
        return 1
    if l == "kanun" or l == "qanun" or l == "melody":
        return 2
    if l == "bass" or l == "sub" or l == "subbass":
        return 3
    if l == "drums" or l == "drum" or l == "kick" or l == "kicks":
        return 4
    return -1


def sym_target_name(i: Int) -> String:
    var n: List[String] = ["all", "mic", "kanun", "bass", "drums"]
    return n[i]


def is_sym_setting(w: String) -> Bool:
    var l = lower(w)
    return (l == "on" or l == "off" or l == "decay" or l == "gain" or l == "drive" or l == "amount" or l == "amt"
        or l == "level" or l == "send" or l == "up" or l == "down" or l == "interval" or l == "transpose"
        or l == "harmony" or l == "harm" or l == "chord")


struct SymChange(Copyable, Movable):
    var has_enabled: Bool
    var enabled: Bool
    var target: Int
    var has_decay: Bool
    var decay: Float32
    var has_drive: Bool
    var drive: Float32
    var drive_key: String
    var has_send: List[Bool]   # amount, mic, kanun, bass, drums
    var send: List[Float32]
    var has_interval: Bool
    var interval: Float64
    var has_harmony: Bool
    var h_ratio: List[Float64]
    var h_weight: List[Float32]

    def __init__(out self):
        self.has_enabled = False
        self.enabled = False
        self.target = SYM_TARGET_NONE
        self.has_decay = False
        self.decay = 0.0
        self.has_drive = False
        self.drive = 0.0
        self.drive_key = String("drive")
        self.has_send = [False, False, False, False, False]
        self.send = [0.0, 0.0, 0.0, 0.0, 0.0]
        self.has_interval = False
        self.interval = 1.0
        self.has_harmony = False
        self.h_ratio = List[Float64]()
        self.h_weight = List[Float32]()

    def any_send(self) -> Bool:
        for b in self.has_send:
            if b:
                return True
        return False

    def kind(self) -> Int:
        """commands.md 8.21 classification."""
        var others = self.target >= 0 or self.any_send()
        if self.has_enabled and not others and not self.has_decay and not self.has_drive:
            return SYM_ON if self.enabled else SYM_OFF
        if self.has_decay and not others and not self.has_enabled and not self.has_drive:
            return SYM_DECAY
        if self.has_drive and not others and not self.has_enabled and not self.has_decay:
            return SYM_DRIVE
        return SYM_CHANGE


def sym_ratio(tok: String, mut err: String) -> Float64:
    """commands.md 8.21 ratio(I)."""
    err = String()
    var l = lower(tok)
    var r: Float64 = 0.0
    var k = find_byte(l, 47)
    if k >= 0:
        var o1 = False
        var o2 = False
        var a = parse_f64(substr(l, 0, k), o1)
        var b = parse_f64(substr(l, k + 1, nbytes(l)), o2)
        if not o1 or not o2:
            err = String(USAGE_SYM)
            return 0.0
        if b == 0.0:
            err = String("sym interval ratio cannot divide by zero")
            return 0.0
        r = a / b
    else:
        var o = False
        r = parse_f64(l, o)
        if not o:
            var m = String()
            for c in l.as_bytes():
                if c != 45 and c != 95 and c != 32:
                    m += String(chr(Int(c)))
            if m == "unison" or m == "root" or m == "fundamental" or m == "f0":
                r = 1.0
            elif m == "minorsecond" or m == "minor2" or m == "m2" or m == "b2" or m == "semitone" or m == "halfstep":
                r = 16.0 / 15.0
            elif m == "second" or m == "majorsecond" or m == "major2" or m == "wholestep" or m == "whole":
                r = 9.0 / 8.0
            elif m == "third" or m == "minorthird" or m == "minor3" or m == "min3" or m == "m3" or m == "b3":
                r = 6.0 / 5.0
            elif m == "majorthird" or m == "major3" or m == "maj3":
                r = 5.0 / 4.0
            elif m == "fourth" or m == "perfectfourth" or m == "p4":
                r = 4.0 / 3.0
            elif m == "tritone" or m == "flatfifth" or m == "sharpfourth" or m == "b5" or m == "#4":
                r = 45.0 / 32.0
            elif m == "fifth" or m == "perfectfifth" or m == "p5":
                r = 3.0 / 2.0
            elif m == "sixth" or m == "minorsixth" or m == "minor6" or m == "min6" or m == "m6" or m == "b6":
                r = 8.0 / 5.0
            elif m == "majorsixth" or m == "major6" or m == "maj6":
                r = 5.0 / 3.0
            elif m == "minorseventh" or m == "m7" or m == "b7":
                r = 9.0 / 5.0
            elif m == "seventh" or m == "majorseventh" or m == "major7":
                r = 15.0 / 8.0
            elif m == "octave" or m == "oct" or m == "8ve":
                r = 2.0
            else:
                err = String(USAGE_SYM)
                return 0.0
    if not (r >= 0.25 and r <= 4.0):
        err = String("sym interval ratio out of range 1/4..4/1")
        return 0.0
    return r


def _sym_value(r: List[String], i: Int, mut err: String) -> Float32:
    if i >= len(r):
        err = String(USAGE_SYM)
        return 0.0
    var ok = False
    var v = parse_f32(r[i], ok)
    if not ok:
        err = String(USAGE_SYM)
        return 0.0
    return v


def _sym_send_index(l: String) -> Int:
    if l == "amount" or l == "amt" or l == "level" or l == "send":
        return 0
    if l == "mic" or l == "input" or l == "live":
        return 1
    if l == "kanun" or l == "qanun" or l == "melody":
        return 2
    if l == "bass" or l == "sub" or l == "subbass":
        return 3
    if l == "drums" or l == "drum" or l == "kick" or l == "kicks":
        return 4
    return -1


def parse_sym(t: List[String], mut err: String) -> SymChange:
    """commands.md 8.21 parse; t[0] is the head."""
    var c = SymChange()
    err = String()
    var r = List[String]()
    for i in range(1, len(t)):
        r.append(t[i])
    if len(r) == 0:
        c.has_enabled = True
        c.enabled = True
        return c^
    if len(r) >= 2 and is_sym_setting(r[1]) and sym_target(r[0]) >= 0:
        c.target = sym_target(r[0])
        _ = r.pop(0)
    var i = 0
    while i < len(r):
        var l = lower(r[i])
        if l == "on" or l == "off":
            c.has_enabled = True
            c.enabled = l == "on"
            i += 1
        elif l == "decay":
            var v = _sym_value(r, i + 1, err)
            if nbytes(err) > 0:
                return c^
            if not (v >= Float32(0.9) and v <= Float32(0.99999)):
                err = String("sym decay out of range 0.9..0.99999")
                return c^
            c.has_decay = True
            c.decay = v
            i += 2
        elif l == "gain" or l == "drive":
            var v = _sym_value(r, i + 1, err)
            if nbytes(err) > 0:
                return c^
            if not (v >= 0.0 and v <= 512.0):
                err = String("sym gain out of range 0..512")
                return c^
            c.has_drive = True
            c.drive = v
            c.drive_key = l
            i += 2
        elif _sym_send_index(l) >= 0:
            var v = _sym_value(r, i + 1, err)
            if nbytes(err) > 0:
                return c^
            if not (v >= 0.0 and v <= 512.0):
                err = String("sym gain out of range 0..512")
                return c^
            var k = _sym_send_index(l)
            c.has_send[k] = True
            c.send[k] = v
            i += 2
        elif l == "up" or l == "down" or l == "interval" or l == "transpose":
            if i + 1 >= len(r):
                err = String(USAGE_SYM)
                return c^
            var rr = sym_ratio(r[i + 1], err)
            if nbytes(err) > 0:
                return c^
            c.has_interval = True
            c.interval = (1.0 / rr) if l == "down" else rr
            i += 2
        elif l == "harmony" or l == "harm" or l == "chord":
            i += 1
            var count = 0
            c.h_ratio.clear()
            c.h_weight.clear()
            while i < len(r):
                if is_sym_setting(r[i]) and count > 0:
                    break
                var rr = sym_ratio(r[i], err)
                if nbytes(err) > 0:
                    return c^
                i += 1
                var w: Float32 = 1.0
                if i < len(r) and not is_sym_setting(r[i]):
                    var ok = False
                    var wv = parse_f32(r[i], ok)
                    if ok:
                        if not (wv >= 0.0 and wv <= 512.0):
                            err = String("sym harmony weight out of range 0..512")
                            return c^
                        w = wv
                        i += 1
                count += 1
                if count > 8:
                    err = String("sym harmony can contain at most 8 intervals")
                    return c^
                c.h_ratio.append(rr)
                c.h_weight.append(w)
            if count == 0:
                err = String(USAGE_SYM)
                return c^
            c.has_harmony = True
        elif l == "sym" or l == "sympathetics" or l == "tanbura" or l == "tambura":
            i += 1
        else:
            err = String(USAGE_SYM)
            return c^
    return c^


def interval_name(r: Float64) -> String:
    """commands.md 9.3 NAME(r)."""
    var vals: List[Float64] = [1.0, 16.0 / 15.0, 9.0 / 8.0, 6.0 / 5.0, 5.0 / 4.0, 4.0 / 3.0, 45.0 / 32.0, 3.0 / 2.0, 8.0 / 5.0, 5.0 / 3.0, 9.0 / 5.0, 15.0 / 8.0, 2.0]
    var names: List[String] = ["unison", "minor-second", "second", "third", "major-third", "fourth", "tritone", "fifth", "sixth", "major-sixth", "minor-seventh", "seventh", "octave"]
    for i in range(len(vals)):
        if abs(r - vals[i]) <= 0.000001:
            return names[i]
    return fixed(r, 5)


def sym_source(c: SymChange) -> String:
    """commands.md 9.3 SYMSRC."""
    var parts = List[String]()
    parts.append(String("sym"))
    if c.target >= 0:
        parts.append(sym_target_name(c.target))
    if c.has_enabled:
        parts.append(String("on") if c.enabled else String("off"))
    if c.has_decay:
        parts.append("decay " + short32(c.decay))
    if c.has_drive:
        parts.append("drive " + short32(c.drive))
    if c.has_interval:
        if c.interval < 1.0:
            parts.append("down " + interval_name(1.0 / c.interval))
        else:
            parts.append("up " + interval_name(c.interval))
    if c.has_harmony:
        parts.append(String("harmony"))
        for k in range(len(c.h_ratio)):
            var nm = String("root") if abs(c.h_ratio[k] - 1.0) <= 0.000001 else interval_name(c.h_ratio[k])
            parts.append(nm + " " + fixed(Float64(c.h_weight[k]), 2))
    var sn: List[String] = ["amount", "mic", "kanun", "bass", "drums"]
    for k in range(5):
        if c.has_send[k]:
            parts.append(sn[k] + " " + short32(c.send[k]))
    return join(parts, " ")


def sym_plain_source(c: SymChange) -> String:
    """The row source of a plain sym command (commands.md 8.21 table)."""
    var k = c.kind()
    if k == SYM_ON:
        return String("sym on")
    if k == SYM_OFF:
        return String("sym off")
    if k == SYM_DECAY:
        return "sym decay " + short32(c.decay)
    if k == SYM_DRIVE:
        return "sym gain " + short32(c.drive)
    return sym_source(c)


def sym_message(c: SymChange) -> String:
    var k = c.kind()
    if k == SYM_ON:
        return String("sympathetic strings on")
    if k == SYM_OFF:
        return String("sympathetic strings off")
    if k == SYM_DECAY:
        return "sym decay " + fixed(Float64(c.decay), 5)
    if k == SYM_DRIVE:
        return "sym gain " + fixed(Float64(c.drive), 2)
    return sym_source(c)


# ---------------------------------------------------------------- nam rows (parse and source only)

comptime NAM_LOGIN = 0
comptime NAM_LOGOUT = 1
comptime NAM_OFF = 2
comptime NAM_ON = 3
comptime NAM_LS = 4
comptime NAM_SEARCH = 5
comptime NAM_IMPORT = 6
comptime NAM_PIN = 7
comptime NAM_TONE3000 = 8
comptime NAM_GAIN = 9
comptime NAM_INPUT = 10
comptime NAM_LATENCY = 11
comptime NAM_LOAD = 12

comptime ROUTE_LEFT = 0
comptime ROUTE_RIGHT = 1
comptime ROUTE_STEREO = 2


struct NamCmd(Copyable, Movable):
    var kind: Int
    var src: String
    var gain: Float32
    var route: Int        # input route, or the latency route (left/right)
    var value: String     # load: the value; pin: the URL; import: the source; search: the query
    var name: String      # pin, tone3000: the name as typed; import: the name after ` as `
    var has_name: Bool
    var tone_id: UInt64

    def __init__(out self):
        self.kind = NAM_LOAD
        self.src = String()
        self.gain = 1.0
        self.route = ROUTE_STEREO
        self.value = String()
        self.name = String()
        self.has_name = False
        self.tone_id = 0

    def schedulable(self) -> Bool:
        return (self.kind == NAM_OFF or self.kind == NAM_ON or self.kind == NAM_PIN or self.kind == NAM_TONE3000
            or self.kind == NAM_GAIN or self.kind == NAM_INPUT or self.kind == NAM_LOAD)


def sanitize_name(s: String) -> String:
    """nam.md 2.2 sanitize."""
    var t = trim(s)
    var m = String()
    for cp in t.codepoints():
        var c = cp.to_u32()
        if (c >= 65 and c <= 90) or (c >= 97 and c <= 122) or (c >= 48 and c <= 57) or c == 45 or c == 95 or c == 46:
            m += String(cp)
        elif is_ws_cp(c):
            m += "-"
    m = _strip_dot_dash(m)
    if nbytes(m) > 64:
        m = substr(m, 0, 64)
    return _strip_dot_dash(m)


def _strip_dot_dash(s: String) -> String:
    var a = 0
    var b = nbytes(s)
    while a < b and (byte_at(s, a) == 46 or byte_at(s, a) == 45):
        a += 1
    while b > a and (byte_at(s, b - 1) == 46 or byte_at(s, b - 1) == 45):
        b -= 1
    return substr(s, a, b)


def _rfind_as(r: String) -> Int:
    var b = r.as_bytes()
    var i = len(b) - 4
    while i >= 0:
        if b[i] == 32 and b[i + 1] == 97 and b[i + 2] == 115 and b[i + 3] == 32:
            return i
        i -= 1
    return -1


def _after_first_token(s: String) -> String:
    """The text after the first token, trimmed."""
    var off = 0
    var seen = False
    for cp in s.codepoints():
        var w = is_ws_cp(cp.to_u32())
        if seen and w:
            break
        if not w:
            seen = True
        off += String(cp).byte_length()
    return trim(substr(s, off, nbytes(s)))


def parse_nam(part: String, mut err: String) -> NamCmd:
    """nam.md 1.1 (commands.md 8.22): kind, row source, gain and route."""
    var c = NamCmd()
    err = String()
    var rest = _after_first_token(trim(part))
    if nbytes(rest) == 0:
        err = String(USAGE_NAM)
        return c^
    var t = tokens(rest)
    var kw = lower(t[0])
    var after = _after_first_token(rest)
    if kw == "login":
        c.kind = NAM_LOGIN
    elif kw == "logout":
        c.kind = NAM_LOGOUT
    elif kw == "off":
        c.kind = NAM_OFF
        c.src = String("nam off")
    elif kw == "on":
        c.kind = NAM_ON
        c.src = String("nam on")
    elif kw == "ls" or kw == "list":
        c.kind = NAM_LS
    elif kw == "search" or kw == "find":
        c.kind = NAM_SEARCH
        c.value = after
        if nbytes(after) == 0:
            err = String("usage: nam search <amp, artist, or tone>; describe the capture to find")
    elif kw == "import" or kw == "pull":
        c.kind = NAM_IMPORT
        if nbytes(after) == 0:
            err = String("usage: nam import <FILENAME.nam|URL> [as name]; type a real .nam file name or URL after nam import")
        else:
            c.value = after
            var k = _rfind_as(after)
            if k >= 0:
                var src = trim(substr(after, 0, k))
                var name = trim(substr(after, k + 4, nbytes(after)))
                c.value = src
                c.name = name
                c.has_name = True
                if nbytes(name) == 0:
                    err = String("usage: nam import <FILENAME.nam|URL> as name; type a cache name after as")
                elif nbytes(src) == 0:
                    err = String("usage: nam import <FILENAME.nam|URL> [as name]; type a real .nam file name or URL after nam import")
    elif kw == "pin" or kw == "require":
        c.kind = NAM_PIN
        var k = _rfind_as(after)
        if nbytes(after) == 0 or k < 0:
            err = String("usage: nam pin <direct-.nam-URL> as <name>")
            return c^
        var url = trim(substr(after, 0, k))
        if not (url.startswith("https://") or url.startswith("http://")):
            err = String("nam pin requires a direct http(s) model URL")
            return c^
        var name = trim(substr(after, k + 4, nbytes(after)))
        if nbytes(name) == 0:
            err = String("nam pin needs a stable name after `as`")
            return c^
        c.value = url
        c.name = name
        c.has_name = True
        c.src = "nam pin " + url + " as " + sanitize_name(name)
    elif kw == "tone3000" or kw == "t3k":
        c.kind = NAM_TONE3000
        if len(t) != 4 or lower(t[2]) != "as":
            err = String("usage: nam tone3000 <tone-id> as <name>")
            return c^
        var ok = False
        var id = parse_uint(t[1], ok)
        if not ok:
            err = String("TONE3000 tone ID must be a number")
            return c^
        c.tone_id = id
        c.name = t[3]
        c.has_name = True
        c.src = "nam tone3000 " + String(id) + " as " + sanitize_name(t[3])
    elif kw == "gain" or kw == "drive":
        c.kind = NAM_GAIN
        if len(t) < 2:
            err = String("usage: nam gain <0..100>; type a number after nam gain")
            return c^
        var ok = False
        var g = parse_plain_decimal_f32(t[1], ok)
        if not ok:
            err = "bad NAM gain '" + t[1] + "'; type a number from 0 to 100"
            return c^
        if not (g >= 0.0 and g <= 100.0):
            err = "NAM gain " + short32(g) + " out of range 0..100; use nam gain <0..100>"
            return c^
        c.gain = g
        c.src = "nam gain " + short32(g)
    elif kw == "input" or kw == "in":
        c.kind = NAM_INPUT
        var w = lower(t[1]) if len(t) >= 2 else String()
        if w == "left" or w == "l" or w == "1":
            c.route = ROUTE_LEFT
            c.src = String("nam input left")
        elif w == "right" or w == "r" or w == "2":
            c.route = ROUTE_RIGHT
            c.src = String("nam input right")
        elif w == "stereo" or w == "both" or w == "lr":
            c.route = ROUTE_STEREO
            c.src = String("nam input stereo")
        else:
            err = String("usage: nam input <left|right|stereo>")
    elif kw == "latency":
        c.kind = NAM_LATENCY
        c.route = ROUTE_LEFT
        if len(t) >= 2:
            var w = lower(t[1])
            if w == "right" or w == "r" or w == "2":
                c.route = ROUTE_RIGHT
            elif not (w == "left" or w == "l" or w == "1"):
                err = String("usage: nam latency <left|right>")
    elif kw == "load":
        c.kind = NAM_LOAD
        if nbytes(after) == 0:
            err = String("usage: nam load <model.nam|cached-name|URL>; type a .nam path, cached name, or URL after nam load")
            return c^
        c.value = after
        c.src = "nam " + after
    else:
        c.kind = NAM_LOAD
        c.value = rest
        c.src = "nam " + rest
    return c^
