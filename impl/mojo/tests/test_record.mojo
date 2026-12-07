# services.md 8 recording tests (section 1): 32 parse, 33 preconditions, 34 no ffmpeg, 35 lengths
# and the WAV header, 36 argv and the success path, 37 two failed attempts, 38 ring geometry and
# the rotation expression, 39 the ASS time format and header. 34, 36 and 37 run a fake `ffmpeg`
# (and `nice`) shell script on a private PATH; nothing reaches the network.

from check import expect, expect_eq, expect_int
from num import nbytes
from settings import VcfBank, FxSettings
from tuning import STARTUP_BASE
from timeline import Row, load_session_text
from record_expand import record_cycles, record_precheck, build_sequence
from record_mix import RecordProgress, render_mix, normalize16, wav16_stereo
from record_graph import build_geometry, rotation_expr, highlight_chain
from std.memory import ArcPointer
from std.ffi import external_call, c_int
from std.os import getenv, setenv, listdir, mkdir as os_mkdir, remove as os_remove
from std.os.path import exists, isdir
from std.pathlib import cwd
from num import cbuf
from fileio import write_file_text, read_file_bytes
from hud_ass import fmt, header_text, build_ass
from ffmpeg import ffmpeg_check, ffmpeg_argv
from record import RecordJob, tmp_base
from worker import Worker


def load_text(t: String) raises -> List[Row]:
    var data = List[UInt8]()
    for b in ("MAQAM_SESSION_V3\n" + t).as_bytes():
        data.append(b)
    var r = load_session_text(data, 120.0, 1.25, VcfBank(), FxSettings(), STARTUP_BASE)
    if not r.ok:
        raise Error("load failed: " + r.err)
    return r.rows.copy()


def u32(d: List[UInt8], at: Int) -> Int:
    return Int(d[at]) | (Int(d[at + 1]) << 8) | (Int(d[at + 2]) << 16) | (Int(d[at + 3]) << 24)


def u16(d: List[UInt8], at: Int) -> Int:
    return Int(d[at]) | (Int(d[at + 1]) << 8)


def tag(d: List[UInt8], at: Int) -> String:
    var s = String()
    for i in range(4):
        s += chr(Int(d[at + i]))
    return s^


def test_32() raises:
    var is_rec = False
    expect_int(record_cycles("m", is_rec), 1, "32 m")
    expect(is_rec, "32 m is record")
    expect_int(record_cycles("m3", is_rec), 3, "32 m3")
    expect_int(record_cycles("M 4", is_rec), 4, "32 M 4")
    expect_int(record_cycles("m0", is_rec), 1, "32 m0")
    expect_int(record_cycles("mx", is_rec), 1, "32 mx")
    expect_int(record_cycles("mute", is_rec), 1, "32 mute")
    expect(is_rec, "32 mute is record")
    _ = record_cycles("major", is_rec)
    expect(not is_rec, "32 major is not record")


def test_33() raises:
    expect_eq(record_precheck(List[Row](), 1, False), "✗ nothing to record; add a phrase first, then run m again", "33 empty")
    var rows = load_text("B|0|90\n")
    expect_eq(record_precheck(rows, 1, False), "✗ no musical phrases to render; add a non-control phrase first, then run m again", "33 bpm only")


def test_35() raises:
    var rows = load_text("P|0|1|d bayati 4444\n")
    expect_eq(record_precheck(rows, 1, False), "", "35 precheck")
    var seq = build_sequence(rows, 1)
    expect_int(len(seq.entries), 1, "35 entries")
    expect(seq.entries[0].sub == 11025.0, "35 sub")
    expect_int(seq.entries[0].bars, 176400, "35 bs")
    expect_int(seq.tail_frames, 99225, "35 tail")
    expect_int(seq.total_frames(), 275625, "35 total")
    var prog = ArcPointer(RecordProgress())
    var m = render_mix(rows, seq, prog)
    expect_int(len(m.out_l), 275625, "35 rendered frames")
    var pcm = normalize16(m.out_l, m.out_r)
    var wav = wav16_stereo(pcm)
    expect_int(len(wav), 44 + 1102500, "35 wav size")
    expect_eq(tag(wav, 0), "RIFF", "35 RIFF")
    expect_int(u32(wav, 4), 1102536, "35 riff size")
    expect_eq(tag(wav, 8), "WAVE", "35 WAVE")
    expect_eq(tag(wav, 12), "fmt ", "35 fmt")
    expect_int(u32(wav, 16), 16, "35 fmt size")
    expect_int(u16(wav, 20), 1, "35 pcm")
    expect_int(u16(wav, 22), 2, "35 channels")
    expect_int(u32(wav, 24), 44100, "35 rate")
    expect_int(u32(wav, 28), 176400, "35 byte rate")
    expect_int(u16(wav, 32), 4, "35 align")
    expect_int(u16(wav, 34), 16, "35 bits")
    expect_eq(tag(wav, 36), "data", "35 data")
    expect_int(u32(wav, 40), 1102500, "35 data size")
    var peak = 0
    for s in pcm:
        peak = max(peak, abs(Int(s)))
    expect(peak > 20000 and peak <= 29491, "35 normalized peak " + String(peak))
    var seq2 = build_sequence(rows, 2)
    expect_int(len(seq2.entries), 2, "35 m2 entries")
    expect_int(seq2.total_frames(), 352800 + 99225, "35 m2 total")
    var long_rows = load_text("B|0|20\nP|1|20|d rast 4444\n")
    var msg = record_precheck(long_rows, 40, False)
    expect(msg.startswith("✗ recording too long: "), "35 too long: " + msg)


