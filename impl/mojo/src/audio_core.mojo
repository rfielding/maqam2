# The body of the output callback (signal-chain.md 4.1, 5.3, 6.3, 7, 8), independent of the
# device API: the device backends (alsa.mojo, coreaudio.mojo) call `callback` once per block they
# are asked for, and tests call it against a fake device. Everything it touches is allocated by
# the constructor; it never allocates, frees, locks, blocks or makes a system call.
#
# Per callback of F frames: trim the input backlog, drain the command ring (applying each command
# in place, heap data moved by swaps and left in the ring for the producer to free), hand a dropped
# NAM model back, render the block in chunks of at most MAX_FRAMES (popping one input frame per
# output frame), convert it into the device's buffer, publish.

from std.atomic import Atomic, Ordering
from engine import Engine
from timeline import AudioCmd, A_SET_NAM_MODEL, A_NAM_LATENCY_PROBE, K_JUMP
from nam import NamModel
from spsc import CmdRing, FrameRing, CMD_CAP, INPUT_CAP
from audio_published import Published, meter_value, latency_us, JUMP_CAP

comptime MAX_FRAMES = 4096   # the engine renders a longer device block in chunks of this size

comptime FMT_F32 = 0         # binary32
comptime FMT_S16 = 1         # signed 16-bit, saturating (4.5)
comptime FMT_S32 = 2         # signed 32-bit, saturating (4.5)

comptime RET_EMPTY = 0
comptime RET_FULL = 1


