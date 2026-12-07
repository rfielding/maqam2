# Synthesis (synthesis.md): voices sample by sample (5), the preallocated voice pool (6) and the
# sympathetic strings (7). Spawning (3) lives in the engine, which knows the frame.

from std.math import sin, cos, exp, tanh, sqrt, pow, floor, log2
from rng import Rng
from num import clampf
from settings import SymChange, WAVE_SIN, WAVE_TRI, WAVE_SQU, WAVE_SAW

comptime TAU64: Float64 = 6.283185307179586
comptime TAU32: Float32 = 6.2831855
comptime QPI32: Float32 = 0.7853982

comptime V_KANUN = 0
comptime V_BASS = 1
comptime V_KICK = 2
comptime V_SNARE = 3
comptime V_CRASH = 4
comptime V_PCT = 5

comptime POOL_CAP = 1024
comptime WAVE_NONE = -1


def voice_name(k: Int) -> String:
    var n: List[String] = ["kanun", "bass", "kick", "snare", "crash", "phrase-change-tom"]
    return n[k]


def default_gain(k: Int) -> Float32:
    if k == V_KICK:
        return 0.65
    if k == V_SNARE:
        return 0.28
    if k == V_CRASH:
        return 0.42
    if k == V_PCT:
        return 0.50
    if k == V_KANUN:
        return 0.20
    return 0.50


@fieldwise_init
struct Voice(Copyable, Movable):
    var kind: Int
    var age: Int
    var freq: Float64
    var phase: Float64
    var sus: Float64
    var gain: Float32
    var pan: Float32
    var pl: Float32   # cos32((pan + 1) * QPI32)
    var pr: Float32   # sin32((pan + 1) * QPI32)
    var done: Bool


def make_voice(kind: Int, freq: Float64, sus: Float64, gain: Float32, pan: Float32) -> Voice:
    var a = (pan + Float32(1.0)) * QPI32
    return Voice(kind, 0, freq, 0.0, sus, gain, pan, cos(a), sin(a), False)


def wave_value(phase: Float64, wave: Int) -> Float32:
    """synthesis.md 5.1 W(phase) with an override."""
    var p = phase - floor(phase)
    if wave == WAVE_TRI:
        return Float32(1.0 - 4.0 * abs(p - 0.5))
    if wave == WAVE_SQU:
        return Float32(1.0) if p < 0.5 else Float32(-1.0)
    if wave == WAVE_SAW:
        return Float32(2.0 * p - 1.0)
    return Float32(sin(p * TAU64))


def kanun_amp(t: Float64, sus: Float64) -> Float64:
    """synthesis.md 5: the kanun envelope at age t seconds (conformance test 12)."""
    if t < 0.015:
        return t / 0.015
    elif t < 0.20:
        return 1.0 - ((t - 0.015) / 0.185) * 0.5
    elif t < sus:
        return 0.50
    elif t < sus + 0.5:
        return max(0.5 * (1.0 - (t - sus) / 0.5), 0.0)
    return 0.0


