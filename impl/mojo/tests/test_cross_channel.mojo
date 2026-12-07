# timeline.md 49: the App-side command channel (512 slots) and its ordered pending queue, with a
# callback test double. A 4096-row load returns at once, logs 4112 Resync lines, and the double
# receives all 4112 commands in order within 10 App ticks; with the callback stopped, 1000 typed
# `bpm` commands are accepted without blocking, and once it runs again it receives their 2000
# commands in order, none lost. Files under build/tests/xchan.

from check import expect, expect_eq, expect_int
from num import join, substr
from fileio import write_file_text
from app import App
from app_fs import make_dirs
from timeline import AudioCmd, A_ADD_PHRASE, A_SET_BPM, A_SET_NAM_MODEL
from audio import AudioStatus
from live_app import LiveLoop, AudioSink, idle_status
from tui_services import UiStub

comptime ROOT = "build/tests/xchan"
comptime SLOTS = 512


struct Callback(AudioSink):
    """A 512-slot channel and a callback that, when running, takes every queued command at each
    App tick (`run_once`), recording kind and entry in arrival order."""
    var queued: Int
    var kinds: List[Int]
    var entries: List[Int]
    var floats: List[Float64]
    var running: Bool

    def __init__(out self):
        self.queued = 0
        self.kinds = List[Int]()
        self.entries = List[Int]()
        self.floats = List[Float64]()
        self.running = True

    def send(mut self, cmd: AudioCmd) -> Bool:
        if self.queued >= SLOTS:
            return False
        self.queued += 1
        self.kinds.append(cmd.kind)
        self.entries.append(cmd.entry)
        self.floats.append(cmd.f)
        return True

    def run_once(mut self):
        if self.running:
            self.queued = 0

    def poll(mut self) -> AudioStatus:
        return idle_status()

    def models_in_flight(self) -> Int:
        return 0

    def is_open(self) -> Bool:
        return True

    def stop(mut self):
        pass


def fresh_app() -> App[UiStub]:
    var a = App[UiStub]()
    a.globals_path = String(ROOT) + "/globals.ml"
    a.nam_cache_dir = String(ROOT) + "/nam"
    a.log.keep = True
    return a^


def field(line: String, name: String) -> String:
    var key = "\"" + name + "\":\""
    var i = line.find(key)
    if i < 0:
        return String()
    var s = i + key.byte_length()
    var e = line.find("\"", s)
    return substr(line, s, e)


def main() raises:
    make_dirs(ROOT)
    var body = String("MAQAM_SESSION_V3\n")
    for i in range(4096):
        body += "P|" + String(i) + "|1|d rast 4\n"
    write_file_text(String(ROOT) + "/big.mq", body)

    var lp = LiveLoop[UiStub, Callback](fresh_app(), Callback())
    _ = lp.app.execute_line("load " + String(ROOT) + "/big.mq")
    expect(lp.app.message.startswith("loaded session ← "), "49 loaded: " + lp.app.message)
    var resync = 0
    for l in lp.app.log.lines:
        if field(l, "label") == "Resync":
            resync += 1
    expect_int(resync, 4112, "49 Resync lines")
    # the order the App issued them in: the same load in a twin App
    var twin = fresh_app()
    _ = twin.execute_line("load " + String(ROOT) + "/big.mq")
    var issued = List[String]()
    for c in twin.take_audio():
        issued.append(c.name())
    expect_int(len(issued), 4112, "49 issued")
    var ticks = 0
    lp.pump()
    while len(lp.sink.kinds) < 4112 and ticks < 10:
        lp.sink.run_once()
        lp.pump()
        ticks += 1
    expect_int(len(lp.sink.kinds), 4112, "49 all commands within 10 ticks")
    var got = List[String]()
    for i in range(4112):
        var c = AudioCmd(lp.sink.kinds[i])
        got.append(c.name())
    for i in range(4112):
        if got[i] != issued[i]:
            raise Error("FAILED: 49 the callback received them in order: at " + String(i) + " got " + got[i] + ", issued " + issued[i])
    var next_entry = 0
    for i in range(4112):
        if lp.sink.kinds[i] == A_ADD_PHRASE:
            expect_int(lp.sink.entries[i], next_entry, "49 rows in file order")
            next_entry += 1
    expect_int(next_entry, 4096, "49 every row")

    # the callback stopped: 1000 typed bpm commands are accepted without blocking
    var lp2 = LiveLoop[UiStub, Callback](fresh_app(), Callback())
    lp2.sink.running = False
    for i in range(1000):
        _ = lp2.app.execute_line("bpm " + String(60 + (i % 200)))
        lp2.pump()
    expect_int(len(lp2.app.rows), 1000, "49 every bpm accepted")
    expect_int(len(lp2.sink.kinds), SLOTS, "49 the channel is full")
    lp2.sink.running = True
    var t = 0
    while len(lp2.sink.kinds) < 2000 and t < 100:
        lp2.sink.run_once()
        lp2.pump()
        t += 1
    expect_int(len(lp2.sink.kinds), 2000, "49 none lost")
    for i in range(1000):
        expect_int(lp2.sink.kinds[2 * i], A_ADD_PHRASE, "49 AddPhrase first")
        expect_int(lp2.sink.kinds[2 * i + 1], A_SET_BPM, "49 then SetBpm")
        expect(lp2.sink.floats[2 * i + 1] == Float64(60 + (i % 200)), "49 in order")
    print("test_cross_channel: ok")
