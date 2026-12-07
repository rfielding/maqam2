# The live loop with a fake audio device: command mode end to end (services.md 5.3, terminal.md
# 1.3, test 22), the ordered pending queue when the channel is full (timeline.md 5.7), one NAM
# model in flight at a time (nam.md 7.1), what the audio side publishes reaching the App and the
# header (terminal.md 3.10), a stream error as a message (2.4), and the latency probe's answer.

from check import expect, expect_eq, expect_int
from app import App
from audio import AudioStatus
from audio_published import Meters, Position as AudioPosition, LatencyReply
from timeline import AudioCmd, A_SET_VOL, A_SET_DRY, A_ADD_PHRASE, A_SET_NAM_MODEL, A_NAM_LATENCY_PROBE
from live_app import LiveLoop, AudioSink, idle_status
from tui_services import UiStub
from cmdmode import split_commands
from rt import Clock


struct FakeSink(AudioSink):
    var kinds: List[Int]
    var capacity: Int       # commands accepted before the channel is "full"
    var in_flight: Int
    var status: AudioStatus

    def __init__(out self, capacity: Int):
        self.kinds = List[Int]()
        self.capacity = capacity
        self.in_flight = 0
        self.status = idle_status()

    def send(mut self, cmd: AudioCmd) -> Bool:
        if len(self.kinds) >= self.capacity:
            return False
        self.kinds.append(cmd.kind)
        if cmd.kind == A_SET_NAM_MODEL:
            self.in_flight += 1
        return True

    def poll(mut self) -> AudioStatus:
        return self.status.copy()

    def models_in_flight(self) -> Int:
        return self.in_flight

    def is_open(self) -> Bool:
        return True

    def stop(mut self):
        pass


def fresh_app() -> App[UiStub]:
    var a = App[UiStub]()
    a.globals_path = String("build/tests/no-such-globals.ml")
    a.log.keep = True
    return a^


