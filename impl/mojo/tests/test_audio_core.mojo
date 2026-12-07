# The live audio path without a device (signal-chain.md 4.1, 4.5, 5.3, 6.3, 7, 8; nam.md 7):
# the command ring, the input queue and its backlog bound (C25), the channel mapping (C27), the
# underrun count (C30), the callback body against a fake device (block timing, commands applied at
# the start of a block, rows moved not copied, the NAM model swap and hand-back), the published
# values (meters, latency and its probe, NAM status, position).

from check import expect, expect_int, expect_near
from std.memory import ArcPointer
from std.math import sin
from spsc import CmdRing, FrameRing
from audio_core import AudioCore, write_block, FMT_F32, FMT_S16, FMT_S32, RET_FULL, RET_EMPTY
from audio_published import NAM_STATUS_NONE, NAM_STATUS_ON, NAM_STATUS_BYPASS, meter_value, latency_us
from timeline import (
    AudioCmd, Row, ModelBox, K_PHRASE, K_JUMP, A_ADD_PHRASE, A_CLEAR, A_SET_BPM, A_REMOVE_PHRASE,
    A_REPLACE_PHRASE, A_INSERT_PHRASE, A_SET_NAM_MODEL, A_SET_NAM_ENABLED, A_RESET_SESSION_STATE,
    A_NAM_LATENCY_PROBE, A_SET_VOL, A_SET_CUR_PHRASE, A_CLEAR_NAM_MODEL, load_session_text,
)
from fileio import read_file_bytes
from settings import VcfBank, FxSettings
from tuning import STARTUP_BASE
from nam import NamModel

comptime BENCH_NAM = "../../patches/bench-a2.nam"
comptime BAYATI = "../../patches/bayati.mq"


def block(mut core: AudioCore, frames: Int, mut buf: List[Float32], playback_ns: Int = 0):
    core.callback(Int(buf.unsafe_ptr()), frames, 2, FMT_F32, playback_ns)


def push(mut core: AudioCore, c: AudioCmd) raises:
    expect(core.cmds.try_push(c), "push into a ring with room")


def session_rows() raises -> List[Row]:
    var lr = load_session_text(read_file_bytes(BAYATI), 120.0, 1.25, VcfBank(), FxSettings(), STARTUP_BASE)
    expect(lr.ok, "bayati.mq loads")
    return lr.rows.copy()


def test_cmd_ring() raises:
    var r = CmdRing(4)
    for i in range(4):
        var c = AudioCmd(A_SET_BPM)
        c.f = Float64(100 + i)
        expect(r.try_push(c), "ring push " + String(i))
    var full = AudioCmd(A_SET_BPM)
    expect(not r.try_push(full), "a full ring refuses without blocking")
    expect_int(r.pending(), 4, "pending")
    for i in range(4):
        var k = r.peek()
        expect(k >= 0, "peek finds the command")
        expect_near(r.slots[k].f, Float64(100 + i), 0.0, "commands come out in order")
        r.pop_done()
    expect_int(r.peek(), -1, "empty after draining")
    expect(r.try_push(full), "room again after the consumer drained")


def test_backlog() raises:
    # C25: block 64, last chunk 256, 1000 queued: 680 dropped (B = 320)
    var q = FrameRing(16384)
    for i in range(1000):
        _ = q.push(Float32(i), 0.0, 1)
    q.set_chunk(256)
    expect_int(q.trim(64), 680, "C25 B = 320 drops 680")
    expect_int(q.size(), 320, "C25 320 remain")
    var l: Float32 = 0.0
    var r: Float32 = 0.0
    var t = 0
    _ = q.pop(l, r, t)
    expect_near(Float64(l), 680.0, 0.0, "C25 the oldest were dropped")
    # chunk 32, 300 queued: 108 dropped (B = 192)
    var q2 = FrameRing(16384)
    for i in range(300):
        _ = q2.push(Float32(i), 0.0, 1)
    q2.set_chunk(32)
    expect_int(q2.trim(64), 108, "C25 B = 192 drops 108")
    # a full queue drops the pushed frame, never waits
    var q3 = FrameRing(16384)
    for i in range(16384):
        expect(q3.push(0.0, 0.0, 1), "fills to 16384")
    expect(not q3.push(1.0, 1.0, 1), "C25 the frame that does not fit is dropped")
    expect_int(q3.size(), 16384, "C25 queue stays at 16384")


