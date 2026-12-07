# LiveAudio: the live audio path the App drives (signal-chain.md 4-8, nam.md 7, terminal.md 1).
#
#   var la = LiveAudio()
#   var rate = la.open(AudioConfig(bufsize=64))   # devices opened, engine built (raises)
#   ... la.core[0].eng may be prepared here, before the device runs (the --play developer flag) ...
#   la.run()                                       # memory locked, one silent block, device started
#   la.send(cmd)                                   # -> False when the 512-command channel is full
#   var st = la.poll()                             # published values; frees what came back
#   la.stop()
#
# `open` raises with the device's error text (ALSA's snd_strerror, CoreAudio's OSStatus, or
# `no audio output device`); the caller words it for its mode (`msg_no_output`,
# `msg_unavailable`, signal-chain.md 6.1). A model goes to the audio side as a SetNamModel command
# whose ModelBox holds it; the callback swaps it in and the box carries the replaced model back,
# freed by `poll` (nam.md 7.1). `models_in_flight` tells the App whether one is still on its way
# (the App sends no other model until it is 0).

from std.sys import CompilationTarget
from std.atomic import Atomic, Ordering
from audio_core import AudioCore, FMT_F32
from audio_published import Meters, Position, LatencyReply
from timeline import AudioCmd, A_SET_NAM_MODEL
from rt import lock_memory
from fileio import eprint
from alsa import AlsaRun, AlsaStream, open_output as alsa_open_output, open_input as alsa_open_input, alsa_error
from coreaudio import CoreAudioRun


@fieldwise_init
struct AudioConfig(Copyable, Movable):
    var bufsize: Int          # terminal.md 1: --bufsize=<frames>, default 64
    var rate: Int             # 0: the device's default (ALSA `default`: 48000 asked)
    var input: Bool           # open the default input device when there is one
    var device: String        # ALSA output PCM (the default device: "default"); unused on macOS
    var input_device: String  # ALSA capture PCM; unused on macOS

    @staticmethod
    def defaults() -> AudioConfig:
        return AudioConfig(64, 0, True, "default", "default")


@fieldwise_init
struct AudioStatus(Copyable, Movable):
    """What the App reads each tick (terminal.md 3.10)."""
    var meters: Meters
    var position: Position
    var nam_active: Bool
    var nam_status: Int        # 0 none, 1 on, 5 bypass
    var underruns: Int
    var probe: LatencyReply    # seq changes when a NamLatencyProbe was answered
    var blocks: Int
    var error: String          # "" or the text of a stream error (once written as `audio error: <text>`)


def msg_no_output() -> String:
    """6.1, TUI mode."""
    return "no audio output device"


def msg_unavailable(err: String) -> List[String]:
    """6.1, command mode: the two stderr lines."""
    var l = List[String]()
    l.append("audio output unavailable (" + err + "); continuing command mode without live playback")
    l.append("to hear live playback, run maqam-live in an environment with an audio device")
    return l^


