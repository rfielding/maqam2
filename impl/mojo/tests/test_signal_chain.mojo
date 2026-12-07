# signal-chain.md conformance tests. Reference values within 1e-4, exact items exactly.
# C25, C27 and C30 (the input queue, channel mapping, underruns) are in test_audio_core; C37's
# setup rows and C38's shape in test_hooks. C19, C23 and C24 inject the bus sums through the
# engine's test seam (Engine.inject); C29 plays a `cab modern` row reached by the sequencer.

from check import expect, expect_eq, expect_int, expect_near
from num import fixed
from std.math import sin, sqrt, log10
from dsp import soft_clip, Ladder, Flanger, Chorus, PingPong, Reverb, Cabinet, cab_length, flush
from settings import FxSettings, VcfBank, P_DL_TIME, P_FL_FB, P_CAB_MIX, FX_REVERB, FX_FLANGER, FX_CAB, CAB_VINTAGE, CAB_MODERN, CAB_OPEN
from timeline import App
from engine import Engine, T_ALL, T_MIC, T_BASS, T_KANUN
from synth import make_voice, V_KICK, V_BASS


def near(got: Float32, want: Float64, name: String) raises:
    expect_near(Float64(got), want, 1e-4, name)


def reverb_impulse(decay: Float32, mix: Float32, amp: Float32, n: Int, mut L: List[Float32], mut R: List[Float32]):
    var rv = Reverb(48000.0)
    rv.set_decay(decay)
    L.clear()
    R.clear()
    for i in range(n):
        var l: Float32 = amp if i == 0 else 0.0
        var r: Float32 = l
        rv.process(l, r, mix)
        L.append(l)
        R.append(r)


def rms(x: List[Float32], a: Int, b: Int) -> Float64:
    var s: Float64 = 0.0
    for i in range(a, b):
        s += Float64(x[i]) * Float64(x[i])
    return sqrt(s / Float64(b - a))


def engine_live(raw: Float32, mut e: Engine, mut l: Float32, mut r: Float32):
    e.frame_step(raw, 0.0, False, l, r)


