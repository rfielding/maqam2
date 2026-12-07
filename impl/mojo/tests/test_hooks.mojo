# The hooks (terminal.md 1.1, 1.2, 1.5; services.md 2 and test 42; timeline.md tests 44-46, 48;
# synthesis.md tests 35, 36; signal-chain.md C37 setup and C38 shape; eventlog.md for the hooks'
# session load). Runs build/maqam-live, so `make check` builds it first; run from impl/mojo.
# terminal.md 24, 28, 29 (hook usage, render load failure, onsets).
# Skipped: C38 over every patch at 60 s (`make bench` runs it per session).

from std.ffi import external_call, c_int
from check import expect, expect_eq, expect_int
from num import cbuf, nbytes
from fileio import read_file_bytes, write_file_bytes
from settings import VcfBank, FxSettings
from tuning import STARTUP_BASE
from timeline import load_session_text, Row
from engine import Engine
from bench_setup import bench_engine
from nam import NamModel
from settings import FX_REVERB

comptime BIN = "./build/maqam-live"
comptime TMP = "build/tests/tmp"


def sh(cmd: String) -> Int:
    var c = cbuf(cmd)
    var st = external_call["system", c_int](c.unsafe_ptr())
    return Int((st >> 8) & 255)


def text(path: String) raises -> String:
    return String(from_utf8=Span(read_file_bytes(path)))


def put(path: String, s: String) raises:
    var d = List[UInt8]()
    for b in s.as_bytes():
        d.append(b)
    write_file_bytes(path, d)


def file_size(path: String) raises -> Int:
    """The size of a large file without reading it (wc -c, on Linux and macOS)."""
    _ = sh("wc -c < '" + path + "' > " + TMP + "/size.txt")
    var t = text(TMP + "/size.txt").strip()
    return Int(t)


def u32_at(d: List[UInt8], i: Int) -> Int:
    return Int(d[i]) | (Int(d[i + 1]) << 8) | (Int(d[i + 2]) << 16) | (Int(d[i + 3]) << 24)


