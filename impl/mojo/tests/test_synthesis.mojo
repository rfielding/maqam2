# synthesis.md conformance tests. Values of the reference algorithm are checked within 1e-4
# (section 13); exact items exactly. 24-27 (the strings): the printed values are checked within
# 1e-4 on the reference path (coefficients recomputed every sample: `frame` 0 on every call), and
# the live path (substitution M1 of Implementation.lean, coefficients every 32 frames) is checked
# against it with the comparison criterion (level per 50 ms within 2 dB). 34's gain and 5's 44.1
# kHz kick are the recorder's arithmetic, checked here; 34's tail is test_record's (services 35);
# 35 and 36 run the binary in test_hooks.

from check import expect, expect_eq, expect_int, expect_near
from num import fixed
from rng import Rng
from synth import (
    Voice, Pool, SymBank, make_voice, sample_voice, default_gain, V_KANUN, V_BASS, V_KICK,
    V_SNARE, V_CRASH, V_PCT, WAVE_NONE, POOL_CAP,
)
from settings import WAVE_SIN, WAVE_TRI, WAVE_SQU, WAVE_SAW, SymChange
from dsp import soft_clip
from engine import Engine, snap, M_PHRASE_START, M_TURNAROUND
from tuning import Bar
from timeline import Row, K_PHRASE, K_BPM
from tuning import zigzag
from synth import kanun_amp
from record_mix import normalize16
from num import nbytes


def samples(kind: Int, freq: Float64, sus: Float64, gain: Float32, wave: Int, mut count: Int, sr: Float64 = 48000.0) -> List[Float32]:
    var v = make_voice(kind, freq, sus, gain, 0.0)
    var r = Rng()
    var out = List[Float32]()
    var dt = 1.0 / sr
    while not v.done:
        out.append(sample_voice(v, dt, wave, r))
    count = len(out)
    return out^


def check_at(s: List[Float32], idx: Int, want: Float64, name: String) raises:
    expect_near(Float64(s[idx]), want, 1e-4, name + " out[" + String(idx) + "]")


def strings_run(targets: List[Float64], decay: Float32, reference: Bool, x: List[Float32], n: Int) -> List[Float32]:
    """The strings tuned to targets, fed x then zeros; reference: coefficients every sample."""
    var sb = SymBank(48000.0)
    sb.set_targets(targets)
    sb.on = True
    if decay >= 0.0:
        sb.set_decay(decay)
    var out = List[Float32]()
    for i in range(n):
        var xi: Float32 = x[i] if i < len(x) else Float32(0.0)
        out.append(sb.process(xi, 0, 0, 0, 0 if reference else i))
    return out^


def levels_within_2db(a: List[Float32], b: List[Float32], name: String) raises:
    """The comparison criterion (registry markdown comparison, item 3): in every 50 ms window
    where the louder RMS is above -50 dBFS, the RMS levels differ by at most 2 dB."""
    from std.math import log10, sqrt
    var w = 2400
    var k = 0
    while (k + 1) * w <= min(len(a), len(b)):
        var sa: Float64 = 0.0
        var sb: Float64 = 0.0
        for i in range(k * w, (k + 1) * w):
            sa += Float64(a[i]) * Float64(a[i])
            sb += Float64(b[i]) * Float64(b[i])
        var ra = sqrt(sa / Float64(w))
        var rb = sqrt(sb / Float64(w))
        if max(ra, rb) > 10.0 ** (-50.0 / 20.0):
            var d = abs(20.0 * log10(max(ra, 1e-30) / max(rb, 1e-30)))
            expect(d <= 2.0, name + ": window " + String(k) + " differs by " + String(d) + " dB")
        k += 1


