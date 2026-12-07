# The signal chain's processors (signal-chain.md 1.2, 3): the ladder VCF, flanger, chorus,
# ping-pong delay, the reverb (registry markdown `reverb`, signal-chain.md 3.5), the cabinet, and
# the soft clip (synthesis.md 8). All memory is allocated by the constructors, before audio starts;
# nothing here allocates per sample.

from std.math import exp, tanh, sin, sqrt, ceil, floor
from num import clampf, round_half_away, round32_half_away

comptime TAU32: Float32 = 6.2831855
comptime PI32: Float32 = 3.1415927


def soft_clip(x: Float32) -> Float32:
    """synthesis.md 8: tanh(d + 0.2 d^3), d = 0.85 x."""
    var d = x * Float32(0.85)
    var y = d + Float32(0.2) * ((d * d) * d)
    return tanh(y)


# ---------------------------------------------------------------- ladder (1.2)

struct Ladder(Copyable, Movable):
    var cs: Float32
    var ct: Float32
    var res: Float32
    var drive: Float32
    var z1: Float32
    var z2: Float32
    var z3: Float32
    var z4: Float32
    var a_s: Float32
    var sr: Float32

    def __init__(out self, sr: Float32):
        self.sr = sr
        self.cs = 1200.0
        self.ct = 1200.0
        self.res = 0.35
        self.drive = 1.5
        self.z1 = 0.0
        self.z2 = 0.0
        self.z3 = 0.0
        self.z4 = 0.0
        self.a_s = exp(Float32(-1.0) / (Float32(0.005) * sr))

    def update(mut self, cutoff: Float32, res: Float32, drive: Float32):
        self.ct = clampf(cutoff, 10.0, self.sr * Float32(0.45))
        self.res = clampf(res, 0.0, 0.98)
        self.drive = clampf(drive, 0.1, 12.0)

    def set(mut self, cutoff: Float32, res: Float32, drive: Float32):
        self.update(cutoff, res, drive)
        self.reset()

    def reset(mut self):
        self.z1 = 0.0
        self.z2 = 0.0
        self.z3 = 0.0
        self.z4 = 0.0

    def process(mut self, x: Float32) -> Float32:
        self.cs = self.ct + self.a_s * (self.cs - self.ct)
        var fc = clampf(self.cs, 10.0, self.sr * Float32(0.45))
        var g = clampf(Float32(1.0) - exp((-TAU32 * fc) / self.sr), 0.0001, 0.98)
        var k = self.res * Float32(1.65)
        var u = clampf(x - k * self.z4, -8.0, 8.0)
        var y = tanh(u * self.drive)
        self.z1 = self.z1 + g * (y - self.z1)
        self.z1 = self.z1 * Float32(0.9995)
        y = tanh(self.z1)
        self.z2 = self.z2 + g * (y - self.z2)
        self.z2 = self.z2 * Float32(0.9995)
        y = tanh(self.z2)
        self.z3 = self.z3 + g * (y - self.z3)
        self.z3 = self.z3 * Float32(0.9995)
        y = tanh(self.z3)
        self.z4 = self.z4 + g * (y - self.z4)
        self.z4 = self.z4 * Float32(0.9995)
        y = self.z4
        var makeup = Float32(1.0) + Float32(0.15) * self.res
        return clampf(y * makeup, -1.0, 1.0)


struct StereoFilter(Copyable, Movable):
    var l: Ladder
    var r: Ladder

    def __init__(out self, sr: Float32):
        self.l = Ladder(sr)
        self.r = Ladder(sr)

    def set(mut self, c: Float32, q: Float32, d: Float32):
        self.l.set(c, q, d)
        self.r.set(c, q, d)

    def update(mut self, c: Float32, q: Float32, d: Float32):
        self.l.update(c, q, d)
        self.r.update(c, q, d)

    def reset(mut self):
        self.l.reset()
        self.r.reset()


# ---------------------------------------------------------------- delay helpers (3.1)

def frac_read(buf: List[Float32], pos: Int, d: Float32) -> Float32:
    var L = len(buf)
    var r = Float32(pos) - d
    if r < 0.0:
        r = r + Float32(L)
    var fr = floor(r)
    var i0 = Int(fr) % L
    var i1 = (i0 + 1) % L
    var frac = r - fr
    return buf[i0] * (Float32(1.0) - frac) + buf[i1] * frac


def lfo_advance(phase: Float32, rate: Float32, sr: Float32) -> Float32:
    var nx = phase + (TAU32 * rate) / sr
    if nx >= TAU32:
        nx = nx - TAU32
    return nx


