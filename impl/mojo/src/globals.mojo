# The globals file (timeline.md 9): master volume, the six bus volumes, dry and tuneto, kept in
# MAQAM_GLOBALS_PATH or ./.globals.ml, written whole before a live vol/dry/tuneto changes anything
# and read once at startup.

from num import short32, trim, nbytes, byte_at, tokens, lower
from fileio import read_file_bytes, write_file_text
from tuning import parse_pitch, Pitch
from tuning import Registry
from command_parse import parse_part, C_VOL, C_DRY, C_TUNETO
from settings import target_name


comptime DEFAULT_GLOBALS = ".globals.ml"


struct Globals(Copyable, Movable):
    var vol: Float32
    var bus_vol: List[Float32]   # all, mic, bass, kanun, drums, sym
    var dry: Float32
    var tuneto: String           # the pitch's source token

    def __init__(out self):
        self.vol = 1.0
        self.bus_vol = [1.0, 1.0, 1.0, 1.0, 1.0, 1.0]
        self.dry = 0.0
        self.tuneto = String("d")


def globals_text(g: Globals) -> String:
    """The file as timeline.md 9 writes it."""
    var s = "vol " + short32(g.vol) + "\n"
    for b in range(6):
        if g.bus_vol[b] != 1.0:
            s += "vol " + target_name(b) + " " + short32(g.bus_vol[b]) + "\n"
    if g.dry != 0.0:
        s += "dry " + short32(g.dry) + "\n"
    s += "tuneto " + g.tuneto + "\n"
    return s^


def write_globals(path: String, g: Globals) -> String:
    """Writes the whole file; returns "" or the rejection text."""
    try:
        write_file_text(path, globals_text(g))
    except e:
        return "could not write " + path + "; check directory permissions, then try the command again: " + String(e)
    return String()


struct GlobalsRead(Movable):
    var g: Globals
    var err: String          # the startup message without `✗ ` (empty: none)
    var tuned: Bool          # a tuneto line was applied
    var pitch: Pitch         # the last tuneto pitch

    def __init__(out self):
        self.g = Globals()
        self.err = String()
        self.tuned = False
        self.pitch = Pitch(100, 0, 4)


def _is_missing(e: String) -> Bool:
    return e == "No such file or directory"


def read_globals(path: String) -> GlobalsRead:
    """timeline.md 9: read at startup; a missing file is not an error; the first error stops the
    reading (earlier lines stay applied)."""
    var r = GlobalsRead()
    var data: List[UInt8]
    try:
        data = read_file_bytes(path)
    except e:
        var t = String(e)
        if not _is_missing(t):
            r.err = "could not read " + path + "; check file permissions or remove the file, then restart maqam-live: " + t
        return r^
    var text: String
    try:
        text = String(from_utf8=Span(data))
    except:
        r.err = "could not read " + path + "; check file permissions or remove the file, then restart maqam-live: stream did not contain valid UTF-8"
        return r^
    var n = 0
    var reg = Registry()
    for l in text.split("\n"):
        n += 1
        var line = trim(String(l))
        if nbytes(line) == 0 or byte_at(line, 0) == 35:
            continue
        var err = String()
        var c = parse_part(line, reg, err)
        if nbytes(err) > 0:
            r.err = path + " line " + String(n) + ": " + err
            return r^
        if c.kind == C_VOL:
            if c.vol.bus < 0:
                r.g.vol = c.vol.v
            else:
                r.g.bus_vol[c.vol.bus] = c.vol.v
        elif c.kind == C_DRY:
            r.g.dry = c.dry
        elif c.kind == C_TUNETO:
            r.g.tuneto = c.pitch.token()
            r.pitch = c.pitch.copy()
            r.tuned = True
        else:
            r.err = path + " line " + String(n) + ": globals only support vol, dry, and tuneto"
            return r^
    return r^