struct AudioCore(Movable):
    var eng: Engine
    var cmds: CmdRing
    var input: FrameRing
    var pub: Published
    var has_input: Bool
    var sr: Float64
    # a model dropped by ResetSessionState or ClearNamModel, on its way back to the App
    var ret_model: List[NamModel]
    var ret_state: Atomic[Int64]
    # scratch, one chunk
    var in_l: List[Float32]
    var in_r: List[Float32]
    var out_l: List[Float32]
    var out_r: List[Float32]
    # latency (8)
    var lat_ms: Float64
    var lat_have: Bool
    var probe_pending: Bool
    # pull-API underrun detection (6.3): the device sample time where the next block should start
    var have_prev: Bool
    var prev_end: Float64
    # diagnostics
    var trimmed: Int

    def __init__(out self, sr: Float64, has_input: Bool):
        self.eng = Engine(sr, MAX_FRAMES)
        self.eng.prepare_live()
        self.eng.has_input = has_input
        self.cmds = CmdRing(CMD_CAP)
        self.input = FrameRing(INPUT_CAP)
        self.pub = Published()
        self.has_input = has_input
        self.sr = sr
        self.ret_model = List[NamModel](capacity=1)
        self.ret_model.append(NamModel())
        self.ret_state = Atomic[Int64](RET_EMPTY)
        self.in_l = List[Float32](length=MAX_FRAMES, fill=0.0)
        self.in_r = List[Float32](length=MAX_FRAMES, fill=0.0)
        self.out_l = List[Float32](length=MAX_FRAMES, fill=0.0)
        self.out_r = List[Float32](length=MAX_FRAMES, fill=0.0)
        self.lat_ms = 0.0
        self.lat_have = False
        self.probe_pending = False
        self.have_prev = False
        self.prev_end = 0.0
        self.trimmed = 0
        self.pub.publish_nam(False, self.eng.nam_status())

    # ------------------------------------------------------------ App side (never the callback)

    def reclaim(mut self) -> Int:
        """Frees, on the calling (non-real-time) thread, what the callback handed back: a dropped
        model, and replaced models left in consumed SetNamModel slots. Returns how many models."""
        var n = self.cmds.reap()
        if self.ret_state.load[ordering=Ordering.ACQUIRE]() == RET_FULL:
            self.ret_model[0] = NamModel()
            self.ret_state.store[ordering=Ordering.RELEASE](RET_EMPTY)
            n += 1
        return n

    # ------------------------------------------------------------ the callback

    def callback(mut self, dst: Int, frames: Int, channels: Int, fmt: Int, playback_ns: Int):
        """One output block of `frames` frames written at address `dst` (interleaved, `channels`
        per frame, sample format `fmt`); playback_ns: when the block will be heard (monotonic ns,
        0 unknown)."""
        self.begin(frames)
        var done = 0
        while done < frames:
            var n = min(MAX_FRAMES, frames - done)
            self.render(n, playback_ns)
            write_block(dst, done, n, channels, fmt, self.out_l, self.out_r)
            done += n
        self.end(frames)

    def begin(mut self, frames: Int):
        """4.1 steps 1 and 2: trim the backlog, drain the commands; then hand back a dropped model."""
        if self.has_input:
            self.trimmed += self.input.trim(frames)
        self.drain()
        if self.eng.nam_held and not self.eng.nam_loaded:
            if self.ret_state.load[ordering=Ordering.ACQUIRE]() == RET_EMPTY:
                if self.eng.take_dropped_model(self.ret_model[0]):
                    self.ret_state.store[ordering=Ordering.RELEASE](RET_FULL)
        if self.eng.nam_dirty:
            self.eng.nam_dirty = False
            self.pub.publish_nam(self.eng.nam_loaded and self.eng.nam_enabled, self.eng.nam_status())

    def drain(mut self):
        """Every command waiting now, in order, each applied in place (7)."""
        while True:
            var i = self.cmds.peek()
            if i < 0:
                break
            ref c = self.cmds.slots[i]
            if c.kind == A_SET_NAM_MODEL:
                if c.model:
                    ref box = c.model.value()[]
                    if len(box.models) > 0:
                        # O(1): the box receives the previous model, freed by the producer
                        self.eng.install_model_swap(box.models[0])
            elif c.kind == A_NAM_LATENCY_PROBE:
                self.probe_pending = True
            else:
                _ = self.eng.apply_live(c)
            self.cmds.pop_done()

    def render(mut self, n: Int, playback_ns: Int):
        """n <= MAX_FRAMES frames into out_l/out_r: one input frame per output frame (4.2 step 1),
        the latency estimate per frame taken (8), the engine, the meters."""
        if self.has_input:
            for i in range(n):
                var l: Float32 = 0.0
                var r: Float32 = 0.0
                var t: Int = 0
                if self.input.pop(l, r, t):
                    self.measure(playback_ns, t)
                self.in_l[i] = l
                self.in_r[i] = r
        self.eng.process_block(self.in_l, self.in_r, n, self.out_l, self.out_r)
        if self.eng.meter_ready:
            self.eng.meter_ready = False
            var lat = latency_us(self.lat_ms) if self.lat_have else 0
            self.pub.publish_meters(meter_value(self.eng.pub_l), meter_value(self.eng.pub_r),
                meter_value(self.eng.pub_nam), lat)

    def measure(mut self, playback_ns: Int, capture_ns: Int):
        """8: measured_ms = playback time of this block - capture time of the frame's chunk."""
        if playback_ns <= 0 or capture_ns <= 0:
            if self.probe_pending:
                self.probe_pending = False
                self.pub.publish_probe(False, 0.0)
            return
        var m = Float64(playback_ns - capture_ns) / 1.0e6
        if self.lat_have:
            self.lat_ms = 0.9 * self.lat_ms + 0.1 * m
        else:
            self.lat_ms = m
            self.lat_have = True
        if self.probe_pending:
            self.probe_pending = False
            self.pub.publish_probe(True, m)

    def end(mut self, frames: Int):
        """Publishes the position snapshot (timeline.md 4.6) and the block counters."""
        ref e = self.eng
        self.pub.begin_position()
        var n = len(e.rows)
        var cur = e.cur
        self.pub.cur.store(Int64(cur))
        if cur < n:
            self.pub.cur_id.store(Int64(e.rows[cur].id))
            self.pub.sub.store(Int64(max(e.last[cur], 0)))
            self.pub.plays.store(Int64(e.passes[cur]))
        else:
            self.pub.cur_id.store(-1)
            self.pub.sub.store(0)
            self.pub.plays.store(0)
        self.pub.next.store(Int64(e.pub_next))
        self.pub.exit.store(Int64(e.pub_exit))
        if e.jumps_dirty:
            e.jumps_dirty = False
            var k = 0
            for i in range(n):
                if e.rows[i].kind == K_JUMP and k < JUMP_CAP:
                    self.pub.jump_ids[k].store(Int64(e.rows[i].id))
                    self.pub.jump_counts[k].store(Int64(e.counters[i]))
                    k += 1
            self.pub.jump_n.store(Int64(k))
            self.pub.jump_last_id.store(Int64(e.jump_last_id))
            self.pub.jump_last_value.store(Int64(e.jump_last_value))
        self.pub.end_position()
        _ = self.pub.blocks.fetch_add[ordering=Ordering.RELAXED](1)
        _ = self.pub.frames.fetch_add[ordering=Ordering.RELAXED](Int64(frames))

    # ------------------------------------------------------------ underruns (6.3)

    def note_device_time(mut self, sample_time: Float64, frames: Int):
        """Pull APIs (CoreAudio): a block starting more than 0.5 frame after the end of the
        previous one is an underrun; a backwards jump (a device restart) is not counted."""
        if self.have_prev and sample_time > self.prev_end + 0.5:
            self.pub.count_underrun()
        self.prev_end = sample_time + Float64(frames)
        self.have_prev = True

    def count_underrun(mut self):
        """Push APIs (ALSA -EPIPE): counted before the stream is recovered."""
        self.pub.count_underrun()