struct Flanger(Movable):
    var fl: List[Float32]
    var fr: List[Float32]
    var pos: Int
    var phase: Float32
    var sr: Float32

    def __init__(out self, sr: Float32):
        self.sr = sr
        var L = Int(ceil(sr * Float32(0.025))) + 4
        self.fl = List[Float32](length=L, fill=0.0)
        self.fr = List[Float32](length=L, fill=0.0)
        self.pos = 0
        self.phase = 0.0

    def clear(mut self):
        for i in range(len(self.fl)):
            self.fl[i] = 0.0
            self.fr[i] = 0.0
        self.pos = 0
        self.phase = 0.0

    def process(mut self, mut l: Float32, mut r: Float32, rate: Float32, depth: Float32, delay_ms: Float32, feedback: Float32, mix: Float32):
        var L = len(self.fl)
        var lfo = Float32(0.5) + Float32(0.5) * sin(self.phase)
        var base = delay_ms * self.sr * Float32(0.001)
        var sweep = base * depth
        var d = clampf(base + sweep * (lfo - Float32(0.5)) * Float32(2.0), 1.0, Float32(L) - Float32(2.0))
        var wl = frac_read(self.fl, self.pos, d)
        var wr = frac_read(self.fr, self.pos, d)
        self.fl[self.pos] = clampf(l + wl * feedback, -1.0, 1.0)
        self.fr[self.pos] = clampf(r + wr * feedback, -1.0, 1.0)
        self.pos = (self.pos + 1) % L
        self.phase = lfo_advance(self.phase, rate, self.sr)
        var dry = Float32(1.0) - mix
        l = clampf(l * dry + wl * mix, -1.0, 1.0)
        r = clampf(r * dry + wr * mix, -1.0, 1.0)


struct Chorus(Movable):
    var cl: List[Float32]
    var cr: List[Float32]
    var pos: Int
    var phase: Float32
    var sr: Float32

    def __init__(out self, sr: Float32):
        self.sr = sr
        var L = Int(ceil(sr * Float32(0.060))) + 4
        self.cl = List[Float32](length=L, fill=0.0)
        self.cr = List[Float32](length=L, fill=0.0)
        self.pos = 0
        self.phase = 0.0

    def clear(mut self):
        for i in range(len(self.cl)):
            self.cl[i] = 0.0
            self.cr[i] = 0.0
        self.pos = 0
        self.phase = 0.0

    def process(mut self, mut l: Float32, mut r: Float32, rate: Float32, depth: Float32, delay_ms: Float32, mix: Float32):
        var L = len(self.cl)
        var lfo_l = Float32(0.5) + Float32(0.5) * sin(self.phase)
        var lfo_r = Float32(0.5) + Float32(0.5) * sin(self.phase + PI32 * Float32(0.67))
        var base = delay_ms * self.sr * Float32(0.001)
        var sweep = base * depth * Float32(0.75)
        var dl = clampf(base + sweep * (lfo_l - Float32(0.5)) * Float32(2.0), 1.0, Float32(L) - Float32(2.0))
        var dr = clampf(base + sweep * (lfo_r - Float32(0.5)) * Float32(2.0), 1.0, Float32(L) - Float32(2.0))
        var wl = frac_read(self.cl, self.pos, dl)
        var wr = frac_read(self.cr, self.pos, dr)
        self.cl[self.pos] = l
        self.cr[self.pos] = r
        self.pos = (self.pos + 1) % L
        self.phase = lfo_advance(self.phase, rate, self.sr)
        l = clampf(l * (Float32(1.0) - mix) + wl * mix, -1.0, 1.0)
        r = clampf(r * (Float32(1.0) - mix) + wr * mix, -1.0, 1.0)


struct PingPong(Movable):
    var pl: List[Float32]
    var pr: List[Float32]
    var pos: Int
    var n_pp: Int
    var sr: Float32

    def __init__(out self, sr: Float32):
        self.sr = sr
        var L = Int(ceil(sr * Float32(2.0))) + 1
        self.pl = List[Float32](length=L, fill=0.0)
        self.pr = List[Float32](length=L, fill=0.0)
        self.pos = 0
        self.n_pp = 1

    def set_time(mut self, time: Float32):
        """2.1 (1): n_pp = clamp(round(time * sr_f), 1, L_pp - 1)."""
        var L = len(self.pl)
        var n = Int(round32_half_away(time * self.sr))
        self.n_pp = max(1, min(n, L - 1))

    def clear(mut self):
        for i in range(len(self.pl)):
            self.pl[i] = 0.0
            self.pr[i] = 0.0
        self.pos = 0

    def process(mut self, mut l: Float32, mut r: Float32, feedback: Float32, mix: Float32):
        var L = len(self.pl)
        var j = (self.pos + L - self.n_pp) % L
        var a = self.pl[j]
        var b = self.pr[j]
        self.pl[self.pos] = clampf(l + b * feedback, -1.0, 1.0)
        self.pr[self.pos] = clampf(r + a * feedback, -1.0, 1.0)
        self.pos = (self.pos + 1) % L
        l = clampf(l + a * mix, -1.0, 1.0)
        r = clampf(r + b * mix, -1.0, 1.0)