def test_38() raises:
    var rows = load_text("P|0|1|d rast 22\n")
    var g = build_geometry(rows)
    expect_int(len(g.ticks), 4, "38 ticks")
    expect(g.ticks[0].kick and not g.ticks[1].kick and g.ticks[2].kick, "38 kicks")
    var hl = highlight_chain(rows, build_sequence(rows, 1), g)
    expect(hl.find("drawbox=x=788:y=206:w=6:h=6:") >= 0, "38 tick 0 outer")
    expect(hl.find("drawbox=x=790:y=208:w=3:h=3:") >= 0, "38 tick 0 inner")
    expect(hl.find("drawbox=x=789:y=509:w=4:h=4:") >= 0, "38 tick 1 outer")
    var rho = rotation_expr(rows, build_sequence(rows, 1), g)
    expect_eq(rho, "((0.785398*between(t,0.000000,0.249900)+2.356194*between(t,0.250000,0.499900))+(3.926991*between(t,0.500000,0.749900)+5.497787*between(t,0.750000,0.999900)))", "38 rho")


def test_39() raises:
    expect_eq(fmt(3725.456), "1:02:05.45", "39 fmt")
    expect_eq(header_text(120.0, 1.25, 1, 1), "   bpm:120  sus:1.2s", "39 header text")
    var rows = load_text("P|0|1|d bayati 4444\n")
    var seq = build_sequence(rows, 1)
    var ass = build_ass(rows, seq, build_geometry(rows))
    expect(ass.startswith("[Script Info]\nScriptType: v4.00+\n"), "39 ass header")
    expect(ass.find("\nDialogue: 2,0:00:00.00,0:00:04.00,Line,,0,0,0,,{\\1c&H00A0FF70&}   bpm:120  sus:1.2s\n") >= 0, "39 first header line")
    expect(ass.find("Dialogue: 2,0:00:00.00,0:00:04.00,URL,,0,0,0,,https://github.com/rfielding/maqam\n") >= 0, "39 url line")
    # the closing stop line: bars end at 4 s, the tail at 6.25 s
    expect(ass.find("Dialogue: 2,0:00:04.00,0:00:06.25,Line,,0,0,30,,") >= 0, "39 closing line")


def test_tmp_base() raises:
    expect_eq(tmp_base("/var/tmp/"), "/var/tmp", "1.6 TMPDIR trailing slash")
    expect_eq(tmp_base("/"), "/tmp", "1.6 TMPDIR root")
    expect_eq(tmp_base(""), "/tmp", "1.6 TMPDIR empty")
    expect_eq(tmp_base("rel/x"), "/tmp", "1.6 TMPDIR relative")
    expect_eq(tmp_base("/a b"), "/tmp", "1.6 TMPDIR bad char")


def test_36_argv() raises:
    var D = String("/tmp/maqam-live-0123456789abcdef")
    var a = ffmpeg_argv(D, 1764201600, "-filter_complex_script", D + "/maqam-filter.txt")
    var s = String()
    for i in range(len(a)):
        if i > 0:
            s += " "
        s += a[i]
    expect_eq(s, "nice -n 10 ffmpeg -y -i /tmp/maqam-live-0123456789abcdef/maqam-live.wav -loop 1 -framerate 30 -i /tmp/maqam-live-0123456789abcdef/maqam-carpet.ppm -loop 1 -framerate 30 -i /tmp/maqam-live-0123456789abcdef/maqam-gosper.ppm -loop 1 -framerate 30 -i /tmp/maqam-live-0123456789abcdef/maqam-jumps.ppm -filter_complex_script /tmp/maqam-live-0123456789abcdef/maqam-filter.txt -map [v] -map 0:a -c:v libx264 -preset veryfast -threads 1 -crf 18 -pix_fmt yuv420p -movflags +faststart -c:a aac -b:a 320k -r 30 -shortest ./.maqam-1764201600.partial.mp4", "36 argv")


