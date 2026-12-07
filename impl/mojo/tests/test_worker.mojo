# The detached-worker hazard (terminal.md 2.4, services.md 1.11: workers still running at quit are
# abandoned). A detached Worker whose owner is gone must not touch freed memory: the thread holds
# its own reference to its job (worker.mojo). 1) A job detached and dropped while it runs still
# reads its own heap data correctly after the allocator has reused freed memory, and its
# destructor runs once, after it returns. 2) An App with the live services dropped while a
# recording runs: the abandoned recorder finishes (a fake `ffmpeg` on a private PATH) and the
# test process carries on. Files under build/tests/worker.

from std.memory import ArcPointer
from std.atomic import Atomic
from std.ffi import external_call, c_int
from std.os import getenv, setenv, listdir
from std.os.path import exists
from std.pathlib import cwd
from check import expect, expect_int
from num import cbuf
from fileio import write_file_text
from app import App
from app_fs import make_dirs
from http import Seam
from services_live import LiveServices
from record_mix import RecordProgress
from worker import Worker, Job

comptime ROOT = "build/tests/worker"


def sleep_ms(ms: Int):
    _ = external_call["usleep", c_int](UInt32(ms * 1000))


def sh(cmd: String):
    var c = cbuf(cmd)
    _ = external_call["system", c_int](c.unsafe_ptr())
    _ = c^


struct Seen(Movable):
    var result: Atomic[Int64]    # the job's sum, published when it returns
    var dels: Atomic[Int64]      # destructor runs

    def __init__(out self):
        self.result = Atomic[Int64](-1)
        self.dels = Atomic[Int64](0)


struct SlowJob(Job):
    var data: List[Int]
    var seen: ArcPointer[Seen]

    def __init__(out self, n: Int, seen: ArcPointer[Seen]):
        self.data = List[Int]()
        for i in range(n):
            self.data.append(i)
        self.seen = seen

    def __del__(deinit self):
        _ = self.seen[].dels.fetch_add(1)

    def run(mut self):
        sleep_ms(150)
        var s = 0
        for v in self.data:
            s += v
        _ = self.seen[].result.store(Int64(s))


def test_detach() raises:
    var seen = ArcPointer(Seen())
    var w = Worker[SlowJob](SlowJob(10000, seen))
    expect(w.start(), "the thread starts")
    w.detach()
    _ = w^
    # reuse the freed memory while the job sleeps
    var junk = List[List[Int]]()
    for _ in range(64):
        junk.append(List[Int](length=10000, fill=-7))
    expect_int(Int(seen[].dels.load()), 0, "the running job is not destroyed with its Worker")
    var n = 0
    while seen[].dels.load() == 0 and n < 400:
        sleep_ms(5)
        n += 1
    expect_int(Int(seen[].result.load()), 49995000, "the detached job read its own data")
    expect_int(Int(seen[].dels.load()), 1, "the job is destroyed once, after it returns")
    _ = junk^
    # a joined worker still destroys its job with the Worker
    var seen2 = ArcPointer(Seen())
    var w2 = Worker[SlowJob](SlowJob(10, seen2))
    _ = w2.start()
    w2.join()
    expect_int(Int(seen2[].result.load()), 45, "joined job")
    expect_int(Int(seen2[].dels.load()), 0, "joined: the Worker still owns the job")
    _ = w2^
    expect_int(Int(seen2[].dels.load()), 1, "joined: destroyed with the Worker")


comptime FAKE = """#!/bin/sh
if [ "$1" = "-version" ]; then exit 0; fi
sleep 0.3
for last; do :; done
: > "$last"
: > "$FAKE_MARK"
exit 0
"""


def test_abandoned_recording() raises:
    var root = String(cwd()) + "/" + ROOT + "/rec"
    sh("rm -rf '" + root + "'")
    for d in [root, root + "/bin", root + "/tmp", root + "/work"]:
        make_dirs(d)
    write_file_text(root + "/bin/ffmpeg", FAKE)
    _ = external_call["chmod", c_int](cbuf(root + "/bin/ffmpeg").unsafe_ptr(), c_int(0o755))
    var old_path = getenv("PATH")
    _ = setenv("PATH", root + "/bin:" + old_path, True)
    _ = setenv("TMPDIR", root + "/tmp", True)
    _ = setenv("FAKE_MARK", root + "/ffmpeg-ran", True)
    var here = cbuf(root + "/work")
    _ = external_call["chdir", c_int](here.unsafe_ptr())
    var progress: ArcPointer[RecordProgress]
    if True:
        var a = App[LiveServices]()
        a.globals_path = root + "/globals.ml"
        a.nam_cache_dir = root + "/nam"
        a.svc.seam = Seam.offline()
        _ = a.execute_line("d rast 4")
        _ = a.execute_line("m")
        expect(a.message.startswith("◉ rendering 1×"), "the recording starts: " + a.message)
        expect(a.svc.busy(), "the recorder runs")
        progress = a.svc.rec_progress
        _ = a^   # the services detach the running recorder (as at quit)
    var junk = List[List[Int]]()
    for _ in range(64):
        junk.append(List[Int](length=20000, fill=-7))
    var n = 0
    while not exists(root + "/ffmpeg-ran") and n < 6000:
        sleep_ms(5)
        n += 1
    expect(exists(root + "/ffmpeg-ran"), "the abandoned recorder reached ffmpeg")
    expect(progress[].total.load() > 0 and progress[].done.load() == progress[].total.load(), "its mix finished")
    # it renames the staged file and cleans up after ffmpeg; give it time, then look
    n = 0
    var mp4 = 0
    while n < 400:
        mp4 = 0
        for name in listdir("."):
            if name.startswith("maqam-") and name.endswith(".mp4"):
                mp4 += 1
        if mp4 > 0:
            break
        sleep_ms(5)
        n += 1
    expect_int(mp4, 1, "the abandoned recorder finished its file")
    _ = junk^
    _ = setenv("PATH", old_path, True)


def main() raises:
    test_detach()
    test_abandoned_recording()
    print("test_worker: ok")
