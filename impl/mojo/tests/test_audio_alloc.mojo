# signal-chain.md 9, "block, allocate or free in the callback": sessions run through the callback
# with a failing allocator. Run with build/allocwatch.so preloaded (the Makefile does, on Linux):
# every allocation or free made while this thread is named "mqrt" renames it "mqrt!". The test
# first proves the watcher sees an allocation, then names the thread around each callback only,
# so the producer's own work (copying commands in, freeing what comes back) is not counted.
# Without the watcher (macOS, or run by hand) it says so and passes unless MAQAM_ALLOCWATCH=1.

from check import expect
from std.ffi import external_call, c_int
from std.os import getenv
from std.memory import ArcPointer
from audio_core import AudioCore, FMT_F32
from timeline import (
    AudioCmd, Row, ModelBox, load_session_text, start_settings, A_ADD_PHRASE, A_CLEAR, A_SET_BPM,
    A_SET_SUSTAIN, A_SET_VCF_BANK, A_SET_FX_SETTINGS, A_SET_SYMPATHETICS, A_SET_CUR_PHRASE,
    A_SET_NAM_MODEL, A_SET_NAM_ENABLED, A_SET_NAM_GAIN, A_RESET_SESSION_STATE, A_REMOVE_PHRASE,
    A_INSERT_PHRASE, A_REPLACE_PHRASE, A_ROTATE, A_MOVE_PHRASE, A_SET_VOL, A_SET_BUS_VOL, A_SET_DRY,
    A_NAM_LATENCY_PROBE, A_SET_PAUSED, A_QUEUE_NEXT_PHRASE,
)
from fileio import read_file_bytes
from settings import VcfBank, FxSettings, FX_FLANGER, FX_CHORUS, FX_REVERB, FX_DELAY, FX_CAB
from tuning import STARTUP_BASE
from nam import NamModel


def set_name(watched: Bool):
    var nb = SIMD[DType.uint8, 16](109, 113, 114, 116, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)   # "mqrt"
    if not watched:
        nb = SIMD[DType.uint8, 16](109, 97, 105, 110, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)    # "main"
    _ = external_call["prctl", c_int](c_int(15), Pointer(to=nb), Int(0), Int(0), Int(0))


def flagged() -> Bool:
    var buf = SIMD[DType.uint8, 16](0)
    _ = external_call["prctl", c_int](c_int(16), Pointer(to=buf), Int(0), Int(0), Int(0))
    return buf[0] == 109 and buf[1] == 113 and buf[4] == 33


def watcher_works(n: Int) -> Bool:
    set_name(True)
    var l = List[Int](capacity=n)
    for i in range(n):
        l.append(i)
    _ = external_call["write", Int](c_int(1), l.unsafe_ptr(), Int(0))
    var f = flagged()
    set_name(False)
    return f


struct Rig(Movable):
    var core: AudioCore
    var buf: List[Float32]
    var blocks: Int
    var n0: Int

    def __init__(out self):
        self.core = AudioCore(48000.0, True)
        self.buf = List[Float32](length=2 * 4096, fill=0.0)
        self.blocks = 0
        self.n0 = 0

    def push(mut self, c: AudioCmd) raises:
        while not self.core.cmds.try_push(c):
            self.run(1, "draining a full ring")

    def run(mut self, n: Int, what: String) raises:
        for _ in range(n):
            # the capture side (not watched): one 64-frame chunk of a sine per block
            for i in range(64):
                var x = Float32(0.5) * Float32(((self.n0 + i) % 97)) / Float32(97.0)
                _ = self.core.input.push(x, x, 1000000000 + self.n0 * 20833)
            self.core.input.set_chunk(64)
            self.n0 += 64
            var frames = 64 if self.blocks % 7 != 3 else 37
            set_name(True)
            self.core.callback(Int(self.buf.unsafe_ptr()), frames, 2, FMT_F32, 1000000000 + self.n0 * 20833 + 3000000)
            var f = flagged()
            set_name(False)
            self.blocks += 1
            expect(not f, "the callback allocated or freed (" + what + ", block " + String(self.blocks) + ")")
            _ = self.core.reclaim()