struct LiveAudio(Movable):
    var core: List[AudioCore]        # one, at a stable address while the device runs
    var alsa: List[AlsaRun]          # Linux
    var ca: List[CoreAudioRun]       # macOS
    var opened: Bool
    var running: Bool
    var rate: Int
    var channels: Int
    var period: Int
    var has_input: Bool
    var memory_locked: Bool
    var error_seen: Bool
    var models_sent: Int

    def __init__(out self):
        self.core = List[AudioCore]()
        self.alsa = List[AlsaRun]()
        self.ca = List[CoreAudioRun]()
        self.opened = False
        self.running = False
        self.rate = 0
        self.channels = 0
        self.period = 0
        self.has_input = False
        self.memory_locked = False
        self.error_seen = False
        self.models_sent = 0

    def open(mut self, cfg: AudioConfig) raises -> Int:
        """Opens the default output (and input) device and builds the engine at the device's rate.
        Returns the rate. Raises with the device's error text."""
        comptime if CompilationTarget.is_macos():
            # the run struct must sit at its final address before callbacks are registered
            self.ca.append(CoreAudioRun(0))
            try:
                self.ca[0].open_output(cfg.bufsize)
            except e:
                self.ca[0].stop()
                self.ca.clear()
                raise e^
            self.rate = self.ca[0].rate
            self.channels = self.ca[0].channels
            self.period = self.ca[0].period
            self.has_input = cfg.input and self.ca[0].open_input(cfg.bufsize)
            self.core.append(AudioCore(Float64(self.rate), self.has_input))
            self.ca[0].core = Int(UnsafePointer(to=self.core[0]))
        else:
            var out = alsa_open_output(cfg.device, cfg.rate, cfg.bufsize)
            var inp = AlsaStream()
            if cfg.input:
                inp = alsa_open_input(cfg.input_device, out.rate, out.period)
            self.rate = out.rate
            self.channels = out.channels
            self.period = out.period
            self.has_input = inp.pcm != 0
            self.core.append(AudioCore(Float64(self.rate), self.has_input))
            self.alsa.append(AlsaRun(Int(UnsafePointer(to=self.core[0])), out^, inp^))
        self.opened = True
        return self.rate

    def run(mut self) raises:
        """6.4: memory locked where the system allows it; where it does not (macOS), every
        buffer has been written and one silent block is rendered with the sequencer held (it
        spawns and advances nothing); then the device started."""
        if not self.opened:
            raise Error("audio device not open")
        self.memory_locked = lock_memory()
        if not self.memory_locked:
            # every buffer was written at construction; one silent block with the sequencer held
            var scratch = List[Float32](length=max(self.period, 1) * max(self.channels, 1) * 2, fill=0.0)
            self.core[0].eng.hold = True
            self.core[0].callback(Int(scratch.unsafe_ptr()), max(self.period, 1), max(self.channels, 1), FMT_F32, 0)
            self.core[0].eng.hold = False
        comptime if CompilationTarget.is_macos():
            self.ca[0].start()
        else:
            self.alsa[0].start()
        self.running = True

    def start(mut self, cfg: AudioConfig) raises -> Int:
        var r = self.open(cfg)
        self.run()
        return r

    def realtime(self) -> String:
        """What the audio thread got (6.4): fifo, rtkit or none on Linux once it has asked; mach on macOS
        (CoreAudio's I/O thread has the time-constraint policy)."""
        comptime if CompilationTarget.is_macos():
            return "mach"
        else:
            if len(self.alsa) == 0:
                return "none"
            var v = self.alsa[0].realtime.load()
            return "fifo" if v == 1 else ("rtkit" if v == 3 else "none")

    def send(mut self, cmd: AudioCmd) -> Bool:
        """Non-blocking: False when the channel is full (the App keeps the command, in order,
        in its pending queue; timeline.md 5.7)."""
        if not self.opened:
            return False
        if self.core[0].cmds.try_push(cmd):
            if cmd.kind == A_SET_NAM_MODEL:
                self.models_sent += 1
            return True
        return False

    def free_slots(self) -> Int:
        return self.core[0].cmds.free_slots() if self.opened else 0

    def models_in_flight(self) -> Int:
        """SetNamModel commands sent whose replaced model has not come back yet."""
        return self.models_sent

    def poll(mut self) -> AudioStatus:
        """The published values; frees, on this thread, the models the callback handed back."""
        if not self.opened:
            return AudioStatus(Meters(0, 0, 0, 0, 0, 0), Position(0, 0, -1, 0, 0, -1, -1, List[Int](), List[Int](), -1, 0),
                False, 0, 0, LatencyReply(0, False, 0.0), 0, "")
        var back = self.core[0].cmds.reap()
        self.models_sent = max(0, self.models_sent - back)
        _ = self.core[0].reclaim()
        ref p = self.core[0].pub
        var err = String()
        var code = Int(p.error_code.load())
        if code != 0:
            comptime if CompilationTarget.is_macos():
                err = "OSStatus " + String(code)
            else:
                err = alsa_error(code)
            if not self.error_seen:
                self.error_seen = True
                eprint("audio error: " + err)
        return AudioStatus(p.read_meters(), p.read_position(), p.nam_active.load() != 0, Int(p.nam_status.load()),
            Int(p.underruns.load()), p.read_probe(), Int(p.blocks.load()), err)

    def stop(mut self):
        if self.running:
            comptime if CompilationTarget.is_macos():
                self.ca[0].stop()
            else:
                self.alsa[0].join()
            self.running = False
        elif self.opened:
            comptime if CompilationTarget.is_macos():
                self.ca[0].stop()
            else:
                self.alsa[0].out.close()
                self.alsa[0].inp.close()
        self.opened = False