def chdir(p: String):
    var c = cbuf(p)
    _ = external_call["chdir", c_int](c.unsafe_ptr())
    _ = c^


def mp4s_here() raises -> Int:
    var n = 0
    for name in listdir("."):
        if name.endswith(".mp4"):
            n += 1
    return n


comptime FAKE = """#!/bin/sh
if [ "$1" = "-version" ]; then exit 0; fi
case "$*" in
  *-filter_complex_script*) echo script >> "$FAKE_LOG" ;;
  *) echo inline >> "$FAKE_LOG" ;;
esac
if [ "$(cat "$FAKE_MODE")" = ok ]; then
  for last; do :; done
  : > "$last"
  exit 0
fi
echo "fake ffmpeg failure" >&2
exit 1
"""


def test_ffmpeg_runs() raises:
    var root = String(cwd()) + "/build/a3/rec"
    _ = external_call["system", c_int](cbuf("rm -rf '" + root + "'").unsafe_ptr())
    for d in [root, root + "/bin", root + "/empty", root + "/tmp", root + "/work"]:
        os_mkdir(d, 0o755)
    write_file_text(root + "/bin/ffmpeg", FAKE)
    _ = external_call["chmod", c_int](cbuf(root + "/bin/ffmpeg").unsafe_ptr(), c_int(0o755))
    var old_path = getenv("PATH")
    _ = setenv("FAKE_LOG", root + "/calls.log", True)
    _ = setenv("FAKE_MODE", root + "/mode", True)
    # 34
    _ = setenv("PATH", root + "/empty", True)
    expect_eq(ffmpeg_check(), "✗ video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again", "34 no ffmpeg")
    _ = setenv("PATH", root + "/bin:" + old_path, True)
    expect_eq(ffmpeg_check(), "", "34 fake ffmpeg passes the check")
    var rows = load_text("P|0|1|d rast 4\n")
    chdir(root + "/work")
    # 36 success
    write_file_text(root + "/mode", "ok")
    var w = Worker[RecordJob](RecordJob(rows.copy(), 1, root + "/tmp"))
    w.start()
    w.join()
    ref j = w.job()
    expect(j.ok, "36 success: " + j.message)
    var final = "./maqam-" + String(j.ts) + ".mp4"
    expect_eq(j.message, "saved → " + final, "36 message")
    expect_eq(j.path, final, "36 path")
    expect(exists(final), "36 mp4 exists")
    expect(not exists("./.maqam-" + String(j.ts) + ".partial.mp4"), "36 partial gone")
    expect(not exists(j.dir), "36 private dir gone")
    expect_eq(j.events[len(j.events) - 1], "RecordDone", "36 events")
    os_remove(final)
    # 37 two failed attempts
    write_file_text(root + "/mode", "fail")
    write_file_text(root + "/calls.log", "")
    var w2 = Worker[RecordJob](RecordJob(rows.copy(), 1, root + "/tmp"))
    w2.start()
    w2.join()
    ref j2 = w2.job()
    expect(not j2.ok, "37 failed")
    expect_eq(j2.message, "✗ ffmpeg failed to create MP4; read " + j2.dir + "/maqam-ffmpeg.log, fix the ffmpeg error shown there, then run m again", "37 message")
    expect(j2.dir.startswith(root + "/tmp/maqam-live-") and j2.dir.byte_length() == (root + "/tmp/maqam-live-").byte_length() + 16, "37 dir name")
    expect_int(mp4s_here(), 0, "37 no mp4 or partial")
    var left = listdir(j2.dir)
    expect_int(len(left), 1, "37 D holds one file")
    expect_eq(left[0], "maqam-ffmpeg.log", "37 D holds the log")
    var calls = String(unsafe_from_utf8=read_file_bytes(root + "/calls.log"))
    expect_eq(calls, "script\ninline\n", "37 two attempts, the second inline")
    expect_eq(j2.events[1], "EncodeFailed", "37 events")
    chdir(root + "/../../..")
    _ = setenv("PATH", old_path, True)
    _ = external_call["system", c_int](cbuf("rm -rf '" + root + "'").unsafe_ptr())


def main() raises:
    test_32()
    test_33()
    test_35()
    test_38()
    test_39()
    test_tmp_base()
    test_36_argv()
    test_ffmpeg_runs()
    print("test_record: ok")