def sample_voice(mut v: Voice, dt: Float64, wave: Int, mut r: Rng) -> Float32:
    """synthesis.md 5: one sample of a voice (out before panning); sets done on the last."""
    var t = Float64(v.age) * dt
    var osc: Float32 = 0.0
    var amp: Float32 = 0.0
    var fin = False
    if v.kind == V_KICK:
        var f = v.freq * (1.0 + 1.8 * exp(-t * 12.0))
        v.phase = v.phase + f * dt
        osc = wave_value(v.phase, wave) if wave != WAVE_NONE else Float32(sin(v.phase * TAU64))
        amp = Float32(exp(-t * 7.0))
        fin = t > 0.55
    elif v.kind == V_PCT:
        var f = v.freq * 3.0 * (1.0 + 1.5 * exp(-t * 20.0))
        v.phase = v.phase + f * dt
        osc = Float32(sin(v.phase * TAU64))
        amp = Float32(exp(-t * 14.0))
        fin = t > 0.25
    elif v.kind == V_SNARE:
        osc = r.rand_signed()
        amp = Float32(exp(-t * 28.0))
        fin = t > 0.14
    elif v.kind == V_CRASH:
        v.phase = v.phase + (v.freq * 10.0) * dt
        var shimmer = Float32(sin(v.phase * TAU64))
        var noise = r.rand_signed()
        osc = noise * Float32(0.7) + shimmer * Float32(0.3)
        if t < 0.004:
            amp = Float32(t / 0.004)
        else:
            amp = Float32(exp(-t * 5.0))
        fin = t > 0.80
    elif v.kind == V_KANUN:
        v.phase = v.phase + v.freq * dt
        if wave != WAVE_NONE:
            osc = wave_value(v.phase, wave)
        else:
            var p = v.phase * TAU64
            osc = Float32((sin(p) + sin(2.0 * p) * 0.25) + sin(3.0 * p) * 0.10) / Float32(1.35)
        var sus = v.sus
        amp = Float32(kanun_amp(t, sus))
        fin = t > sus + 0.55
    else:
        v.phase = v.phase + v.freq * dt
        osc = wave_value(v.phase, wave) if wave != WAVE_NONE else Float32(sin(v.phase * TAU64))
        var sus = v.sus
        var a: Float64
        if t < 0.10:
            a = t / 0.10
        elif t < sus:
            a = 1.0
        elif t < sus + 0.20:
            a = max(1.0 - (t - sus) / 0.20, 0.0)
        else:
            a = 0.0
        amp = Float32(a)
        fin = t > sus + 0.25
    v.age += 1
    if fin:
        v.done = True
    return clampf(((osc * amp) * v.gain) * Float32(1.0), -1.0, 1.0)


struct Pool(Movable):
    var v: List[Voice]
    var n: Int

    def __init__(out self):
        self.v = List[Voice](capacity=POOL_CAP)
        for _ in range(POOL_CAP):
            self.v.append(make_voice(V_KICK, 0.0, 0.0, 0.0, 0.0))
        self.n = 0

    def add(mut self, var voice: Voice) -> Bool:
        if self.n >= POOL_CAP:
            return False
        self.v[self.n] = voice^
        self.n += 1
        return True

    def remove_done(mut self):
        var w = 0
        for i in range(self.n):
            if not self.v[i].done:
                if w != i:
                    self.v[w] = self.v[i].copy()
                w += 1
        self.n = w

    def clear(mut self):
        self.n = 0


# ---------------------------------------------------------------- the sympathetic strings (7)

comptime MODE_CAP = 256
comptime TARGET_MODES = 64
comptime CAND_CAP = 576
comptime CONTROL_RATE = 32

comptime CENTS8_LO: Float32 = 0.99538824   # 2^(-8/1200)
comptime CENTS8_HI: Float32 = 1.0046330    # 2^(8/1200)


@fieldwise_init
struct Mode(Copyable, Movable):
    var freq: Float32
    var coupling: Float32
    var targeted: Bool
    var mphase: Float32
    var mrate: Float32
    var y1: Float32
    var y2: Float32
    var coef: Float32
    var rad: Float32


def near8(q: Float32, f: Float32) -> Bool:
    """1200 |log2(q / f)| < 8, as a ratio test."""
    var r = q / f
    return r > CENTS8_LO and r < CENTS8_HI


def fract32(x: Float32) -> Float32:
    return x - Float32(Int(x)) if x >= 0.0 else x - (-Float32(Int(-x)))


