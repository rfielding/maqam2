# maqam-live (terminal.md 1): the two offline hooks (1.1, 1.2; services.md 2; signal-chain.md
# 6.4-6.6), command mode (1.3; services.md 5) and the TUI (2-4).

from std.sys import argv, exit, CompilationTarget
from std.os import getenv
from std.math import ceil, sin
from std.ffi import external_call, c_int
from num import (
    parse_uint, parse_f64, is_float_text, trim, nbytes, substr, fixed, byte_at, round_half_away,
)
from fileio import read_file_bytes, write_file_bytes, append_file_text, wav_float_mono, eprint, oprint, append_str
from tuning import STARTUP_BASE
from settings import VcfBank, FxSettings
from timeline import (
    App, Row, AudioCmd, LoadResult, load_session_text, start_settings, cycle_frames, K_NAM,
)
from engine import Engine, bus_name
from bench_setup import bench_engine
from synth import voice_name
from nam import NamModel
from rt import Clock, request_realtime, lock_memory

from audio_args import take_device_args
from cmdmode import select_mode, MODE_TUI
from live_main import run_tui, run_command_mode
from services_live import LiveServices

# the services the live modes run with
comptime LiveUi = LiveServices

comptime USAGE_RENDER = "usage: maqam-live --render <session.mq> --cycles <n> --rate <hz> --wav <out.wav> [--onsets <path>]"
comptime USAGE_BENCH = "usage: maqam-live --bench <session.mq> --seconds <s> --frames 64 --rate 48000 [--nam <capture.nam>] [--period-log <path>]"
comptime MAX_RATE: UInt64 = 16777216
comptime MAX_FRAMES: UInt64 = 1048576
comptime BLOCK = 64


# ---------------------------------------------------------------- arguments (terminal.md 1)

@fieldwise_init
struct Flags(Copyable, Movable):
    var names: List[String]
    var values: List[String]
    var given: List[Bool]
    var ok: Bool


def parse_pairs(args: List[String], start: Int, allowed: List[String]) -> Flags:
    """`<flag> <value>` pairs in any order; the first occurrence wins."""
    var f = Flags(allowed.copy(), List[String](length=len(allowed), fill=String()), List[Bool](length=len(allowed), fill=False), True)
    var i = start
    while i < len(args):
        var k = -1
        for j in range(len(allowed)):
            if args[i] == allowed[j]:
                k = j
        if k < 0 or i + 1 >= len(args):
            f.ok = False
            return f^
        if not f.given[k]:
            f.given[k] = True
            f.values[k] = args[i + 1]
        i += 2
    return f^


def positive_int(s: String, maxv: UInt64, mut ok: Bool) -> Int:
    """A positive decimal integer at most maxv (digits only)."""
    ok = False
    var n = nbytes(s)
    if n == 0:
        return 0
    for i in range(n):
        var c = byte_at(s, i)
        if c < 48 or c > 57:
            return 0
    var o = False
    var v = parse_uint(s, o)
    if not o or v == 0 or v > maxv:
        return 0
    ok = True
    return Int(v)


# ---------------------------------------------------------------- the session load (timeline.md 5.5)

struct EventLog(Movable):
    """MAQAM_EVENT_LOG for the hooks (eventlog.md): only the session load, as session 1 of the
    Session branch. Unset, nothing is opened or written. A failed write is shown once on stderr
    (`✗ event log: <reason>`) and logging stops."""
    var path: String
    var on: Bool
    var last: Int

    def __init__(out self, path: String):
        self.path = path
        self.on = nbytes(path) > 0
        self.last = 0

    def line(mut self, session: String, frm: String, to: String, label: String, cause: Int) -> Int:
        """Writes one line; returns its ts (strictly increasing)."""
        var t = Clock().now()
        if t <= self.last:
            t = self.last + 1
        self.last = t
        if not self.on:
            return t
        var s = "{\"ts\":\"" + String(t) + "\",\"session\":\"" + session + "\",\"from\":\"" + frm + "\",\"to\":\"" + to + "\",\"label\":\"" + label + "\""
        if cause >= 0:
            s += ",\"cause\":\"" + String(cause) + "\""
        try:
            append_file_text(self.path, s + "}\n")
        except e:
            eprint("✗ event log: " + String(e))
            self.on = False
        return t


