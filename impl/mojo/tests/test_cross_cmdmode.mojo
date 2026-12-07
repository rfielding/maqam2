# Command mode with the live services and a callback test double instead of an audio device:
# services.md 8 test 48 (a recording through command mode, with a fake `ffmpeg` on a private PATH,
# and without one), eventlog.md 1 (no MAQAM_EVENT_LOG: no file) and 2 (the interactions of
# `d bayati 44 -- bpm 999 -- q`), 5 (every `session` field a decimal string, or two joined by `.`
# for messages to Audio). Files under build/tests/xcmd.

from std.os import setenv, unsetenv, getenv, listdir
from std.os.path import exists
from std.pathlib import cwd
from std.ffi import external_call, c_int
from check import expect, expect_eq, expect_int
from num import cbuf, join, substr, nbytes
from fileio import write_file_text
from app import App
from app_fs import make_dirs
from timeline import AudioCmd
from audio import AudioStatus
from live_app import LiveLoop, AudioSink, idle_status
from http import Seam
from services_live import LiveServices

comptime ROOT = "build/tests/xcmd"


struct Callback(AudioSink):
    var n: Int

    def __init__(out self):
        self.n = 0

    def send(mut self, cmd: AudioCmd) -> Bool:
        self.n += 1
        return True

    def poll(mut self) -> AudioStatus:
        return idle_status()

    def models_in_flight(self) -> Int:
        return 0

    def is_open(self) -> Bool:
        return True

    def stop(mut self):
        pass


def sh(cmd: String):
    var c = cbuf(cmd)
    _ = external_call["system", c_int](c.unsafe_ptr())
    _ = c^


def chdir(p: String):
    var c = cbuf(p)
    _ = external_call["chdir", c_int](c.unsafe_ptr())
    _ = c^


def field(line: String, name: String) -> String:
    var key = "\"" + name + "\":\""
    var i = line.find(key)
    if i < 0:
        return String()
    var s = i + key.byte_length()
    var e = line.find("\"", s)
    return substr(line, s, e)


def loop(root: String) -> LiveLoop[LiveServices, Callback]:
    var a = App[LiveServices]()
    a.globals_path = root + "/globals.ml"
    a.nam_cache_dir = root + "/nam"
    a.svc.seam = Seam.offline()
    return LiveLoop[LiveServices, Callback](a^, Callback())


comptime FAKE = """#!/bin/sh
if [ "$1" = "-version" ]; then exit 0; fi
for last; do :; done
: > "$last"
exit 0
"""


def decimal(s: String) -> Bool:
    if nbytes(s) == 0:
        return False
    for b in s.as_bytes():
        if b < 48 or b > 57:
            return False
    return True


def main() raises:
    var root = String(cwd()) + "/" + ROOT
    sh("rm -rf '" + root + "'")
    for d in [root, root + "/bin", root + "/empty", root + "/tmp", root + "/work"]:
        make_dirs(d)
    write_file_text(root + "/bin/ffmpeg", FAKE)
    _ = external_call["chmod", c_int](cbuf(root + "/bin/ffmpeg").unsafe_ptr(), c_int(0o755))
    var old_path = getenv("PATH")
    _ = setenv("TMPDIR", root + "/tmp", True)
    _ = unsetenv("MAQAM_EVENT_LOG")
    chdir(root + "/work")

    # 48 with ffmpeg
    _ = setenv("PATH", root + "/bin:" + old_path, True)
    var lp = loop(root)
    lp.app.startup()
    var err = List[String]()
    var out = String()
    var has = False
    var cmds: List[String] = ["d rast 4", "m"]
    lp.command_mode(cmds, False, err, out, has)
    expect(len(err) >= 3, "48 stderr lines")
    expect_eq(err[0], "> d rast 4", "48 echo 1")
    var i_m = -1
    for i in range(len(err)):
        if err[i] == "> m":
            i_m = i
    expect(i_m > 0 and i_m + 1 < len(err), "48 echo m")
    expect_eq(err[i_m + 1], "◉ rendering 1×…", "48 rendering line")
    expect(has, "48 stdout line")
    expect(out.startswith("./maqam-") and out.endswith(".mp4"), "48 stdout is the path: " + out)
    expect(exists(out), "48 the recording exists")
    # eventlog 1: MAQAM_EVENT_LOG unset, no file created (only the recording)
    for n in listdir("."):
        expect(n.endswith(".mp4"), "eventlog 1 no other file: " + n)
    sh("rm -f ./maqam-*.mp4")

    # 48 without ffmpeg
    _ = setenv("PATH", root + "/empty", True)
    var lp2 = loop(root)
    lp2.app.startup()
    var err2 = List[String]()
    var out2 = String()
    var has2 = False
    lp2.command_mode(cmds, False, err2, out2, has2)
    expect(has2, "48 stdout without ffmpeg")
    expect_eq(out2, "✗ video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again", "48 no ffmpeg")
    _ = setenv("PATH", old_path, True)

    # eventlog 2 and 5
    var lp3 = loop(root)
    lp3.app.log.keep = True
    lp3.app.startup()
    var err3 = List[String]()
    var out3 = String()
    var has3 = False
    var c3: List[String] = ["d bayati 44", "bpm 999", "q"]
    lp3.command_mode(c3, False, err3, out3, has3)
    var got = List[String]()
    for l in lp3.app.log.lines:
        var s = field(l, "session")
        got.append(s + " " + field(l, "label"))
        var dot = s.find(".")
        if dot >= 0:
            expect(decimal(substr(s, 0, dot)) and decimal(substr(s, dot + 1, nbytes(s))), "eventlog 5 session: " + s)
            expect(field(l, "to") == "Audio", "eventlog 5 dotted only for Audio: " + l)
        else:
            expect(decimal(s), "eventlog 5 session: " + s)
    expect_eq(join(got, ", "), "1 Command, 1.1 Phrase, 1 Shown, 2 Command, 2 Rejected, 3 Quit, 3.1 Stop", "eventlog 2")
    var first = lp3.app.log.lines[0]
    expect(first.find("\"fields\":{\"line\":\"d bayati 44\"}") >= 0, "eventlog 2 Command line field")
    expect(lp3.app.log.lines[1].find("\"fields\":{\"kind\":\"AddPhrase\",\"entry_id\":\"0\"}") >= 0, "eventlog 2 Phrase fields")

    chdir(root + "/../../../..")
    _ = unsetenv("TMPDIR")
    sh("rm -rf '" + root + "'")
    print("test_cross_cmdmode: ok")