struct Partition(Movable):
    var modes: List[Mode]
    var n: Int
    var enabled: Bool
    var amount: Float32
    var decay: Float32
    var gain: Float32
    var env: Float32
    var prev_env: Float32
    var floor_: Float32
    var gate: Float32
    var prev_in: Float32
    var dirty: Bool
    var untargeted: Int
    var silent: Bool    # every mode's y1 and y2 are exactly 0
    var pending: Int    # samples skipped while silent and undriven (drift phase owed)

    def __init__(out self, amount: Float32):
        self.modes = List[Mode](capacity=MODE_CAP)
        for _ in range(MODE_CAP):
            self.modes.append(Mode(0.0, 0.0, False, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0))
        self.n = 0
        self.enabled = True
        self.amount = amount
        self.decay = 0.999
        self.gain = 2.0
        self.env = 0.0
        self.prev_env = 0.0
        self.floor_ = 0.002
        self.gate = 0.0
        self.prev_in = 0.0
        self.dirty = True
        self.untargeted = 0
        self.silent = True
        self.pending = 0

    def reset(mut self, amount: Float32):
        self.n = 0
        self.enabled = True
        self.amount = amount
        self.decay = 0.999
        self.gain = 2.0
        self.env = 0.0
        self.prev_env = 0.0
        self.floor_ = 0.002
        self.gate = 0.0
        self.prev_in = 0.0
        self.dirty = True
        self.untargeted = 0
        self.silent = True
        self.pending = 0

    def has_energy(self) -> Bool:
        if self.silent:
            return False
        for i in range(self.n):
            if max(abs(self.modes[i].y1), abs(self.modes[i].y2)) > Float32(0.00001):
                return True
        return False

    def coefficients(mut self, sr32: Float32):
        """drift, pole radius and coefficient of every mode (at the control rate)."""
        var expo = Float32(1.0) / (sr32 * Float32(0.001))
        for i in range(self.n):
            ref m = self.modes[i]
            var drift = sin(m.mphase) * Float32(1.7)
            var fs = m.freq * pow(Float32(2.0), drift / Float32(1200.0))
            var fd = sqrt(max(fs / Float32(440.0), Float32(0.5)))
            var rad = pow(self.decay, fd * expo)
            m.rad = rad
            m.coef = (Float32(2.0) * rad) * cos((TAU32 * fs) / sr32)
        self.dirty = False

    def retune(mut self, cf: List[Float32], ca: List[Float32], nk: Int, sr32: Float32):
        for i in range(self.n):
            self.modes[i].targeted = False
        for c in range(nk):
            var q = cf[c]
            var a = ca[c]
            var found = -1
            for i in range(self.n):
                if near8(q, self.modes[i].freq):
                    found = i
                    break
            if found >= 0:
                self.modes[found].freq = q
                self.modes[found].coupling = a
                self.modes[found].targeted = True
            else:
                if self.n >= MODE_CAP:
                    var qi = -1
                    var qv: Float32 = 0.0
                    for i in range(self.n):
                        if not self.modes[i].targeted:
                            var e = max(abs(self.modes[i].y1), abs(self.modes[i].y2))
                            if qi < 0 or e < qv:
                                qi = i
                                qv = e
                    for i in range(qi, self.n - 1):
                        self.modes[i] = self.modes[i + 1].copy()
                    self.n -= 1
                var mph = fract32(q * Float32(0.071)) * TAU32
                var mr = Float32(0.08) + fract32(q * Float32(0.013)) * Float32(0.24)
                self.modes[self.n] = Mode(q, a, True, mph, mr, 0.0, 0.0, 0.0, 0.0)
                self.n += 1
        var u = 0
        for i in range(self.n):
            if not self.modes[i].targeted:
                u += 1
        self.untargeted = u
        self.dirty = True

    def process(mut self, x: Float32, sr32: Float32, recompute: Bool) -> Float32:
        var d = tanh(x * self.gain)
        var m = abs(d)
        self.env = self.env + (m - self.env) * Float32(0.0025)
        var onset = max(self.env - self.prev_env, Float32(0.0))
        self.prev_env = self.env
        if self.env < self.floor_ * Float32(2.0):
            self.floor_ = self.floor_ + (self.env - self.floor_) * Float32(0.0002)
        self.floor_ = clampf(self.floor_, 0.00005, 0.05)
        var thr = max(self.floor_ * Float32(3.5), Float32(0.0015))
        var want: Float32 = 1.0 if self.env > thr else 0.0
        var rate: Float32 = 0.01 if want > self.gate else 0.0008
        self.gate = self.gate + (want - self.gate) * rate
        var edge = d - self.prev_in
        self.prev_in = d
        var sus_x = (d * Float32(0.72) + edge * Float32(3.5)) * self.gate
        var strike = onset * Float32(300.0)
        if self.n == 0:
            return 0.0
        if self.silent and sus_x == 0.0 and strike == 0.0:
            # Silent and undriven: every resonator stays exactly 0 and so does the output; only
            # the drift phase would move, and it is advanced in one step when the partition
            # next runs (substitution: skipped silent partitions).
            self.pending += 1
            return 0.0
        var inc = (Float32(self.pending + 1) * TAU32) / sr32
        self.pending = 0
        for i in range(self.n):
            ref md = self.modes[i]
            var ph = md.mphase + inc * md.mrate
            if ph >= TAU32:
                ph = ph - TAU32 * Float32(Int(ph / TAU32))
            md.mphase = ph
        if recompute or self.dirty:
            self.coefficients(sr32)
        var sum: Float32 = 0.0
        var all_zero = True
        var any_quiet_untargeted = False
        for i in range(self.n):
            ref md = self.modes[i]
            var drv: Float32 = 0.0
            if md.targeted:
                drv = sus_x * (Float32(1.0) - md.rad) + strike * Float32(0.003)
            var y = ((md.coef * md.y1) - ((md.rad * md.rad) * md.y2)) + (drv * md.coupling)
            md.y2 = md.y1
            md.y1 = clampf(y, -4.0, 4.0) if abs(y) >= Float32(1e-30) else Float32(0.0)
            sum = sum + md.y1 * md.coupling
            if md.y1 != 0.0 or md.y2 != 0.0:
                all_zero = False
            if not md.targeted and max(abs(md.y1), abs(md.y2)) <= Float32(0.00001):
                any_quiet_untargeted = True
        self.silent = all_zero
        var raw = (sum / Float32(8.0)) * Float32(0.65)
        var out = tanh(raw + tanh(raw * Float32(3.0)) * Float32(0.22))
        if any_quiet_untargeted:
            var w = 0
            for i in range(self.n):
                var keep = self.modes[i].targeted or max(abs(self.modes[i].y1), abs(self.modes[i].y2)) > Float32(0.00001)
                if keep:
                    if w != i:
                        self.modes[w] = self.modes[i].copy()
                    w += 1
            self.n = w
            var u = 0
            for i in range(self.n):
                if not self.modes[i].targeted:
                    u += 1
            self.untargeted = u
        return out