def test_channel_mapping() raises:
    # C27: L = 0.5, R = -0.1
    var l = List[Float32](length=1, fill=0.5)
    var r = List[Float32](length=1, fill=-0.1)
    var mono = List[Float32](length=1, fill=9.0)
    write_block(Int(mono.unsafe_ptr()), 0, 1, 1, FMT_F32, l, r)
    expect_near(Float64(mono[0]), 0.2, 1e-7, "C27 mono device gets (L + R) / 2")
    var quad = List[Float32](length=4, fill=9.0)
    write_block(Int(quad.unsafe_ptr()), 0, 1, 4, FMT_F32, l, r)
    expect_near(Float64(quad[0]), 0.5, 0.0, "C27 ch0 = L")
    expect_near(Float64(quad[1]), Float64(Float32(-0.1)), 0.0, "C27 ch1 = R")
    expect(quad[2] == 0.0 and quad[3] == 0.0, "C27 further channels 0")
    var s16 = List[Int16](length=2, fill=0)
    var big = List[Float32](length=1, fill=1.0)
    var neg = List[Float32](length=1, fill=-1.0)
    write_block(Int(s16.unsafe_ptr()), 0, 1, 2, FMT_S16, big, neg)
    expect(s16[0] == 32767 and s16[1] == -32767, "s16 conversion saturates at full scale")
    var s32 = List[Int32](length=2, fill=0)
    write_block(Int(s32.unsafe_ptr()), 0, 1, 2, FMT_S32, big, l)
    expect(s32[0] == 2147483647, "s32 full scale")


def test_underruns() raises:
    # C30: a sample-time jump of 256 frames counts exactly 1; the next block is still rendered
    var core = AudioCore(48000.0, False)
    var buf = List[Float32](length=128, fill=0.0)
    core.note_device_time(0.0, 64)
    block(core, 64, buf)
    core.note_device_time(64.0, 64)
    block(core, 64, buf)
    expect_int(Int(core.pub.underruns.load()), 0, "contiguous blocks are not underruns")
    core.note_device_time(128.0 + 256.0, 64)
    block(core, 64, buf)
    expect_int(Int(core.pub.underruns.load()), 1, "C30 a 256-frame jump counts 1")
    core.note_device_time(0.0, 64)   # a backwards jump (device restart)
    block(core, 64, buf)
    expect_int(Int(core.pub.underruns.load()), 1, "C30 a backwards jump is not counted")
    core.count_underrun()            # ALSA -EPIPE
    expect_int(Int(core.pub.underruns.load()), 2, "C30 -EPIPE counts")
    expect_int(Int(core.pub.blocks.load()), 4, "every block rendered")


