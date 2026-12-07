# The recorder's own mix loop (services.md 1.5, synthesis.md 10): a reference algorithm at
# 44100 Hz with its own phrase copies, voice pool, filters, effects and generators (E and R set
# to s0 when a recording starts), no sympathetic strings, NAM, live input, cabinet, volumes or
# dry mix; then peak normalization to 16-bit PCM. Exact: the entries, every bar length, the frame
# at which each event fires and which voices it spawns, and so the frame count; comparable: the
# samples. The live engine is never touched (the recorder runs on a worker thread).

from std.math import floor
from std.atomic import Atomic
from std.memory import ArcPointer
from std.ffi import external_call, c_int
from num import clampf
from rng import Rng
from timeline import Row
from settings import (
    VcfBank, FxSettings, WAVE_MIC, P_FL_RATE, P_FL_DEPTH, P_FL_DELAY, P_FL_FB, P_FL_MIX, P_CH_RATE,
    P_CH_DEPTH, P_CH_DELAY, P_CH_MIX, P_RV_MIX, P_RV_DECAY, P_DL_TIME, P_DL_FB, P_DL_MIX, FX_FLANGER,
    FX_CHORUS, FX_REVERB, FX_DELAY,
)
from synth import Pool, make_voice, sample_voice, default_gain, V_KANUN, V_BASS, V_KICK, V_SNARE, V_CRASH, WAVE_NONE
from dsp import StereoFilter, Flanger, Chorus, PingPong, Reverb, soft_clip
from engine import snap
from tuning import Bar
from record_expand import Sequence, REC_SR

comptime T_ALL = 0
comptime T_MIC = 1
comptime T_BASS = 2
comptime T_KANUN = 3
comptime T_DRUMS = 4
comptime T_SYM = 5

comptime MS_NONE = 0
comptime MS_PHRASE_START = 1
comptime MS_TURNAROUND = 2
comptime MS_LOOP_WARNING = 3


struct RecordProgress(Movable):
    var done: Atomic[Int64]
    var total: Atomic[Int64]

    def __init__(out self):
        self.done = Atomic[Int64](0)
        self.total = Atomic[Int64](0)