struct SymBank(Movable):
    var parts: List[Partition]   # mic, kanun, bass, drums
    var on: Bool
    var targets: List[Float64]
    var interval: Float64
    var h_ratio: List[Float64]
    var h_weight: List[Float32]
    var wf: List[Float64]
    var ww: List[Float32]
    var cf: List[Float32]
    var ca: List[Float32]
    var tuned_id: Int
    var sr32: Float32

    def __init__(out self, sr: Float64):
        self.parts = List[Partition]()
        self.parts.append(Partition(1.0))
        self.parts.append(Partition(0.0))
        self.parts.append(Partition(0.0))
        self.parts.append(Partition(0.0))
        self.on = False
        self.targets = List[Float64](capacity=1024)
        self.interval = 1.0
        self.h_ratio = List[Float64](capacity=8)
        self.h_weight = List[Float32](capacity=8)
        self.wf = List[Float64](capacity=4096)
        self.ww = List[Float32](capacity=4096)
        self.cf = List[Float32](capacity=CAND_CAP)
        self.ca = List[Float32](capacity=CAND_CAP)
        self.tuned_id = -2
        self.sr32 = Float32(sr)

    def reset(mut self):
        """The session reset: a bank in the default state, with no modes."""
        self.parts[0].reset(1.0)
        self.parts[1].reset(0.0)
        self.parts[2].reset(0.0)
        self.parts[3].reset(0.0)
        self.on = False
        self.targets.clear()
        self.interval = 1.0
        self.h_ratio.clear()
        self.h_weight.clear()
        self.tuned_id = -2

    def has_energy(self) -> Bool:
        for i in range(4):
            if self.parts[i].has_energy():
                return True
        return False

    def set_targets(mut self, scale: List[Float64]):
        self.targets.clear()
        for f in scale:
            if len(self.targets) < 1024:
                self.targets.append(f)
        self.retune()

    def retune(mut self):
        """7.2: weighted list, partials, the 64 lowest candidates, then each partition's modes."""
        self.wf.clear()
        self.ww.clear()
        if len(self.h_ratio) == 0:
            for t in self.targets:
                self.wf.append(t * self.interval)
                self.ww.append(1.0)
            if len(self.targets) > 0:
                var x0 = self.targets[0] * self.interval
                self.wf.append((x0 * 4.0) / 3.0)
                self.ww.append(1.0)
                self.wf.append((x0 * 3.0) / 2.0)
                self.ww.append(1.0)
        else:
            var W: Float32 = 0.0
            for w in self.h_weight:
                W += max(w, Float32(0.0))
            W = max(W, Float32(1.0))
            for t in self.targets:
                for j in range(len(self.h_ratio)):
                    if len(self.wf) < 4096:
                        self.wf.append(t * self.h_ratio[j])
                        self.ww.append(max(self.h_weight[j], Float32(0.0)) / W)
        self.cf.clear()
        self.ca.clear()
        comptime ks = SIMD[DType.float32, 16](1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 0, 0, 0, 0, 0, 0, 0)
        comptime cs = SIMD[DType.float32, 16](1.00, 0.92, 0.78, 0.66, 0.56, 0.46, 0.38, 0.30, 0.24, 0, 0, 0, 0, 0, 0, 0)
        for i in range(len(self.wf)):
            var fr = self.wf[i]
            var w = max(self.ww[i], Float32(0.0))
            if w <= Float32(1.1920929e-7):
                continue
            if not (fr > 0.0) or fr - fr != 0.0:
                continue
            var h = Float32(fr)
            if h == 0.0 or h - h != 0.0:
                continue
            while h >= 320.0:
                h = h * Float32(0.5)
            while h < 320.0:
                h = h * Float32(2.0)
            for p in range(9):
                var q = h * ks[p]
                if q > 4500.0:
                    continue
                var c2 = cs[p] * w
                var found = -1
                for c in range(len(self.cf)):
                    if near8(q, self.cf[c]):
                        found = c
                        break
                if found >= 0:
                    self.ca[found] = self.ca[found] + c2
                elif len(self.cf) < CAND_CAP:
                    self.cf.append(q)
                    self.ca.append(c2)
        for i in range(1, len(self.cf)):
            var k = i
            while k > 0 and self.cf[k] < self.cf[k - 1]:
                var tf = self.cf[k]
                self.cf[k] = self.cf[k - 1]
                self.cf[k - 1] = tf
                var ta = self.ca[k]
                self.ca[k] = self.ca[k - 1]
                self.ca[k - 1] = ta
                k -= 1
        var nk = min(len(self.cf), TARGET_MODES)
        for p in range(4):
            self.parts[p].retune(self.cf, self.ca, nk, self.sr32)

    def apply(mut self, c: SymChange):
        """7.1: a sym change."""
        var t = c.target
        var whole = t < 0 or t == 0
        if c.has_enabled:
            # no target: the master enable; `all` names the four partitions (commands.md gap 26)
            if t < 0:
                self.on = c.enabled
            elif t == 0:
                for p in range(4):
                    self.parts[p].enabled = c.enabled
            else:
                self.parts[t - 1].enabled = c.enabled
        for p in range(4):
            if whole or p == t - 1:
                if c.has_decay:
                    self.parts[p].decay = clampf(c.decay, 0.9, 0.99999)
                    self.parts[p].dirty = True
                if c.has_drive:
                    self.parts[p].gain = clampf(c.drive, 0.0, 512.0)
                if c.has_send[0]:
                    self.parts[p].amount = clampf(c.send[0], 0.0, 512.0)
        for p in range(4):
            if c.has_send[p + 1]:
                self.parts[p].amount = clampf(c.send[p + 1], 0.0, 512.0)
        var re = False
        if c.has_interval:
            self.interval = c.interval
            self.h_ratio.clear()
            self.h_weight.clear()
            re = True
        if c.has_harmony:
            self.h_ratio.clear()
            self.h_weight.clear()
            for k in range(len(c.h_ratio)):
                self.h_ratio.append(c.h_ratio[k])
                self.h_weight.append(c.h_weight[k])
            re = True
        if re:
            self.retune()

    def set_decay(mut self, d: Float32):
        for p in range(4):
            self.parts[p].decay = clampf(d, 0.9, 0.99999)
            self.parts[p].dirty = True

    def set_gain(mut self, g: Float32):
        for p in range(4):
            self.parts[p].gain = clampf(g, 0.0, 512.0)

    def process(mut self, mic: Float32, kanun: Float32, bass: Float32, drums: Float32, frame: Int) -> Float32:
        """One sample: the four partitions excited (7.4) and summed."""
        var rc = frame % CONTROL_RATE == 0
        var xs = SIMD[DType.float32, 4](mic, kanun, bass, drums)
        var out: Float32 = 0.0
        for p in range(4):
            var x: Float32 = 0.0
            if self.on and self.parts[p].enabled:
                x = xs[p] * self.parts[p].amount
            out = out + self.parts[p].process(x, self.sr32, rc)
        return out