def load_or_exit(path: String, mut log: EventLog) -> LoadResult:
    """The hook's session load (terminal.md 1.5 messages; eventlog.md 4, Session branch)."""
    var s = log.line("1", "Performer", "App", "Session", -1)
    var w = log.line("1", "App", "Disk", "ReadOrWrite", s)
    var data: List[UInt8]
    try:
        data = read_file_bytes(path)
    except e:
        _ = log.line("1", "Disk", "App", "Failed", w)
        _ = log.line("1", "App", "Performer", "LoadFailed", s)
        eprint("maqam-live: could not read " + path + ": " + String(e))
        exit(1)
        return LoadResult()
    _ = log.line("1", "Disk", "App", "Done", w)
    var lr = load_session_text(data, 120.0, 1.25, VcfBank(), FxSettings(), STARTUP_BASE)
    if not lr.ok:
        _ = log.line("1", "App", "Performer", "LoadFailed", s)
        eprint("maqam-live: could not load " + path + ": " + lr.err)
        exit(1)
    # timeline.md 5.5: Clear, ResetSessionState, four start settings, SetVol, six SetBusVol,
    # SetDry, SetPaused, (no NAM commands in the hooks), one AddPhrase per row, SetCurPhrase
    var n = 16 + len(lr.rows)
    for i in range(n):
        _ = log.line("1." + String(i + 1), "App", "Audio", "Resync", -1)
    _ = log.line("1", "App", "Performer", "Loaded", s)
    return lr^


# ---------------------------------------------------------------- --render (services.md 2)

def run_render(args: List[String], event_log: String):
    if len(args) < 3:
        eprint(USAGE_RENDER)
        exit(2)
    var path = args[2]
    var allowed: List[String] = ["--cycles", "--rate", "--wav", "--onsets"]
    var f = parse_pairs(args, 3, allowed)
    if not f.ok or not f.given[0] or not f.given[1] or not f.given[2]:
        eprint(USAGE_RENDER)
        exit(2)
    var o1 = False
    var o2 = False
    var cycles = positive_int(f.values[0], 18446744073709551615, o1)
    var rate = positive_int(f.values[1], MAX_RATE, o2)
    if not o1 or not o2 or nbytes(f.values[2]) == 0 or (f.given[3] and nbytes(f.values[3]) == 0):
        eprint(USAGE_RENDER)
        exit(2)
    var wav = f.values[2]
    var log = EventLog(event_log)
    var lr = load_or_exit(path, log)
    var onsets = f.values[3]
    var with_onsets = f.given[3]
    if with_onsets:
        try:
            write_file_bytes(onsets, List[UInt8]())
        except e:
            eprint("maqam-live: could not write " + onsets + ": " + String(e))
            exit(1)
    var sr = Float64(rate)
    var lc = cycle_frames(lr.rows, sr)
    var cap = 600 * rate
    # F = cycles * Lc, saturating at the cap (only whether F exceeds the cap matters beyond it)
    var F = cap + 1
    if lc == 0:
        F = 0
    elif cycles <= (cap + 1) // lc + 1:
        F = min(cycles * lc, cap + 1)
    var blocks = (F + BLOCK - 1) // BLOCK
    var total = min(blocks * BLOCK, cap)
    var eng = Engine(sr, BLOCK)
    eng.record = with_onsets
    eng.load_session(lr.rows)
    var samples = List[Float32](capacity=total)
    var zl = List[Float32](length=BLOCK, fill=0.0)
    var zr = List[Float32](length=BLOCK, fill=0.0)
    var ol = List[Float32](length=BLOCK, fill=0.0)
    var orr = List[Float32](length=BLOCK, fill=0.0)
    var done = 0
    while done < total:
        eng.process_block(zl, zr, BLOCK, ol, orr)
        for i in range(BLOCK):
            if done < total:
                samples.append((ol[i] + orr[i]) * Float32(0.5))
                done += 1
    try:
        write_file_bytes(wav, wav_float_mono(samples, rate))
    except e:
        eprint("maqam-live: could not write " + wav + ": " + String(e))
        exit(1)
    if with_onsets:
        var out = List[UInt8]()
        for i in range(len(eng.on_frame)):
            if eng.on_frame[i] >= total:
                break
            append_str(out, "{\"frame\":\"" + String(eng.on_frame[i]) + "\",\"voice\":\"" + voice_name(eng.on_kind[i]) + "\",\"bus\":\"" + bus_name(eng.on_bus[i]) + "\",\"freq_hz\":\"" + fixed(eng.on_freq[i], 6) + "\"}\n")
        try:
            write_file_bytes(onsets, out)
        except e:
            eprint("maqam-live: could not write " + onsets + ": " + String(e))
            exit(1)
    exit(0)


