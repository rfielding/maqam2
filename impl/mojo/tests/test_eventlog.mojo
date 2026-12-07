# eventlog.md conformance tests (section 5, the App's side: every interaction typed into the App;
# command mode itself is the TUI's), and services.md 8 tests 1-17, 19, 20 (the App's check, apply
# and rollback of an LLM edit, and the minimizer), with a fake Services implementation for the
# parts a real service would play (an edit's returned commands, an LLM request in flight:
# commands.md test 147). Skipped: services.md 18 (splitting a reply is the services' 3.11).

from std.os import setenv, unsetenv
from check import expect, expect_eq, expect_int
from num import nbytes, join, substr
from fileio import read_file_bytes
from timeline import AudioCmd
from eventlog import EventLog
from tuning import Registry
from app import App, Outcome
from app_fs import make_dirs, remove_file
from command_llm import minimize_commands
from services_api import (
    Services, ServiceEvent, RecordRequest, LlmRequest, FetchRequest, EV_LLM_COMMANDS,
)

comptime ROOT = "build/tests/evlog"


struct FakeServices(Services):
    """An LLM that answers an edit with preset commands; one request at a time."""
    var in_flight: Bool
    var answer: List[String]
    var pending: List[ServiceEvent]
    var applied: String

    def __init__(out self):
        self.in_flight = False
        self.answer = List[String]()
        self.pending = List[ServiceEvent]()
        self.applied = String()

    def record_busy(mut self) -> Bool:
        return False

    def record_check(mut self, req: RecordRequest) -> String:
        return String()

    def record_start(mut self, req: RecordRequest, mut log: EventLog):
        pass

    def llm_check(mut self, provider: Int, prompt: String, edit: Bool) -> String:
        if self.in_flight:
            if edit:
                return String("already asking LLM; wait for the current answer, then try again")
            return String("already asking LLM")
        return String()

    def llm_start(mut self, req: LlmRequest, mut log: EventLog) -> String:
        self.in_flight = True
        var q = log.line(req.interaction, "App", "Llm", "Ask", req.cause)
        if req.edit:
            _ = log.line(req.interaction, "Llm", "App", "Commands", q)
            var ev = ServiceEvent(EV_LLM_COMMANDS, String())
            ev.commands = self.answer.copy()
            ev.interaction = req.interaction
            ev.cause = req.cause
            self.pending.append(ev^)
        return String("asking claude...")

    def llm_applied(mut self, result: String):
        self.applied = result
        self.in_flight = False

    def clock_in(mut self, device: String):
        pass

    def clock_out(mut self, device: String, bpm: Float64):
        pass

    def clock_out_bpm(mut self, bpm: Float64):
        pass

    def fetch_busy(mut self) -> Bool:
        return False

    def fetch_login_waiting(mut self, req: FetchRequest) -> String:
        return String()

    def fetch_start(mut self, req: FetchRequest, mut log: EventLog) -> String:
        return String("downloading NAM capture → ") + req.name

    def abandon_fetches(mut self):
        pass

    def nam_login(mut self) -> String:
        return String()

    def nam_logout(mut self) -> String:
        return String()

    def nam_search(mut self, query: String) -> String:
        return String()

    def poll(mut self, mut log: EventLog) -> List[ServiceEvent]:
        var out = self.pending.copy()
        self.pending.clear()
        return out^


def field(line: String, name: String) -> String:
    var key = "\"" + name + "\":\""
    var i = line.find(key)
    if i < 0:
        return String()
    var s = i + key.byte_length()
    var e = line.find("\"", s)
    return substr(line, s, e)


def labels(log: EventLog) -> String:
    var out = List[String]()
    for l in log.lines:
        out.append(field(l, "session") + " " + field(l, "label"))
    return join(out, ", ")


def fresh() -> App[]:
    var a = App()
    a.globals_path = String(ROOT) + "/globals.ml"
    a.nam_cache_dir = String(ROOT) + "/nam"
    a.log.keep = True
    return a^


def rows[S: Services](a: App[S]) -> String:
    var parts = List[String]()
    for r in a.rows:
        parts.append(String(r.id) + ":" + r.src)
    return join(parts, " | ")


