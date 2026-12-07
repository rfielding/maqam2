# The Linux devices through ALSA (libasound, linked with -lasound): the output stream driven by
# its own thread, the capture stream by another (signal-chain.md 5, 6). The output thread asks for
# SCHED_FIFO before its loop, then renders a block (AudioCore.callback, which never blocks) and
# hands it to the device with a blocking write: the device is the clock. A write returning -EPIPE
# is an underrun, counted before the stream is recovered and the write retried (6.3). The capture
# thread reads chunks and pushes their frames into the input queue (5.3) without blocking on it.
#
# Only the threads' loops make system calls; the callback they call makes none.

from std.ffi import external_call, c_int
from std.atomic import Atomic, Ordering
from std.math import ceil
from audio_core import AudioCore, FMT_F32, FMT_S16, FMT_S32
from rt import Clock, request_realtime
from fileio import eprint

comptime SND_PCM_STREAM_PLAYBACK = 0
comptime SND_PCM_STREAM_CAPTURE = 1
comptime SND_PCM_ACCESS_RW_INTERLEAVED = 3
comptime SND_PCM_FORMAT_S16_LE = 2
comptime SND_PCM_FORMAT_S32_LE = 10
comptime SND_PCM_FORMAT_FLOAT_LE = 14
comptime EPIPE = 32

comptime IN_MAX_CHANNELS = 32
comptime IN_MAX_CHUNK = 8192


def cstr(s: String) -> List[UInt8]:
    var b = List[UInt8](capacity=s.byte_length() + 1)
    for c in s.as_bytes():
        b.append(c)
    b.append(0)
    return b^


def alsa_error(code: Int) -> String:
    """snd_strerror(code) as text."""
    var p = external_call["snd_strerror", Int](c_int(code))
    if p == 0:
        return "error " + String(code)
    var out = String()
    var q = UnsafePointer[UInt8, MutAnyOrigin](unsafe_from_address=p)
    var bytes = List[UInt8]()
    var i = 0
    while q[unsafe_offset=i] != 0 and i < 512:
        bytes.append(q[unsafe_offset=i])
        i += 1
    out = String(unsafe_from_utf8=bytes)
    return out


struct HwParams(Movable):
    """An snd_pcm_hw_params_t, allocated by ALSA and freed with it."""
    var p: Int

    def __init__(out self) raises:
        self.p = 0
        var rc = external_call["snd_pcm_hw_params_malloc", c_int](Pointer(to=self.p))
        if rc < 0:
            raise Error(alsa_error(Int(rc)))

    def __del__(deinit self):
        if self.p != 0:
            external_call["snd_pcm_hw_params_free", NoneType](self.p)


struct AlsaStream(Movable):
    """One opened PCM: its handle and what the device granted."""
    var pcm: Int
    var rate: Int
    var channels: Int
    var period: Int
    var buffer: Int
    var fmt: Int          # FMT_F32, FMT_S16 or FMT_S32
    var frame_bytes: Int

    def __init__(out self):
        self.pcm = 0
        self.rate = 0
        self.channels = 0
        self.period = 0
        self.buffer = 0
        self.fmt = FMT_F32
        self.frame_bytes = 0

    def close(mut self):
        if self.pcm != 0:
            _ = external_call["snd_pcm_drop", c_int](self.pcm)
            _ = external_call["snd_pcm_close", c_int](self.pcm)
            self.pcm = 0


def sample_bytes(fmt: Int) -> Int:
    return 2 if fmt == FMT_S16 else 4


