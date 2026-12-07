# MIDI clock in and out (services.md 4) over raw MIDI device files (Linux ALSA raw MIDI, e.g.
# /dev/snd/midiC2D0), opened with POSIX openat. The specification names raw device files, not a
# sequencer API, so the same code runs on macOS, where such files normally do not exist and the
# commands fail at open with the OS error text (4, first paragraph).
#
# The byte logic is pure and tested without a device: `ClockIn.on_byte` (4.2) and
# `ClockOutSched` (4.3). The device workers wrap them: `ClockInJob` publishes tempi through an
# atomic mailbox the App polls and forwards as set-bpm audio commands; `ClockOutJob` takes bpm
# updates from an atomic mailbox and a stop request, writes 0xFC on stop and exits.
#
# Positive invariant: clockout writes 0xFA first and then one 0xF8 per 1/24 quarter note; on a
# replaced clockout 0xFC precedes the new worker's 0xFA. Negative: a received tempo outside
# 20..400 never reaches the engine (clamped); errors after opening never crash or loop (the
# worker stops silently); no busy loop (sleeps at most 2 ms).

from std.atomic import Atomic
from std.memory import ArcPointer
from std.ffi import external_call, c_int
from std.sys import CompilationTarget
from std.sys._libc_errno import set_errno, ErrNo
from std.time import perf_counter_ns
from num import nbytes, trim, cbuf, substr
from fileio import os_error_text
from worker import Job

comptime CLOCK_NONE = 0
comptime CLOCK_IN = 1
comptime CLOCK_OUT = 2

comptime MIDI_CLOCK: UInt8 = 0xF8
comptime MIDI_START: UInt8 = 0xFA
comptime MIDI_STOP: UInt8 = 0xFC


struct ClockCommand(Copyable, Movable):
    var kind: Int
    var device: String

    def __init__(out self):
        self.kind = CLOCK_NONE
        self.device = String()


def parse_clock_command(part: String) -> ClockCommand:
    """4.1: `clockin`/`clockout` exactly, or followed by one space; the device trimmed."""
    var c = ClockCommand()
    var words: List[String] = ["clockin", "clockout"]
    for wi in range(2):
        var w = words[wi]
        if part == w or part.startswith(w + " "):
            c.kind = CLOCK_IN if wi == 0 else CLOCK_OUT
            c.device = trim(substr(part, nbytes(w), nbytes(part)))
            return c^
    return c^


def clock_command_message(c: ClockCommand) -> String:
    """The message shown when the command is typed (a usage error or the start message)."""
    var w = String("clockin") if c.kind == CLOCK_IN else String("clockout")
    if nbytes(c.device) == 0:
        return "✗ usage: " + w + " <device>"
    if c.kind == CLOCK_IN:
        return "clock ← " + c.device
    return "clock → " + c.device


def clock_open_failed(kind: Int, device: String, reason: String) -> String:
    var w = String("clockin") if kind == CLOCK_IN else String("clockout")
    return "✗ " + w + ": cannot open " + device + ": " + reason


# ---------------------------------------------------------------- 4.2 clockin logic

struct ClockIn(Copyable, Movable):
    var have_ref: Bool
    var last_us: Int
    var ring: List[Int]
    var count: Int
    var idx: Int
    var last_sent: Float64

    def __init__(out self):
        self.have_ref = False
        self.last_us = 0
        self.ring = List[Int](length=8, fill=0)
        self.count = 0
        self.idx = 0
        self.last_sent = 0.0

    def on_byte(mut self, b: UInt8, now_us: Int, mut send_bpm: Float64) -> Bool:
        """True when a set-bpm (clamped to 20..400, in send_bpm) is to be sent."""
        if b != MIDI_CLOCK:
            return False
        if not self.have_ref:
            self.have_ref = True
            self.last_us = now_us
            return False
        var iv = now_us - self.last_us
        self.last_us = now_us
        self.ring[self.idx] = iv
        self.idx = (self.idx + 1) % 8
        if self.count < 8:
            self.count += 1
        if self.count < 2:
            return False
        var s = 0
        for i in range(self.count):
            s += self.ring[i]
        var avg = Float64(s) / Float64(self.count)
        var bpm = 60000000.0 / (avg * 24.0)
        if abs(bpm - self.last_sent) > 0.5:
            self.last_sent = bpm
            send_bpm = min(max(bpm, 20.0), 400.0)
            return True
        return False


# ---------------------------------------------------------------- 4.3 clockout schedule

struct ClockOutSched(Copyable, Movable):
    var bpm: Float64
    var interval: Float64   # seconds
    var next: Float64

    def __init__(out self, app_bpm: Float64, now: Float64):
        self.bpm = max(app_bpm, 1.0)
        self.interval = 60.0 / (self.bpm * 24.0)
        self.next = now + self.interval

    def update(mut self, new: Float64):
        if abs(new - self.bpm) > 0.1 and new > 1.0:
            self.bpm = new
            self.interval = 60.0 / (self.bpm * 24.0)

    def poll(mut self, now: Float64, mut sleep_s: Float64) -> Bool:
        """True: write 0xF8 now. Otherwise sleep_s = min(next − now, 2 ms)."""
        if now >= self.next:
            self.next += self.interval
            if now > self.next + self.interval:
                self.next = now + self.interval
            sleep_s = 0.0
            return True
        sleep_s = min(self.next - now, 0.002)
        return False


# ---------------------------------------------------------------- device I/O