# ---------------------------------------------------------------- reverb (3.5)

def flush(v: Float32) -> Float32:
    if abs(v) < Float32(1e-15):
        return 0.0
    return v


def delay_len(ms: Float64, sr: Float64) -> Int:
    return max(1, Int(round_half_away((ms * sr) / 1000.0)))


struct DelayLine(Copyable, Movable):
    var buf: List[Float32]
    var p: Int

    def __init__(out self, n: Int):
        self.buf = List[Float32](length=n, fill=0.0)
        self.p = 0

    def clear(mut self):
        for i in range(len(self.buf)):
            self.buf[i] = 0.0
        self.p = 0


struct Reverb(Movable):
    var sr: Float64
    var a: Float32
    var c: Float32
    var g: List[Float32]
    var k: Float32
    var ap: List[DelayLine]   # 0..3 left, 4..7 right
    var lines: List[DelayLine]
    var z: List[Float32]
    var hp: List[Float32]     # per channel: x1, y1, x2, y2 (left 0..3, right 4..7)
    var decay: Float32

    def __init__(out self, sr: Float64):
        from std.math import pi
        self.sr = sr
        self.a = Float32(exp(-2.0 * pi * 120.0 / sr))
        self.c = Float32(1.0 - exp(-2.0 * pi * 5000.0 / sr))
        self.ap = List[DelayLine]()
        var apms: List[Float64] = [4.77, 3.59, 12.73, 9.31]
        for i in range(4):
            self.ap.append(DelayLine(delay_len(apms[i], sr)))
        for i in range(4):
            self.ap.append(DelayLine(delay_len(1.07 * apms[i], sr)))
        self.lines = List[DelayLine]()
        var tms: List[Float64] = [29.7, 37.1, 41.1, 43.7, 53.3, 59.9, 67.7, 73.3]
        for i in range(8):
            self.lines.append(DelayLine(delay_len(tms[i], sr)))
        self.z = List[Float32](length=8, fill=0.0)
        self.hp = List[Float32](length=8, fill=0.0)
        self.g = List[Float32](length=8, fill=0.0)
        self.k = 0.0
        self.decay = -1.0
        self.set_decay(0.65)

    def set_decay(mut self, decay: Float32):
        """Line gains g_i = 10^(-3 D_i / (sr T60)) and wet gain k = 0.6 / sqrt(T60)."""
        from std.math import pow
        if decay == self.decay:
            return
        self.decay = decay
        var t60 = 0.25 * pow(16.0, Float64(decay) / 0.98)
        for i in range(8):
            var d = Float64(len(self.lines[i].buf))
            self.g[i] = Float32(pow(10.0, -3.0 * d / (self.sr * t60)))
        self.k = Float32(0.6 / sqrt(t60))

    def clear(mut self):
        for i in range(8):
            self.ap[i].clear()
            self.lines[i].clear()
            self.z[i] = 0.0
            self.hp[i] = 0.0

    def _channel(mut self, x: Float32, ch: Int) -> Float32:
        var o = ch * 4
        var y1 = flush(self.a * ((self.hp[o + 1] + x) - self.hp[o]))
        self.hp[o] = flush(x)
        self.hp[o + 1] = y1
        var y2 = flush(self.a * ((self.hp[o + 3] + y1) - self.hp[o + 2]))
        self.hp[o + 2] = y1
        self.hp[o + 3] = y2
        var v = y2
        for j in range(4):
            ref d = self.ap[o + j]
            var b = d.buf[d.p]
            var w = v + Float32(0.6) * b
            var out = b - Float32(0.6) * w
            d.buf[d.p] = flush(w)
            d.p += 1
            if d.p == len(d.buf):
                d.p = 0
            v = out
        return v

    def process(mut self, mut l: Float32, mut r: Float32, m: Float32):
        var il = self._channel(l, 0)
        var ir = self._channel(r, 1)
        for i in range(8):
            ref d = self.lines[i]
            var s = d.buf[d.p]
            self.z[i] = flush(self.z[i] + self.c * (self.g[i] * s - self.z[i]))
        var S = ((((((self.z[0] + self.z[1]) + self.z[2]) + self.z[3]) + self.z[4]) + self.z[5]) + self.z[6]) + self.z[7]
        var h = S / Float32(4.0)
        for i in range(8):
            ref d = self.lines[i]
            var inp = il if i % 2 == 0 else ir
            d.buf[d.p] = flush((self.z[i] - h) + inp)
            d.p += 1
            if d.p == len(d.buf):
                d.p = 0
        var wl = self.k * (((self.z[0] + self.z[2]) + self.z[4]) + self.z[6])
        var wr = self.k * (((self.z[1] + self.z[3]) + self.z[5]) + self.z[7])
        l = clampf(l * (Float32(1.0) - m) + wl * m, -1.0, 1.0)
        r = clampf(r * (Float32(1.0) - m) + wr * m, -1.0, 1.0)

    def state_all_zero(self) -> Bool:
        for i in range(8):
            if self.z[i] != 0.0 or self.hp[i] != 0.0:
                return False
            for v in self.lines[i].buf:
                if v != 0.0:
                    return False
            for v in self.ap[i].buf:
                if v != 0.0:
                    return False
        return True

    def has_subnormal_state(self) -> Bool:
        """True when some state value is nonzero with magnitude below 1e-15."""
        for i in range(8):
            if self.z[i] != 0.0 and abs(self.z[i]) < Float32(1e-15):
                return True
            for v in self.lines[i].buf:
                if v != 0.0 and abs(v) < Float32(1e-15):
                    return True
            for v in self.ap[i].buf:
                if v != 0.0 and abs(v) < Float32(1e-15):
                    return True
        return False