def test_strings() raises:
    """24-27 on the reference path, and the live path compared to it."""
    from std.math import sin
    var imp: List[Float32] = [0.2]
    var t3: List[Float64] = [220.0, 275.0, 330.0]
    var y24 = strings_run(t3, -1.0, True, imp, 48001)
    var i24: List[Int] = [0, 1, 2, 10, 100, 480, 4800, 24000, 48000]
    var v24: List[Float64] = [0.003789, 0.007394, 0.010654, 0.020097, -0.007819, 0.006630, 0.002798, 0.003978, 0.000278]
    for j in range(len(i24)):
        check_at(y24, i24[j], v24[j], "24 reference y")
    levels_within_2db(strings_run(t3, -1.0, False, imp, 48001), y24, "24 live vs reference")
    var t220: List[Float64] = [220.0]
    var d25: List[Float32] = [0.9, 0.999, 0.99999]
    var v25: List[Float64] = [0.0, -0.000211, -0.000257]
    for j in range(3):
        var sb = SymBank(48000.0)
        sb.set_targets(t220)
        sb.on = True
        sb.set_decay(d25[j])
        var y: Float32 = 0.0
        for i in range(48001):
            var yi = sb.process(Float32(0.2) if i == 0 else Float32(0.0), 0, 0, 0, 0)
            if i == 4800:
                y = yi
        expect_near(Float64(y), v25[j], 1e-4 if j > 0 else 5e-7, "25 y[4800] decay " + String(d25[j]))
        expect(sb.has_energy() == (j > 0), "25 energy after 48001 samples, decay " + String(d25[j]))
        levels_within_2db(strings_run(t220, d25[j], False, imp, 48001), strings_run(t220, d25[j], True, imp, 48001), "25 live vs reference")
    var x26 = List[Float32]()
    for n in range(12000):
        x26.append(Float32(0.05) * sin(Float32(6.2831855) * Float32(440.0) * Float32(n) / Float32(48000.0)))
    var t440: List[Float64] = [440.0]
    var y26 = strings_run(t440, -1.0, True, x26, 48000)
    var pk: Float32 = 0.0
    for v in y26:
        pk = max(pk, abs(v))
    expect_near(Float64(pk), 0.273284, 1e-4, "26 peak |y|")
    check_at(y26, 24000, 0.073022, "26 reference y")
    levels_within_2db(strings_run(t440, -1.0, False, x26, 48000), y26, "26 live vs reference")
    var sb27 = SymBank(48000.0)
    sb27.set_targets(t440)
    sb27.on = True
    for i in range(4800):
        _ = sb27.process(Float32(0.1 * sin(6.283185307179586 * 440.0 * Float64(i) / 48000.0)), 0, 0, 0, 0)
    var t554: List[Float64] = [554.0]
    sb27.set_targets(t554)
    expect_int(sb27.parts[0].n, 38, "27 modes after retune")
    expect_int(sb27.parts[0].untargeted, 19, "27 untargeted")
    expect_near(Float64(sb27.process(0.0, 0, 0, 0, 0)), -0.057053, 1e-4, "27 next sample (reference)")


def test_default_excitation() raises:
    """32: sym on, a kanun signal, no live input, default amounts: every partition's input is 0
    and the output stays 0; after `sym kanun 1` the kanun partition is fed the kanun mono sum
    (the same response as the mic partition fed that signal by its default amount 1)."""
    from std.math import sin
    from timeline import App
    var sc: List[Float64] = [293.6648, 330.3729, 348.0, 391.5531]
    var a = SymBank(48000.0)
    a.set_targets(sc)
    a.on = True
    for i in range(4800):
        var k = Float32(0.3 * sin(6.283185307179586 * 293.6648 * Float64(i) / 48000.0))
        expect(a.process(0.0, k, 0.0, 0.0, i) == 0.0, "32 default amounts: output 0 at " + String(i))
    expect(not a.has_energy(), "32 default amounts: nothing excited")
    var app = App()
    _ = app.execute_line("sym kanun 1")
    var b = SymBank(48000.0)
    b.set_targets(sc)
    b.on = True
    b.apply(app.rows[0].sym)
    expect(b.parts[1].amount == 1.0, "32 sym kanun 1 sets the kanun amount")
    var m = SymBank(48000.0)
    m.set_targets(sc)
    m.on = True
    var heard = False
    for i in range(4800):
        var k = Float32(0.3 * sin(6.283185307179586 * 293.6648 * Float64(i) / 48000.0))
        var yb = b.process(0.0, k, 0.0, 0.0, i)
        var ym = m.process(k, 0.0, 0.0, 0.0, i)
        expect(yb == ym, "32 the kanun partition's input is the kanun mono sum at " + String(i))
        if yb != 0.0:
            heard = True
    expect(heard, "32 the kanun partition sounds")


def test_non_phrase_root() raises:
    """37 (G16): spawning while the current entry is a control row uses root 293.6648, no scale."""
    var e = Engine(48000.0, 64)
    e.record = True
    e.add_phrase(Row(K_BPM, 0, "bpm 120"))
    e.cur = 0
    e.ev = True
    e.ev_hz = 440.0
    e.ev_kick = True
    e.milestone = M_TURNAROUND
    e.spawn_frame()
    var bass_turn = -1.0
    var bass_half = -1.0
    var k8 = -1.0
    for i in range(len(e.on_kind)):
        if e.on_kind[i] == V_BASS and bass_turn < 0.0:
            bass_turn = e.on_freq[i]
        elif e.on_kind[i] == V_BASS:
            bass_half = e.on_freq[i]
        if e.on_kind[i] == V_KANUN and k8 < 0.0 and e.on_freq[i] != 440.0:
            k8 = e.on_freq[i]
    expect_near(bass_turn, ((293.6648 * 0.5) * 3.0) / 4.0, 1e-9, "37 turnaround bass from D4")
    expect_eq(fixed(bass_half, 6), "146.832400", "37 bass r * 0.5")
    expect_near(k8, 293.6648 / 8.0, 1e-9, "37 kanun r / 8 unsnapped (empty scale)")
    # no entry at all: root 0
    var e2 = Engine(48000.0, 64)
    e2.record = True
    e2.ev = True
    e2.ev_hz = 440.0
    e2.ev_kick = True
    e2.spawn_frame()
    for i in range(len(e2.on_kind)):
        if e2.on_kind[i] == V_BASS:
            expect_near(e2.on_freq[i], 0.0, 0.0, "37 no entry: root 0")