def main() raises:
    make_dirs(ROOT)
    _ = unsetenv("OPENAI_API_KEY")
    _ = unsetenv("ANTHROPIC_API_KEY")
    _ = unsetenv("CLAUDE_API_KEY")

    # 1: no MAQAM_EVENT_LOG: nothing is written
    _ = unsetenv("MAQAM_EVENT_LOG")
    var a = fresh()
    a.startup()
    expect(not a.log.on, "eventlog 1 off")

    # 2: three interactions
    a = fresh()
    _ = a.execute_line("d bayati 44")
    _ = a.execute_line("bpm 999")
    _ = a.execute_line("q")
    expect_eq(labels(a.log), "1 Command, 1.1 Phrase, 1 Shown, 2 Command, 2 Rejected, 3 Quit, 3.1 Stop", "eventlog 2 lines")
    expect(a.log.lines[0].find("\"fields\":{\"line\":\"d bayati 44\"}") >= 0, "eventlog 2 command fields")
    expect(a.log.lines[1].find("\"fields\":{\"kind\":\"AddPhrase\",\"entry_id\":\"0\"}") >= 0, "eventlog 2 phrase fields: " + a.log.lines[1])
    expect_eq(field(a.log.lines[2], "cause"), field(a.log.lines[0], "ts"), "eventlog 2 Shown cause")

    # 3: a save that cannot write
    a = fresh()
    _ = a.execute_line("d bayati 44")
    a.log.lines.clear()
    _ = a.execute_line("save /nonexistent-dir/x.mq")
    expect_eq(labels(a.log), "2 Session, 2 ReadOrWrite, 2 Failed, 2 LoadFailed", "eventlog 3")
    expect(a.message.startswith("✗ save failed: "), "eventlog 3 message")

    # 4: a load: Resync per audio command, then Loaded, with causes
    a = fresh()
    var o = a.execute_line("load ../../patches/default.mq")
    expect(a.message.startswith("loaded session ← "), "eventlog 4 message: " + a.message)
    var n = len(a.log.lines)
    expect_eq(field(a.log.lines[0], "label"), "Session", "eventlog 4 Session")
    expect_eq(field(a.log.lines[1], "label"), "ReadOrWrite", "eventlog 4 ReadOrWrite")
    expect_eq(field(a.log.lines[2], "label"), "Done", "eventlog 4 Done")
    expect_eq(field(a.log.lines[n - 1], "label"), "Loaded", "eventlog 4 Loaded")
    expect_int(n - 4, len(o.audio), "eventlog 4 one Resync per audio command")
    for i in range(3, n - 1):
        expect_eq(field(a.log.lines[i], "label"), "Resync", "eventlog 4 Resync " + String(i))
        expect_eq(field(a.log.lines[i], "session"), "1." + String(i - 2), "eventlog 4 Resync session")
    expect_eq(field(a.log.lines[1], "cause"), field(a.log.lines[0], "ts"), "eventlog 4 ReadOrWrite cause")
    expect_eq(field(a.log.lines[2], "cause"), field(a.log.lines[1], "ts"), "eventlog 4 Done cause")
    expect_eq(field(a.log.lines[n - 1], "cause"), field(a.log.lines[0], "ts"), "eventlog 4 Loaded cause")
    expect_eq(o.audio[0].name(), "Clear", "eventlog 4 first Clear")
    expect_eq(o.audio[1].name(), "ResetSessionState", "eventlog 4 then ResetSessionState")
    expect_eq(o.audio[len(o.audio) - 1].name(), "SetCurPhrase", "eventlog 4 last SetCurPhrase")

    # 5: ts strictly increasing, session format
    var last = 0
    for l in a.log.lines:
        var t = Int(field(l, "ts"))
        expect(t > last, "eventlog 5 increasing")
        last = t

    # 6: a prompt with no API key
    a = fresh()
    _ = a.execute_line("claude: add d rast 44")
    expect_eq(labels(a.log), "1 Command, 1 Rejected", "eventlog 6")
    expect_eq(a.message, "✗ environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to ask claude to edit", "eventlog 6 message")

    # 7: only declared fields; the log file itself through MAQAM_EVENT_LOG
    var path = String(ROOT) + "/events.jsonl"
    remove_file(path)
    _ = setenv("MAQAM_EVENT_LOG", path, True)
    a = fresh()
    a.startup()
    _ = unsetenv("MAQAM_EVENT_LOG")
    _ = a.execute_line("d bayati 44; vcf bass 900; x 0; nam pin https://example.com/a.nam?sig=SECRET as a")
    var text = String(from_utf8=Span(read_file_bytes(path)))
    expect(text.find("SECRET") < 0, "eventlog 7 no query string")
    expect(text.find("\"label\":\"Fetch\",\"fields\":{\"url\":\"https://example.com/a.nam\",\"name\":\"a\"}") >= 0, "eventlog 7 Fetch")
    for l in text.split("\n"):
        var s = String(l)
        if nbytes(s) == 0:
            continue
        var f = s.find("\"fields\":")
        if f < 0:
            continue
        var lab = field(s, "label")
        var fs = substr(s, f, nbytes(s))
        if lab == "Command":
            expect(fs.startswith("\"fields\":{\"line\":"), "eventlog 7 Command fields")
        elif lab == "Phrase":
            expect(fs.startswith("\"fields\":{\"kind\":"), "eventlog 7 Phrase fields")
        elif lab == "Fetch":
            expect(fs.startswith("\"fields\":{\"url\":"), "eventlog 7 Fetch fields")
        else:
            raise Error("FAILED: eventlog 7 undeclared fields on " + lab)
    remove_file(path)

    # services.md 8: the allowlist (1-14), each command alone as an edit
    var allowed: List[String] = ["d bayati 4444", "e minor 43 r16", "i 0 bpm 140", "sym decay 0.999 drive 2 kanun 0.5 bass 0.5", "vcf mic cut 1200", "cut 800", "pingpong on", "cab vintage", "fx off", "create Foo 1/1 9/8 6/5 4/3", "nam tone3000 12345 as foo", "nam pin https://example.com/a.nam as foo"]
    for c in allowed:
        a = fresh()
        var cmds: List[String] = [c]
        var m = a.apply_llm_commands(cmds, 1, -1)
        expect_eq(m, "LLM applied 1 edit command(s)", "services allowlist " + c)
    a = fresh()
    _ = a.execute_line("d bayati 4444; d rast 4")
    for c in ["j 0 else 1 2", "edit 0 d hijaz 332", "x 0 1", "delete Bayati"]:
        var b = fresh()
        _ = b.execute_line("d bayati 4444; d rast 4")
        var cmds: List[String] = [String(c)]
        expect_eq(b.apply_llm_commands(cmds, 1, -1), "LLM applied 1 edit command(s)", "services allowlist " + String(c))
    a = fresh()
    var nf: List[String] = ["nam foo"]
    expect_eq(a.apply_llm_commands(nf, 1, -1), "✗ LLM returned `nam foo`, but NAM is live input state, not a score edit; import a real .nam file with `nam import FILENAME.nam as name`, then run `nam name` yourself", "services 12")
    for c in ["save", "save x.mq", "load x.mq", "m", "m2", "q", "z 0", "pause", "start", "help", "ls", "audition d rast", "clear", "vol 0.5", "vol mic 0.5", "dry 20", "tuneto a4", "chatgpt: hi"]:
        a = fresh()
        var cmds: List[String] = [String(c)]
        expect_eq(a.apply_llm_commands(cmds, 1, -1), "✗ LLM returned `" + String(c) + "`, but LLM edits cannot run save/load/playback/system commands; ask it for score-edit commands only", "services 13 " + String(c))
    a = fresh()
    var st: List[String] = ["set tempo 180"]
    expect_eq(a.apply_llm_commands(st, 1, -1), "✗ LLM returned `set tempo 180`, which is not valid: unknown pitch 'set'; ask it to return maqam-live commands only", "services 14")
    var ck: List[String] = ["clockin foo"]
    expect_eq(a.apply_llm_commands(ck, 1, -1), "✗ LLM returned `clockin foo`, which is not valid: unknown pitch 'clockin'; ask it to return maqam-live commands only", "services 14 clockin")

    # 15: check-all
    a = fresh()
    _ = a.execute_line("d bayati 4444")
    _ = a.take_audio()
    var c15: List[String] = ["e rast 4", "save"]
    _ = a.apply_llm_commands(c15, 1, -1)
    expect(a.message.find("`save`, but LLM edits cannot run") >= 0, "services 15 message")
    expect_eq(rows(a), "0:d bayati 4444", "services 15 rows")
    expect_int(len(a.take_audio()), 0, "services 15 audio")
    expect_int(a.next_id, 1, "services 15 next id")

    # 16: rollback
    var c16: List[String] = ["e minor 332", "edit 999 d major 332"]
    _ = a.apply_llm_commands(c16, 1, -1)
    expect_eq(a.message, "✗ no phrase id 999; restored the previous phrases, so ask for a simpler edit or try again", "services 16 message")
    expect_eq(rows(a), "0:d bayati 4444", "services 16 rows")
    expect_int(a.next_id, 1, "services 16 next id")
    expect_int(len(a.take_audio()), 0, "services 16 audio")

    # 17: success
    a = fresh()
    var c17: List[String] = ["bpm 140", "d rast 4"]
    _ = a.apply_llm_commands(c17, 1, -1)
    expect_eq(rows(a), "0:bpm 140 | 1:d rast 4", "services 17 rows")
    expect_eq(a.message, "LLM applied 2 edit command(s)", "services 17 message")

    # 19, 20: minimizing
    var reg = Registry()
    var m1: List[String] = ["e minor 43", "e minor 43", "e minor 43", "e minor 43"]
    expect_eq(join(minimize_commands(m1, 7, reg), "; "), "e minor 43 r4", "services 19a")
    var m2: List[String] = ["e minor 332", "d major 332332", "e minor 332", "d major 332332", "e minor 332", "d major 332332"]
    expect_eq(join(minimize_commands(m2, 7, reg), "; "), "e minor 332; d major 332332; j 7 3", "services 19b")
    var m3: List[String] = ["bpm 140", "e minor 332", "d major 332332", "e minor 332", "d major 332332"]
    expect_eq(join(minimize_commands(m3, 7, reg), "; "), "bpm 140; e minor 332; d major 332332; j 8 2", "services 19c")
    var m4: List[String] = ["e minor 332", "bpm 140", "e minor 332", "bpm 140"]
    expect_eq(join(minimize_commands(m4, 7, reg), "; "), "e minor 332; bpm 140; e minor 332; bpm 140", "services 19d")
    var m5: List[String] = ["e minor 43 r2", "e minor 43 r2", "e minor 43 r2", "e minor 43 r2"]
    expect_eq(join(minimize_commands(m5, 5, reg), "; "), "e minor 43 r8", "services 20a")
    var m6: List[String] = ["d rast 4", "d rast 4", "d rast 4"]
    expect_eq(join(minimize_commands(m6, 5, reg), "; "), "d rast 4; d rast 4; d rast 4", "services 20b")
    var m7: List[String] = ["i 0 bpm 90", "d rast 4", "d rast 4", "d rast 4", "d rast 4"]
    expect_eq(join(minimize_commands(m7, 5, reg), "; "), "i 0 bpm 90; d rast 4 r16", "services 20c")
    var m8: List[String] = ["up 0", "a rast 4", "b rast 4", "a rast 4", "b rast 4"]
    expect_eq(join(minimize_commands(m8, 5, reg), "; "), "up 0; a rast 4; b rast 4; j 5 2", "services 20d")
    var m9: List[String] = ["nam pin https://x.test/a.nam as a", "a rast 4", "b rast 4", "a rast 4", "b rast 4"]
    expect_eq(join(minimize_commands(m9, 5, reg), "; "), "nam pin https://x.test/a.nam as a; a rast 4; b rast 4; j 6 2", "services 20e")
    var m10: List[String] = ["e minor 43 r16", "e minor 43 r16", "e minor 43 r16", "e minor 43 r16"]
    expect_int(len(minimize_commands(m10, 5, reg)), 4, "services 20f")

    # an edit through the services seam: Prompt, Ask, Commands, Apply per held command, Applied;
    # and commands.md 147 (a request in flight)
    var f = App[FakeServices]()
    f.globals_path = String(ROOT) + "/globals.ml"
    f.log.keep = True
    f.svc.answer = ["bpm 140", "d rast 4"]
    _ = f.execute_line("claude: add d rast 4")
    expect_eq(f.message, "asking claude...", "llm asking")
    _ = f.execute_line("claude: what is a jins?")
    expect_eq(f.message, "✗ already asking LLM", "commands 147 question")
    _ = f.execute_line("claude: add d rast 44")
    expect_eq(f.message, "✗ already asking LLM; wait for the current answer, then try again", "commands 147 edit")
    f.service_tick()
    expect_eq(f.message, "LLM applied 2 edit command(s)", "llm applied")
    expect_eq(f.svc.applied, "LLM applied 2 edit command(s)", "llm applied reported")
    expect_eq(rows(f), "0:bpm 140 | 1:d rast 4", "llm rows")
    expect_eq(labels(f.log), "1 Prompt, 1 Ask, 1 Commands, 2 Command, 2 Rejected, 3 Command, 3 Rejected, 1.1 Apply, 1.2 Apply, 1.3 Apply, 1 Applied", "llm log")
    expect_int(len(f.take_audio()), 3, "llm audio")

    print("test_eventlog: all expectations met")
