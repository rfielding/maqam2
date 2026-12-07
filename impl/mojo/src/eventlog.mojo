# The event log (eventlog.md): MAQAM_EVENT_LOG, one JSON line per message of protocol MaqamLive
# the App takes part in, with interaction numbers, the nested sessions of messages to Audio, the
# line format of section 2 and the strictly increasing ts. The App writes every line; this object
# is also handed to the services so that their workers' outcomes are logged under the same rules.

from std.time import perf_counter_ns
from std.collections import Dict
from fileio import append_file_text, eprint


def json_str(s: String) -> String:
    """A JSON string literal."""
    var out = String("\"")
    for cp in s.codepoints():
        var c = cp.to_u32()
        if c == 34:
            out += "\\\""
        elif c == 92:
            out += "\\\\"
        elif c == 10:
            out += "\\n"
        elif c == 13:
            out += "\\r"
        elif c == 9:
            out += "\\t"
        elif c < 32:
            var hx = "0123456789abcdef"
            out += "\\u00" + String(hx[byte=Int(c >> 4)]) + String(hx[byte=Int(c & 15)])
        else:
            out += String(cp)
    out += "\""
    return out^


struct Fields(Copyable, Movable):
    """The `fields` object of one line, in declaration order (eventlog.md 2)."""
    var names: List[String]
    var values: List[String]

    def __init__(out self):
        self.names = List[String]()
        self.values = List[String]()

    def add(mut self, name: String, value: String):
        self.names.append(name)
        self.values.append(value)

    def text(self) -> String:
        var s = String("{")
        for i in range(len(self.names)):
            if i > 0:
                s += ","
            s += json_str(self.names[i]) + ":" + json_str(self.values[i])
        s += "}"
        return s^


struct EventLog(Movable):
    var path: String
    var on: Bool
    var last: Int
    var interactions: Int
    var audio_seq: Dict[Int, Int]   # interaction -> messages to Audio so far
    var failure: String             # `event log: {reason}` once a write failed (shown once)
    var lines: List[String]         # every line written (tests read them); bounded
    var keep: Bool

    def __init__(out self):
        """No log: nothing is opened or written."""
        self.path = String()
        self.on = False
        self.last = 0
        self.interactions = 0
        self.audio_seq = Dict[Int, Int]()
        self.failure = String()
        self.lines = List[String]()
        self.keep = False

    def __init__(out self, path: String):
        self.path = path
        self.on = path.byte_length() > 0
        self.last = 0
        self.interactions = 0
        self.audio_seq = Dict[Int, Int]()
        self.failure = String()
        self.lines = List[String]()
        self.keep = False

    def begin(mut self) -> Int:
        """Numbers a new interaction (1, 2, ...)."""
        self.interactions += 1
        return self.interactions

    def next_ts(mut self) -> Int:
        var t = Int(perf_counter_ns())
        if t <= self.last:
            t = self.last + 1
        self.last = t
        return t

    def write(mut self, session: String, frm: String, to: String, label: String, cause: Int, fields: Fields) -> Int:
        """One line; returns its ts. cause < 0: none. fields without names: no member."""
        var t = self.next_ts()
        if not self.on and not self.keep:
            return t
        var s = "{\"ts\":\"" + String(t) + "\",\"session\":\"" + session + "\",\"from\":\"" + frm + "\",\"to\":\"" + to + "\",\"label\":\"" + label + "\""
        if cause >= 0:
            s += ",\"cause\":\"" + String(cause) + "\""
        if len(fields.names) > 0:
            s += ",\"fields\":" + fields.text()
        s += "}"
        if self.keep and len(self.lines) < 100000:
            self.lines.append(s)
        if self.on:
            try:
                append_file_text(self.path, s + "\n")
            except e:
                self.failure = "event log: " + String(e)
                self.on = False
        return t

    def line(mut self, interaction: Int, frm: String, to: String, label: String, cause: Int) -> Int:
        return self.write(String(interaction), frm, to, label, cause, Fields())

    def line_f(mut self, interaction: Int, frm: String, to: String, label: String, cause: Int, fields: Fields) -> Int:
        return self.write(String(interaction), frm, to, label, cause, fields)

    def to_audio(mut self, interaction: Int, label: String, fields: Fields) -> Int:
        """A message from App to Audio: its own nested session `{n}.{k}` (eventlog.md 1)."""
        var k = self.audio_seq.get(interaction, 0) + 1
        self.audio_seq[interaction] = k
        return self.write(String(interaction) + "." + String(k), "App", "Audio", label, -1, fields)

    def take_failure(mut self) -> String:
        var f = self.failure
        self.failure = String()
        return f^
