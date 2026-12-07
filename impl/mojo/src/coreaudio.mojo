# The macOS devices through AudioToolbox/CoreAudio (linked with -framework AudioToolbox,
# CoreAudio, CoreFoundation): the default output AudioUnit pulls blocks through a render callback
# written here with the C ABI, which calls AudioCore.callback; the default input device runs on an
# AUHAL unit whose input callback renders the captured chunk into a preallocated buffer list and
# pushes its frames into the input queue (signal-chain.md 5, 6). CoreAudio's I/O threads already
# run under the Mach time-constraint policy (6.4). Underruns are detected from the output time
# stamps' sample time (6.3). Every call into CoreAudio here happens in `open_*`, `start` or `stop`,
# never in the callbacks except AudioUnitRender on the input unit (the documented pull of the
# captured data, which neither allocates nor locks).
#
# UNVERIFIED: this file is compiled for arm64-apple-macosx (make check-macos) but has not been run
# on a Mac from this repository; the layouts and constants are those of the AudioToolbox headers.

from std.ffi import external_call, c_int
from std.atomic import Atomic, Ordering
from audio_core import AudioCore, FMT_F32
from rt import Clock
from fileio import eprint

# four-character codes
comptime kAudioUnitType_Output: UInt32 = 0x61756F75            # 'auou'
comptime kAudioUnitSubType_DefaultOutput: UInt32 = 0x64656620  # 'def '
comptime kAudioUnitSubType_HALOutput: UInt32 = 0x6168616C      # 'ahal'
comptime kAudioUnitManufacturer_Apple: UInt32 = 0x6170706C     # 'appl'
comptime kAudioFormatLinearPCM: UInt32 = 0x6C70636D            # 'lpcm'
comptime kAudioHardwarePropertyDefaultOutputDevice: UInt32 = 0x644F7574   # 'dOut'
comptime kAudioHardwarePropertyDefaultInputDevice: UInt32 = 0x64496E20    # 'dIn '
comptime kAudioDevicePropertyBufferFrameSize: UInt32 = 0x6673697A         # 'fsiz'
comptime kAudioDevicePropertyBufferFrameSizeRange: UInt32 = 0x66737A23    # 'fsz#'
comptime kAudioObjectPropertyScopeGlobal: UInt32 = 0x676C6F62             # 'glob'
comptime kAudioObjectSystemObject: UInt32 = 1
# properties and scopes
comptime kAudioUnitProperty_StreamFormat: UInt32 = 8
comptime kAudioUnitProperty_SetRenderCallback: UInt32 = 23
comptime kAudioOutputUnitProperty_CurrentDevice: UInt32 = 2000
comptime kAudioOutputUnitProperty_EnableIO: UInt32 = 2003
comptime kAudioOutputUnitProperty_SetInputCallback: UInt32 = 2005
comptime kAudioUnitScope_Global: UInt32 = 0
comptime kAudioUnitScope_Input: UInt32 = 1
comptime kAudioUnitScope_Output: UInt32 = 2
# format flags: float | packed (interleaved: no NonInterleaved flag)
comptime kFloatPacked: UInt32 = 1 | 8
# AudioTimeStamp flags
comptime kSampleTimeValid: UInt32 = 1
comptime kHostTimeValid: UInt32 = 2

comptime IN_MAX_FRAMES = 8192
comptime IN_MAX_CHANNELS = 32

comptime RenderFn = def(Int, Int, Int, UInt32, UInt32, Int) thin abi("C") -> Int32


@fieldwise_init
struct ComponentDesc(Copyable, Movable):
    var type: UInt32
    var subtype: UInt32
    var manufacturer: UInt32
    var flags: UInt32
    var mask: UInt32


@fieldwise_init
struct StreamDesc(Copyable, Movable):
    """AudioStreamBasicDescription (40 bytes)."""
    var rate: Float64
    var format_id: UInt32
    var format_flags: UInt32
    var bytes_per_packet: UInt32
    var frames_per_packet: UInt32
    var bytes_per_frame: UInt32
    var channels: UInt32
    var bits: UInt32
    var reserved: UInt32


def float_desc(rate: Float64, channels: Int) -> StreamDesc:
    var c = UInt32(max(channels, 1))
    return StreamDesc(rate, kAudioFormatLinearPCM, kFloatPacked, 4 * c, 1, 4 * c, c, 32, 0)