def main() raises:
    # command mode end to end
    var lp = LiveLoop[UiStub, FakeSink](fresh_app(), FakeSink(100000))
    lp.app.startup()
    var args: List[String] = ["d", "bayati", "4444", "--", "bpm", "90", "--", "--", "bogus"]
    var cmds = split_commands(args)
    var err = List[String]()
    var out = String()
    var has = False
    lp.command_mode(cmds, False, err, out, has)
    expect_int(len(err), 5, "5.3 stderr line count")
    expect_eq(err[0], "> d bayati 4444", "5.3 echo 1")
    expect_eq(err[1], "> bpm 90", "5.3 echo 2")
    expect_eq(err[2], "BPM line → 90.00", "5.3 message 2")
    expect_eq(err[3], "> bogus", "5.3 echo 3")
    expect_eq(err[4], "✗ unknown pitch 'bogus'", "5.3 message 3")
    expect(has and out == "✗ unknown pitch 'bogus'", "5.3 stdout line")
    expect(lp.sink.kinds[0] == A_SET_VOL, "2.1 startup SetVol first")
    var phrases = 0
    for k in lp.sink.kinds:
        if k == A_ADD_PHRASE:
            phrases += 1
    expect(phrases >= 1, "the phrase reached the audio side")
    var quits = 0
    for ln in lp.app.log.lines:
        if ln.find("\"label\":\"Quit\"") >= 0:
            quits += 1
    expect_int(quits, 1, "eventlog: the end of command mode is one Quit")

    # the initial message is printed again; q is logged once and ignored
    var lq = LiveLoop[UiStub, FakeSink](fresh_app(), FakeSink(100000))
    lq.app.startup()
    var a2: List[String] = ["ls", "--", "q"]
    var e2 = List[String]()
    lq.command_mode(split_commands(a2), False, e2, out, has)
    var q2 = 0
    for ln in lq.app.log.lines:
        if ln.find("\"label\":\"Quit\"") >= 0:
            q2 += 1
    expect_int(q2, 1, "eventlog: q logs the only Quit")
    var lr = LiveLoop[UiStub, FakeSink](fresh_app(), FakeSink(100000))
    lr.app.startup()
    var a3: List[String] = ["sym", "on"]
    var e3 = List[String]()
    lr.command_mode(split_commands(a3), False, e3, out, has)
    expect(len(e3) == 2, "5.3 a message after sym on")

    # the pending queue: in order, nothing lost when the channel is full
    var lf = LiveLoop[UiStub, FakeSink](fresh_app(), FakeSink(1))
    lf.app.startup()
    lf.pump()
    expect_int(len(lf.sink.kinds), 1, "5.7 one fits")
    var waiting = len(lf.pending)
    expect(waiting >= 1, "5.7 the rest wait")
    lf.sink.capacity = 1000
    lf.pump()
    expect_int(len(lf.pending), 0, "5.7 drained")
    expect_int(len(lf.sink.kinds), 1 + waiting, "5.7 all sent")
    expect(lf.sink.kinds[len(lf.sink.kinds) - 1] == A_SET_DRY, "5.7 order kept")

    # one model in flight at a time
    var lm = LiveLoop[UiStub, FakeSink](fresh_app(), FakeSink(1000))
    lm.app.sent.append(AudioCmd(A_SET_NAM_MODEL))
    lm.app.sent.append(AudioCmd(A_SET_NAM_MODEL))
    lm.app.sent.append(AudioCmd(A_SET_VOL))
    lm.pump()
    expect_int(len(lm.sink.kinds), 1, "7.1 the second model waits")
    expect_int(len(lm.pending), 2, "7.1 and what follows it")
    lm.sink.in_flight = 0
    lm.pump()
    expect_int(len(lm.sink.kinds), 3, "7.1 sent once the first came back, then the rest")
    expect(lm.sink.kinds[1] == A_SET_NAM_MODEL and lm.sink.kinds[2] == A_SET_VOL, "7.1 in order")

    # published values reach the App and the header
    var lp2 = LiveLoop[UiStub, FakeSink](fresh_app(), FakeSink(1000))
    _ = lp2.app.execute_line("d bayati 4444")
    _ = lp2.app.execute_line("e rast 332")
    var st = idle_status()
    st.position = AudioPosition(2, 1, 1, 3, 0, 0, 0, [7], [2], 7, 2)
    st.meters = Meters(1, 500000, 1000000, 0, 2500, 2500)
    st.underruns = 3
    st.nam_status = 5
    lp2.sink.status = st.copy()
    lp2.tick()
    expect(lp2.app.position.cur == 1 and lp2.app.position.sub == 3, "3.10 position")
    expect_int(lp2.app.jump_counters.get(7, -1), 2, "3.10 jump counter")
    expect(lp2.meter.underruns == 3 and lp2.meter.lat_us == 2500 and lp2.meter.in_l == 500000, "3.10 meters")
    expect_eq(lp2.meter.nam, "bypass", "3.10 NAM status")
    var f = lp2.frame(80, 24)
    expect(f.screen.text_row(0).find("xrun:3  lat L:2.5ms R:2.5ms  in L:-6 R:0dB post:-∞dB NAM:bypass") >= 0, "3.4 header from the audio side")
    expect(f.screen.text_row(2).find("▶") >= 0, "3.4 the playing row from the audio side")

    # a stream error becomes the message, once
    st.error = String("Broken pipe")
    lp2.sink.status = st.copy()
    lp2.tick()
    expect_eq(lp2.app.message, "✗ audio error: Broken pipe", "2.4 audio error message")
    lp2.app.message = String()
    lp2.tick()
    expect_eq(lp2.app.message, "", "2.4 shown once")

    # the latency probe's answer
    var lt = LiveLoop[UiStub, FakeSink](fresh_app(), FakeSink(1000))
    _ = lt.app.execute_line("nam latency")
    lt.pump()
    expect(lt.probe_wait, "nam.md latency: waiting")
    var s2 = idle_status()
    s2.probe = LatencyReply(1, True, 12.34)
    lt.sink.status = s2.copy()
    lt.tick()
    expect_eq(lt.app.message, "NAM input round-trip latency: 12.3 ms", "nam.md latency result")
    print("test_live_app: ok")