def test_sym_all_target() raises:
    """commands.md 149 (gap 26): `sym all off` disables every partition, master unchanged; a line
    without a target sets the master enable."""
    var b = SymBank(48000.0)
    b.on = True
    var c = SymChange()
    c.target = 0
    c.has_enabled = True
    c.enabled = False
    b.apply(c)
    expect(b.on, "149 sym all off leaves the master enable")
    for p in range(4):
        expect(not b.parts[p].enabled, "149 sym all off disables partition " + String(p))
    var m = SymChange()
    m.target = -1
    m.has_enabled = True
    m.enabled = False
    b.apply(m)
    expect(not b.on, "a line without a target sets the master enable")


def main() raises:
    test_non_phrase_root()
    test_sym_all_target()
    test_strings()
    test_default_excitation()
    # 1-3. the generator
    var r = Rng()
    expect(r.next() == 0xC28F90157BF12006 and r.next() == 0x5AD7617F2675B91B and r.next() == 0xF75572E9262F72DC, "1 next x3")
    r = Rng()
    var rs: List[String] = ["-0.239997", "-0.645151", "-0.033852", "-0.617785", "-0.354011"]
    for w in rs:
        expect_eq(fixed(Float64(r.rand_signed()), 6), w, "2 rand_signed")
    r = Rng()
    var ru: List[String] = ["0.380002", "0.177424", "0.483074", "0.191108", "0.322995"]
    for w in ru:
        expect_eq(fixed(Float64(r.rand_unit()), 6), w, "3 rand_unit")
    r = Rng()
    var top: Float32 = 0.0
    for _ in range(1000000):
        top = max(top, r.rand_unit())
    expect(top == Float32(0.49999994), "3 the largest of 10^6 values is 0.49999994: " + String(top))
    # 4. kick 40 Hz
    var n = 0
    var k = samples(V_KICK, 40.0, 0.0, 0.65, WAVE_NONE, n)
    expect_int(n, 26402, "4 kick samples")
    var k4: List[Float64] = [0.009529, 0.019052, 0.028566, 0.038070, 0.047562]
    for i in range(5):
        check_at(k, i, k4[i], "4 kick")
    check_at(k, 48, 0.423480, "4 kick")
    check_at(k, 480, 0.294389, "4 kick")
    check_at(k, 4800, 0.303453, "4 kick")
    check_at(k, 9600, 0.042448, "4 kick")
    check_at(k, 24000, -0.001637, "4 kick")
    # 5. kick at the recorder's 44100 Hz
    var k44 = samples(V_KICK, 40.0, 0.0, 0.65, WAVE_NONE, n, 44100.0)
    expect_int(n, 24257, "5 kick samples at 44.1 kHz")
    var k5: List[Float64] = [0.010372, 0.020736, 0.031090, 0.041430, 0.051755]
    for i in range(5):
        check_at(k44, i, k5[i], "5 kick 44.1k")
    check_at(k44, 100, 0.639532, "5 kick 44.1k")
    # 6
    var k35 = samples(V_KICK, 35.0, 0.0, 0.65, WAVE_NONE, n)
    expect_int(n, 26402, "6 kick 35 samples")
    check_at(k35, 0, 0.008338, "6 kick 35")
    check_at(k35, 48, 0.378270, "6 kick 35")
    check_at(k35, 480, -0.203017, "6 kick 35")
    check_at(k35, 4800, 0.283160, "6 kick 35")
    var k60 = samples(V_KICK, 60.0, 0.0, 0.65, WAVE_NONE, n)
    check_at(k60, 0, 0.014293, "6 kick 60")
    check_at(k60, 48, 0.567262, "6 kick 60")
    check_at(k60, 4800, 0.311624, "6 kick 60")
    # 7. kick overrides
    var kt = samples(V_KICK, 40.0, 0.0, 0.65, WAVE_TRI, n)
    check_at(kt, 0, -0.643933, "7 tri")
    check_at(kt, 4800, -0.071471, "7 tri")
    var kq = samples(V_KICK, 40.0, 0.0, 0.65, WAVE_SQU, n)
    check_at(kq, 0, 0.650000, "7 squ")
    check_at(kq, 1, 0.649905, "7 squ")
    check_at(kq, 4800, 0.322780, "7 squ")
    var kw = samples(V_KICK, 40.0, 0.0, 0.65, WAVE_SAW, n)
    check_at(kw, 0, -0.646967, "7 saw")
    check_at(kw, 4800, -0.197126, "7 saw")
    var ks = samples(V_KICK, 40.0, 0.0, 0.65, WAVE_SIN, n)
    check_at(ks, 4800, 0.303453, "7 sin")
    for i in range(len(ks)):
        expect(abs(Float64(ks[i]) - Float64(k[i])) < 5e-7, "7 sin equals test 4 to 6 decimals at " + String(i))
    # 8. snare
    var sn = samples(V_SNARE, 0.0, 0.0, 0.28, WAVE_NONE, n)
    expect_int(n, 6722, "8 snare samples")
    var s8: List[Float64] = [-0.067199, -0.180537, -0.009468, -0.172677, -0.098892]
    for i in range(5):
        check_at(sn, i, s8[i], "8 snare")
    check_at(sn, 480, -0.186145, "8 snare")
    check_at(sn, 4800, -0.005073, "8 snare")
    var rs8 = Rng()
    var vs8 = make_voice(V_SNARE, 0.0, 0.0, 0.28, 0.0)
    for _ in range(100):
        _ = sample_voice(vs8, 1.0 / 48000.0, WAVE_NONE, rs8)
    var rr8 = Rng()
    for _ in range(100):
        _ = rr8.next()
    expect(rs8.next() == rr8.next(), "8 one R draw per sample")
    # 9. crash
    var cr = samples(V_CRASH, 400.0, 0.0, 0.42, WAVE_NONE, n)
    expect_int(n, 38402, "9 crash samples")
    expect(cr[0] == 0.0, "9 crash out[0] = 0")
    check_at(cr, 1, -0.000420, "9 crash")
    check_at(cr, 2, 0.001209, "9 crash")
    check_at(cr, 192, 0.036262, "9 crash")
    check_at(cr, 480, -0.186068, "9 crash")
    check_at(cr, 4800, -0.014921, "9 crash")
    # 10. phrase-change tom
    var pc = samples(V_PCT, 60.0, 0.0, 0.5, WAVE_NONE, n)
    expect_int(n, 12002, "10 tom samples")
    check_at(pc, 0, 0.029435, "10 tom")
    check_at(pc, 1, 0.058744, "10 tom")
    check_at(pc, 2, 0.087825, "10 tom")
    check_at(pc, 480, 0.434370, "10 tom")
    check_at(pc, 4800, -0.111536, "10 tom")
    # 11, 13, 14. kanun
    var ka = samples(V_KANUN, 440.0, 1.25, 0.2, WAVE_NONE, n)
    expect_int(n, 86402, "11 kanun samples")
    check_at(ka, 1, 0.000042, "11 kanun")
    check_at(ka, 720, -0.070621, "11 kanun")
    check_at(ka, 4800, 0.011810, "11 kanun")
    check_at(ka, 9600, 0.007666, "11 kanun")
    check_at(ka, 60000, 0.007666, "11 kanun")
    check_at(ka, 72000, 0.003833, "11 kanun")
    check_at(ka, 84000, 0.0, "11 kanun")
    # 12. the envelope
    var e12t: List[Float64] = [0.0075, 0.1, 0.2, 1.0, 1.5, 1.75, 2.5]
    var e12a: List[Float64] = [0.5, 0.770270, 0.5, 0.5, 0.25, 0.0, 0.0]
    for i in range(len(e12t)):
        expect_near(kanun_amp(e12t[i], 1.25), e12a[i], 1e-6, "12 amp at " + String(e12t[i]))
    var kn = samples(V_KANUN, 440.0, 1.25, 0.2, WAVE_SIN, n)
    check_at(kn, 1, 0.000032, "13 sin override")
    check_at(kn, 720, -0.126676, "13 sin override")
    check_at(kn, 9600, 0.005756, "13 sin override")
    var kz = samples(V_KANUN, 440.0, 1.25, 0.2, WAVE_SAW, n)
    check_at(kz, 720, 0.043667, "13 saw override")
    check_at(kz, 9600, -0.098167, "13 saw override")
    var k05 = samples(V_KANUN, 440.0, 0.05, 0.2, WAVE_NONE, n)
    expect_int(n, 28802, "14 kanun sus 0.05 samples")
    check_at(k05, 720, -0.070621, "14 kanun sus 0.05")
    check_at(k05, 9600, 0.007666, "14 kanun sus 0.05")
    expect_near(kanun_amp(Float64(9600) * (1.0 / 48000.0), 0.05), 0.5, 1e-6, "14 amp still 0.5 at 0.2 s (sample 9600)")
    # 15. bass
    var b = samples(V_BASS, 146.8324, 1.0, 0.15, WAVE_NONE, n)
    expect_int(n, 60002, "15 bass samples")
    expect_near(Float64(b[1]), 0.0000012, 1e-6, "15 bass out[1]")
    check_at(b, 4800, -0.138145, "15 bass")
    check_at(b, 9600, 0.109642, "15 bass")
    check_at(b, 48000, -0.128891, "15 bass")
    check_at(b, 52800, -0.008791, "15 bass")
    check_at(b, 57600, 0.0, "15 bass")
    var b2 = samples(V_BASS, 110.0, 0.05, 0.5, WAVE_NONE, n)
    expect_int(n, 14402, "15 bass 110 samples")
    check_at(b2, 2400, -0.003600, "15 bass 110")
    check_at(b2, 4800, 0.007199, "15 bass 110")
    check_at(b2, 9600, 0.001800, "15 bass 110")
    # 16. pans
    r = Rng()
    var pans: List[String] = ["-0.215997", "-0.580636", "-0.030467", "-0.556006", "-0.318610", "-0.832596"]
    for w in pans:
        expect_eq(fixed(Float64((r.rand_unit() - Float32(0.5)) * Float32(1.8)), 6), w, "16 pan")
    var v0 = make_voice(V_KANUN, 1.0, 1.0, 1.0, 0.0)
    expect(v0.pl.to_bits() == 0x3F3504F3 and v0.pr.to_bits() == 0x3F3504F3, "16 pan law at 0")
    var v9 = make_voice(V_KANUN, 1.0, 1.0, 1.0, -0.9)
    expect_near(Float64(v9.pl), 0.996917, 1e-6, "16 pan -0.9 cos")
    expect_near(Float64(v9.pr), 0.078459, 1e-6, "16 pan -0.9 sin")
    var v2 = make_voice(V_KANUN, 1.0, 1.0, 1.0, -0.215997)
    expect_near(Float64(v2.pl), 0.816338, 1e-6, "16 pan -0.215997 cos")
    expect_near(Float64(v2.pr), 0.577574, 1e-6, "16 pan -0.215997 sin")
    # 17. soft clip
    var sx: List[Float32] = [0.1, 0.25, 0.5, 0.8, 1.0, 1.5, 2.0, -2.0, -0.3, 10.0]
    var sw: List[Float64] = [0.084918, 0.211192, 0.413937, 0.630886, 0.749943, 0.934088, 0.990690, -0.990690, -0.252720, 1.000000]
    for i in range(len(sx)):
        expect_near(Float64(soft_clip(sx[i])), sw[i], 1e-4, "17 soft_clip " + String(sx[i]))
    expect(soft_clip(0.0) == 0.0, "17 soft_clip 0")
    # 18. snap
    var sc: List[Float64] = [293.6648, 330.3729, 348.0, 391.5531]
    expect_eq(fixed(snap(36.7081, sc), 4), "73.4162", "18 snap 36.7081")
    expect_eq(fixed(snap(495.55935, sc), 4), "587.3296", "18 snap 495.55935")
    expect_eq(fixed(snap(73.4162, sc), 4), "73.4162", "18 snap 73.4162")
    expect(snap(5.0, List[Float64]()) == 5.0, "18 empty scale")
    # 19-21. spawn lists through the engine
    var e = Engine(48000.0, 64)
    e.record = True
    var row = Row(K_PHRASE, 0, "x")
    row.bar.scale = sc.copy()
    row.bar.root_hz = 293.6648
    row.bar.total = 16
    e.add_phrase(row^)
    e.bpm = 120.0
    e.milestone = M_PHRASE_START
    e.ev = True
    e.ev_hz = 293.6648
    e.ev_kick = True
    e.spawn_frame()
    # phrase-start voices, 6 ladder voices (P 3.0), crash, kick, 3 kanun, bass
    expect_int(len(e.on_kind), 2 + 6 + 1 + 1 + 3 + 1, "19 spawn count")
    expect(e.on_kind[8] == V_CRASH and e.on_kind[9] == V_KICK, "19 crash then kick")
    expect_eq(fixed(e.on_freq[11], 4), "73.4162", "19 snap root/8")
    expect_eq(fixed(e.on_freq[12], 4), "73.4162", "19 snap root/4")
    expect_eq(fixed(e.on_freq[13], 4), "146.8324", "19 bass root/2")
    expect_eq(fixed(e.pool.v[10].sus, 4), "1.2500", "19 kanun sus")
    expect_eq(fixed(e.pool.v[11].sus, 4), "1.0625", "19 kanun sus 0.85")
    expect_eq(fixed(e.pool.v[13].sus, 4), "0.2375", "19 bass sus")
    expect_eq(fixed(Float64(e.pool.v[10].pan), 6), "-0.215997", "19 pan 1")
    expect_eq(fixed(Float64(e.pool.v[12].pan), 6), "-0.030467", "19 pan 3")
    expect_eq(fixed(e.on_freq[7], 6), "9.177025", "21 ladder last")
    # 19 in full (the voices after the phrase start and ladder: indices 8..13)
    var w19k: List[Int] = [V_CRASH, V_KICK, V_KANUN, V_KANUN, V_KANUN, V_BASS]
    var w19f: List[String] = ["400.0000", "40.0000", "293.6648", "73.4162", "73.4162", "146.8324"]
    var w19s: List[String] = ["", "", "1.2500", "1.0625", "0.2500", "0.2375"]
    var w19g: List[String] = ["", "", "0.2000", "0.1000", "0.1000", "0.1500"]
    var w19p: List[String] = ["0.000000", "0.000000", "-0.215997", "-0.580636", "-0.030467", "0.000000"]
    for j in range(6):
        ref vj = e.pool.v[8 + j]
        expect_int(e.on_kind[8 + j], w19k[j], "19 voice kind " + String(j))
        expect_eq(fixed(e.on_freq[8 + j], 4), w19f[j], "19 voice freq " + String(j))
        if nbytes(w19s[j]) > 0:
            expect_eq(fixed(vj.sus, 4), w19s[j], "19 voice sus " + String(j))
            expect_eq(fixed(Float64(vj.gain), 4), w19g[j], "19 voice gain " + String(j))
        expect_eq(fixed(Float64(vj.pan), 6), w19p[j], "19 voice pan " + String(j))
    # 21: the ladder's gains for root 293.6648
    var w21g: List[String] = ["0.04", "0.10", "0.15", "0.11", "0.06", "0.02"]
    var w21f: List[String] = ["293.664800", "146.832400", "73.416200", "36.708100", "18.354050", "9.177025"]
    for j in range(6):
        expect_eq(fixed(e.on_freq[2 + j], 6), w21f[j], "21 ladder freq " + String(j))
        expect_eq(fixed(Float64(e.pool.v[2 + j].gain), 2), w21g[j], "21 ladder gain " + String(j))
    # 20. snare with Turnaround, continuing R
    e.milestone = M_TURNAROUND
    e.ev_hz = 330.3729
    e.ev_kick = False
    e.spawn_frame()
    var base = 14
    expect(e.on_kind[base] == V_KICK and e.on_freq[base] == 35.0, "20 kick 35")
    expect_eq(fixed(e.on_freq[base + 1], 4), "110.1243", "20 leading tone")
    expect(e.on_kind[base + 2] == V_SNARE, "20 snare")
    expect_eq(fixed(Float64(e.pool.v[base + 2].pan), 6), "-0.556006", "20 snare pan")
    expect_eq(fixed(e.on_freq[base + 4], 4), "587.3296", "20 snap fifth")
    expect_eq(fixed(Float64(e.pool.v[base + 4].pan), 6), "-0.832596", "20 last pan")
    expect_eq(fixed(e.pool.v[base + 1].sus, 4), "0.1250", "20 bass sus")
    expect_eq(fixed(Float64(e.pool.v[base + 1].gain), 4), "0.4500", "20 bass gain")
    expect(e.on_kind[base + 3] == V_KANUN and fixed(e.on_freq[base + 3], 4) == "330.3729", "20 kanun 330.3729")
    expect_eq(fixed(e.pool.v[base + 3].sus, 4), "1.2500", "20 kanun sus")
    expect_eq(fixed(Float64(e.pool.v[base + 3].pan), 6), "-0.318610", "20 kanun pan")
    expect_eq(fixed(e.pool.v[base + 4].sus, 4), "0.6250", "20 fifth sus")
    expect_eq(fixed(Float64(e.pool.v[base + 4].gain), 4), "0.0600", "20 fifth gain")
    expect_int(len(e.on_kind), base + 5, "20 five voices")
    # 21. ladder for root 40
    var e2 = Engine(48000.0, 64)
    e2.record = True
    var row2 = Row(K_PHRASE, 0, "x")
    row2.bar.root_hz = 40.0
    row2.bar.total = 16
    e2.add_phrase(row2^)
    e2.milestone = M_PHRASE_START
    e2.ev = False
    e2.spawn_frame()
    expect_int(len(e2.on_kind), 2 + 3, "21 ladder stops before 5 Hz")
    var w21b: List[String] = ["40.0000/0.04", "20.0000/0.10", "10.0000/0.15"]
    for j in range(3):
        expect_eq(fixed(e2.on_freq[2 + j], 4) + "/" + fixed(Float64(e2.pool.v[2 + j].gain), 2), w21b[j], "21 root 40 ladder " + String(j))
    # 22. strings tuned to (220)
    var sb = SymBank(48000.0)
    var t220: List[Float64] = [220.0]
    sb.set_targets(t220)
    ref p0 = sb.parts[0]
    expect_int(p0.n, 19, "22 mode count")
    var mf: List[String] = ["330.0000", "440.0000", "586.6667", "660.0000", "880.0000", "990.0000", "1173.3334", "1320.0000", "1650.0000", "1760.0000", "1980.0000", "2200.0000", "2346.6667", "2640.0000", "2933.3335", "3300.0000", "3520.0000", "3960.0000", "4400.0000"]
    var mc: List[String] = ["1.0000", "1.0000", "1.0000", "0.9200", "0.9200", "0.7800", "0.9200", "1.4400", "0.5600", "1.4400", "0.4600", "0.5600", "0.6600", "0.8400", "0.5600", "0.3000", "0.8400", "0.2400", "0.3000"]
    for i in range(19):
        expect_eq(fixed(Float64(p0.modes[i].freq), 4), mf[i], "22 mode freq " + String(i))
        expect_eq(fixed(Float64(p0.modes[i].coupling), 4), mc[i], "22 coupling " + String(i))
    expect_near(Float64(p0.modes[0].mphase), 2.701772, 1e-5, "22 mphase")
    expect_near(Float64(p0.modes[0].mrate), 0.149600, 1e-5, "22 mrate")
    # 23
    var sb23 = SymBank(48000.0)
    sb23.set_targets(sc)
    expect_int(sb23.parts[0].n, 34, "23 mode count")
    expect_eq(fixed(Float64(sb23.parts[0].modes[2].coupling), 0), "2", "23 third coupling")
    var w23: List[String] = ["330.3729/1", "348.0000/1", "391.5531/2", "440.4972/1"]
    for j in range(4):
        expect_eq(fixed(Float64(sb23.parts[0].modes[j].freq), 4) + "/" + fixed(Float64(sb23.parts[0].modes[j].coupling), 0), w23[j], "23 mode " + String(j))
    expect_eq(fixed(Float64(sb23.parts[0].modes[33].freq), 4), "4404.9717", "23 last mode")
    # 24/25. impulse: bounded, rings, decays by decay
    var sb24 = SymBank(48000.0)
    var t3: List[Float64] = [220.0, 275.0, 330.0]
    sb24.set_targets(t3)
    expect_int(sb24.parts[0].n, 22, "24 mode count")
    sb24.on = True
    var y0 = sb24.process(0.2, 0, 0, 0, 0)
    expect_near(Float64(y0), 0.003789, 1e-4, "24 y[0]")
    var peak: Float32 = 0.0
    for i in range(1, 48001):
        var y = sb24.process(0.0, 0, 0, 0, i)
        peak = max(peak, abs(y))
    expect(peak < 1.0 and peak > 0.001, "24 bounded and ringing")
    var sb25 = SymBank(48000.0)
    sb25.set_targets(t220)
    sb25.on = True
    sb25.set_decay(0.9)
    _ = sb25.process(0.2, 0, 0, 0, 0)
    for i in range(1, 48001):
        _ = sb25.process(0.0, 0, 0, 0, i)
    expect(not sb25.has_energy(), "25 decay 0.9: no energy after 48001 samples")
    # 27. retune keeps ringing strings
    var sb27 = SymBank(48000.0)
    var t440: List[Float64] = [440.0]
    sb27.set_targets(t440)
    sb27.on = True
    from std.math import sin
    for i in range(4800):
        _ = sb27.process(Float32(0.1 * sin(6.283185307179586 * 440.0 * Float64(i) / 48000.0)), 0, 0, 0, i)
    var t554: List[Float64] = [554.0]
    sb27.set_targets(t554)
    expect_int(sb27.parts[0].n, 38, "27 modes after retune")
    expect_int(sb27.parts[0].untargeted, 19, "27 untargeted")
    expect(sb27.process(0.0, 0, 0, 0, 4800) != 0.0, "27 next sample nonzero")
    # 28. silent bank
    var sb28 = SymBank(48000.0)
    sb28.on = True
    expect(sb28.process(0.5, 0, 0, 0, 0) == 0.0, "28 no modes")
    var sb28b = SymBank(48000.0)
    sb28b.set_targets(t440)
    sb28b.on = True
    for i in range(100):
        expect(sb28b.process(0.0, 0, 0, 0, i) == 0.0, "28 tuned, no excitation: 0.0")
    # 29. harmony weights
    var sb29 = SymBank(48000.0)
    var hc = SymChange()
    hc.has_harmony = True
    hc.h_ratio = [1.0, 1.2, 1.5]
    hc.h_weight = [0.5, 0.25, 0.25]
    sb29.targets = t220.copy()
    sb29.apply(hc)
    expect(len(sb29.wf) == 3 and sb29.wf[1] == 264.0 and sb29.ww[0] == 0.5 and sb29.ww[2] == 0.25, "29 weighted list")
    expect(sb29.wf[0] == 220.0 and sb29.wf[2] == 330.0 and sb29.ww[1] == 0.25, "29 (220, 0.5), (264, 0.25), (330, 0.25)")
    expect(sb29.ww[0] + sb29.ww[1] + sb29.ww[2] == 1.0, "29 weights sum to 1")
    # 30, 31. evolution
    var w = List[Int]()
    zigzag(4, 4, w)
    expect(len(w) == 5 and w[1] == 4 and w[2] == 2 and w[3] == 4 and w[4] == 0, "31 zigzag(4,4)")
    zigzag(1, 3, w)
    expect(len(w) == 2 and w[0] == 0 and w[1] == 0, "31 zigzag(1,3)")
    zigzag(5, 9, w)
    expect(w == [0, 4, 2, 4, 2, 0], "31 zigzag(5,9)")
    zigzag(0, 2, w)
    expect(w == [0], "31 zigzag(0,2)")
    var bx = Bar()
    bx.groups = [4, 3, 2]
    bx.scale = [1.0, 2.0, 3.0, 4.0, 5.0]
    bx.waypoints = [0, 4, 2, 0]
    bx.degrees = List[Int](length=9, fill=0)
    bx.ev_freq = List[Float64](length=9, fill=0.0)
    bx.ev_kick = List[Bool](length=9, fill=False)
    bx.total = 9
    bx.expand()
    expect(bx.degrees == [0, 1, 2, 3, 4, 3, 3, 2, 1], "31 expand((0,4,2,0), (4,3,2))")
    var bar = Bar()
    bar.groups = [3, 3, 2]
    bar.scale = sc.copy()
    bar.waypoints = [0, 3, 1, 0]
    bar.degrees = List[Int](length=8, fill=0)
    bar.ev_freq = List[Float64](length=8, fill=0.0)
    bar.ev_kick = List[Bool](length=8, fill=False)
    bar.total = 8
    bar.expand()
    expect(bar.degrees == [0, 1, 2, 3, 2, 2, 1, 1], "30 degrees before")
    var E = Rng()
    bar.evolve(E)
    expect(bar.waypoints == [0, 3, 2, 0], "30 waypoints after one evolve")
    expect(bar.degrees == [0, 1, 2, 3, 3, 2, 2, 1], "30 degrees after one evolve")
    for _ in range(5):
        bar.evolve(E)
    expect(bar.waypoints == [0, 3, 2, 0], "30 unchanged after five more")
    # 33. pool bound: no voice, three pan draws
    var e3 = Engine(48000.0, 64)
    var row3 = Row(K_PHRASE, 0, "x")
    row3.bar.scale = sc.copy()
    row3.bar.root_hz = 293.6648
    row3.bar.total = 16
    e3.add_phrase(row3^)
    e3.record = True
    for _ in range(POOL_CAP):
        _ = e3.pool.add(make_voice(V_BASS, 100.0, 10.0, 0.1, 0.0))
    e3.ev = True
    e3.ev_kick = False
    e3.ev_hz = 330.0
    e3.milestone = 0
    e3.spawn_frame()
    expect_int(e3.pool.n, POOL_CAP, "33 no voice created")
    expect_int(len(e3.on_kind), 0, "33 no onset line")
    var ref_r = Rng()
    for _ in range(3):
        _ = ref_r.rand_unit()
    expect(e3.R.next() == ref_r.next(), "33 R in step with an unbounded list")
    # 34: a session whose peak is 0.45 is written with gain 2.0
    var pl: List[Float32] = [0.45, 0.1, -0.2]
    var pr: List[Float32] = [0.0, -0.45, 0.05]
    var pcm = normalize16(pl, pr)
    expect(Int(pcm[0]) == Int(Float32(0.45) * Float32(2.0) * Float32(32767.0)) and Int(pcm[2]) == Int(Float32(0.1) * Float32(2.0) * Float32(32767.0)), "34 gain 2.0 for peak 0.45")
    print("test_synthesis: all expectations met")
