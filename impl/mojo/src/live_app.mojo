# The live program: the App, the audio device and the services driven together (terminal.md 2;
# services.md 5). The App issues audio commands; they go to the audio side through the 512-slot
# channel in order, the ones that do not fit waiting in a pending queue (timeline.md 5.7), and a
# NAM model never goes while another is still in flight (nam.md 7.1). What the audio side
# publishes (position, jump counters, meters, underruns, NAM status, a stream error, a latency
# probe's answer) comes back into the App and the header at every App tick.
#
# `LiveLoop` is generic over the audio sink so the tests drive it with a fake device; the program
# uses `LiveSink` (LiveAudio, or no device in command mode when none opened).

from std.collections import Dict
from num import fixed
from rt import Clock
from timeline import AudioCmd, A_SET_NAM_MODEL, A_NAM_LATENCY_PROBE
from audio import LiveAudio, AudioStatus
from audio_published import Meters, Position as AudioPosition, LatencyReply
from app import App, Position
from tui_services import UiServices, Progress
from tui_state import Editor, log_quit
from keys import decode_key
from draw import Frame, draw_frame
from draw_overlay import OvLine, help_lines
from draw_timeline import Meter, Playback
from fileio import eprint
from term import Terminal, terminal_size, read_interrupted

comptime PROBE_TIMEOUT_NS = 2000000000
comptime UI_WAIT_MS = 40


trait AudioSink(Movable, Deinitable):
    def send(mut self, cmd: AudioCmd) -> Bool: ...
    def poll(mut self) -> AudioStatus: ...
    def models_in_flight(self) -> Int: ...
    def is_open(self) -> Bool: ...
    def stop(mut self): ...


def idle_status() -> AudioStatus:
    return AudioStatus(Meters(0, 0, 0, 0, 0, 0), AudioPosition(0, 0, -1, 0, 0, -1, -1, List[Int](), List[Int](), -1, 0),
        False, 0, 0, LatencyReply(0, False, 0.0), 0, String())


struct LiveSink(AudioSink):
    """The live device, or none (command mode without an audio device: commands are discarded)."""
    var la: LiveAudio
    var open: Bool

    def __init__(out self, var la: LiveAudio, open: Bool):
        self.la = la^
        self.open = open

    def send(mut self, cmd: AudioCmd) -> Bool:
        if not self.open:
            return True
        return self.la.send(cmd)

    def poll(mut self) -> AudioStatus:
        if not self.open:
            return idle_status()
        return self.la.poll()

    def models_in_flight(self) -> Int:
        return self.la.models_in_flight() if self.open else 0

    def is_open(self) -> Bool:
        return self.open

    def stop(mut self):
        if self.open:
            self.la.stop()
            self.open = False