def open_output(name: String, want_rate: Int, bufsize: Int) raises -> AlsaStream:
    """6.1, 6.2: the PCM `name` (ALSA `default` has no default configuration, so 48000 Hz and 2
    channels are asked and the granted values used), 32-bit float when the device takes it
    (else S32, else S16, converted and saturated, 4.5), the period clamp(bufsize, min, max)
    announced on stderr before the stream opens. Raises with the ALSA error text."""
    var s = AlsaStream()
    var n = cstr(name)
    var rc = external_call["snd_pcm_open", c_int](Pointer(to=s.pcm), n.unsafe_ptr(), c_int(SND_PCM_STREAM_PLAYBACK), c_int(0))
    _ = len(n)
    if rc < 0:
        raise Error(alsa_error(Int(rc)))
    try:
        var hw = HwParams()
        check(external_call["snd_pcm_hw_params_any", c_int](s.pcm, hw.p))
        check(external_call["snd_pcm_hw_params_set_access", c_int](s.pcm, hw.p, c_int(SND_PCM_ACCESS_RW_INTERLEAVED)))
        var afmt = SND_PCM_FORMAT_FLOAT_LE
        s.fmt = FMT_F32
        if external_call["snd_pcm_hw_params_test_format", c_int](s.pcm, hw.p, c_int(afmt)) != 0:
            afmt = SND_PCM_FORMAT_S32_LE
            s.fmt = FMT_S32
            if external_call["snd_pcm_hw_params_test_format", c_int](s.pcm, hw.p, c_int(afmt)) != 0:
                afmt = SND_PCM_FORMAT_S16_LE
                s.fmt = FMT_S16
        check(external_call["snd_pcm_hw_params_set_format", c_int](s.pcm, hw.p, c_int(afmt)))
        var ch = UInt32(2)
        check(external_call["snd_pcm_hw_params_set_channels_near", c_int](s.pcm, hw.p, Pointer(to=ch)))
        var rate = UInt32(want_rate if want_rate > 0 else 48000)
        var dir = c_int(0)
        check(external_call["snd_pcm_hw_params_set_rate_near", c_int](s.pcm, hw.p, Pointer(to=rate), Pointer(to=dir)))
        var pmin = UInt64(0)
        var pmax = UInt64(0)
        var n_req = UInt64(max(bufsize, 0))
        var r1 = external_call["snd_pcm_hw_params_get_period_size_min", c_int](hw.p, Pointer(to=pmin), Pointer(to=dir))
        var r2 = external_call["snd_pcm_hw_params_get_period_size_max", c_int](hw.p, Pointer(to=pmax), Pointer(to=dir))
        if r1 == 0 and r2 == 0 and pmax >= pmin:
            n_req = max(pmin, min(n_req, pmax))
        eprint("Requested buffer size: Fixed(" + String(n_req) + ")")
        var period = max(n_req, UInt64(1))
        check(external_call["snd_pcm_hw_params_set_period_size_near", c_int](s.pcm, hw.p, Pointer(to=period), Pointer(to=dir)))
        var buf = period * 3
        check(external_call["snd_pcm_hw_params_set_buffer_size_near", c_int](s.pcm, hw.p, Pointer(to=buf)))
        check(external_call["snd_pcm_hw_params", c_int](s.pcm, hw.p))
        _ = external_call["snd_pcm_hw_params_get_period_size", c_int](hw.p, Pointer(to=period), Pointer(to=dir))
        _ = external_call["snd_pcm_hw_params_get_buffer_size", c_int](hw.p, Pointer(to=buf))
        _ = external_call["snd_pcm_hw_params_get_channels", c_int](hw.p, Pointer(to=ch))
        _ = external_call["snd_pcm_hw_params_get_rate", c_int](hw.p, Pointer(to=rate), Pointer(to=dir))
        s.rate = Int(rate)
        s.channels = Int(ch)
        s.period = Int(period)
        s.buffer = Int(buf)
        s.frame_bytes = s.channels * sample_bytes(s.fmt)
        check(external_call["snd_pcm_prepare", c_int](s.pcm))
    except e:
        s.close()
        raise e^
    return s^


def check(rc: c_int) raises:
    if rc < 0:
        raise Error(alsa_error(Int(rc)))


