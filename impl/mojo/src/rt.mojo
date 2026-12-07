# Real-time support shared by the bench and the live audio path (signal-chain.md 6.4): the
# monotonic clock with absolute waits, the real-time scheduling request and memory locking.
# Every call here is made before a timed loop or a device starts, never from the audio callback.

from std.sys import CompilationTarget
from std.ffi import external_call, c_int
from rt_rtkit import rtkit_make_realtime


@fieldwise_init
struct Timespec(Copyable, Movable):
    var sec: Int
    var nsec: Int


@fieldwise_init
struct SchedParam(Copyable, Movable):
    var prio: Int32


@fieldwise_init
struct Timebase(Copyable, Movable):
    var numer: UInt32
    var denom: UInt32


@fieldwise_init
struct TimeConstraint(Copyable, Movable):
    var period: UInt32
    var computation: UInt32
    var constraint: UInt32
    var preemptible: UInt32


struct Clock(Copyable, Movable):
    """Monotonic nanoseconds and absolute waits: CLOCK_MONOTONIC with clock_nanosleep
    TIMER_ABSTIME on Linux; mach_absolute_time and mach_wait_until on macOS."""
    var numer: UInt64
    var denom: UInt64

    def __init__(out self):
        self.numer = 1
        self.denom = 1
        comptime if CompilationTarget.is_macos():
            var tb = Timebase(0, 0)
            _ = external_call["mach_timebase_info", c_int](Pointer(to=tb))
            self.numer = UInt64(tb.numer)
            self.denom = UInt64(tb.denom)

    def now(self) -> Int:
        comptime if CompilationTarget.is_macos():
            var t = external_call["mach_absolute_time", UInt64]()
            return self.ticks_to_ns(t)
        else:
            var ts = Timespec(0, 0)
            _ = external_call["clock_gettime", c_int](c_int(1), Pointer(to=ts))
            return ts.sec * 1000000000 + ts.nsec

    def ticks_to_ns(self, t: UInt64) -> Int:
        """Mach absolute-time ticks (also CoreAudio host time) to nanoseconds; identity on Linux."""
        return Int((t // self.denom) * self.numer + ((t % self.denom) * self.numer) // self.denom)

    def ns_to_ticks(self, t_ns: Int) -> UInt64:
        return (UInt64(t_ns) // self.numer) * self.denom + ((UInt64(t_ns) % self.numer) * self.denom) // self.numer

    def wait_until(self, t_ns: Int):
        """Blocks until the monotonic clock reaches t_ns (returns at once when it has)."""
        comptime if CompilationTarget.is_macos():
            _ = external_call["mach_wait_until", c_int](self.ns_to_ticks(t_ns))
        else:
            var ts = Timespec(t_ns // 1000000000, t_ns % 1000000000)
            while True:
                # clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &ts, NULL); EINTR retries
                var rc = external_call["clock_nanosleep", c_int](c_int(1), c_int(1), Pointer(to=ts), Int(0))
                if rc != 4:
                    break

    def sleep_ns(self, d: Int):
        self.wait_until(self.now() + d)


def request_realtime(frames: Int, rate: Int) -> String:
    """Asked once by the thread that will run the timed loop, before it: SCHED_FIFO 10 (Linux),
    the Mach time-constraint policy with period = one block and computation at most half of it
    (macOS); on Linux without SCHED_FIFO, RealtimeKit (rt_rtkit.mojo). Returns what was granted:
    `fifo`, `rtkit`, `mach` or `none` (never an error)."""
    comptime if CompilationTarget.is_macos():
        var clock = Clock()
        var period_ns = frames * 1000000000 // max(rate, 1)
        var to_ticks = (UInt64(period_ns) * clock.denom) // clock.numer
        var pol = TimeConstraint(UInt32(to_ticks), UInt32(to_ticks // 2), UInt32(to_ticks), UInt32(1))
        var th = external_call["mach_thread_self", UInt32]()
        # thread_policy_set(thread, THREAD_TIME_CONSTRAINT_POLICY = 2, &pol, count = 4)
        var rc = external_call["thread_policy_set", c_int](th, c_int(2), Pointer(to=pol), UInt32(4))
        return "mach" if rc == 0 else "none"
    else:
        var p = SchedParam(10)
        var rc = external_call["sched_setscheduler", c_int](c_int(0), c_int(1), Pointer(to=p))
        if rc == 0:
            return "fifo"
        if rtkit_make_realtime(10):
            return "rtkit"
        # Without real-time scheduling, 1 ns timer slack (PR_SET_TIMERSLACK, free tier) so the
        # absolute waits wake close to each release.
        _ = external_call["prctl", c_int](c_int(29), Int(1), Int(0), Int(0), Int(0))
        return "none"


def lock_memory() -> Bool:
    """mlockall(MCL_CURRENT | MCL_FUTURE) where the system allows it (Linux; macOS libc has the
    call but the kernel does not lock, so the spec has callers there write every buffer once and,
    live, render one silent block before the device starts; memory_locked is false there).
    True when memory was locked."""
    comptime if CompilationTarget.is_macos():
        return False
    else:
        return external_call["mlockall", c_int](c_int(3)) == 0