def test_block_timing_and_commands() raises:
    var core = AudioCore(48000.0, False)
    var buf = List[Float32](length=2 * 8192, fill=0.0)
    var rows = session_rows()
    expect(len(rows) > 0, "session has rows")
    for r in rows:
        var c = AudioCmd(A_ADD_PHRASE)
        c.row = r.copy()
        push(core, c)
    expect_int(len(core.eng.rows), 0, "commands wait for the next callback")
    block(core, 64, buf)
    expect_int(len(core.eng.rows), len(rows), "commands applied at the start of the block")
    expect_int(core.cmds.pending(), 0, "the ring is drained")
    # rows were moved, not copied: the slot now holds a spare row (not the session row)
    expect(core.cmds.slots[0].row.src != rows[0].src or rows[0].src.byte_length() == 0, "AddPhrase moves the row out of its slot")
    # odd block lengths, longer than one engine chunk
    block(core, 37, buf)
    block(core, 5000, buf)
    expect_int(Int(core.pub.frames.load()), 64 + 37 + 5000, "every frame the device asked for")
    expect_int(core.eng.frame, 64 + 37 + 5000, "the engine ran one frame per device frame")
    var playing = False
    for i in range(5000 * 2):
        if buf[i] != 0.0:
            playing = True
    expect(playing, "the session sounds")
    # RemovePhrase leaves the removed row in its slot for the producer to free
    var id0 = core.eng.rows[0].id
    var src0 = core.eng.rows[0].src
    var rm = AudioCmd(A_REMOVE_PHRASE)
    rm.i = id0
    push(core, rm)
    block(core, 64, buf)
    expect_int(len(core.eng.rows), len(rows) - 1, "RemovePhrase removed one row")
    var k = (core.cmds.head.load() - 1) % 512
    expect(core.cmds.slots[Int(k)].row.src == src0, "the removed row is handed back in the slot")
    # Clear keeps the rows in spare (no free), AddPhrase reuses them
    var spare_before = len(core.eng.spare)
    push(core, AudioCmd(A_CLEAR))
    block(core, 64, buf)
    expect_int(len(core.eng.rows), 0, "Clear empties the timeline")
    expect_int(len(core.eng.spare), spare_before + len(rows) - 1, "cleared rows wait in spare")
    expect_int(core.eng.pool.n, 0, "Clear silences voices")


def test_position() raises:
    var core = AudioCore(48000.0, False)
    var buf = List[Float32](length=128, fill=0.0)
    var rows = session_rows()
    for r in rows:
        var c = AudioCmd(A_ADD_PHRASE)
        c.row = r.copy()
        push(core, c)
    block(core, 64, buf)
    var p = core.pub.read_position()
    expect_int(p.cur, core.eng.cur, "position: cur")
    expect_int(p.cur_id, core.eng.rows[core.eng.cur].id, "position: id of the current row")
    expect(p.seq % 2 == 0 and p.seq > 0, "position snapshot published")


def test_meters_and_latency() raises:
    var core = AudioCore(48000.0, True)
    var buf = List[Float32](length=128, fill=0.0)
    var cap_ns = 1000000000
    # one capture chunk per block, 0.25 on both channels, captured 5 ms before playback
    var probe = AudioCmd(A_NAM_LATENCY_PROBE)
    push(core, probe)
    for b in range(7500):
        for i in range(64):
            _ = core.input.push(0.25, Float32(-0.5) if b == 10 and i == 3 else Float32(0.25), cap_ns)
        core.input.set_chunk(64)
        block(core, 64, buf, cap_ns + 5000000)
        if b == 0:
            var rep = core.pub.read_probe()
            expect_int(rep.seq, 1, "the probe is answered at the first frame taken")
            expect(rep.ok, "comparable clocks")
            expect_near(rep.ms, 5.0, 1e-9, "measured_ms")
        cap_ns += 1333333
    var m = core.pub.read_meters()
    expect_int(m.seq, 1, "meters published after 10 * sr frames (480000)")
    expect_int(m.in_l, 250000, "input level left: round_down(0.25 * 1e6)")
    expect_int(m.in_r, 500000, "input level right: the peak since the last publication")
    expect_int(m.nam, 250000, "NAM output level: peak |live| (NAM off: raw)")
    expect(m.lat_l_us > 0, "latency published once estimated")
    # the output of the mic bus is the input (C18: 0.5 in, 0.5 out; here 0.25)
    expect_near(Float64(buf[0]), 0.25, 1e-6, "C18 live input reaches both channels")
    expect_near(Float64(buf[1]), 0.25, 1e-6, "C18 right")
    expect_int(meter_value(5.0), 4000000, "meter clamps at 4")
    expect_int(latency_us(0.0001), 1, "latency at least 1 us")
    # no timestamps: the probe reports incompatible clocks
    var probe2 = AudioCmd(A_NAM_LATENCY_PROBE)
    push(core, probe2)
    _ = core.input.push(0.1, 0.1, 0)
    block(core, 64, buf, 0)
    var rep2 = core.pub.read_probe()
    expect_int(rep2.seq, 2, "second probe answered")
    expect(not rep2.ok, "incompatible clocks reported")