def wts(n: Int) -> String:
    """W(0..n-1) of nam.md 11 as a JSON array."""
    var s = String("[")
    for i in range(n):
        if i > 0:
            s += ","
        s += String(Float64(2 * (i % 18) - 17) / 40.0)
    return s + "]"


def a1(fields: String) -> String:
    return "{\"input_size\":1,\"condition_size\":1,\"gated\":false,\"head_bias\":false," + fields + "}"


def wavenet(config: String, weights: String) -> String:
    return "{\"version\":\"0.5.4\",\"architecture\":\"WaveNet\",\"config\":" + config + ",\"weights\":" + weights + "}"


def c2_text() -> String:
    return wavenet("{\"layers\":[" + a1("\"channels\":2,\"head_size\":1,\"kernel_size\":2,\"dilations\":[1,2],\"activation\":\"Tanh\",\"head_bias\":true") + "],\"head\":null,\"head_scale\":1.0}", wts(42))


def c4_text() -> String:
    return wavenet(
        "{\"layers\":[" + a1("\"channels\":2,\"head_size\":1,\"kernel_size\":3,\"dilations\":[1,2],\"activation\":\"Tanh\"") + ","
        + a1("\"input_size\":2,\"channels\":1,\"head_size\":1,\"kernel_size\":2,\"dilations\":[4],\"activation\":\"Tanh\",\"head_bias\":true")
        + "],\"head\":null,\"head_scale\":1.0}",
        wts(59),
    )


def test_c20() raises:
    """nam.md C20: C2 installed and playing, then C4 installed while the callback runs under the
    watcher: no allocation or free on the audio thread; C2 comes back in C4's box and is freed
    here (the producer's thread); the first output after the swap is C4's for a fresh state."""
    var rig = Rig()
    var c = AudioCmd(A_SET_NAM_MODEL)
    c.model = ArcPointer(ModelBox(NamModel.from_string(c2_text())))
    rig.push(c)
    rig.run(20, "C20: C2 installed")
    expect(rig.core.eng.nam_loaded, "C20: C2 installed")
    while rig.blocks % 7 == 3:
        rig.run(1, "C20: aligning to a 64-frame block")
    var c4 = AudioCmd(A_SET_NAM_MODEL)
    c4.model = ArcPointer(ModelBox(NamModel.from_string(c4_text())))
    rig.push(c4)
    rig.run(1, "C20: C4 installed by a swap")
    expect(c4.model.value()[].models[0].top >= 0, "C20: C2 came back in C4's box, not freed on the audio thread")
    var back = c4.model.value()[].models[0].sample_rate()
    expect(back == 48000.0, "C20: the returned model is C2")
    _ = c4^   # C2 is freed here, on this thread
    var fresh = NamModel.from_string(c4_text())
    for i in range(64):
        var x = rig.core.eng.raw_input(rig.core.in_l[i], rig.core.in_r[i]) * rig.core.eng.nam_gain
        var want = fresh.process(x)
        if abs(rig.core.eng.nam_buf[i] - want) > 1e-6:
            raise Error("FAILED: C20: output " + String(i) + " after the swap is " + String(rig.core.eng.nam_buf[i]) + ", C4 fresh gives " + String(want))


