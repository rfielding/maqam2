# Timing of NAM inference alone (nam.md 6.12, 7.2): loads patches/bench-a2.nam (or argv[1]) and
# runs ~10 s of a 0.5 amplitude 82.4069 Hz sine at 48 kHz through process_block in 64-frame
# blocks, reporting p50/p99/max microseconds per block against the 1333.3 us period.
# Percentiles are by nearest rank (sorted[ceil(p * n) - 1]), as the bench hook defines them.

from std.sys import argv
from std.math import sin, pi, ceil
from std.time import perf_counter_ns
from std.collections import List
from nam import NamModel


def main() raises:
    var path = String("../../patches/bench-a2.nam")
    var seconds = 10.0
    var args = argv()
    if len(args) > 1:
        path = String(args[1])
    if len(args) > 2:
        seconds = Float64(String(args[2]))
    var t0 = perf_counter_ns()
    var m = NamModel.load(path)
    var t1 = perf_counter_ns()
    var rate = 48000.0
    var frames = 64
    var blocks = Int(ceil(seconds * rate / Float64(frames)))
    # The input, computed before timing.
    var input = List[Float32](capacity=blocks * frames)
    for i in range(blocks * frames):
        input.append(Float32(0.5 * sin(2.0 * pi * 82.4069 * Float64(i) / rate)))
    var buf = List[Float32](length=frames, fill=0.0)
    var times = List[Float64](capacity=blocks)
    var peak: Float32 = 0.0
    for b in range(blocks):
        for i in range(frames):
            buf[i] = input[b * frames + i]
        var s = perf_counter_ns()
        m.process_block(buf, frames)
        var e = perf_counter_ns()
        times.append(Float64(e - s) / 1000.0)
        for i in range(frames):
            peak = max(peak, abs(buf[i]))
    sort(times)
    var n = len(times)
    var p50 = times[Int(ceil(0.50 * Float64(n))) - 1]
    var p99 = times[Int(ceil(0.99 * Float64(n))) - 1]
    var mx = times[n - 1]
    var total: Float64 = 0.0
    for t in times:
        total += t
    var period = Float64(frames) / rate * 1.0e6
    print("model:", path)
    print("load_ms:", Float64(t1 - t0) / 1.0e6)
    print("blocks:", n, "frames:", frames, "rate:", Int(rate), "period_us:", period)
    print("block_p50_us:", p50, "block_p99_us:", p99, "block_max_us:", mx, "mean_us:", total / Float64(n))
    print("p99_share_of_period:", p99 / period, "max_share_of_period:", mx / period)
    print("output_peak:", peak)
    # The same run one sample at a time through process(), for comparison.
    m.reset()
    var times1 = List[Float64](capacity=blocks)
    for b in range(blocks):
        var s = perf_counter_ns()
        for i in range(frames):
            buf[i] = m.process(input[b * frames + i])
        var e = perf_counter_ns()
        times1.append(Float64(e - s) / 1000.0)
    sort(times1)
    print("per-sample process(), us per 64 frames: p50", times1[Int(ceil(0.50 * Float64(n))) - 1],
          "p99", times1[Int(ceil(0.99 * Float64(n))) - 1], "max", times1[n - 1])
