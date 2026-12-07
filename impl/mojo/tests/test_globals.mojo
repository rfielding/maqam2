# timeline.md 9 conformance tests 37, 38 and 40 (the globals file: written first, read at startup,
# MAQAM_GLOBALS_PATH). Every file is under build/tests/globals.

from std.os import setenv, unsetenv
from check import expect, expect_eq, expect_int
from num import fixed
from fileio import read_file_bytes, write_file_text
from tuning import Pitch, pitch_hz
from app import App
from app_fs import make_dirs, remove_file

comptime DIR = "build/tests/globals"


def text(path: String) raises -> String:
    return String(from_utf8=Span(read_file_bytes(path)))


def main() raises:
    make_dirs(DIR)
    var gp = String(DIR) + "/g.ml"
    remove_file(gp)
    _ = unsetenv("MAQAM_EVENT_LOG")

    # 37: the file's exact text
    var a = App()
    a.globals_path = gp
    for l in ["vol 0.5", "vol kanun 1.5", "vol mic 1", "dry 25%", "tuneto c+5"]:
        _ = a.execute_line(l)
    expect_eq(text(gp), "vol 0.5\nvol kanun 1.5\ndry 25\ntuneto c+5\n", "37 four lines")
    for l in ["tuneto d", "dry 0", "vol 1", "vol kanun 1"]:
        _ = a.execute_line(l)
    expect_eq(text(gp), "vol 1\ntuneto d\n", "37 two lines")
    write_file_text(gp, "bpm 120\n")
    var b = App()
    b.globals_path = gp
    b.startup()
    expect_eq(b.message, "✗ " + gp + " line 1: globals only support vol, dry, and tuneto", "37 startup message")

    # startup applies the file and sends SetVol, the buses not at 1, SetDry
    write_file_text(gp, "# live\n\nvol 0.5\nvol kanun 1.5\ndry 25\ntuneto a\n")
    var c = App()
    c.globals_path = gp
    c.startup()
    var sent = c.take_audio()
    expect_int(len(sent), 3, "startup audio count")
    expect_eq(sent[0].name() + " " + sent[1].name() + " " + sent[2].name(), "SetVol SetBusVol SetDry", "startup audio")
    expect(c.vol == 0.5 and c.bus_vol[3] == 1.5 and c.dry == 25.0, "startup values")
    expect_eq(fixed(pitch_hz(c.base, Pitch(100, 0, 4)), 4), "293.3333", "startup tuneto")
    write_file_text(gp, "vol 0.5\nvol 7\ntuneto a\n")
    var e = App()
    e.globals_path = gp
    e.startup()
    expect_eq(e.message, "✗ " + gp + " line 2: vol 7 out of range 0–2", "first error stops")
    expect(e.vol == 0.5, "earlier lines stay applied")
    expect_eq(fixed(e.base, 4), "293.6648", "later lines not applied")

    # 38: MAQAM_GLOBALS_PATH, and the default path
    write_file_text(gp, "tuneto a\n")
    _ = setenv("MAQAM_GLOBALS_PATH", gp, True)
    var f = App()
    f.startup()
    expect_eq(f.globals_path, gp, "38 env path")
    expect_eq(fixed(pitch_hz(f.base, Pitch(100, 0, 4)), 4), "293.3333", "38 hz(d4)")
    _ = unsetenv("MAQAM_GLOBALS_PATH")
    var h = App()
    expect_eq(h.globals_path, ".globals.ml", "38 default path")
    remove_file(gp)
    var m = App()
    m.globals_path = gp
    m.startup()
    expect_eq(m.message, "? for help", "38 missing file is not an error")

    # 40: written first
    var w = App()
    w.globals_path = String("/nonexistent-dir/g.ml")
    var o = w.execute_line("vol 0.5")
    expect_eq(w.message, "✗ could not write /nonexistent-dir/g.ml; check directory permissions, then try the command again: No such file or directory", "40 message")
    expect(w.vol == 1.0, "40 vol")
    expect_int(len(o.audio), 0, "40 audio")
    expect_eq(o.results[0].label, "Rejected", "40 label")
    for l in ["tuneto a", "dry 25", "vol kanun 1.5"]:
        o = w.execute_line(l)
        expect_int(len(o.audio), 0, "40 audio " + l)
    expect(w.dry == 0.0 and w.bus_vol[3] == 1.0, "40 values")
    expect_eq(fixed(pitch_hz(w.base, Pitch(100, 0, 4)), 4), "293.6648", "40 hz(d4)")

    print("test_globals: all expectations met")