struct Mixer(Movable):
    var pool: Pool
    var R: Rng
    var E: Rng
    var filters: List[StereoFilter]
    var bank: VcfBank
    var fx: FxSettings
    var flanger: Flanger
    var chorus: Chorus
    var pingpong: PingPong
    var reverb: Reverb
    var rev_was_on: Bool
    var dt: Float64
    var out_l: List[Float32]
    var out_r: List[Float32]

    def __init__(out self, capacity: Int):
        var sr32 = Float32(REC_SR)
        self.pool = Pool()
        self.R = Rng()
        self.E = Rng()
        self.filters = List[StereoFilter]()
        for _ in range(6):
            self.filters.append(StereoFilter(sr32))
        self.bank = VcfBank()
        self.fx = FxSettings()
        self.flanger = Flanger(sr32)
        self.chorus = Chorus(sr32)
        self.pingpong = PingPong(sr32)
        self.reverb = Reverb(Float64(REC_SR))
        self.rev_was_on = False
        self.dt = 1.0 / Float64(REC_SR)
        self.out_l = List[Float32](capacity=capacity)
        self.out_r = List[Float32](capacity=capacity)

    # ------------------------------------------------------------ settings

    def set_filters(mut self):
        for t in range(6):
            self.filters[t].set(self.bank.s[t].cutoff, self.bank.s[t].res, self.bank.s[t].drive)

    def update_filters(mut self):
        for t in range(6):
            self.filters[t].update(self.bank.s[t].cutoff, self.bank.s[t].res, self.bank.s[t].drive)

    def set_fx(mut self):
        """The FX processor receives the current settings (signal-chain.md 2.1)."""
        self.pingpong.set_time(self.fx.v[P_DL_TIME])
        self.reverb.set_decay(self.fx.v[P_RV_DECAY])
        var on = self.fx.on[FX_REVERB]
        if on and not self.rev_was_on:
            self.reverb.clear()
        self.rev_was_on = on

    # ------------------------------------------------------------ spawning (synthesis.md 3.3)

    def spawn(mut self, kind: Int, freq: Float64, sus: Float64, gain: Float32, panned: Bool):
        var pan: Float32 = 0.0
        if panned:
            pan = (self.R.rand_unit() - Float32(0.5)) * Float32(1.8)
        _ = self.pool.add(make_voice(kind, freq, sus, gain, pan))

    def spawn_phrase_start(mut self, root: Float64, S: Float64):
        self.spawn(V_KANUN, root, S * 2.5, 0.22, False)
        self.spawn(V_KANUN, root * 0.5, S * 2.0, 0.14, False)

    def spawn_sub_bass(mut self, root: Float64, P: Float64):
        var factors = SIMD[DType.float64, 8](1.0, 0.5, 0.25, 0.125, 0.0625, 0.03125, 0, 0)
        var gains = SIMD[DType.float32, 8](0.04, 0.10, 0.15, 0.11, 0.06, 0.02, 0, 0)
        for i in range(6):
            var f = root * factors[i]
            if f < 8.0:
                break
            self.spawn(V_BASS, f, P, gains[i], False)

    def spawn_voices(mut self, hz: Float64, kick: Bool, S: Float64, milestone: Int, scale: List[Float64], root: Float64):
        var sub = 0.25
        if milestone == MS_TURNAROUND:
            self.spawn(V_KICK, 35.0, 0.0, default_gain(V_KICK), False)
            self.spawn(V_BASS, ((root * 0.5) * 3.0) / 4.0, sub * 0.5, 0.45, False)
        elif milestone == MS_LOOP_WARNING:
            self.spawn(V_KICK, 60.0, 0.0, default_gain(V_KICK), False)
        elif milestone == MS_PHRASE_START:
            self.spawn(V_CRASH, 400.0, 0.0, default_gain(V_CRASH), False)
        if kick:
            self.spawn(V_KICK, 40.0, 0.0, default_gain(V_KICK), False)
            self.spawn(V_KANUN, hz, S, default_gain(V_KANUN), True)
            self.spawn(V_KANUN, snap(root / 8.0, scale), S * 0.85, 0.1, True)
            self.spawn(V_KANUN, snap(root / 4.0, scale), S * 0.20, 0.1, True)
            self.spawn(V_BASS, root * 0.5, sub * 0.95, 0.15, False)
        else:
            self.spawn(V_SNARE, 0.0, 0.0, default_gain(V_SNARE), True)
            self.spawn(V_KANUN, hz, S, default_gain(V_KANUN), True)
            self.spawn(V_KANUN, snap(hz * 1.5, scale), S * 0.50, 0.06, True)

    # ------------------------------------------------------------ one frame

    def fx_run(mut self, mut L: Float32, mut R: Float32):
        if self.fx.on[FX_FLANGER]:
            self.flanger.process(L, R, self.fx.v[P_FL_RATE], self.fx.v[P_FL_DEPTH], self.fx.v[P_FL_DELAY], self.fx.v[P_FL_FB], self.fx.v[P_FL_MIX])
        if self.fx.on[FX_CHORUS]:
            self.chorus.process(L, R, self.fx.v[P_CH_RATE], self.fx.v[P_CH_DEPTH], self.fx.v[P_CH_DELAY], self.fx.v[P_CH_MIX])
        if self.fx.on[FX_DELAY]:
            self.pingpong.process(L, R, self.fx.v[P_DL_FB], self.fx.v[P_DL_MIX])
        if self.fx.on[FX_REVERB]:
            self.reverb.process(L, R, self.fx.v[P_RV_MIX])

    def mix_frame(mut self):
        self.pool.remove_done()
        var ALL = self.bank.s[T_ALL].enabled
        if self.pool.n == 0:
            for t in range(6):
                self.filters[t].reset()
            if self.fx.active():
                var L: Float32 = 0.0
                var R: Float32 = 0.0
                self.fx_run(L, R)
                L = soft_clip(L)
                R = soft_clip(R)
                if ALL:
                    L = self.filters[T_ALL].l.process(L)
                    R = self.filters[T_ALL].r.process(R)
                self.out_l.append(clampf(L, -1.0, 1.0))
                self.out_r.append(clampf(R, -1.0, 1.0))
            else:
                self.out_l.append(0.0)
                self.out_r.append(0.0)
            return
        var dl: Float32 = 0.0
        var dr: Float32 = 0.0
        var bl = SIMD[DType.float32, 8](0)
        var br = SIMD[DType.float32, 8](0)
        for vi in range(self.pool.n):
            ref v = self.pool.v[vi]
            var part = -1
            if not ALL:
                if v.kind == V_BASS:
                    part = T_BASS
                elif v.kind == V_KANUN:
                    part = T_KANUN
                elif v.kind == V_KICK:
                    part = T_DRUMS
                if part >= 0 and not self.bank.s[part].enabled:
                    part = -1
            var wave = WAVE_NONE
            if part >= 0 and self.bank.s[part].wave != WAVE_MIC:
                wave = self.bank.s[part].wave
            var s = sample_voice(v, self.dt, wave, self.R)
            var l = s * v.pl
            var r = s * v.pr
            if part >= 0:
                bl[part] += l
                br[part] += r
            else:
                dl += l
                dr += r
        var L = dl
        var R = dr
        if not ALL:
            for t in range(T_MIC, T_SYM + 1):
                if self.bank.s[t].enabled:
                    L += self.filters[t].l.process(bl[t])
                    R += self.filters[t].r.process(br[t])
        if self.fx.active():
            self.fx_run(L, R)
        L = soft_clip(L)
        R = soft_clip(R)
        if ALL:
            L = self.filters[T_ALL].l.process(L)
            R = self.filters[T_ALL].r.process(R)
        self.out_l.append(clampf(L, -1.0, 1.0))
        self.out_r.append(clampf(R, -1.0, 1.0))
        self.pool.remove_done()


def _yield_briefly():
    _ = external_call["usleep", c_int](UInt32(250))