def test_backlog_in_callback() raises:
    var core = AudioCore(48000.0, True)
    var buf = List[Float32](length=128, fill=0.0)
    for i in range(1000):
        _ = core.input.push(Float32(i) / 2000.0, 0.0, 1)
    core.input.set_chunk(256)
    block(core, 64, buf)
    expect_int(core.trimmed, 680, "the callback trims before taking frames")
    expect_int(core.input.size(), 320 - 64, "then takes one frame per output frame")


def test_nam_swap_and_handback() raises:
    var core = AudioCore(48000.0, True)
    var buf = List[Float32](length=128, fill=0.0)
    var m = NamModel.load(BENCH_NAM)
    var c = AudioCmd(A_SET_NAM_MODEL)
    c.model = ArcPointer(ModelBox(m^))
    push(core, c)
    expect_int(Int(core.pub.nam_status.load()), NAM_STATUS_NONE, "no model at startup")
    block(core, 64, buf)
    expect(core.eng.nam_loaded and core.eng.nam_enabled, "SetNamModel installs and enables")
    expect_int(Int(core.pub.nam_status.load()), NAM_STATUS_ON, "status on")
    expect_int(Int(core.pub.nam_active.load()), 1, "NAM active")
    # the slot's box now holds what was replaced (an empty model), freed by the producer
    expect_int(len(c.model.value()[].models), 1, "the box keeps one model")
    expect(c.model.value()[].models[0].top < 0, "the replaced (empty) model came back in the box")
    var off = AudioCmd(A_SET_NAM_ENABLED)
    off.b = False
    push(core, off)
    block(core, 64, buf)
    expect_int(Int(core.pub.nam_status.load()), NAM_STATUS_BYPASS, "status bypass")
    expect_int(Int(core.pub.nam_active.load()), 0, "bypassed is not active")
    # a second model replaces the first; the first comes back in the second's box
    var m2 = NamModel.load(BENCH_NAM)
    var c2 = AudioCmd(A_SET_NAM_MODEL)
    c2.model = ArcPointer(ModelBox(m2^))
    push(core, c2)
    block(core, 64, buf)
    expect(c2.model.value()[].models[0].top >= 0, "the replaced model is handed back, not freed")
    expect_int(Int(core.pub.nam_status.load()), NAM_STATUS_ON, "installing enables")
    _ = core.reclaim()
    # ResetSessionState drops the model: it comes back through the return slot
    push(core, AudioCmd(A_RESET_SESSION_STATE))
    block(core, 64, buf)
    expect(not core.eng.nam_loaded, "reset removes the model")
    expect_int(Int(core.pub.nam_status.load()), NAM_STATUS_NONE, "status none after reset")
    expect_int(Int(core.ret_state.load()), RET_FULL, "the dropped model is handed back")
    expect(core.ret_model[0].top >= 0, "it is the real model")
    expect_int(core.reclaim(), 1, "the App frees it")
    expect_int(Int(core.ret_state.load()), RET_EMPTY, "the return slot is free again")


def main() raises:
    test_cmd_ring()
    test_backlog()
    test_channel_mapping()
    test_underruns()
    test_block_timing_and_commands()
    test_position()
    test_meters_and_latency()
    test_backlog_in_callback()
    test_nam_swap_and_handback()
    print("test_audio_core: ok")