@fieldwise_init
struct PropAddr(Copyable, Movable):
    """AudioObjectPropertyAddress."""
    var selector: UInt32
    var scope: UInt32
    var element: UInt32


@fieldwise_init
struct ValueRange(Copyable, Movable):
    """AudioValueRange."""
    var lo: Float64
    var hi: Float64


@fieldwise_init
struct RenderCallback(Copyable, Movable):
    """AURenderCallbackStruct."""
    var proc: RenderFn
    var ref_con: Int


def os_error(what: String, st: Int32) -> String:
    return what + " failed (OSStatus " + String(st) + ")"


def default_device(selector: UInt32) -> UInt32:
    var addr = PropAddr(selector, kAudioObjectPropertyScopeGlobal, 0)
    var dev = UInt32(0)
    var size = UInt32(4)
    var st = external_call["AudioObjectGetPropertyData", Int32](kAudioObjectSystemObject, Pointer(to=addr), UInt32(0), Int(0), Pointer(to=size), Pointer(to=dev))
    if st != 0:
        return 0
    return dev


def clamp_buffer(dev: UInt32, bufsize: Int) -> Int:
    """6.2: clamp(bufsize, min, max) of the device's buffer-frame-size range, or bufsize."""
    var addr = PropAddr(kAudioDevicePropertyBufferFrameSizeRange, kAudioObjectPropertyScopeGlobal, 0)
    var r = ValueRange(0.0, 0.0)
    var size = UInt32(16)
    var st = external_call["AudioObjectGetPropertyData", Int32](dev, Pointer(to=addr), UInt32(0), Int(0), Pointer(to=size), Pointer(to=r))
    if st != 0 or r.hi < r.lo:
        return bufsize
    return Int(max(r.lo, min(Float64(bufsize), r.hi)))


def set_buffer(dev: UInt32, n: Int) -> Int32:
    var addr = PropAddr(kAudioDevicePropertyBufferFrameSize, kAudioObjectPropertyScopeGlobal, 0)
    var v = UInt32(max(n, 1))
    return external_call["AudioObjectSetPropertyData", Int32](dev, Pointer(to=addr), UInt32(0), Int(0), UInt32(4), Pointer(to=v))


def new_unit(subtype: UInt32) raises -> Int:
    var desc = ComponentDesc(kAudioUnitType_Output, subtype, kAudioUnitManufacturer_Apple, 0, 0)
    var comp = external_call["AudioComponentFindNext", Int](Int(0), Pointer(to=desc))
    if comp == 0:
        raise Error("no audio output device")
    var unit = Int(0)
    var st = external_call["AudioComponentInstanceNew", Int32](comp, Pointer(to=unit))
    if st != 0 or unit == 0:
        raise Error(os_error("AudioComponentInstanceNew", st))
    return unit


def dispose_unit(unit: Int):
    if unit != 0:
        _ = external_call["AudioOutputUnitStop", Int32](unit)
        _ = external_call["AudioUnitUninitialize", Int32](unit)
        _ = external_call["AudioComponentInstanceDispose", Int32](unit)