def render_mix(rows: List[Row], seq: Sequence, progress: ArcPointer[RecordProgress]) -> Mixer:
    """The whole recording, unnormalized (two f32 channels in the mixer's out buffers)."""
    var total = seq.total_frames()
    var m = Mixer(total)
    _ = progress[].total.store(Int64(total))
    if len(seq.entries) == 0:
        return m^
    # the recorder's own copies of the phrases (their bars evolve)
    var bars = List[Bar]()
    for r in rows:
        bars.append(r.bar.copy())
    var first = seq.occs[seq.entries[0].occ].copy()
    m.bank = first.bank.copy()
    m.fx = first.fx.copy()
    var vg = first.vcf_gen
    var fg = first.fx_gen
    m.set_filters()
    m.set_fx()
    var frames = 0
    for ei in range(len(seq.entries)):
        ref e = seq.entries[ei]
        ref o = seq.occs[e.occ]
        ref row = rows[o.pos]
        if o.vcf_gen != vg:
            vg = o.vcf_gen
            m.bank = o.bank.copy()
            m.set_filters()
        if o.fx_gen != fg:
            fg = o.fx_gen
            m.fx = o.fx.copy()
            m.set_fx()
        var reps = max(row.repeat, 1)
        var T = row.bar.total
        var root = bars[o.pos].root_hz
        if e.play == 0:
            m.spawn_phrase_start(root, o.sus)
            var P = min(Float64(T) * (60.0 / (o.bpm * 2.0)) * Float64(reps), 3.0)
            m.spawn_sub_bass(root, P)
        var last_play = e.play + 1 >= reps
        var next_differs = ei + 1 < len(seq.entries) and seq.occs[seq.entries[ei + 1].occ].pos != o.pos
        var prev = -1
        for p in range(e.bars):
            if T > 0:
                var curr = min(Int(floor(Float64(p) / e.sub)), T - 1)
                if curr != prev:
                    prev = curr
                    var ms = MS_NONE
                    if e.play == 0 and curr == 0:
                        ms = MS_PHRASE_START
                    elif last_play and curr + 1 >= T:
                        ms = MS_TURNAROUND if next_differs else MS_LOOP_WARNING
                    m.spawn_voices(bars[o.pos].ev_freq[curr], bars[o.pos].ev_kick[curr], o.sus, ms, bars[o.pos].scale, root)
                    m.bank.tick()
                    m.update_filters()
                    m.fx.tick()
                    m.set_fx()
            m.mix_frame()
            frames += 1
            if frames % 4096 == 0:
                _yield_briefly()
        bars[o.pos].evolve(m.E)
        _ = progress[].done.store(Int64(frames))
    # tail
    m.set_filters()
    m.set_fx()
    var o0 = seq.occs[seq.entries[0].occ].copy()
    m.spawn_phrase_start(rows[o0.pos].bar.root_hz, o0.sus)
    m.spawn_sub_bass(rows[o0.pos].bar.root_hz, min(o0.sus, 2.0))
    for _ in range(seq.tail_frames):
        m.mix_frame()
        frames += 1
        if frames % 4096 == 0:
            _yield_briefly()
    _ = progress[].done.store(Int64(frames))
    return m^


def normalize16(l: List[Float32], r: List[Float32]) -> List[Int16]:
    """Interleaved L, R as 16-bit integers after peak normalization (1.5)."""
    var peak: Float32 = 0.0
    for i in range(len(l)):
        peak = max(peak, abs(l[i]), abs(r[i]))
    var gain: Float32 = Float32(0.9) / peak if peak > Float32(0.001) else Float32(1.0)
    var out = List[Int16](capacity=2 * len(l))
    for i in range(len(l)):
        out.append(Int16(Int(clampf(l[i] * gain * Float32(32767.0), -32768.0, 32767.0))))
        out.append(Int16(Int(clampf(r[i] * gain * Float32(32767.0), -32768.0, 32767.0))))
    return out^


def wav16_stereo(samples: List[Int16]) -> List[UInt8]:
    """1.6 `maqam-live.wav`: the 44-byte PCM header, then interleaved little-endian i16."""
    var frames = len(samples) // 2
    var D = 4 * frames
    var d = List[UInt8](capacity=44 + D)
    for c in "RIFF".as_bytes():
        d.append(c)
    _u32(d, 36 + D)
    for c in "WAVEfmt ".as_bytes():
        d.append(c)
    _u32(d, 16)
    _u16(d, 1)
    _u16(d, 2)
    _u32(d, 44100)
    _u32(d, 176400)
    _u16(d, 4)
    _u16(d, 16)
    for c in "data".as_bytes():
        d.append(c)
    _u32(d, D)
    for s in samples:
        var v = Int(s) & 0xFFFF
        d.append(UInt8(v & 0xFF))
        d.append(UInt8(v >> 8))
    return d^


def _u16(mut d: List[UInt8], v: Int):
    d.append(UInt8(v & 0xFF))
    d.append(UInt8((v >> 8) & 0xFF))


def _u32(mut d: List[UInt8], v: Int):
    d.append(UInt8(v & 0xFF))
    d.append(UInt8((v >> 8) & 0xFF))
    d.append(UInt8((v >> 16) & 0xFF))
    d.append(UInt8((v >> 24) & 0xFF))