def main() raises:
    _ = sh("mkdir -p " + TMP)
    var err = TMP + "/err.txt"
    var R = String("usage: maqam-live --render <session.mq> --cycles <n> --rate <hz> --wav <out.wav> [--onsets <path>]\n")
    var B = String("usage: maqam-live --bench <session.mq> --seconds <s> --frames 64 --rate 48000 [--nam <capture.nam>] [--period-log <path>]\n")
    # usage errors: exit 2 and the usage line
    var bad_r: List[String] = [
        "--render", "--render s.mq --cycles 1 --rate 8000", "--render s.mq --cycles 0 --rate 8000 --wav o.wav",
        "--render s.mq --cycles 1 --rate 16777217 --wav o.wav", "--render s.mq --cycles 1 --rate 8000 --wav",
        "--render s.mq --cycles 1 --rate 8000 --wav o.wav --bogus 1", "--render s.mq --cycles -1 --rate 8000 --wav o.wav",
        # terminal.md 24
        "--render s.mq --cycles 0 --rate 48000 --wav o.wav", "--render s.mq --cycles 1",
        "--render s.mq --cycles 1 --rate 48000 --wav o.wav --onsets",
        # services.md 40: no --wav
        "--render s.mq --cycles 2 --rate 48000",
    ]
    for a in bad_r:
        expect_int(sh(BIN + " " + a + " 2>" + err), 2, "usage exit 2: " + a)
        expect_eq(text(err), R, "render usage line: " + a)
    var bad_b: List[String] = [
        "--bench s.mq --seconds 0 --frames 64 --rate 48000", "--bench s.mq --seconds 601 --frames 64 --rate 48000",
        "--bench s.mq --seconds 1 --frames 1048577 --rate 48000", "--bench s.mq --seconds 1 --frames 64",
        "--bench s.mq --seconds x --frames 64 --rate 48000",
        # terminal.md 24
        "--bench s.mq --seconds 2 --speed 2", "--bench s.mq --seconds 1 --frames 64 --rate 16777217",
    ]
    for a in bad_b:
        expect_int(sh(BIN + " " + a + " 2>" + err), 2, "usage exit 2: " + a)
        expect_eq(text(err), B, "bench usage line: " + a)
    # read and load errors
    expect_int(sh(BIN + " --render /nonexistent/s.mq --cycles 1 --rate 8000 --wav " + TMP + "/o.wav 2>" + err), 1, "read error exit 1")
    expect_eq(text(err), "maqam-live: could not read /nonexistent/s.mq: No such file or directory\n", "read error text")
    put(TMP + "/dup.mq", "MAQAM_SESSION_V3\nP|0|1|d bayati 4444\nP|0|1|d rast 332\n")
    expect_int(sh(BIN + " --render " + TMP + "/dup.mq --cycles 1 --rate 8000 --wav " + TMP + "/o.wav 2>" + err), 1, "load error exit 1")
    expect_eq(text(err), "maqam-live: could not load " + TMP + "/dup.mq: line 3: duplicate id 0\n", "load error text")
    # terminal.md 28: as typed, at 48 kHz, and no WAV written
    _ = sh("rm -f " + TMP + "/s.mq " + TMP + "/o28.wav")
    put(TMP + "/s.mq", "MAQAM_SESSION_V3\nP|0|1|d bayati 4444\nP|0|1|d rast 332\n")
    expect_int(sh("cd " + TMP + " && ../../maqam-live --render s.mq --cycles 1 --rate 48000 --wav o28.wav 2>err28.txt"), 1, "28 exit 1")
    expect_eq(text(TMP + "/err28.txt"), "maqam-live: could not load s.mq: line 3: duplicate id 0\n", "28 text")
    expect_int(sh("test ! -e " + TMP + "/o28.wav"), 0, "28 no WAV written")
    _ = sh("rm -f " + TMP + "/s.mq")
    expect_int(sh("cd " + TMP + " && ../../maqam-live --render s.mq --cycles 1 --rate 48000 --wav o28.wav 2>err28.txt"), 1, "28 missing exit 1")
    expect_eq(text(TMP + "/err28.txt"), "maqam-live: could not read s.mq: No such file or directory\n", "28 missing text")
    expect_int(sh("test ! -e " + TMP + "/o28.wav"), 0, "28 missing: no WAV written")
    put(TMP + "/one.mq", "MAQAM_SESSION_V3\nP|0|1|d bayati 4444\n")
    expect_int(sh(BIN + " --render " + TMP + "/one.mq --cycles 1 --rate 8000 --wav /nonexistent/o.wav 2>" + err), 1, "write error exit 1")
    expect_eq(text(err), "maqam-live: could not write /nonexistent/o.wav: No such file or directory\n", "write error text")
    # --bufsize is taken out first; a bad value is reported and ignored
    expect_int(sh(BIN + " --bufsize=x --render " + TMP + "/one.mq --cycles 1 --rate 8000 --wav " + TMP + "/b.wav 2>" + err), 0, "bufsize stripped")
    expect_eq(text(err), "Failed to parse: invalid digit found in string\n", "bufsize reason")
    # the WAV header and the frame count: one phrase of 16 subdivisions at 120 bpm, 8 kHz:
    # D = 2000, a pass 32000 frames = 500 blocks
    var w = read_file_bytes(TMP + "/b.wav")
    expect_int(len(w), 58 + 4 * 32000, "WAV size")
    expect_int(u32_at(w, 4), 50 + 4 * 32000, "RIFF size")
    expect_int(u32_at(w, 16), 18, "fmt size")
    expect_int(Int(w[20]) | (Int(w[21]) << 8), 3, "IEEE float")
    expect_int(u32_at(w, 24), 8000, "rate")
    expect_int(u32_at(w, 46), 32000, "fact frames")
    expect_int(u32_at(w, 54), 4 * 32000, "data size")
    # timeline.md 45 frame counts (default.mq, 2 cycles at 8 kHz), 48 (only jumps: no frames)
    expect_int(sh(BIN + " --render ../../patches/default.mq --cycles 2 --rate 8000 --wav " + TMP + "/d.wav"), 0, "default render")
    expect_int(len(read_file_bytes(TMP + "/d.wav")), 58 + 4 * 4096128, "45 default 2 cycles: 4096128 frames")
    put(TMP + "/jumps.mq", "MAQAM_SESSION_V3\nJ|1|2|0\nJ|2|1|0\n")
    expect_int(sh(BIN + " --render " + TMP + "/jumps.mq --cycles 4 --rate 8000 --wav " + TMP + "/j.wav"), 0, "jumps render")
    expect_int(len(read_file_bytes(TMP + "/j.wav")), 58, "48 no frames")
    # 44: db.mq is capped at 600 s; 1 and 3 cycles write the same bytes
    expect_int(sh(BIN + " --render ../../patches/db.mq --cycles 1 --rate 8000 --wav " + TMP + "/db1.wav"), 0, "db render 1")
    expect_int(sh(BIN + " --render ../../patches/db.mq --cycles 3 --rate 8000 --wav " + TMP + "/db3.wav"), 0, "db render 3")
    var db1 = read_file_bytes(TMP + "/db1.wav")
    expect_int(len(db1), 58 + 19200000, "44 db 4800000 frames")
    expect(db1 == read_file_bytes(TMP + "/db3.wav"), "44 db 1 and 3 cycles identical")
    # services.md 42: exact 48 kHz frame counts, and the same render twice gives identical files
    put(TMP + "/rast.mq", "MAQAM_SESSION_V3\nP|0|1|d rast 4444\n")
    expect_int(sh(BIN + " --render " + TMP + "/rast.mq --cycles 2 --rate 48000 --wav " + TMP + "/r1.wav"), 0, "42 render")
    expect_int(sh(BIN + " --render " + TMP + "/rast.mq --cycles 2 --rate 48000 --wav " + TMP + "/r2.wav"), 0, "42 render again")
    var r1 = read_file_bytes(TMP + "/r1.wav")
    expect_int(len(r1), 58 + 1536000, "42 384 000 frames")
    expect_int(u32_at(r1, 54), 1536000, "42 data size 1 536 000")
    expect(r1 == read_file_bytes(TMP + "/r2.wav"), "42 identical renders")
    expect_int(sh(BIN + " --render ../../patches/db.mq --cycles 1 --rate 48000 --wav " + TMP + "/db48.wav"), 0, "42 db render 48 kHz")
    expect_int(file_size(TMP + "/db48.wav"), 58 + 4 * 28800000, "42 db 28 800 000 frames (600 s)")
    _ = sh("rm -f " + TMP + "/db48.wav " + TMP + "/db1.wav " + TMP + "/db3.wav")
    # timeline.md 45 at 48 kHz: one cycle of default.mq writes 192 002 blocks, 12 288 128 frames
    expect_int(sh(BIN + " --render ../../patches/default.mq --cycles 1 --rate 48000 --wav " + TMP + "/d48.wav"), 0, "45 default render 48 kHz")
    expect_int(file_size(TMP + "/d48.wav"), 58 + 4 * 12288128, "45 default 1 cycle at 48 kHz: 12 288 128 frames")
    _ = sh("rm -f " + TMP + "/d48.wav")
    # timeline.md 46: --cycles 2 --rate 48000 gives F = 480002 and writes 7501 blocks, 480 064 frames
    put(TMP + "/t46.mq", "MAQAM_SESSION_V3\nB|0|120\nP|1|2|d bayati 22\nJ|2|1|2\nP|4|1|g hijaz 22\nT|3|stop\n")
    expect_int(sh(BIN + " --render " + TMP + "/t46.mq --cycles 2 --rate 48000 --wav " + TMP + "/t46.wav"), 0, "46 render")
    expect_int(file_size(TMP + "/t46.wav"), 58 + 4 * 480064, "46 480 064 frames")
    # synthesis.md 36: the onset record of the first frame
    expect_int(sh(BIN + " --render " + TMP + "/one.mq --cycles 1 --rate 8000 --wav " + TMP + "/o.wav --onsets " + TMP + "/o.jsonl"), 0, "onsets render")
    var lines = text(TMP + "/o.jsonl").split("\n")
    var want: List[String] = [
        "{\"frame\":\"0\",\"voice\":\"kanun\",\"bus\":\"dry\",\"freq_hz\":\"293.664800\"}",
        "{\"frame\":\"0\",\"voice\":\"kanun\",\"bus\":\"dry\",\"freq_hz\":\"146.832400\"}",
        "{\"frame\":\"0\",\"voice\":\"bass\",\"bus\":\"dry\",\"freq_hz\":\"293.664800\"}",
        "{\"frame\":\"0\",\"voice\":\"bass\",\"bus\":\"dry\",\"freq_hz\":\"146.832400\"}",
        "{\"frame\":\"0\",\"voice\":\"bass\",\"bus\":\"dry\",\"freq_hz\":\"73.416200\"}",
        "{\"frame\":\"0\",\"voice\":\"bass\",\"bus\":\"dry\",\"freq_hz\":\"36.708100\"}",
        "{\"frame\":\"0\",\"voice\":\"bass\",\"bus\":\"dry\",\"freq_hz\":\"18.354050\"}",
        "{\"frame\":\"0\",\"voice\":\"bass\",\"bus\":\"dry\",\"freq_hz\":\"9.177025\"}",
        "{\"frame\":\"0\",\"voice\":\"crash\",\"bus\":\"dry\",\"freq_hz\":\"400.000000\"}",
        "{\"frame\":\"0\",\"voice\":\"kick\",\"bus\":\"dry\",\"freq_hz\":\"40.000000\"}",
        "{\"frame\":\"0\",\"voice\":\"kanun\",\"bus\":\"dry\",\"freq_hz\":\"293.664800\"}",
    ]
    for i in range(len(want)):
        expect_eq(String(lines[i]), want[i], "36 onset line " + String(i))
    # terminal.md 29: d rast 22 at 48 kHz: 48 000 frames, 26 onset lines (14 at 0, 3 at 12000, 5 at
    # 24000, 4 at 36000), every bus dry, snares at 0 Hz
    put(TMP + "/r22.mq", "MAQAM_SESSION_V3\nP|0|1|d rast 22\n")
    expect_int(sh(BIN + " --render " + TMP + "/r22.mq --cycles 1 --rate 48000 --wav " + TMP + "/r22.wav --onsets " + TMP + "/r22.jsonl"), 0, "29 render")
    expect_int(len(read_file_bytes(TMP + "/r22.wav")), 58 + 4 * 48000, "29 48 000 frames")
    var ol = text(TMP + "/r22.jsonl").split("\n")
    expect_int(len(ol), 27, "29 26 lines")
    var at = List[Int](length=4, fill=0)
    for i in range(26):
        var l = String(ol[i])
        expect(l.find("\"bus\":\"dry\"") > 0, "29 dry bus: " + l)
        if l.startswith("{\"frame\":\"0\","):
            at[0] += 1
        elif l.startswith("{\"frame\":\"12000\","):
            at[1] += 1
        elif l.startswith("{\"frame\":\"24000\","):
            at[2] += 1
        elif l.startswith("{\"frame\":\"36000\","):
            at[3] += 1
        else:
            raise Error("FAILED: 29 unexpected frame: " + l)
        if l.find("\"voice\":\"snare\"") > 0:
            expect(l.endswith("\"freq_hz\":\"0.000000\"}"), "29 a snare line at 0 Hz: " + l)
    expect(at[0] == 14 and at[1] == 3 and at[2] == 5 and at[3] == 4, "29 counts 14/3/5/4: " + String(at[0]) + "/" + String(at[1]) + "/" + String(at[2]) + "/" + String(at[3]))
    expect_eq(String(ol[0]), "{\"frame\":\"0\",\"voice\":\"kanun\",\"bus\":\"dry\",\"freq_hz\":\"293.664800\"}", "29 first line")
    expect(String(ol[22]).find("\"voice\":\"kick\"") > 0, "29 the LoopWarning kick first at 36000: " + String(ol[22]))
    expect(String(ol[23]).find("\"voice\":\"snare\"") > 0 and String(ol[14]).find("\"voice\":\"snare\"") > 0, "29 the snare events start with the snare voice")
    put(TMP + "/vk.mq", "MAQAM_SESSION_V3\nV|0|vcf kanun 800\nP|1|1|d bayati 4444\n")
    expect_int(sh(BIN + " --render " + TMP + "/vk.mq --cycles 1 --rate 8000 --wav " + TMP + "/vk.wav --onsets " + TMP + "/vk.jsonl"), 0, "vcf kanun render")
    var vl = text(TMP + "/vk.jsonl").split("\n")
    expect_eq(String(vl[0]), "{\"frame\":\"1\",\"voice\":\"kanun\",\"bus\":\"kanun\",\"freq_hz\":\"293.664800\"}", "36 kanun bus with vcf kanun")
    expect_eq(String(vl[2]), "{\"frame\":\"1\",\"voice\":\"bass\",\"bus\":\"dry\",\"freq_hz\":\"293.664800\"}", "36 bass stays dry")
    # synthesis.md 35: determinism, and blocks of 64 vs 4096
    expect_int(sh(BIN + " --render " + TMP + "/one.mq --cycles 1 --rate 8000 --wav " + TMP + "/o2.wav --onsets " + TMP + "/o2.jsonl"), 0, "second render")
    expect(read_file_bytes(TMP + "/o.wav") == read_file_bytes(TMP + "/o2.wav"), "35 identical WAV")
    expect(read_file_bytes(TMP + "/o.jsonl") == read_file_bytes(TMP + "/o2.jsonl"), "35 identical onsets")
    var data = read_file_bytes("../../patches/default.mq")
    var lr = load_session_text(data, 120.0, 1.25, VcfBank(), FxSettings(), STARTUP_BASE)
    var e1 = Engine(48000.0, 4096)
    var e2 = Engine(48000.0, 4096)
    e1.load_session(lr.rows)
    e2.load_session(lr.rows)
    var z = List[Float32](length=4096, fill=0.0)
    var a1 = List[Float32](length=4096, fill=0.0)
    var b1 = List[Float32](length=4096, fill=0.0)
    var a2 = List[Float32](length=4096, fill=0.0)
    var b2 = List[Float32](length=4096, fill=0.0)
    var s1 = List[Float32]()
    var s2 = List[Float32]()
    for _ in range(12):
        e1.process_block(z, z, 4096, a1, b1)
        for i in range(4096):
            s1.append(a1[i] + b1[i])
    for _ in range(12 * 64):
        e2.process_block(z, z, 64, a2, b2)
        for i in range(64):
            s2.append(a2[i] + b2[i])
    expect(s1 == s2, "35 blocks of 64 and 4096 give identical samples")
    # signal-chain.md C37 setup: `sym on` and `reverb on` run as typed after the session's rows;
    # the strings and the reverb are on at the first frame; with --nam the NAM status is on
    var lr37 = load_session_text(read_file_bytes(TMP + "/one.mq"), 120.0, 1.25, VcfBank(), FxSettings(), STARTUP_BASE)
    var rows37 = List[Row]()
    var e37 = bench_engine(lr37, 48000.0, 64, rows37)
    expect_int(len(rows37), len(lr37.rows) + 2, "C37 two rows follow the session's")
    expect_eq(rows37[len(rows37) - 2].src, "sym on", "C37 sym on row")
    expect_eq(rows37[len(rows37) - 1].src, "reverb", "C37 reverb on row (stored as `reverb`, commands.md)")
    expect(e37.sym.on and e37.fx.on[FX_REVERB], "C37 strings and reverb on at the first frame")
    expect(e37.has_input, "C37 the bench feeds input")
    e37.set_nam_model(NamModel.load("../../patches/bench-a2.nam"))
    expect(e37.nam_enabled and e37.nam_loaded, "C37 with --nam the NAM status is on")
    # the bench: JSON shape, period log, --nam failures
    var out = TMP + "/bench.json"
    var plog = TMP + "/p.jsonl"
    expect_int(sh(BIN + " --bench " + TMP + "/one.mq --seconds 0.1 --frames 64 --rate 48000 --period-log " + plog + " >" + out), 0, "bench exit 0")
    var j = text(out)
    expect(j.startswith("{\"frames\":64,\"rate\":48000,\"callbacks\":75,\"deadline_misses\":"), "bench JSON head: " + j)
    expect(j.find("\"callback_p50_us\":") > 0 and j.find("\"release_late_max_us\":") > 0 and j.find("\"slack_min_us\":") > 0 and j.find("\"memory_locked\":") > 0, "bench JSON members")
    expect(j.endswith("}\n"), "bench JSON ends with one newline")
    var pl = text(plog).split("\n")
    expect_int(len(pl), 3 * 75 + 1, "period log: three lines per block")
    expect(String(pl[0]).find("\"session\":\"0\",\"from\":\"Device\",\"to\":\"Audio\",\"label\":\"Pull\"}") > 0, "period log first line")
    expect_int(sh(BIN + " --bench " + TMP + "/one.mq --seconds 0.1 --frames 64 --rate 48000 --period-log /nonexistent/p.jsonl >/dev/null 2>" + err), 1, "period log write error")
    expect_eq(text(err), "maqam-live: cannot write /nonexistent/p.jsonl: No such file or directory\n", "period log error text")
    expect_int(sh(BIN + " --bench " + TMP + "/one.mq --seconds 0.1 --frames 64 --rate 48000 --nam /nonexistent/x.nam >" + out + " 2>" + err), 1, "nam read error")
    expect_eq(text(err), "maqam-live: could not read /nonexistent/x.nam: No such file or directory\n", "nam read error text")
    expect_eq(text(out), "", "nothing on stdout on a nam failure")
    expect_int(sh(BIN + " --bench " + TMP + "/one.mq --seconds 0.1 --frames 64 --rate 48000 --nam " + TMP + "/one.mq 2>" + err), 1, "nam load error")
    expect(text(err).startswith("maqam-live: could not load " + TMP + "/one.mq: failed to parse .nam JSON: "), "nam load error text: " + text(err))
    expect_int(sh(BIN + " --bench " + TMP + "/one.mq --seconds 0.1 --frames 64 --rate 48000 --nam ../../patches/bench-a2.nam >" + out), 0, "bench with the bench capture")
    # the event log of the session load (eventlog.md 4, Session branch; timeline.md 42's count)
    _ = sh("rm -f " + TMP + "/ev.jsonl " + TMP + "/ev2.jsonl")
    expect_int(sh(BIN + " --render ../../patches/default.mq --cycles 1 --rate 8000 --wav " + TMP + "/x.wav 2>/dev/null; test ! -e " + TMP + "/ev.jsonl"), 0, "event log unset: no file")
    expect_int(sh("MAQAM_EVENT_LOG=" + TMP + "/ev.jsonl " + BIN + " --render " + TMP + "/one.mq --cycles 1 --rate 8000 --wav " + TMP + "/x.wav"), 0, "render with the event log")
    var ev = text(TMP + "/ev.jsonl").split("\n")
    expect_int(len(ev), 3 + 17 + 1 + 1, "event log lines: Session, ReadOrWrite, Done, 17 Resync, Loaded")
    expect(String(ev[0]).find("\"session\":\"1\",\"from\":\"Performer\",\"to\":\"App\",\"label\":\"Session\"}") > 0, "event log Session line")
    expect(String(ev[3]).find("\"session\":\"1.1\",\"from\":\"App\",\"to\":\"Audio\",\"label\":\"Resync\"}") > 0, "event log first Resync")
    expect(String(ev[20]).find("\"label\":\"Loaded\",\"cause\":\"") > 0, "event log Loaded with its cause")
    expect_int(sh("MAQAM_EVENT_LOG=" + TMP + "/ev2.jsonl " + BIN + " --render " + TMP + "/dup.mq --cycles 1 --rate 8000 --wav " + TMP + "/x.wav 2>/dev/null"), 1, "failed load with the event log")
    var ev2 = text(TMP + "/ev2.jsonl").split("\n")
    expect(len(ev2) == 5 and String(ev2[2]).find("\"label\":\"Done\"") > 0 and String(ev2[3]).find("\"label\":\"LoadFailed\"") > 0, "event log of a failed load: Done then LoadFailed")
    print("test_hooks: all expectations met")