def write_block(dst: Int, offset: Int, n: Int, channels: Int, fmt: Int, l: List[Float32], r: List[Float32]):
    """4.5: channel 0 = L, channel 1 = R, further channels 0; one channel gets (L + R) * 0.5;
    integer formats receive each binary32 value converted and saturated."""
    var C = max(channels, 1)
    if fmt == FMT_F32:
        var p = UnsafePointer[Float32, MutAnyOrigin](unsafe_from_address=dst)
        for i in range(n):
            var base = (offset + i) * C
            if C == 1:
                p[unsafe_offset=base] = (l[i] + r[i]) * Float32(0.5)
            else:
                p[unsafe_offset=base] = l[i]
                p[unsafe_offset=base + 1] = r[i]
                for c in range(2, C):
                    p[unsafe_offset=base + c] = 0.0
    elif fmt == FMT_S16:
        var p = UnsafePointer[Int16, MutAnyOrigin](unsafe_from_address=dst)
        for i in range(n):
            var base = (offset + i) * C
            if C == 1:
                p[unsafe_offset=base] = to_s16((l[i] + r[i]) * Float32(0.5))
            else:
                p[unsafe_offset=base] = to_s16(l[i])
                p[unsafe_offset=base + 1] = to_s16(r[i])
                for c in range(2, C):
                    p[unsafe_offset=base + c] = 0
    else:
        var p = UnsafePointer[Int32, MutAnyOrigin](unsafe_from_address=dst)
        for i in range(n):
            var base = (offset + i) * C
            if C == 1:
                p[unsafe_offset=base] = to_s32((l[i] + r[i]) * Float32(0.5))
            else:
                p[unsafe_offset=base] = to_s32(l[i])
                p[unsafe_offset=base + 1] = to_s32(r[i])
                for c in range(2, C):
                    p[unsafe_offset=base + c] = 0


def to_s16(x: Float32) -> Int16:
    var v = Float64(x) * 32767.0
    if not (v > -32768.0):
        return -32768
    if v > 32767.0:
        return 32767
    return Int16(Int(v + 0.5) if v >= 0.0 else -Int(-v + 0.5))


def to_s32(x: Float32) -> Int32:
    var v = Float64(x) * 2147483647.0
    if not (v > -2147483648.0):
        return -2147483648
    if v > 2147483647.0:
        return 2147483647
    return Int32(Int(v + 0.5) if v >= 0.0 else -Int(-v + 0.5))