def _at_fdcwd() -> c_int:
    comptime if CompilationTarget.is_macos():
        return c_int(-2)
    else:
        return c_int(-100)


def open_device(path: String, write: Bool, mut err: String) -> c_int:
    var p = cbuf(path)
    set_errno(ErrNo(0))
    var fd = external_call["openat", c_int](_at_fdcwd(), p.unsafe_ptr(), c_int(1) if write else c_int(0), c_int(0))
    _ = p^
    if fd < 0:
        err = os_error_text()
    return fd


def _now_s() -> Float64:
    return Float64(perf_counter_ns()) / 1.0e9


def _sleep_s(s: Float64):
    if s > 0.0:
        _ = external_call["usleep", c_int](UInt32(Int(s * 1.0e6)))


def _write_byte(fd: c_int, b: UInt8) -> Bool:
    var buf = List[UInt8](length=1, fill=b)
    var w = external_call["write", Int](fd, buf.unsafe_ptr(), 1)
    _ = buf^
    return w == 1


struct ClockShared(Movable):
    """The mailboxes between a clock worker and the App."""
    var stop: Atomic[Int64]
    var opened: Atomic[Int64]     # 0 pending, 1 open, -1 failed (open_err set before)
    var bpm_seq: Atomic[Int64]    # clockin → App: bumped after bpm_bits is stored
    var bpm_bits: Atomic[Int64]
    var upd_seq: Atomic[Int64]    # App → clockout
    var upd_bits: Atomic[Int64]

    def __init__(out self):
        self.stop = Atomic[Int64](0)
        self.opened = Atomic[Int64](0)
        self.bpm_seq = Atomic[Int64](0)
        self.bpm_bits = Atomic[Int64](0)
        self.upd_seq = Atomic[Int64](0)
        self.upd_bits = Atomic[Int64](0)


struct ClockInJob(Job):
    var device: String
    var shared: ArcPointer[ClockShared]
    var open_err: String

    def __init__(out self, device: String):
        self.device = device
        self.shared = ArcPointer(ClockShared())
        self.open_err = String()

    def run(mut self):
        var err = String()
        var fd = open_device(self.device, False, err)
        if fd < 0:
            self.open_err = err
            _ = self.shared[].opened.store(-1)
            return
        _ = self.shared[].opened.store(1)
        var logic = ClockIn()
        var buf = List[UInt8](length=1, fill=0)
        var pfd = List[UInt8](length=8, fill=0)
        var f = Int(fd)
        pfd[0] = UInt8(f & 0xFF)
        pfd[1] = UInt8((f >> 8) & 0xFF)
        pfd[2] = UInt8((f >> 16) & 0xFF)
        pfd[3] = UInt8((f >> 24) & 0xFF)
        pfd[4] = 1
        while self.shared[].stop.load() == 0:
            pfd[6] = 0
            pfd[7] = 0
            var r = external_call["poll", c_int](pfd.unsafe_ptr(), UInt64(1), c_int(2))
            if r < 0:
                break
            if r == 0:
                continue
            var n = external_call["read", Int](fd, buf.unsafe_ptr(), 1)
            if n != 1:
                break   # end of file or a read error: stop silently
            var bpm: Float64 = 0.0
            if logic.on_byte(buf[0], Int(perf_counter_ns() // 1000), bpm):
                _ = self.shared[].bpm_bits.store(Int64(bpm.to_bits()))
                _ = self.shared[].bpm_seq.fetch_add(1)
        _ = external_call["close", c_int](fd)


struct ClockOutJob(Job):
    var device: String
    var start_bpm: Float64
    var shared: ArcPointer[ClockShared]
    var open_err: String

    def __init__(out self, device: String, app_bpm: Float64):
        self.device = device
        self.start_bpm = app_bpm
        self.shared = ArcPointer(ClockShared())
        self.open_err = String()

    def run(mut self):
        var err = String()
        var fd = open_device(self.device, True, err)
        if fd < 0:
            self.open_err = err
            _ = self.shared[].opened.store(-1)
            return
        _ = self.shared[].opened.store(1)
        if not _write_byte(fd, MIDI_START):
            _ = external_call["close", c_int](fd)
            return
        var sched = ClockOutSched(self.start_bpm, _now_s())
        var seen: Int64 = 0
        while True:
            if self.shared[].stop.load() != 0:
                _ = _write_byte(fd, MIDI_STOP)
                break
            var s = self.shared[].upd_seq.load()
            if s != seen:
                seen = s
                sched.update(Float64(from_bits=UInt64(self.shared[].upd_bits.load())))
            var sl: Float64 = 0.0
            if sched.poll(_now_s(), sl):
                if not _write_byte(fd, MIDI_CLOCK):
                    break
            else:
                _sleep_s(sl)
        _ = external_call["close", c_int](fd)


def clock_send_bpm(shared: ArcPointer[ClockShared], bpm: Float64):
    """App → clockout: a bpm update (only from the `bpm <value>` command, 4.3)."""
    _ = shared[].upd_bits.store(Int64(bpm.to_bits()))
    _ = shared[].upd_seq.fetch_add(1)


def clock_take_bpm(shared: ArcPointer[ClockShared], mut last_seq: Int64, mut bpm: Float64) -> Bool:
    """App ← clockin: True with the newest tempo when a new one was published."""
    var s = shared[].bpm_seq.load()
    if s == last_seq:
        return False
    last_seq = s
    bpm = Float64(from_bits=UInt64(shared[].bpm_bits.load()))
    return True