struct CoreAudioRun(Movable):
    """What the two callbacks share; lives at a stable address while the units run."""
    var core: Int              # address of the AudioCore
    var out_unit: Int
    var in_unit: Int
    var rate: Int
    var channels: Int
    var period: Int
    var in_rate: Int
    var in_channels: Int
    var clock: Clock
    # the input AudioBufferList: mNumberBuffers, then one AudioBuffer {channels, bytes, data}
    var in_abl: List[UInt64]
    var in_data: List[Float32]
    var started: Bool

    def __init__(out self, core: Int):
        self.core = core
        self.out_unit = 0
        self.in_unit = 0
        self.rate = 0
        self.channels = 0
        self.period = 0
        self.in_rate = 0
        self.in_channels = 0
        self.clock = Clock()
        self.in_abl = List[UInt64](length=3, fill=0)
        self.in_data = List[Float32](length=IN_MAX_FRAMES * IN_MAX_CHANNELS, fill=0.0)
        self.started = False

    def open_output(mut self, bufsize: Int) raises:
        """6.1, 6.2: the default output unit at its device's rate and channel count, fed binary32
        interleaved; the device buffer set to clamp(bufsize, range), announced on stderr."""
        var dev = default_device(kAudioHardwarePropertyDefaultOutputDevice)
        if dev == 0:
            raise Error("no audio output device")
        self.out_unit = new_unit(kAudioUnitSubType_DefaultOutput)
        var hw = float_desc(48000.0, 2)
        var size = UInt32(40)
        var st = external_call["AudioUnitGetProperty", Int32](self.out_unit, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Output, UInt32(0), Pointer(to=hw), Pointer(to=size))
        if st != 0:
            raise Error(os_error("AudioUnitGetProperty(StreamFormat)", st))
        self.rate = Int(hw.rate)
        self.channels = max(Int(hw.channels), 1)
        var client = float_desc(hw.rate, self.channels)
        st = external_call["AudioUnitSetProperty", Int32](self.out_unit, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Input, UInt32(0), Pointer(to=client), UInt32(40))
        if st != 0:
            raise Error(os_error("AudioUnitSetProperty(StreamFormat)", st))
        var n = clamp_buffer(dev, bufsize)
        eprint("Requested buffer size: Fixed(" + String(n) + ")")
        _ = set_buffer(dev, n)
        self.period = n
        var cb = RenderCallback(ca_render, Int(UnsafePointer(to=self)))
        st = external_call["AudioUnitSetProperty", Int32](self.out_unit, kAudioUnitProperty_SetRenderCallback, kAudioUnitScope_Input, UInt32(0), Pointer(to=cb), UInt32(16))
        if st != 0:
            raise Error(os_error("AudioUnitSetProperty(SetRenderCallback)", st))
        st = external_call["AudioUnitInitialize", Int32](self.out_unit)
        if st != 0:
            raise Error(os_error("AudioUnitInitialize", st))

    def open_input(mut self, bufsize: Int) -> Bool:
        """5.1, 5.2: the default input device on an AUHAL unit, delivering binary32 at its own
        rate (no resampling); False (no message) when there is none or it fails to open."""
        var dev = default_device(kAudioHardwarePropertyDefaultInputDevice)
        if dev == 0:
            return False
        try:
            self.in_unit = new_unit(kAudioUnitSubType_HALOutput)
        except:
            self.in_unit = 0
            return False
        var one = UInt32(1)
        var zero = UInt32(0)
        var ok = external_call["AudioUnitSetProperty", Int32](self.in_unit, kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Input, UInt32(1), Pointer(to=one), UInt32(4)) == 0
        ok = ok and external_call["AudioUnitSetProperty", Int32](self.in_unit, kAudioOutputUnitProperty_EnableIO, kAudioUnitScope_Output, UInt32(0), Pointer(to=zero), UInt32(4)) == 0
        ok = ok and external_call["AudioUnitSetProperty", Int32](self.in_unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, UInt32(0), Pointer(to=dev), UInt32(4)) == 0
        var hw = float_desc(48000.0, 2)
        var size = UInt32(40)
        ok = ok and external_call["AudioUnitGetProperty", Int32](self.in_unit, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Input, UInt32(1), Pointer(to=hw), Pointer(to=size)) == 0
        if not ok:
            dispose_unit(self.in_unit)
            self.in_unit = 0
            return False
        self.in_rate = Int(hw.rate)
        self.in_channels = min(max(Int(hw.channels), 1), IN_MAX_CHANNELS)
        var client = float_desc(hw.rate, self.in_channels)
        if external_call["AudioUnitSetProperty", Int32](self.in_unit, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Output, UInt32(1), Pointer(to=client), UInt32(40)) != 0:
            dispose_unit(self.in_unit)   # 5.1: no binary32 from the device: no live input
            self.in_unit = 0
            return False
        if self.in_rate != self.rate:
            eprint("warning: input runs at " + String(self.in_rate) + " Hz but output at " + String(self.rate)
                + " Hz; use the same interface for input and output, at the same rate in Audio MIDI Setup")
        var n = clamp_buffer(dev, bufsize)
        var st = set_buffer(dev, n)
        if st != 0:
            eprint("warning: input rejected " + String(n) + " frames at " + String(self.in_rate) + " Hz (OSStatus " + String(st) + "); using device default")
        var cb = RenderCallback(ca_input, Int(UnsafePointer(to=self)))
        if (external_call["AudioUnitSetProperty", Int32](self.in_unit, kAudioOutputUnitProperty_SetInputCallback, kAudioUnitScope_Global, UInt32(0), Pointer(to=cb), UInt32(16)) != 0
                or external_call["AudioUnitInitialize", Int32](self.in_unit) != 0):
            dispose_unit(self.in_unit)
            self.in_unit = 0
            return False
        return True

    def start(mut self) raises:
        if self.in_unit != 0:
            if external_call["AudioOutputUnitStart", Int32](self.in_unit) != 0:
                dispose_unit(self.in_unit)   # 5.1: fails to start: no live input, no message
                self.in_unit = 0
        var st = external_call["AudioOutputUnitStart", Int32](self.out_unit)
        if st != 0:
            raise Error(os_error("AudioOutputUnitStart", st))
        self.started = True

    def stop(mut self):
        dispose_unit(self.out_unit)
        self.out_unit = 0
        dispose_unit(self.in_unit)
        self.in_unit = 0
        self.started = False


