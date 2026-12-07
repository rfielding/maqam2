# MIDI clock: services.md 8 tests 43-46, the byte logic without a device, and the clockout and
# clockin workers on ordinary files (a raw MIDI device is a file of bytes; no device needed).

from std.ffi import external_call, c_int
from std.os.path import exists
from num import cbuf
from fileio import write_file_bytes, read_file_bytes
from midi import (
    parse_clock_command, clock_command_message, clock_open_failed, ClockIn, ClockOutSched, ClockInJob,
    ClockOutJob, clock_send_bpm, CLOCK_IN, CLOCK_OUT, CLOCK_NONE, open_device,
)
from worker import Worker


def expect(cond: Bool, what: String) raises:
    if not cond:
        raise Error("FAIL: " + what)


def expect_eq(got: String, want: String, what: String) raises:
    if got != want:
        raise Error("FAIL: " + what + "\n  got:  " + repr(got) + "\n  want: " + repr(want))


def near(a: Float64, b: Float64, tol: Float64) -> Bool:
    return abs(a - b) <= tol


def main() raises:
    # 43
    var ci = ClockIn()
    var ivs = List[Int]()
    for _ in range(3):
        ivs.append(20833)
    for _ in range(10):
        ivs.append(10416)
    var t = 1000
    var bpm: Float64 = 0.0
    expect(not ci.on_byte(0xF8, t, bpm), "first byte is the reference")
    var sent = List[Float64]()
    var at = List[Int]()
    for i in range(len(ivs)):
        t += ivs[i]
        if ci.on_byte(0xF8, t, bpm):
            sent.append(bpm)
            at.append(i + 1)
    var want: List[Float64] = [120.0019, 137.146, 150.0042, 160.0051, 168.0059, 174.5521, 192.0086, 213.3447, 240.0154]
    var want_at: List[Int] = [2, 4, 5, 6, 7, 8, 9, 10, 11]
    expect(len(sent) == len(want), "43 count " + String(len(sent)))
    for i in range(len(want)):
        expect(near(sent[i], want[i], 0.0006) and at[i] == want_at[i], "43 value " + String(i) + ": " + String(sent[i]))
    expect(not ci.on_byte(0xFA, t + 5, bpm) and not ci.on_byte(0xFC, t + 9, bpm), "other bytes ignored")
    # 44
    var c44 = ClockIn()
    var t44 = 0
    var last: Float64 = 0.0
    var n44 = 0
    for _ in range(12):
        if c44.on_byte(0xF8, t44, bpm):
            last = bpm
            n44 += 1
        t44 += 5000
    expect(last == 400.0 and n44 == 1, "44 clamped to 400")
    # 45 on virtual time
    var sch = ClockOutSched(120.0, 0.0)
    var now = 0.0
    var ticks = List[Float64]()
    for _ in range(200000):
        var sl: Float64 = 0.0
        if sch.poll(now, sl):
            ticks.append(now)
            if len(ticks) == 49:
                break
        else:
            now += sl
    var avg = (ticks[48] - ticks[0]) / 48.0
    expect(near(avg * 1.0e6, 20833.3, 0.1), "45 interval at 120: " + String(avg * 1.0e6))
    sch.update(90.0)
    var t0 = now
    var n = 0
    var first = -1.0
    var lastt = 0.0
    for _ in range(200000):
        var sl: Float64 = 0.0
        if sch.poll(now, sl):
            if first < 0.0:
                first = now
            lastt = now
            n += 1
            if n == 25:
                break
        else:
            now += sl
    expect(near((lastt - first) / 24.0 * 1.0e6, 27777.8, 0.1), "45 interval at 90")
    var before = sch.interval
    sch.update(90.05)
    expect(sch.interval == before, "45 90.05 ignored")
    sch.update(1.0)
    expect(sch.interval == before, "bpm 1 ignored")
    _ = t0
    # no catch-up burst after a stall
    var s2 = ClockOutSched(120.0, 0.0)
    var sl2: Float64 = 0.0
    expect(s2.poll(10.0, sl2), "late tick fires")
    expect(not s2.poll(10.0, sl2) and near(sl2, 0.002, 1e-12), "no burst after a stall")

    # 46 and 4.1
    var c1 = parse_clock_command("clockin ")
    expect(c1.kind == CLOCK_IN and clock_command_message(c1) == "✗ usage: clockin <device>", "46 clockin space")
    var c2 = parse_clock_command("clockin")
    expect_eq(clock_command_message(c2), "✗ usage: clockin <device>", "46 clockin")
    var c3 = parse_clock_command("clockout   ")
    expect_eq(clock_command_message(c3), "✗ usage: clockout <device>", "46 clockout")
    var c4 = parse_clock_command("clockout /nonexistent")
    expect_eq(clock_command_message(c4), "clock → /nonexistent", "46 start")
    expect_eq(clock_command_message(parse_clock_command("clockin /dev/snd/midiC2D0")), "clock ← /dev/snd/midiC2D0", "clockin start")
    expect(parse_clock_command("clockinx").kind == CLOCK_NONE and parse_clock_command("Clockin x").kind == CLOCK_NONE, "exact word")
    var w46 = Worker[ClockOutJob](ClockOutJob("/nonexistent", 120.0))
    w46.run_here()
    expect_eq(clock_open_failed(CLOCK_OUT, "/nonexistent", w46.job().open_err), "✗ clockout: cannot open /nonexistent: No such file or directory", "46 open failure")

    # clockout worker on a file: 0xFA first, 0xF8 ticks, 0xFC on stop
    var tmpl = cbuf("/tmp/maqam-a3-midi-XXXXXX")
    var fdt = external_call["mkstemp", c_int](tmpl.unsafe_ptr())
    _ = external_call["close", c_int](fdt)
    var path = String(unsafe_from_utf8=Span(tmpl)[0:len(tmpl) - 1])
    var wo = Worker[ClockOutJob](ClockOutJob(path, 240.0))
    expect(wo.start(), "thread started")
    _ = external_call["usleep", c_int](UInt32(120000))
    clock_send_bpm(wo.job().shared, 120.0)
    _ = external_call["usleep", c_int](UInt32(60000))
    _ = wo.job().shared[].stop.store(1)
    wo.join()
    expect(wo.done(), "clockout done")
    var bytes = read_file_bytes(path)
    expect(len(bytes) >= 3 and bytes[0] == 0xFA and bytes[len(bytes) - 1] == 0xFC, "FA first, FC last")
    var f8 = 0
    for i in range(1, len(bytes) - 1):
        if bytes[i] == 0xF8:
            f8 += 1
    expect(f8 >= 8 and f8 <= 20, "about 12 ticks in 180 ms: " + String(f8))
    # clockin worker on a file: reads to end of file, then stops silently
    var clk = List[UInt8]()
    for _ in range(5):
        clk.append(0xF8)
    write_file_bytes(path, clk)
    var wi = Worker[ClockInJob](ClockInJob(path))
    expect(wi.start(), "clockin thread")
    for _ in range(500):
        if wi.done():
            break
        _ = external_call["usleep", c_int](UInt32(2000))
    wi.join()
    expect(wi.done() and wi.job().shared[].opened.load() == 1, "clockin opened and stopped at end of file")
    var cu = cbuf(path)
    _ = external_call["unlink", c_int](cu.unsafe_ptr())
    print("test_midi: all passed")