# ---------------------------------------------------------------- cabinet (3.6)

def cab_params(model: Int) -> List[Float32]:
    if model == 1:
        return [105.0, 6400.0, 145.0, 42.0]
    if model == 2:
        return [70.0, 7200.0, 92.0, 25.0]
    return [85.0, 5200.0, 115.0, 32.0]


def cab_length(sr: Float32) -> Int:
    var s = max(sr, Float32(8000.0))
    var n = Int(round32_half_away(s * Float32(0.006)))
    return max(64, min(n, 384))


struct Cabinet(Movable):
    var h: List[Float32]
    var hr: List[Float32]      # h reversed, for the contiguous dot product
    var hist: List[Float32]    # doubled ring: hist[p] and hist[p + N] hold the same sample
    var p: Int
    var n: Int
    var model: Int
    var sr: Float32

    def __init__(out self, sr: Float32):
        self.sr = sr
        self.n = cab_length(sr)
        self.h = List[Float32](length=self.n, fill=0.0)
        self.hr = List[Float32](length=self.n, fill=0.0)
        self.hist = List[Float32](length=2 * self.n, fill=0.0)
        self.p = 0
        self.model = -1
        self.build(0)

    def build(mut self, model: Int):
        """The impulse response of a model, peak-normalized; never reallocates."""
        self.model = model
        var prm = cab_params(model)
        var low = prm[0]
        var high = prm[1]
        var resn = prm[2]
        var damp = prm[3]
        var s = max(self.sr, Float32(8000.0))
        var alpha = Float32(1.0) - exp(((Float32(-2.0) * PI32) * high) / s)
        var beta = exp(((Float32(-2.0) * PI32) * low) / s)
        var lp: Float32 = 0.0
        var hs: Float32 = 0.0
        var peak: Float32 = 0.0
        for i in range(self.n):
            var t = Float32(i) / s
            var imp: Float32 = 1.0 if i == 0 else 0.0
            var e = imp + (sin(((Float32(2.0) * PI32) * resn) * t) * exp((-damp) * t)) * Float32(0.22)
            lp = lp + alpha * (e - lp)
            var hp = lp - hs
            hs = lp + beta * hp
            self.h[i] = hp * exp(Float32(-70.0) * t)
            peak = max(peak, abs(self.h[i]))
        peak = max(peak, Float32(0.000001))
        for i in range(self.n):
            self.h[i] = self.h[i] / peak
        for i in range(self.n):
            self.hr[i] = self.h[self.n - 1 - i]

    def clear_history(mut self):
        for i in range(len(self.hist)):
            self.hist[i] = 0.0
        self.p = 0

    def process(mut self, x: Float32, m: Float32) -> Float32:
        var N = self.n
        self.hist[self.p] = x
        self.hist[self.p + N] = x
        # wet = sum_n hist[p - n] h[n] = sum_m hist[p + 1 + m] hr[m] over the doubled ring
        var wet: Float32 = 0.0
        var base = self.p + 1
        var hp = self.hist.unsafe_ptr()
        var rp = self.hr.unsafe_ptr()
        for mm in range(N):
            wet += hp[base + mm] * rp[mm]
        self.p = (self.p + 1) % N
        return x * (Float32(1.0) - m) + wet * m