def ca_render(ref_con: Int, flags: Int, ts: Int, bus: UInt32, frames: UInt32, data: Int) abi("C") -> Int32:
    """The output render callback: the device's block of `frames` frames into ioData."""
    var run = UnsafePointer[CoreAudioRun, MutAnyOrigin](unsafe_from_address=ref_con)
    var core = UnsafePointer[AudioCore, MutAnyOrigin](unsafe_from_address=run[].core)
    var n = Int(frames)
    var tflags = UnsafePointer[UInt32, MutAnyOrigin](unsafe_from_address=ts + 56)[]
    if tflags & kSampleTimeValid != 0:
        core[].note_device_time(UnsafePointer[Float64, MutAnyOrigin](unsafe_from_address=ts)[], n)
    var playback = 0
    if tflags & kHostTimeValid != 0:
        playback = run[].clock.ticks_to_ns(UnsafePointer[UInt64, MutAnyOrigin](unsafe_from_address=ts + 8)[])
    var nbuf = Int(UnsafePointer[UInt32, MutAnyOrigin](unsafe_from_address=data)[])
    if nbuf >= 1:
        var ch = Int(UnsafePointer[UInt32, MutAnyOrigin](unsafe_from_address=data + 8)[])
        var dst = UnsafePointer[Int, MutAnyOrigin](unsafe_from_address=data + 16)[]
        core[].callback(dst, n, ch, FMT_F32, playback)
    return 0


def ca_input(ref_con: Int, flags: Int, ts: Int, bus: UInt32, frames: UInt32, data: Int) abi("C") -> Int32:
    """The input callback: pull the captured chunk with AudioUnitRender into the preallocated
    buffer list, then push its frames with the chunk's capture time (host time)."""
    var run = UnsafePointer[CoreAudioRun, MutAnyOrigin](unsafe_from_address=ref_con)
    var core = UnsafePointer[AudioCore, MutAnyOrigin](unsafe_from_address=run[].core)
    var n = min(Int(frames), IN_MAX_FRAMES)
    var ch = run[].in_channels
    var abl = run[].in_abl.unsafe_ptr()
    abl[0] = 1
    abl[1] = UInt64(ch) | (UInt64(n * ch * 4) << 32)
    abl[2] = UInt64(Int(run[].in_data.unsafe_ptr()))
    var st = external_call["AudioUnitRender", Int32](run[].in_unit, flags, ts, bus, UInt32(n), Int(abl))
    if st != 0:
        return st
    var t = 0
    var tflags = UnsafePointer[UInt32, MutAnyOrigin](unsafe_from_address=ts + 56)[]
    if tflags & kHostTimeValid != 0:
        t = run[].clock.ticks_to_ns(UnsafePointer[UInt64, MutAnyOrigin](unsafe_from_address=ts + 8)[])
    var p = run[].in_data.unsafe_ptr()
    for i in range(n):
        var l = p[i * ch]
        var r = p[i * ch + 1] if ch > 1 else l
        _ = core[].input.push(l, r, t)
    core[].input.set_chunk(n)
    return 0