struct LiveLoop[S: UiServices, A: AudioSink](Movable):
    var app: App[Self.S]
    var sink: Self.A
    var ed: Editor
    var pending: List[AudioCmd]
    var meter: Meter
    var error_shown: Bool
    var probe_wait: Bool
    var probe_seq: Int
    var probe_deadline: Int
    var clock: Clock
    var help: List[OvLine]

    def __init__(out self, var app: App[Self.S], var sink: Self.A):
        self.app = app^
        self.sink = sink^
        self.ed = Editor()
        self.pending = List[AudioCmd]()
        self.meter = Meter.initial()
        self.error_shown = False
        self.probe_wait = False
        self.probe_seq = 0
        self.probe_deadline = 0
        self.clock = Clock()
        self.help = List[OvLine]()

    # ------------------------------------------------------------ audio commands

    def pump(mut self):
        """Takes the App's new audio commands and sends what fits, in order."""
        var fresh = self.app.take_audio()
        for c in fresh:
            if c.kind == A_NAM_LATENCY_PROBE:
                self.probe_wait = True
                self.probe_seq = self.sink.poll().probe.seq if self.sink.is_open() else 0
                self.probe_deadline = self.clock.now() + PROBE_TIMEOUT_NS
            self.pending.append(c.copy())
        var sent = 0
        while sent < len(self.pending):
            if self.pending[sent].kind == A_SET_NAM_MODEL and self.sink.models_in_flight() > 0:
                break
            if not self.sink.send(self.pending[sent]):
                break
            sent += 1
        if sent > 0:
            var rest = List[AudioCmd]()
            for i in range(sent, len(self.pending)):
                rest.append(self.pending[i].copy())
            self.pending = rest^

    # ------------------------------------------------------------ the App tick (2.3)

    def sync_audio(mut self):
        """What the audio side published, into the App and the header (3.10)."""
        var st = self.sink.poll()
        if self.sink.is_open():
            ref p = st.position
            var ap = Position()
            ap.cur = p.cur
            ap.sub = p.sub
            ap.plays = p.plays
            ap.next = p.next
            ap.exit = p.exit
            ap.latency_ms = Float64(st.meters.lat_l_us) / 1000.0 if st.meters.lat_l_us > 0 else -1.0
            self.app.set_position(ap)
            for i in range(len(p.jump_ids)):
                self.app.set_jump_counter(p.jump_ids[i], p.jump_counts[i])
            self.meter.underruns = st.underruns
            self.meter.lat_us = st.meters.lat_l_us
            self.meter.in_l = st.meters.in_l
            self.meter.in_r = st.meters.in_r
            self.meter.post = st.meters.nam
            if st.error.byte_length() > 0 and not self.error_shown:
                self.error_shown = True
                self.app.message = "✗ audio error: " + st.error
        if self.probe_wait:
            if self.sink.is_open() and st.probe.seq != self.probe_seq:
                self.probe_wait = False
                if st.probe.ok:
                    self.app.message = "NAM input round-trip latency: " + fixed(st.probe.ms, 1) + " ms"
                else:
                    self.app.message = String("✗ latency test: audio device timestamps use incompatible clocks")
            elif self.clock.now() >= self.probe_deadline:
                self.probe_wait = False
                self.app.message = String("✗ latency test: no live input")
        # the NAM status (3.10): the services' login/download states first, then the model
        var pr = self.app.svc.progress()
        if pr.nam_status.byte_length() > 0:
            self.meter.nam = pr.nam_status
        elif self.sink.is_open():
            self.meter.nam = String("none") if st.nam_status == 0 else (String("on") if st.nam_status == 1 else String("bypass"))
        else:
            self.meter.nam = self.app.nam_status()

    def tick(mut self):
        self.sync_audio()
        self.app.service_tick()
        self.pump()

    def frame(mut self, W: Int, H: Int) -> Frame:
        if len(self.help) == 0:
            self.help = help_lines()
        ref p = self.app.position
        var pb = Playback(p.cur, p.sub, p.plays, p.exit)
        var pr = self.app.svc.progress()
        return draw_frame(self.app, self.ed, self.meter, pb, pr, self.help, W, H)

    # ------------------------------------------------------------ the UI loop (2.2)

    def ui_loop(mut self, mut term: Terminal) -> Int:
        """Runs until the quit flag (returns 0) or the end of terminal input (129, as SIGHUP)."""
        var queued = List[UInt8]()
        var pos = 0
        while True:
            self.tick()
            var W = 80
            var H = 24
            terminal_size(W, H)
            var f = self.frame(W, H)
            term.draw(f.screen, f.cursor_on, f.cx, f.cy)
            if pos >= len(queued):
                queued.clear()
                pos = 0
                if term.wait_input(UI_WAIT_MS):
                    var n = term.read_input(queued)
                    if n == 0 or (n < 0 and not read_interrupted()):
                        return 129
            if pos < len(queued):
                var k = decode_key(queued, pos)
                pos += k.used
                self.ed.handle(self.app, k)
                self.pump()
            if self.app.quit:
                return 0

    # ------------------------------------------------------------ command mode (services.md 5.3)

    def command_mode(mut self, commands: List[String], echo: Bool, mut err_lines: List[String], mut out_line: String, mut has_out: Bool):
        """Steps 2-5 (the App has been started): the stderr lines are collected in err_lines (and
        written to stderr as they come when echo), the stdout line in out_line (has_out False:
        none). Waits by polling every 100 ms."""
        var quit_logged = False
        self.pump()
        for cmd in commands:
            err_lines.append("> " + cmd)
            if echo:
                eprint("> " + cmd)
            var out = self.app.execute_line(cmd)
            for r in out.results:
                if r.label == "Quit":
                    quit_logged = True
            self.pump()
            while self.app.svc.progress().llm_busy:
                self.clock.sleep_ns(100000000)
                self.tick()
            self.tick()
            if self.app.message.byte_length() > 0:
                err_lines.append(self.app.message)
                if echo:
                    eprint(self.app.message)
        while self.app.svc.progress().recording:
            self.clock.sleep_ns(100000000)
            self.tick()
        self.tick()
        if not quit_logged:
            log_quit(self.app)
        var pr = self.app.svc.progress()
        has_out = True
        if pr.last_recording.byte_length() > 0:
            out_line = pr.last_recording
        elif self.app.message.byte_length() > 0:
            out_line = self.app.message
        else:
            has_out = False