def open_input(name: String, out_rate: Int, bufsize: Int) -> AlsaStream:
    """5.1, 5.2: the capture PCM as 32-bit float (else no input), 2 channels asked, the output's
    rate when supported (else its own, with the warning), the buffer clamped to the device's
    range (a refused buffer: the warning, then the device default). pcm == 0: no live input, no
    message (a device that is missing or fails to open)."""
    var s = AlsaStream()
    var n = cstr(name)
    var orc = external_call["snd_pcm_open", c_int](Pointer(to=s.pcm), n.unsafe_ptr(), c_int(SND_PCM_STREAM_CAPTURE), c_int(0))
    _ = len(n)
    if orc < 0:
        s.pcm = 0
        return s^
    var with_period = True
    var warned_rate = False
    while True:
        try:
            var hw = HwParams()
            check(external_call["snd_pcm_hw_params_any", c_int](s.pcm, hw.p))
            check(external_call["snd_pcm_hw_params_set_access", c_int](s.pcm, hw.p, c_int(SND_PCM_ACCESS_RW_INTERLEAVED)))
            if external_call["snd_pcm_hw_params_test_format", c_int](s.pcm, hw.p, c_int(SND_PCM_FORMAT_FLOAT_LE)) != 0:
                s.close()   # 5.1: no 32-bit float, no live input
                return s^
            check(external_call["snd_pcm_hw_params_set_format", c_int](s.pcm, hw.p, c_int(SND_PCM_FORMAT_FLOAT_LE)))
            var ch = UInt32(2)
            check(external_call["snd_pcm_hw_params_set_channels_near", c_int](s.pcm, hw.p, Pointer(to=ch)))
            var dir = c_int(0)
            var rate = UInt32(out_rate)
            if external_call["snd_pcm_hw_params_test_rate", c_int](s.pcm, hw.p, UInt32(out_rate), c_int(0)) == 0:
                check(external_call["snd_pcm_hw_params_set_rate", c_int](s.pcm, hw.p, UInt32(out_rate), c_int(0)))
            else:
                # SPEC GAP (5.2): ALSA reports no default rate; "its own default" is taken as the
                # rate nearest 48000 the device grants.
                rate = UInt32(48000)
                check(external_call["snd_pcm_hw_params_set_rate_near", c_int](s.pcm, hw.p, Pointer(to=rate), Pointer(to=dir)))
            var req = UInt64(max(bufsize, 1))
            if with_period:
                var pmin = UInt64(0)
                var pmax = UInt64(0)
                if (external_call["snd_pcm_hw_params_get_period_size_min", c_int](hw.p, Pointer(to=pmin), Pointer(to=dir)) == 0
                        and external_call["snd_pcm_hw_params_get_period_size_max", c_int](hw.p, Pointer(to=pmax), Pointer(to=dir)) == 0
                        and pmax >= pmin):
                    req = max(pmin, min(req, pmax))
                var period = req
                var rc = external_call["snd_pcm_hw_params_set_period_size_near", c_int](s.pcm, hw.p, Pointer(to=period), Pointer(to=dir))
                var buf = period * 4
                if rc == 0:
                    rc = external_call["snd_pcm_hw_params_set_buffer_size_near", c_int](s.pcm, hw.p, Pointer(to=buf))
                if rc == 0:
                    rc = external_call["snd_pcm_hw_params", c_int](s.pcm, hw.p)
                if rc < 0:
                    eprint("warning: input rejected " + String(req) + " frames at " + String(rate) + " Hz (" + alsa_error(Int(rc)) + "); using device default")
                    with_period = False
                    continue
            else:
                check(external_call["snd_pcm_hw_params", c_int](s.pcm, hw.p))
            var period = UInt64(0)
            _ = external_call["snd_pcm_hw_params_get_period_size", c_int](hw.p, Pointer(to=period), Pointer(to=dir))
            _ = external_call["snd_pcm_hw_params_get_channels", c_int](hw.p, Pointer(to=ch))
            _ = external_call["snd_pcm_hw_params_get_rate", c_int](hw.p, Pointer(to=rate), Pointer(to=dir))
            s.rate = Int(rate)
            s.channels = min(Int(ch), IN_MAX_CHANNELS)
            s.period = min(max(Int(period), 1), IN_MAX_CHUNK)
            s.frame_bytes = Int(ch) * 4
            if s.rate != out_rate and not warned_rate:
                warned_rate = True
                eprint("warning: input runs at " + String(s.rate) + " Hz but output at " + String(out_rate)
                    + " Hz; use the same interface for input and output, at the same rate in Audio MIDI Setup")
            check(external_call["snd_pcm_prepare", c_int](s.pcm))
            return s^
        except:
            s.close()   # 5.1: fails to open or start: no live input, no message
            return s^