def us1(ns: Int) -> String:
    """Microseconds with one decimal ({:.1})."""
    return fixed(Float64(ns) / 1000.0, 1)


def log_line(ts: Int, session: Int, frm: String, to: String, label: String, cause: Int) -> String:
    var s = "{\"ts\":\"" + String(ts) + "\",\"session\":\"" + String(session) + "\",\"from\":\"" + frm + "\",\"to\":\"" + to + "\",\"label\":\"" + label + "\""
    if cause >= 0:
        s += ",\"cause\":\"" + String(cause) + "\""
    return s + "}\n"


# ---------------------------------------------------------------- --bench (terminal.md 1.2)

def run_bench(args: List[String], event_log: String):
    if len(args) < 3:
        eprint(USAGE_BENCH)
        exit(2)
    var path = args[2]
    var allowed: List[String] = ["--seconds", "--frames", "--rate", "--nam", "--period-log"]
    var f = parse_pairs(args, 3, allowed)
    if not f.ok or not f.given[0] or not f.given[1] or not f.given[2]:
        eprint(USAGE_BENCH)
        exit(2)
    var os = False
    var seconds: Float64 = 0.0
    if is_float_text(f.values[0]):
        seconds = parse_f64(f.values[0], os)
    var o1 = False
    var o2 = False
    var frames = positive_int(f.values[1], MAX_FRAMES, o1)
    var rate = positive_int(f.values[2], MAX_RATE, o2)
    if not os or not (seconds > 0.0 and seconds <= 600.0) or not o1 or not o2:
        eprint(USAGE_BENCH)
        exit(2)
    if (f.given[3] and nbytes(f.values[3]) == 0) or (f.given[4] and nbytes(f.values[4]) == 0):
        eprint(USAGE_BENCH)
        exit(2)
    var log = EventLog(event_log)
    var lr = load_or_exit(path, log)
    var sr = Float64(rate)
    var bench_rows = List[Row]()
    var eng = bench_engine(lr, sr, frames, bench_rows)
    if f.given[3]:
        var np = f.values[3]
        try:
            # the OS error text for an unreadable capture (terminal.md 1.5), then the model's own
            # checks (nam.md 6.11, the 64 MiB bound included)
            _ = read_file_bytes(np)
        except e:
            eprint("maqam-live: could not read " + np + ": " + String(e))
            exit(1)
        try:
            eng.set_nam_model(NamModel.load(np))
        except e:
            var msg = String(e)
            if msg.startswith("could not read "):
                eprint("maqam-live: " + msg)
            else:
                eprint("maqam-live: could not load " + np + ": " + msg)
            exit(1)
    var cb_f = ceil((seconds * sr) / Float64(frames))
    var callbacks = max(1, Int(cb_f))
    # everything the loop touches, allocated and written before it
    var in_l = List[Float32](length=frames, fill=0.0)
    var in_r = List[Float32](length=frames, fill=0.0)
    var out_l = List[Float32](length=frames, fill=0.0)
    var out_r = List[Float32](length=frames, fill=0.0)
    var rel = List[Int](length=callbacks, fill=0)
    var beg = List[Int](length=callbacks, fill=0)
    var end = List[Int](length=callbacks, fill=0)
    var locked = lock_memory()
    var rt = request_realtime(frames, rate)
    var clock = Clock()
    var period = Float64(frames) * 1.0e9 / sr
    var w = 2.0 * 3.141592653589793 * 82.4069 / sr
    var t0 = clock.now() + 5000000
    var n0 = 0
    for k in range(callbacks):
        for i in range(frames):
            var x = Float32(0.5 * sin(w * Float64(n0 + i)))
            in_l[i] = x
            in_r[i] = x
        n0 += frames
        var r = t0 + Int(round_half_away(Float64(k) * period))
        clock.wait_until(r)
        var s = clock.now()
        eng.process_block(in_l, in_r, frames, out_l, out_r)
        var e = clock.now()
        rel[k] = r
        beg[k] = s
        end[k] = e
    # results
    var times = List[Int](capacity=callbacks)
    var misses = 0
    var late_max = 0
    for k in range(callbacks):
        var d = end[k] - rel[k]
        times.append(d)
        if d * rate > frames * 1000000000:
            misses += 1
        late_max = max(late_max, beg[k] - rel[k])
    sort(times)
    var n = callbacks
    var p50 = times[Int(ceil(0.50 * Float64(n))) - 1]
    var p99 = times[Int(ceil(0.99 * Float64(n))) - 1]
    var mx = times[n - 1]
    var slack = Float64(frames) * 1.0e9 / sr - Float64(mx)
    if f.given[4]:
        var lp = f.values[4]
        var out = List[UInt8]()
        var last = -1
        var ip = 0   # next Pull
        var ib = 0   # next Block
        while ib < callbacks:
            if ip < callbacks and (rel[ip] < end[ib] or (rel[ip] == end[ib] and ip <= ib)):
                var ts = rel[ip] if rel[ip] > last else last + 1
                last = ts
                rel[ip] = ts
                append_str(out, log_line(ts, ip, "Device", "Audio", "Pull", -1))
                ip += 1
            else:
                var ts = end[ib] if end[ib] > last else last + 1
                last = ts
                append_str(out, log_line(ts, ib, "Audio", "Device", "Block", rel[ib]))
                var played = (ts - rel[ib]) * rate <= frames * 1000000000
                var vt = ts + 1
                last = vt
                append_str(out, log_line(vt, ib, "Device", "Audio", "Played" if played else "Skipped", ts))
                ib += 1
        try:
            write_file_bytes(lp, out)
        except e:
            eprint("maqam-live: cannot write " + lp + ": " + String(e))
            exit(1)
    oprint("{\"frames\":" + String(frames) + ",\"rate\":" + String(rate) + ",\"callbacks\":" + String(callbacks)
        + ",\"deadline_misses\":" + String(misses) + ",\"callback_p50_us\":" + us1(p50)
        + ",\"callback_p99_us\":" + us1(p99) + ",\"callback_max_us\":" + us1(mx)
        + ",\"release_late_max_us\":" + us1(late_max) + ",\"slack_min_us\":" + fixed(slack / 1000.0, 1)
        + ",\"realtime\":\"" + rt + "\",\"memory_locked\":" + ("true" if locked else "false") + "}")
    exit(0)


def main():
    # the environment is read once, at startup
    var event_log = getenv("MAQAM_EVENT_LOG")
    var raw = argv()
    var all = List[String]()
    for i in range(len(raw)):
        all.append(String(raw[i]))
    var dev = take_device_args(all)
    for e in dev.errors:
        eprint(e)
    var args = dev.args.copy()
    var bufsize = dev.bufsize
    if len(args) >= 2 and args[1] == "--render":
        run_render(args, event_log)
    if len(args) >= 2 and args[1] == "--bench":
        run_bench(args, event_log)
    var rest = List[String]()
    for i in range(1, len(args)):
        rest.append(args[i])
    if select_mode(rest) == MODE_TUI:
        run_tui[LiveUi](bufsize)
    run_command_mode[LiveUi](rest, bufsize)