def main() raises:
    if not watcher_works(1000 + getenv("HOME").byte_length()):
        if getenv("MAQAM_ALLOCWATCH") == "1":
            raise Error("FAILED: the allocation watcher is not active (LD_PRELOAD build/allocwatch.so)")
        print("test_audio_alloc: allocation watcher unavailable here; skipped")
        return
    var rig = Rig()
    var lr = load_session_text(read_file_bytes("../../patches/dgrowl.mq"), 120.0, 1.25, VcfBank(), FxSettings(), STARTUP_BASE)
    expect(lr.ok, "dgrowl.mq loads")
    var st = start_settings(lr.rows)
    # timeline.md 5.5 load sequence, plus sym on and every effect on
    rig.push(AudioCmd(A_CLEAR))
    rig.push(AudioCmd(A_RESET_SESSION_STATE))
    var c = AudioCmd(A_SET_BPM)
    c.f = st.bpm
    rig.push(c)
    c = AudioCmd(A_SET_SUSTAIN)
    c.f = st.sus
    rig.push(c)
    c = AudioCmd(A_SET_VCF_BANK)
    c.bank = st.bank.copy()
    rig.push(c)
    c = AudioCmd(A_SET_FX_SETTINGS)
    c.fxs = st.fx.copy()
    for e in [FX_FLANGER, FX_CHORUS, FX_REVERB, FX_DELAY, FX_CAB]:
        c.fxs.on[e] = True
    rig.push(c)
    c = AudioCmd(A_SET_SYMPATHETICS)
    c.b = True
    rig.push(c)
    for r in lr.rows:
        c = AudioCmd(A_ADD_PHRASE)
        c.row = r.copy()
        rig.push(c)
    c = AudioCmd(A_SET_CUR_PHRASE)
    c.i = 0
    rig.push(c)
    rig.run(200, "session load and playback")
    # a NAM model installed, played, bypassed, replaced
    c = AudioCmd(A_SET_NAM_MODEL)
    c.model = ArcPointer(ModelBox(NamModel.load("../../patches/bench-a2.nam")))
    rig.push(c)
    rig.run(200, "NAM installed")
    c = AudioCmd(A_SET_NAM_GAIN)
    c.f = 2.0
    rig.push(c)
    c = AudioCmd(A_SET_NAM_ENABLED)
    c.b = False
    rig.push(c)
    rig.push(AudioCmd(A_NAM_LATENCY_PROBE))
    rig.run(50, "NAM bypassed")
    c = AudioCmd(A_SET_NAM_MODEL)
    c.model = ArcPointer(ModelBox(NamModel.load("../../patches/bench-a2.nam")))
    rig.push(c)
    rig.run(50, "NAM replaced")
    # structural edits while playing
    var ids = List[Int]()
    for r in lr.rows:
        ids.append(r.id)
    c = AudioCmd(A_REMOVE_PHRASE)
    c.i = ids[len(ids) - 1]
    rig.push(c)
    c = AudioCmd(A_INSERT_PHRASE)
    c.i = 1
    c.row = lr.rows[0].copy()
    c.row.id = 9999
    rig.push(c)
    c = AudioCmd(A_REPLACE_PHRASE)
    c.row = lr.rows[0].copy()
    c.row.id = 9999
    rig.push(c)
    rig.push(AudioCmd(A_ROTATE))
    c = AudioCmd(A_MOVE_PHRASE)
    c.i = 9999
    c.b = True
    rig.push(c)
    c = AudioCmd(A_QUEUE_NEXT_PHRASE)
    c.i = ids[0]
    rig.push(c)
    c = AudioCmd(A_SET_VOL)
    c.f = 0.8
    rig.push(c)
    c = AudioCmd(A_SET_BUS_VOL)
    c.i = 2
    c.f = 0.5
    rig.push(c)
    c = AudioCmd(A_SET_DRY)
    c.f = 20.0
    rig.push(c)
    rig.run(200, "edits")
    c = AudioCmd(A_SET_PAUSED)
    c.b = True
    rig.push(c)
    rig.run(20, "paused")
    c = AudioCmd(A_SET_PAUSED)
    c.b = False
    rig.push(c)
    # a second load: Clear, reset (drops the model: handed back), all rows again
    rig.push(AudioCmd(A_CLEAR))
    rig.push(AudioCmd(A_RESET_SESSION_STATE))
    for r in lr.rows:
        c = AudioCmd(A_ADD_PHRASE)
        c.row = r.copy()
        rig.push(c)
    rig.run(300, "second load")
    expect(rig.core.ret_state.load() == 0, "the dropped model was handed back and freed by the App")
    test_c20()
    print("test_audio_alloc: ok (" + String(rig.blocks) + " callbacks, no allocation or free)")