struct AlsaRun(Movable):
    """What the two threads share; lives at a stable address while they run."""
    var core: Int                 # address of the AudioCore
    var out: AlsaStream
    var inp: AlsaStream
    var out_buf: List[UInt8]      # one period, interleaved, in the device format
    var in_buf: List[Float32]     # one capture chunk, interleaved
    var stop: Atomic[Int64]
    var realtime: Atomic[Int64]   # 0 asking, 1 fifo, 2 none, 3 rtkit
    var out_tid: UInt64
    var in_tid: UInt64
    var out_running: Bool
    var in_running: Bool
    var clock: Clock

    def __init__(out self, core: Int, var out: AlsaStream, var inp: AlsaStream):
        self.core = core
        self.out_buf = List[UInt8](length=max(out.period, 1) * max(out.frame_bytes, 1), fill=0)
        self.in_buf = List[Float32](length=IN_MAX_CHUNK * IN_MAX_CHANNELS, fill=0.0)
        self.out = out^
        self.inp = inp^
        self.stop = Atomic[Int64](0)
        self.realtime = Atomic[Int64](0)
        self.out_tid = 0
        self.in_tid = 0
        self.out_running = False
        self.in_running = False
        self.clock = Clock()

    def start(mut self) raises:
        var me = Int(UnsafePointer(to=self))
        if external_call["pthread_create", c_int](Pointer(to=self.out_tid), Int(0), alsa_output_main, me) != 0:
            raise Error("could not start the audio thread")
        self.out_running = True
        if self.inp.pcm != 0:
            if external_call["pthread_create", c_int](Pointer(to=self.in_tid), Int(0), alsa_input_main, me) == 0:
                self.in_running = True

    def join(mut self):
        self.stop.store(1)
        if self.out_running:
            _ = external_call["pthread_join", c_int](self.out_tid, Int(0))
            self.out_running = False
        if self.in_running:
            _ = external_call["pthread_join", c_int](self.in_tid, Int(0))
            self.in_running = False
        self.out.close()
        self.inp.close()


def alsa_output_main(arg: Int) abi("C") -> Int:
    """The output thread: real time once, then render and write until stopped."""
    var run = UnsafePointer[AlsaRun, MutAnyOrigin](unsafe_from_address=arg)
    var core = UnsafePointer[AudioCore, MutAnyOrigin](unsafe_from_address=run[].core)
    var period = run[].out.period
    var rt = request_realtime(period, run[].out.rate)
    run[].realtime.store(Int64(1) if rt == "fifo" else (Int64(3) if rt == "rtkit" else Int64(2)))
    var pcm = run[].out.pcm
    var fb = run[].out.frame_bytes
    var rate = run[].out.rate
    var buf = Int(run[].out_buf.unsafe_ptr())
    while run[].stop.load[ordering=Ordering.RELAXED]() == 0:
        # when this block will be heard: now plus the frames already queued in the device
        var delay = Int(0)
        var playback = run[].clock.now()
        if external_call["snd_pcm_delay", c_int](pcm, Pointer(to=delay)) == 0 and delay > 0:
            playback += delay * 1000000000 // rate
        core[].callback(buf, period, run[].out.channels, run[].out.fmt, playback)
        var done = 0
        while done < period:
            var w = external_call["snd_pcm_writei", Int](pcm, buf + done * fb, UInt64(period - done))
            if w == -EPIPE:
                core[].count_underrun()   # 6.3: counted, then recovered and retried
                _ = external_call["snd_pcm_prepare", c_int](pcm)
                continue
            if w < 0:
                var rc = external_call["snd_pcm_recover", c_int](pcm, c_int(w), c_int(1))
                if rc < 0:
                    core[].pub.error_code.store(Int64(rc))
                    return 0
                continue
            done += w
    return 0


def alsa_input_main(arg: Int) abi("C") -> Int:
    """The capture thread: read a chunk, push its frames (dropped when the queue is full)."""
    var run = UnsafePointer[AlsaRun, MutAnyOrigin](unsafe_from_address=arg)
    var core = UnsafePointer[AudioCore, MutAnyOrigin](unsafe_from_address=run[].core)
    var pcm = run[].inp.pcm
    var ch = max(run[].inp.frame_bytes // 4, 1)
    var chunk = min(run[].inp.period, len(run[].in_buf) // ch)
    var rate = max(run[].inp.rate, 1)
    var p = run[].in_buf.unsafe_ptr()
    while run[].stop.load[ordering=Ordering.RELAXED]() == 0:
        var r = external_call["snd_pcm_readi", Int](pcm, Int(p), UInt64(chunk))
        if r == -EPIPE:
            _ = external_call["snd_pcm_prepare", c_int](pcm)
            continue
        if r < 0:
            if external_call["snd_pcm_recover", c_int](pcm, c_int(r), c_int(1)) < 0:
                return 0   # the input is lost; the app keeps running without it
            continue
        # the chunk's capture time: when its first frame entered the device
        var t = run[].clock.now() - r * 1000000000 // rate
        for i in range(r):
            var l = p[i * ch]
            var rr = p[i * ch + 1] if ch > 1 else l
            _ = core[].input.push(l, rr, t)
        core[].input.set_chunk(r)
    return 0