def main() raises:
    # C1
    var c1x: List[Float32] = [0.1, 0.5, 1.0, 2.0, -2.0, 4.0]
    var c1y: List[Float64] = [0.084918, 0.413937, 0.749943, 0.990690, -0.990690, 1.000000]
    for i in range(6):
        near(soft_clip(c1x[i]), c1y[i], "C1 " + String(c1x[i]))
    # C2 ladder step
    var ld = Ladder(48000.0)
    ld.set(1200.0, 0.35, 1.5)
    var c2: List[Float64] = [0.000297, 0.001308, 0.003454, 0.007096, 0.012495, 0.019802, 0.029058, 0.040209]
    var y: Float32 = 0.0
    for i in range(4800):
        y = ld.process(0.5)
        if i < 8:
            near(y, c2[i], "C2 output " + String(i))
        if i == 47:
            near(y, 0.391818, "C2 output 47")
        if i == 479:
            near(y, 0.372487, "C2 output 479")
    near(y, 0.372487, "C2 output 4799")
    # C3 ladder impulse at 44.1 kHz
    var l3 = Ladder(44100.0)
    l3.set(900.0, 0.65, 3.5)
    var c3: List[Float64] = [0.000659, 0.002216, 0.004657, 0.007822, 0.011478, 0.015367, 0.019236, 0.022854]
    var mx3: Float32 = -10.0
    var mn3: Float32 = 10.0
    var imx3 = -1
    var imn3 = -1
    for i in range(2001):
        var y3 = l3.process(Float32(1.0) if i == 0 else Float32(0.0))
        if i < 8:
            near(y3, c3[i], "C3 output " + String(i))
        if y3 > mx3:
            mx3 = y3
            imx3 = i
        if y3 < mn3:
            mn3 = y3
            imn3 = i
    near(mx3, 0.031536, "C3 maximum")
    expect_int(imx3, 12, "C3 maximum at 12")
    near(mn3, -0.025935, "C3 minimum")
    expect_int(imn3, 30, "C3 minimum at 30")
    for i in range(3 * 44100):
        var y3 = l3.process(0.0)
        if i >= 3 * 44100 - 2000:
            expect(abs(y3) < 0.001, "C3 after 3 s below 0.001")
    # C4, C5
    var l4 = Ladder(48000.0)
    l4.set(5000.0, 0.35, 1.5)
    _ = l4.process(0.0)
    expect_near(Float64(l4.cs), 1215.800537, 1e-3, "C4 cs after 1")
    for _ in range(239):
        _ = l4.process(0.0)
    expect_near(Float64(l4.cs), 3602.064453, 1e-2, "C4 cs after 240")
    var l5 = Ladder(48000.0)
    l5.set(22000.0, 0.35, 1.5)
    expect(l5.ct == 21600.0, "C5 ct")
    expect_eq(fixed(Float64(l5.a_s), 6), "0.995842", "C5 as")
    # C6 bank exclusivity
    var a = App()
    a.execute_line("vcf bass 500")
    a.execute_line("vcf kanun 700")
    expect(a.bank.s[T_BASS].enabled and a.bank.s[T_KANUN].enabled and a.bank.focus == T_KANUN, "C6 bass and kanun")
    a.execute_line("vcf off")
    for t in range(6):
        expect(not a.bank.s[t].enabled, "C6 vcf off disables " + String(t))
    a.execute_line("vcf 900")
    a.execute_line("vcf mic 800")
    expect(a.bank.s[T_MIC].enabled and not a.bank.s[T_ALL].enabled, "C6 mic after all")
    a.execute_line("res 0.5")
    expect_near(Float64(a.bank.s[T_MIC].res), 0.5, 1e-7, "C6 res follows the focus")
    # C7 VCF ticks
    var b = App()
    b.execute_line("vcf bass 1200")
    b.execute_line("vcf bass cut=+100t")
    for _ in range(3):
        b.bank.tick()
    expect(b.bank.s[T_BASS].cutoff == 1500.0, "C7 three ticks")
    b.execute_line("vcf bass cut=+0")
    for _ in range(3):
        b.bank.tick()
    expect(b.bank.s[T_BASS].cutoff == 1500.0, "C7 step stopped")
    b.execute_line("vcf bass 21950")
    b.execute_line("vcf bass cut=+100t")
    b.bank.tick()
    expect(b.bank.s[T_BASS].cutoff == 22000.0, "C7 clamped")
    b.execute_line("vcf bass 900 cut=+100t")
    expect(b.bank.s[T_BASS].cutoff == 22000.0 and b.bank.s[T_BASS].cut_step == 100.0, "C7 the later word wins: only the step is set")
    var b7 = App()
    b7.execute_line("vcf bass 1200")
    b7.execute_line("vcf bass cut=+100t")
    b7.execute_line("vcf bass off")
    expect(not b7.bank.s[T_BASS].enabled, "C7 bass disabled")
    var cut7 = b7.bank.s[T_BASS].cutoff
    for _ in range(3):
        b7.bank.tick()
    expect(b7.bank.s[T_BASS].cutoff == cut7, "C7 a disabled setting's steps do not move it")
    # C8, C9 cabinet response
    var cab = Cabinet(48000.0)
    expect_int(cab.n, 288, "C8 N")
    var c8m: List[Int] = [CAB_VINTAGE, CAB_MODERN, CAB_OPEN]
    var c8h: List[List[Float64]] = [
        [0.676958, -1.000000, 0.822135, -0.893225, 0.843134, -0.850058, -0.024736],
        [0.646312, -1.000000, 0.830571, -0.882050, 0.843747, -0.839168, -0.010660],
        [0.626472, -1.000000, 0.843174, -0.889528, 0.860271, -0.857271, -0.043557],
    ]
    for m in range(3):
        cab.build(c8m[m])
        expect_int(cab.n, 288, "C8 N model " + String(m))
        for i in range(6):
            near(cab.h[i], c8h[m][i], "C8 model " + String(m) + " h" + String(i))
        near(cab.h[287], c8h[m][6], "C8 model " + String(m) + " last")
        var pk = 0
        for i in range(288):
            if abs(cab.h[i]) > abs(cab.h[pk]):
                pk = i
        expect_int(pk, 1, "C8 model " + String(m) + " peak at index 1")
    expect_int(cab_length(44100.0), 265, "C9 44.1k")
    expect_int(cab_length(4000.0), 64, "C9 4k")
    expect_int(cab_length(96000.0), 384, "C9 96k")
    expect_int(cab_length(8000.0), 64, "C9 8k")
    var c96 = Cabinet(96000.0)
    near(c96.h[0], 0.781046, "C9 96k h0")
    near(c96.h[1], -1.0, "C9 96k h1")
    var c441 = Cabinet(44100.0)
    near(c441.h[0], 0.664331, "C9 44.1k h0")
    near(c441.h[1], -1.0, "C9 44.1k h1")
    for sr9 in [Float32(8000.0), Float32(4000.0)]:
        var c9 = Cabinet(sr9)
        expect_int(c9.n, 64, "C9 N at " + String(sr9))
        near(c9.h[0], 0.531272, "C9 h0 at " + String(sr9))
        near(c9.h[1], -1.0, "C9 h1 at " + String(sr9))
    # C10 processing
    var cv = Cabinet(48000.0)
    near(cv.process(1.0, 1.0), 0.676958, "C10 mix 1 [0]")
    near(cv.process(0.0, 1.0), -1.0, "C10 mix 1 [1]")
    near(cv.process(0.0, 1.0), 0.822135, "C10 mix 1 [2]")
    var cm = Cabinet(48000.0)
    cm.build(CAB_MODERN)
    var c10: List[Float64] = [0.323156, -0.176844, 0.238442, -0.202583, 0.219290]
    for i in range(5):
        near(cm.process(0.5, 1.0), c10[i], "C10 modern " + String(i))
    var ch10 = Cabinet(48000.0)
    near(ch10.process(1.0, 0.5), 0.838479, "C10 mix 0.5 [0]")
    near(ch10.process(0.0, 0.5), -0.5, "C10 mix 0.5 [1]")
    near(ch10.process(0.0, 0.5), 0.411068, "C10 mix 0.5 [2]")
    # cabinet off (the engine's live stage): 0.25 passes, the history is not written
    var e10 = Engine(48000.0, 64)
    e10.has_input = True
    var ol10: Float32 = 0.0
    var or10: Float32 = 0.0
    e10.frame_step(0.25, 0.0, False, ol10, or10)
    expect(e10.last_live == 0.25, "C10 cabinet off: 0.25 gives 0.25")
    var hist0 = True
    for v in e10.cab.hist:
        if v != 0.0:
            hist0 = False
    expect(hist0, "C10 cabinet off: history not written")
    # C11 flanger
    var fl = Flanger(48000.0)
    for i in range(400):
        var l: Float32 = 1.0 if i == 0 else 0.0
        var r: Float32 = l
        fl.process(l, r, 0.22, 0.75, 2.8, 0.45, 0.35)
        expect(l == r, "C11 right equals left")
        if i == 0:
            near(l, 0.65, "C11 [0]")
        elif i == 134:
            near(l, 0.073871, "C11 [134]")
        elif i == 135:
            near(l, 0.277160, "C11 [135]")
        elif i == 269:
            near(l, 0.027230, "C11 [269]")
        elif i == 270:
            near(l, 0.107911, "C11 [270]")
        elif i == 271:
            near(l, 0.023281, "C11 [271]")
        else:
            expect(l == 0.0, "C11 zero at " + String(i))
    # C12 chorus
    var ch = Chorus(48000.0)
    for i in range(1500):
        var l: Float32 = 1.0 if i == 0 else 0.0
        var r: Float32 = l
        ch.process(l, r, 0.7, 0.55, 18.0, 0.32)
        if i == 0:
            near(l, 0.68, "C12 left 0")
            near(r, 0.68, "C12 right 0")
        elif i == 893:
            near(l, 0.278359, "C12 left 893")
        elif i == 894:
            near(l, 0.052031, "C12 left 894")
        elif i == 1150:
            near(r, 0.315273, "C12 right 1150")
        if i != 0 and i != 893 and i != 894:
            expect(abs(l) < 1e-4, "C12 left zero at " + String(i) + ": " + String(l))
        if i != 0 and i != 1150:
            expect(abs(r) < 1e-4, "C12 right zero at " + String(i) + ": " + String(r))
    # C13 ping-pong
    var pp = PingPong(48000.0)
    pp.set_time(0.28)
    expect_int(pp.n_pp, 13440, "C13 n_pp")
    var pp44 = PingPong(44100.0)
    pp44.set_time(0.28)
    expect_int(pp44.n_pp, 12348, "C13 n_pp 44.1k")
    for i in range(45000):
        var l: Float32 = 1.0 if i == 0 else 0.0
        var r: Float32 = 0.0
        pp.process(l, r, 0.42, 0.22)
        if i == 0:
            expect(l == 1.0 and r == 0.0, "C13 left 1 at 0")
        elif i == 13440:
            near(l, 0.22, "C13 left 13440")
        elif i == 26880:
            near(r, 0.0924, "C13 right 26880")
        elif i == 40320:
            near(l, 0.038808, "C13 left 40320")
        elif i != 0:
            expect(l == 0.0 and r == 0.0, "C13 zero at " + String(i))
    # C14 reverb constants
    var rv = Reverb(48000.0)
    var aps: List[Int] = [229, 172, 611, 447, 245, 184, 654, 478]
    var tks: List[Int] = [1426, 1781, 1973, 2098, 2558, 2875, 3250, 3518]
    for i in range(8):
        expect_int(len(rv.ap[i].buf), aps[i], "C14 allpass " + String(i))
        expect_int(len(rv.lines[i].buf), tks[i], "C14 tank " + String(i))
    var r44 = Reverb(44100.0)
    var aps44: List[Int] = [210, 158, 561, 411, 225, 169, 601, 439]
    var tks44: List[Int] = [1310, 1636, 1813, 1927, 2351, 2642, 2986, 3233]
    for i in range(8):
        expect_int(len(r44.ap[i].buf), aps44[i], "C14 44.1k allpass " + String(i))
        expect_int(len(r44.lines[i].buf), tks44[i], "C14 44.1k tank " + String(i))
    near(rv.a, 0.984415, "C14 a")
    near(rv.c, 0.480297, "C14 c")
    near(rv.k, 0.478471, "C14 k decay 0.65")
    var g65: List[Float64] = [0.877653, 0.849597, 0.834799, 0.825304, 0.791281, 0.768655, 0.742723, 0.724728]
    for i in range(8):
        near(rv.g[i], g65[i], "C14 g" + String(i) + " decay 0.65")
    rv.set_decay(0.0)
    near(rv.k, 1.2, "C14 k decay 0")
    near(rv.g[0], 0.440048, "C14 g0 decay 0")
    near(rv.g[1], 0.358715, "C14 g1 decay 0")
    rv.set_decay(0.98)
    near(rv.k, 0.3, "C14 k decay 0.98")
    near(rv.g[0], 0.949989, "C14 g0 decay 0.98")
    near(rv.g[1], 0.937933, "C14 g1 decay 0.98")
    expect_near(0.25 * (16.0 ** (0.0 / 0.98)), 0.25, 1e-12, "C14 T60 decay 0")
    expect_near(0.25 * (16.0 ** (Float64(Float32(0.98)) / 0.98)), 4.0, 1e-6, "C14 T60 decay 0.98")
    for i in range(8):
        expect(rv.g[i] < 1.0, "C14 g below 1")
    # C15 impulse
    var L = List[Float32]()
    var R = List[Float32]()
    reverb_impulse(0.65, 0.18, 1.0, 4000, L, R)
    near(L[0], 0.82, "C15 [0]")
    for i in range(1, 1426):
        expect(L[i] == 0.0, "C15 left zero at " + String(i))
    for i in range(1, 1781):
        expect(R[i] == 0.0, "C15 right zero at " + String(i))
    near(R[0], 0.82, "C15 right [0]")
    near(L[1426], 0.004560, "C15 left 1426")
    near(L[1427], 0.002227, "C15 left 1427")
    near(L[1428], 0.001019, "C15 left 1428")
    near(R[1781], 0.004414, "C15 right 1781")
    near(R[1782], 0.002156, "C15 right 1782")
    near(R[1783], 0.000986, "C15 right 1783")
    near(L[2000], 0.001398, "C15 left 2000")
    near(R[2000], 0.000142, "C15 right 2000")
    near(L[3999], -0.000170, "C15 left 3999")
    near(R[3999], -0.000055, "C15 right 3999")
    var r15 = Reverb(48000.0)
    for i in range(48000 * 10 + 4000):
        var l: Float32 = 1.0 if i == 0 else 0.0
        var r: Float32 = l
        r15.process(l, r, 0.18)
    expect(r15.state_all_zero(), "C15 after 10 s of zeros every state value is 0")
    # C16 restart through the engine's lifecycle (receive settings: off then on clears)
    var e16 = Engine(48000.0, 64)
    var fx = FxSettings()
    fx.on[FX_REVERB] = True
    e16.set_fx_settings(fx)
    for i in range(2000):
        var l: Float32 = 1.0 if i == 0 else 0.0
        var r: Float32 = l
        e16.reverb.process(l, r, 0.18)
    fx.on[FX_REVERB] = False
    e16.set_fx_settings(fx)
    fx.on[FX_REVERB] = True
    e16.set_fx_settings(fx)
    for i in range(4000):
        var l: Float32 = 1.0 if i == 0 else 0.0
        var r: Float32 = l
        e16.reverb.process(l, r, 0.18)
        expect(l == L[i] and r == R[i], "C16 equals a fresh reverb at " + String(i))
    # C16: the same after ResetSessionState
    var e16b = Engine(48000.0, 64)
    e16b.set_fx_settings(fx)
    for i in range(2000):
        var l: Float32 = 1.0 if i == 0 else 0.0
        var r: Float32 = l
        e16b.reverb.process(l, r, 0.18)
    e16b.reset_session_state()
    for i in range(4000):
        var l: Float32 = 1.0 if i == 0 else 0.0
        var r: Float32 = l
        e16b.reverb.process(l, r, 0.18)
        expect(l == L[i] and r == R[i], "C16 after ResetSessionState equals a fresh reverb at " + String(i))
    # C17/C33 linearity, C35 flush
    var L1 = List[Float32]()
    var R1 = List[Float32]()
    var Lh = List[Float32]()
    var Rh = List[Float32]()
    reverb_impulse(0.65, 1.0, 1.0, 10000, L1, R1)
    reverb_impulse(0.65, 1.0, 0.5, 10000, Lh, Rh)
    for i in range(10000):
        expect(Lh[i] == L1[i] * 0.5 and Rh[i] == R1[i] * 0.5, "C17 half at " + String(i))
    # C33: within 1e-9 at every index below 10 * T60 * sr, for decay 0, 0.65, 0.98
    for d33 in [Float32(0.0), Float32(0.65), Float32(0.98)]:
        var n33 = Int(10.0 * 0.25 * (16.0 ** (Float64(d33) / 0.98)) * 48000.0)
        var A1 = List[Float32]()
        var B1 = List[Float32]()
        var Ah = List[Float32]()
        var Bh = List[Float32]()
        reverb_impulse(d33, 1.0, 1.0, n33, A1, B1)
        reverb_impulse(d33, 1.0, 0.5, n33, Ah, Bh)
        for i in range(n33):
            if abs(Float64(Ah[i]) - 0.5 * Float64(A1[i])) > 1e-9 or abs(Float64(Bh[i]) - 0.5 * Float64(B1[i])) > 1e-9:
                raise Error("FAILED: C33 half at " + String(i) + ", decay " + String(d33))
    # C31 tail, C32 density and width, for decay 0, 0.65, 0.98
    var decays: List[Float32] = [0.0, 0.65, 0.98]
    for d in decays:
        var t60 = 0.25 * (16.0 ** (Float64(d) / 0.98))
        var n = Int(1.5 * t60 * 48000.0) + 2400 + 10
        var TL = List[Float32]()
        var TR = List[Float32]()
        reverb_impulse(d, 1.0, 1.0, n, TL, TR)
        var early = rms(TL, 1440, 3840)
        var at15 = rms(TL, Int(1.5 * t60 * 48000.0), Int(1.5 * t60 * 48000.0) + 2400)
        var at05 = rms(TL, Int(0.5 * t60 * 48000.0), Int(0.5 * t60 * 48000.0) + 2400)
        expect(at15 <= early * 0.001, "C31 tail at 1.5 T60, decay " + String(d))
        expect(at05 > early * 0.001, "C31 tail at 0.5 T60, decay " + String(d))
        var earlyr = rms(TR, 1440, 3840)
        var at15r = rms(TR, Int(1.5 * t60 * 48000.0), Int(1.5 * t60 * 48000.0) + 2400)
        var at05r = rms(TR, Int(0.5 * t60 * 48000.0), Int(0.5 * t60 * 48000.0) + 2400)
        expect(at15r <= earlyr * 0.001, "C31 right tail at 1.5 T60, decay " + String(d))
        expect(at05r > earlyr * 0.001, "C31 right tail at 0.5 T60, decay " + String(d))
    var DL = List[Float32]()
    var DR = List[Float32]()
    reverb_impulse(0.65, 1.0, 1.0, 9600, DL, DR)
    var sxy: Float64 = 0.0
    var sxx: Float64 = 0.0
    var syy: Float64 = 0.0
    var mx: Float64 = 0.0
    var my: Float64 = 0.0
    for i in range(4800, 9600):
        expect(DL[i] != 0.0 and DR[i] != 0.0, "C32 nonzero at " + String(i))
        mx += Float64(DL[i])
        my += Float64(DR[i])
    mx /= 4800.0
    my /= 4800.0
    for i in range(4800, 9600):
        sxy += (Float64(DL[i]) - mx) * (Float64(DR[i]) - my)
        sxx += (Float64(DL[i]) - mx) ** 2
        syy += (Float64(DR[i]) - my) ** 2
    expect(abs(sxy / sqrt(sxx * syy)) < 0.3, "C32 correlation below 0.3")
    # C34 low end
    var lev = List[Float64]()
    for hz in [40.0, 1000.0]:
        var rz = Reverb(48000.0)
        var acc: Float64 = 0.0
        for i in range(144000):
            var x = Float32(0.5 * sin(6.283185307179586 * hz * Float64(i) / 48000.0))
            var l = x
            var r = x
            rz.process(l, r, 1.0)
            if i >= 96000:
                acc += Float64(l) * Float64(l)
        lev.append(sqrt(acc / 48000.0))
    expect(20.0 * log10(lev[0] / lev[1]) <= -12.0, "C34 40 Hz at least 12 dB below 1 kHz")
    # C35: after C31's impulse and 10 s + 3 T60 of zeros every state value is 0, for each decay;
    # no subnormal is ever written: every write goes through flush (checked here on its own), the
    # one-sample state every sample and the delay lines (each value kept at least 172 samples)
    # every 64 samples
    expect(flush(Float32(1e-16)) == 0.0 and flush(Float32(-9e-16)) == 0.0 and flush(Float32(2e-15)) == Float32(2e-15), "C35 flush")
    for d35 in [Float32(0.0), Float32(0.65), Float32(0.98)]:
        var r35 = Reverb(48000.0)
        r35.set_decay(d35)
        var n35 = Int((10.0 + 3.0 * 0.25 * (16.0 ** (Float64(d35) / 0.98))) * 48000.0) + 1
        for i in range(n35):
            var l: Float32 = 1.0 if i == 0 else 0.0
            var r: Float32 = l
            r35.process(l, r, 1.0)
            for k in range(8):
                if (r35.z[k] != 0.0 and abs(r35.z[k]) < Float32(1e-15)) or (r35.hp[k] != 0.0 and abs(r35.hp[k]) < Float32(1e-15)):
                    raise Error("FAILED: C35 subnormal state at " + String(i))
            if i % 64 == 0 and r35.has_subnormal_state():
                raise Error("FAILED: C35 subnormal delay state at " + String(i))
        expect(r35.state_all_zero(), "C35 state exactly 0, decay " + String(d35))
    # C18 mic bus, C20 dry route, C21 vcf all, C22 vcf mic, C26 quiet
    var e = Engine(48000.0, 64)
    e.has_input = True
    var ol: Float32 = 0.0
    var orr: Float32 = 0.0
    engine_live(0.5, e, ol, orr)
    expect(ol == 0.5 and orr == 0.5, "C18 (0.5, 0.5)")
    e.vol = 2.0
    e.bus_vol[T_MIC] = 0.75
    engine_live(0.5, e, ol, orr)
    expect(ol == 0.75 and orr == 0.75, "C18 vol 2, vol mic 0.75")
    e.vol = 1.0
    e.bus_vol[T_MIC] = 1.0
    engine_live(1.5, e, ol, orr)
    expect(ol == 1.0, "C18 clamped")
    e.nam_route = 0
    expect(e.raw_input(0.8, 0.2) == 0.8, "C20 route left")
    e.nam_route = 1
    expect(e.raw_input(0.8, 0.2) == 0.2, "C20 route right")
    e.nam_route = 2
    expect(e.raw_input(0.8, 0.2) == 0.5, "C20 route both")
    e.dry_pct = 100.0
    engine_live(0.8, e, ol, orr)
    near(ol, 0.8, "C20 dry 100")
    # the whole frame, input (0.8, 0.2) with dry 100, for each route
    var c20_want: List[Float64] = [0.8, 0.2, 0.5]
    for route in range(3):
        var e20 = Engine(48000.0, 64)
        e20.has_input = True
        e20.nam_route = route
        e20.dry_pct = 100.0
        var il = List[Float32](length=1, fill=0.8)
        var ir = List[Float32](length=1, fill=0.2)
        var outl = List[Float32](length=1, fill=0.0)
        var outr = List[Float32](length=1, fill=0.0)
        e20.process_block(il, ir, 1, outl, outr)
        near(outl[0], c20_want[route], "C20 route " + String(route) + " left")
        near(outr[0], c20_want[route], "C20 route " + String(route) + " right")
    var e21 = Engine(48000.0, 64)
    e21.has_input = True
    var app21 = App()
    app21.execute_line("vcf 1200 0.35 1.5")
    e21.set_bank(app21.bank.copy())
    var c21: List[Float64] = [0.000258, 0.001138, 0.003008]
    for i in range(48000):
        engine_live(0.5, e21, ol, orr)
        if i < 3:
            near(ol, c21[i], "C21 output " + String(i))
    near(ol, 0.320325, "C21 after 1 s")
    var e21m = Engine(48000.0, 64)
    e21m.has_input = True
    e21m.set_bank(app21.bank.copy())
    e21m.bus_vol[T_MIC] = 0.3
    var olm: Float32 = 0.0
    var orm: Float32 = 0.0
    var e21r = Engine(48000.0, 64)
    e21r.has_input = True
    e21r.set_bank(app21.bank.copy())
    for i in range(100):
        engine_live(0.5, e21m, olm, orm)
        engine_live(0.5, e21r, ol, orr)
        expect(olm == ol and orm == orr, "C21 vol mic has no effect at " + String(i))
    var e22 = Engine(48000.0, 64)
    e22.has_input = True
    var app22 = App()
    app22.execute_line("vcf mic 1200")
    e22.set_bank(app22.bank.copy())
    for i in range(3):
        engine_live(0.5, e22, ol, orr)
        near(ol, c2[i], "C22 output " + String(i))
    var e26 = Engine(48000.0, 64)
    engine_live(0.0, e26, ol, orr)
    expect(ol == 0.0 and orr == 0.0 and e26.frame == 1, "C26 quiet")
    for t in range(6):
        ref fl26 = e26.filters[t]
        expect(fl26.l.z1 == 0.0 and fl26.l.z2 == 0.0 and fl26.l.z3 == 0.0 and fl26.l.z4 == 0.0 and fl26.r.z1 == 0.0 and fl26.r.z2 == 0.0 and fl26.r.z3 == 0.0 and fl26.r.z4 == 0.0, "C26 the filters' z are 0")
    var e26b = Engine(48000.0, 64)
    e26b.has_input = True
    engine_live(0.0, e26b, ol, orr)
    expect(ol == 0.0 and orr == 0.0, "C26 input present, zero input: outputs 0")
    expect(e26b.frame == 1, "C26 the frame is processed")
    # C19 master and mic sum: dry pair (1.0, -0.5) injected, live 0.5, vol 1
    var e19 = Engine(48000.0, 64)
    e19.has_input = True
    e19.inject = True
    e19.inj_dry_l = 1.0
    e19.inj_dry_r = -0.5
    engine_live(0.5, e19, ol, orr)
    near(ol, 1.0, "C19 left")
    near(orr, 0.086063, "C19 right")
    e19.dry_pct = 25.0
    engine_live(0.5, e19, ol, orr)
    near(ol, 0.875, "C19 dry 25 left")
    near(orr, 0.189547, "C19 dry 25 right")
    # C23 flanger through the soft clip: dry pair impulse 1 on both
    var e23 = Engine(48000.0, 64)
    var fx23 = FxSettings()
    fx23.on[FX_FLANGER] = True
    e23.set_fx_settings(fx23)
    e23.inject = True
    for i in range(136):
        e23.inj_dry_l = 1.0 if i == 0 else 0.0
        e23.inj_dry_r = e23.inj_dry_l
        engine_live(0.0, e23, ol, orr)
        if i == 0:
            near(ol, 0.527179, "C23 left 0")
        elif i == 134:
            near(ol, 0.062757, "C23 left 134")
        elif i == 135:
            near(ol, 0.233796, "C23 left 135")
    # C24 bus volume: vcf bass 500, vol bass 0: an injected bass pair of 1.0 contributes exactly 0
    var app24 = App()
    app24.execute_line("vcf bass 500")
    var e24a = Engine(48000.0, 64)
    var e24b = Engine(48000.0, 64)
    e24a.set_bank(app24.bank.copy())
    e24b.set_bank(app24.bank.copy())
    e24a.bus_vol[T_BASS] = 0.0
    e24b.bus_vol[T_BASS] = 0.0
    e24a.has_input = True
    e24b.has_input = True
    e24a.inject = True
    e24a.inj_bus_l[T_BASS] = 1.0
    e24a.inj_bus_r[T_BASS] = 1.0
    var la: Float32 = 0.0
    var ra: Float32 = 0.0
    for i in range(200):
        engine_live(0.0, e24a, la, ra)
        engine_live(0.0, e24b, ol, orr)
        expect(la == ol and ra == orr, "C24 a muted bass bus contributes exactly 0 at " + String(i))
    # vcf bass off, vol bass 0: the sub-bass voices go to dry, unscaled
    var e24c = Engine(48000.0, 64)
    var e24d = Engine(48000.0, 64)
    e24c.bus_vol[T_BASS] = 0.0
    _ = e24c.pool.add(make_voice(V_BASS, 110.0, 0.0, 0.5, 0.0))
    _ = e24d.pool.add(make_voice(V_BASS, 110.0, 0.0, 0.5, 0.0))
    var heard = False
    for i in range(400):
        engine_live(0.0, e24c, la, ra)
        engine_live(0.0, e24d, ol, orr)
        expect(la == ol and ra == orr, "C24 bass voices on dry ignore vol bass at " + String(i))
        if la != 0.0:
            heard = True
    expect(heard, "C24 the bass voice sounds")
    # C29 a `cab modern` row reached by the sequencer while the model is vintage: from that frame
    # the live input goes through the modern response with cleared history (C10's modern values)
    var app29 = App()
    app29.execute_line("d bayati 1111")
    app29.execute_line("cab modern")
    var e29 = Engine(48000.0, 64)
    e29.load_session(app29.rows)
    var fx29 = FxSettings()
    fx29.on[FX_CAB] = True
    fx29.model = CAB_VINTAGE
    e29.set_fx_settings(fx29)
    e29.has_input = True
    var at29 = -1
    var got29 = List[Float32]()
    for f29 in range(60000):
        engine_live(0.5, e29, ol, orr)
        if at29 < 0 and e29.fx.model == CAB_MODERN:
            at29 = f29
        if at29 >= 0 and len(got29) < 5:
            got29.append(e29.last_live)
    expect(at29 > 0, "C29 the row is reached mid-run")
    for i in range(5):
        near(got29[i], c10[i], "C29 modern response, cleared history, sample " + String(i))
    # C28 FX ticks
    var f = App()
    f.execute_line("delay time=0.01")
    f.execute_line("delay time=+0.5t")
    for _ in range(5):
        f.fx.tick()
    expect(f.fx.v[P_DL_TIME] == 2.0, "C28 time clamped at 2")
    var pp28 = PingPong(48000.0)
    pp28.set_time(f.fx.v[P_DL_TIME])
    expect_int(pp28.n_pp, 96000, "C28 n_pp")
    f.execute_line("flanger feedback=0.9")
    f.execute_line("flanger feedback=+0.1t")
    f.fx.tick()
    near(f.fx.v[P_FL_FB], 0.95, "C28 flanger feedback")
    f.execute_line("cab mix=+0.1t")
    expect(f.message.startswith("FX line"), "C28 cab step accepted")
    f.fx.tick()
    expect(f.fx.v[P_CAB_MIX] == 1.0, "C28 cab mix never moves")
    # C36 per-frame quiet decision: a kick spawned at frame 10 of a block sounds at frame 10
    for at36 in [10, 0, 63]:
        var e36 = Engine(48000.0, 64)
        for i in range(64):
            if i == at36:
                _ = e36.pool.add(make_voice(V_KICK, 40.0, 0.0, 0.65, 0.0))
            engine_live(0.0, e36, ol, orr)
            if i < at36:
                expect(ol == 0.0 and orr == 0.0, "C36 quiet before the kick at " + String(i))
            if i == at36:
                expect(ol != 0.0, "C36 the kick's first sample at " + String(at36))
    # C37 bench input and setup
    var w = 2.0 * 3.141592653589793 * 82.4069 / 48000.0
    var c37: List[Float64] = [0.0, 0.005393, 0.010786, 0.016178]
    for i in range(4):
        expect_near(0.5 * sin(w * Float64(i)), c37[i], 1e-4, "C37 input " + String(i))
    expect_near(0.5 * sin(w * 12000.0), -0.298260, 1e-4, "C37 input 12000")
    print("test_signal_chain: all expectations met")
