# The App with the live services (services_live.mojo), end to end: services.md 8 tests 15-17 and
# 31 through a real LLM job on the fake network seam (the App checks, applies or rolls back what
# the job returns, and the history records it), 28 (no request without a key), commands.md 147
# (one request in flight); the Prompt branch of the event log (eventlog.md 4) and test 7 (no key
# in any line); services.md 33, 34 and commands.md 102 through the App with a fake `ffmpeg` on a
# private PATH, and the Record branch's lines (services.md 1.12); the clockout replacement order
# of services.md 4.1 and a clockin open failure. Nothing reaches the network: every App gets the
# fake or offline seam right after construction. Files are under build/tests/svclive.

from std.os import setenv, unsetenv, getenv, listdir, remove as os_remove
from std.os.path import exists
from std.pathlib import cwd
from std.ffi import external_call, c_int
from check import expect, expect_eq, expect_int
from num import nbytes, join, substr, cbuf
from fileio import write_file_text, write_file_bytes, read_file_bytes
from eventlog import EventLog
from app import App
from app_fs import make_dirs
from http import Seam, FakeRoute
from http_text import bytes_of
from services_api import EV_MESSAGE, EV_CLOCK_BPM
from timeline import A_SET_BPM
from services_live import LiveServices

comptime ROOT = "build/tests/svclive"
comptime KEY = "sk-test-secret-0123456789"
comptime CLAUDE_URL = "https://api.anthropic.com/v1/messages"
comptime OPENAI_URL = "https://api.openai.com/v1/chat/completions"


def sleep_ms(ms: Int):
    _ = external_call["usleep", c_int](UInt32(ms * 1000))


def chdir(p: String):
    var c = cbuf(p)
    _ = external_call["chdir", c_int](c.unsafe_ptr())
    _ = c^


def sh(cmd: String):
    var c = cbuf(cmd)
    _ = external_call["system", c_int](c.unsafe_ptr())
    _ = c^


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
        out.append(field(l, "label"))
    return join(out, " ")


def fresh(root: String) -> App[LiveServices]:
    var a = App[LiveServices]()
    a.globals_path = root + "/globals.ml"
    a.nam_cache_dir = root + "/nam"
    a.log.keep = True
    a.svc.seam = Seam.fake()
    return a^


def rows(a: App[LiveServices]) -> String:
    var parts = List[String]()
    for r in a.rows:
        parts.append(String(r.id) + ":" + r.src)
    return join(parts, " | ")


def settle(mut a: App[LiveServices], what: String) raises:
    """App ticks until every worker has reported (at most 60 s)."""
    var n = 0
    while a.svc.busy():
        a.service_tick()
        sleep_ms(5)
        n += 1
        if n > 12000:
            raise Error("FAILED: " + what + ": the services did not finish")
    a.service_tick()


def claude_edit_route(cmds: String) -> FakeRoute:
    var r = FakeRoute("POST", CLAUDE_URL, 200)
    r.chunks.append(bytes_of("{\"content\":[{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"apply_maqam_commands\",\"input\":{\"commands\":" + cmds + "}}]}"))
    return r^


def no_key_in_log(a: App[LiveServices], name: String) raises:
    for l in a.log.lines:
        expect(l.find(KEY) < 0, name + ": the API key is in an event log line")


# ---------------------------------------------------------------- LLM (services.md 3)

def test_llm() raises:
    var root = String(ROOT) + "/llm"
    make_dirs(root)
    _ = setenv("ANTHROPIC_API_KEY", KEY, True)
    _ = unsetenv("OPENAI_API_KEY")

    # 17: success; the Prompt branch; 31 the history of an applied edit
    var a = fresh(root)
    a.svc.seam.add_route(claude_edit_route("[\"bpm 140\", \"d rast 4\"]"))
    _ = a.execute_line("claude: make it faster")
    expect_eq(a.message, "asking claude for edits...", "27 waiting message")
    # commands.md 147: one request in flight (its result is not collected before the next tick)
    _ = a.execute_line("claude: what is a jins?")
    expect_eq(a.message, "✗ already asking LLM", "147 question while in flight")
    _ = a.execute_line("claude: add d rast")
    expect_eq(a.message, "✗ already asking LLM; wait for the current answer, then try again", "147 edit while in flight")
    settle(a, "17")
    expect_eq(rows(a), "0:bpm 140 | 1:d rast 4", "17 rows")
    expect_eq(a.message, "LLM applied 2 edit command(s)", "17 message")
    var lb = labels(a.log)
    expect(lb.startswith("Prompt Ask Command Rejected Command Rejected Commands Apply"), "17 Prompt branch lines: " + lb)
    expect(lb.endswith("Applied"), "17 ends Applied: " + lb)
    expect_int(a.svc.history_len(), 2, "31 one exchange")
    expect_eq(a.svc.history_at(0).role, "user", "31 user role")
    expect(a.svc.history_at(0).content.startswith("User wants this edit:\nmake it faster\n\n"), "31 user is the edit prompt")
    expect_eq(a.svc.history_at(1).content, "Tool returned commands:\nbpm 140\nd rast 4\n\nApplication result:\nLLM applied 2 edit command(s)", "31 assistant")
    var body = a.svc.seam.shared[].bodies[0]
    expect(body.find(KEY) < 0, "secret: the key is not in the body")
    expect(a.svc.seam.shared[].log[0].find("x-api-key: " + KEY) >= 0, "the key goes in the header")
    no_key_in_log(a, "eventlog 7 (17)")

    # 15: check-all: nothing applied, nothing sent
    var b = fresh(root)
    _ = b.execute_line("d bayati 4444")
    _ = b.take_audio()
    b.svc.seam.add_route(claude_edit_route("[\"e rast 4\", \"save\"]"))
    _ = b.execute_line("claude: add e rast")
    settle(b, "15")
    expect_eq(b.message, "✗ LLM returned `save`, but LLM edits cannot run save/load/playback/system commands; ask it for score-edit commands only", "15 message")
    expect_eq(rows(b), "0:d bayati 4444", "15 rows")
    expect_int(len(b.take_audio()), 0, "15 nothing sent")
    expect_int(b.next_id, 1, "15 next id")
    expect(labels(b.log).endswith("Commands RolledBack"), "15 RolledBack: " + labels(b.log))
    expect(b.svc.history_at(1).content.endswith("Application result:\n" + b.message), "3.6 refused edit keeps its exchange")

    # 16: rollback, with E taken from the command itself
    var e_app = fresh(root)
    _ = e_app.execute_line("edit 999 d major 332")
    var E = e_app.message
    expect(E.startswith("✗ "), "16 E is an error")
    var c = fresh(root)
    _ = c.execute_line("d bayati 4444")
    _ = c.take_audio()
    c.svc.seam.add_route(claude_edit_route("[\"e minor 332\", \"edit 999 d major 332\"]"))
    _ = c.execute_line("claude: change it")
    settle(c, "16")
    expect_eq(c.message, E + "; restored the previous phrases, so ask for a simpler edit or try again", "16 message")
    expect_eq(rows(c), "0:d bayati 4444", "16 rows")
    expect_int(c.next_id, 1, "16 next id")
    expect_int(len(c.take_audio()), 0, "16 nothing sent")
    expect(labels(c.log).find("Apply ") < 0, "16 no Apply")

    # a question: Answer, Explained, the cleaned answer, its exchange
    var q = fresh(root)
    var rq = FakeRoute("POST", CLAUDE_URL, 200)
    rq.chunks.append(bytes_of("{\"content\":[{\"type\":\"text\",\"text\":\"a jins is  a\\n\\n tetrachord\"}]}"))
    q.svc.seam.add_route(rq^)
    _ = q.execute_line("claude: what is a jins?")
    expect_eq(q.message, "asking claude...", "question waiting message")
    settle(q, "question")
    expect_eq(q.message, "a jins is a\ntetrachord", "question answer")
    expect(labels(q.log).endswith("Prompt Ask Answer Explained"), "question lines: " + labels(q.log))
    expect_eq(q.svc.history_at(0).content, "what is a jins?", "question history user")

    # 30 through the App: a failed request, LlmFailed, AskFailed, no history
    var f = fresh(root)
    var r401 = FakeRoute("POST", CLAUDE_URL, 401)
    r401.chunks.append(bytes_of("{\"error\":{\"message\":\"invalid  x-api-key\"}}"))
    f.svc.seam.add_route(r401^)
    _ = f.execute_line("claude: what is sym?")
    settle(f, "30")
    expect_eq(f.message, "✗ LLM HTTP 401: invalid x-api-key; check the API key, model name, and account access, then try again", "30 message")
    expect(labels(f.log).endswith("Prompt Ask LlmFailed AskFailed"), "30 lines: " + labels(f.log))
    expect_int(f.svc.history_len(), 0, "30 no history")

    # 28: no key, no request (the seam counts every attempt)
    _ = setenv("ANTHROPIC_API_KEY", "", True)
    _ = unsetenv("CLAUDE_API_KEY")
    var k = fresh(root)
    _ = k.execute_line("claude: what is a jins?")
    expect_eq(k.message, "✗ environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to talk to claude", "28 claude")
    _ = k.execute_line("chatgpt: add sym")
    expect_eq(k.message, "✗ environment variable OPENAI_API_KEY needs to be set to ask chatgpt to edit", "28 chatgpt")
    expect_int(k.svc.seam.attempts(), 0, "28 no request")
    expect_eq(labels(k.log), "Command Rejected Command Rejected", "eventlog 6 no Prompt, no Ask")
    _ = unsetenv("ANTHROPIC_API_KEY")


# ---------------------------------------------------------------- recording (services.md 1)

comptime FAKE = """#!/bin/sh
if [ "$1" = "-version" ]; then exit 0; fi
if [ "$(cat "$FAKE_MODE")" = ok ]; then
  for last; do :; done
  : > "$last"
  exit 0
fi
echo "fake ffmpeg failure" >&2
exit 1
"""


def files_here(suffix: String) raises -> Int:
    var n = 0
    for name in listdir("."):
        if name.endswith(suffix):
            n += 1
    return n


def test_record() raises:
    var root = String(cwd()) + "/" + ROOT + "/rec"
    sh("rm -rf '" + root + "'")
    for d in [root, root + "/bin", root + "/empty", root + "/tmp", root + "/work"]:
        make_dirs(d)
    write_file_text(root + "/bin/ffmpeg", FAKE)
    _ = external_call["chmod", c_int](cbuf(root + "/bin/ffmpeg").unsafe_ptr(), c_int(0o755))
    var old_path = getenv("PATH")
    _ = setenv("FAKE_MODE", root + "/mode", True)
    _ = setenv("TMPDIR", root + "/tmp", True)
    write_file_text(root + "/mode", "ok")
    chdir(root + "/work")

    # 33: rejected before anything starts
    var a = fresh(root)
    _ = a.execute_line("m")
    expect_eq(a.message, "✗ nothing to record; add a phrase first, then run m again", "33 empty")
    expect(not a.svc.busy(), "33 no worker")
    _ = a.execute_line("bpm 90")
    _ = a.execute_line("m")
    expect_eq(a.message, "✗ no musical phrases to render; add a non-control phrase first, then run m again", "33 bpm only")
    expect(not a.svc.busy(), "33 bpm only: no worker")
    expect_int(len(listdir(".")), 0, "33 no file created")
    expect_int(len(listdir(root + "/tmp")), 0, "33 no temp dir")

    # 34: no ffmpeg on PATH
    _ = setenv("PATH", root + "/empty", True)
    var b = fresh(root)
    _ = b.execute_line("d rast 4")
    _ = b.execute_line("m")
    expect_eq(b.message, "✗ video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again", "34 message")
    expect(not b.svc.busy(), "34 no worker")
    expect(labels(b.log).endswith("Command Rejected"), "34 a rejected Command: " + labels(b.log))

    # commands.md 102 and services.md 1.12: a recording through the App
    _ = setenv("PATH", root + "/bin:" + old_path, True)
    var c = fresh(root)
    _ = c.execute_line("d bayati 44")
    _ = c.execute_line("m3")
    expect_eq(c.message, "◉ rendering 3×…", "102 m3")
    var d = fresh(root)
    _ = d.execute_line("d bayati 44")
    _ = d.execute_line("mic")
    expect_eq(d.message, "◉ rendering 1×…", "102 mic")
    _ = d.execute_line("m3")
    expect_eq(d.message, "✗ already rendering", "102 already rendering")
    var pr = d.svc.progress()
    expect(pr.recording, "terminal 3.7 progress while rendering")
    settle(c, "102 m3")
    settle(d, "102 mic")
    expect(c.message.startswith("saved → ./maqam-") and c.message.endswith(".mp4"), "36 saved message: " + c.message)
    var path = substr(c.message, nbytes("saved → "), nbytes(c.message))
    expect(exists(path), "36 the mp4 exists")
    expect_eq(c.svc.progress().last_recording, path, "services 5.3 last recording")
    expect_int(files_here(".partial.mp4"), 0, "36 no partial left")
    var lc = labels(c.log)
    expect(lc.endswith("Record Render Encode Encoded WriteMp4 Written Saved RecordDone"), "1.12 success lines: " + lc)
    var saved_line = String()
    for l in c.log.lines:
        if field(l, "label") == "Saved":
            saved_line = l
    expect(saved_line.find("\"fields\":{\"path\":\"" + path + "\"}") >= 0, "1.12 Saved path: " + saved_line)
    expect(d.message.startswith("saved → ./maqam-"), "mic saved: " + d.message)
    # a new m is accepted once the result was shown (1.11)
    _ = d.execute_line("m")
    expect_eq(d.message, "◉ rendering 1×…", "1.11 a new m after the result")
    settle(d, "second m")
    sh("rm -f ./maqam-*.mp4")

    # ffmpeg fails: EncodeFailed, RenderFailed, RecordFailed; no mp4 left
    write_file_text(root + "/mode", "fail")
    var e = fresh(root)
    _ = e.execute_line("d rast 4")
    _ = e.execute_line("m")
    settle(e, "37")
    expect(e.message.startswith("✗ ffmpeg failed to create MP4; read "), "37 message: " + e.message)
    expect(labels(e.log).endswith("Record Render Encode EncodeFailed RenderFailed RecordFailed"), "1.12 failure lines: " + labels(e.log))
    expect_int(files_here(".mp4"), 0, "1.11 no mp4 or partial")

    chdir(root + "/../../../..")
    _ = setenv("PATH", old_path, True)
    _ = unsetenv("TMPDIR")
    sh("rm -rf '" + root + "'")


# ---------------------------------------------------------------- MIDI clock (services.md 4.1)

def poll_until(mut s: LiveServices, mut log: EventLog, want_prefix: String, what: String) raises -> String:
    var n = 0
    while n < 2000:
        var evs = s.poll(log)
        for ev in evs:
            if ev.kind == EV_MESSAGE and ev.text.startswith(want_prefix):
                return ev.text
        sleep_ms(2)
        n += 1
    raise Error("FAILED: " + what + ": no message starting " + want_prefix)


def test_clock() raises:
    var root = String(ROOT) + "/clock"
    make_dirs(root)
    var log = EventLog()
    var s = LiveServices()
    s.seam = Seam.offline()
    s.clock_in("/nonexistent/midi")
    var m = poll_until(s, log, "✗ clockin", "4.1 clockin open failure")
    expect(m.startswith("✗ clockin: cannot open /nonexistent/midi: "), "4.1 clockin message: " + m)
    expect(m.find("No such file") >= 0, "4.1 OS error text: " + m)
    # clockout replacement: the old worker has written 0xFC and exited when the new one starts
    var dev = root + "/midi-out"
    var dev2 = root + "/midi-out2"
    write_file_text(dev, "")
    write_file_text(dev2, "")
    s.clock_out(dev, 240.0)
    expect(s.cout.value().job().start_bpm == 240.0, "4.3 clockout starts from the bpm it is handed")
    sleep_ms(30)
    s.clock_out(dev2, 0.5)
    expect(s.cout.value().job().start_bpm == 1.0, "4.3 bpm = max(App bpm, 1)")
    var data = read_file_bytes(dev)
    expect(len(data) > 3, "4.3 bytes written")
    expect(data[0] == 0xFA, "4.3 first byte Start")
    expect(data[1] == 0xF8, "4.3 then Timing Clock")
    expect(data[len(data) - 1] == 0xFC, "4.1 the replaced clockout wrote Stop last, before the call returned")
    sleep_ms(30)
    var data2 = read_file_bytes(dev2)
    expect(len(data2) > 0 and data2[0] == 0xFA, "4.1 the new clockout starts with Start")
    # clockin from a file of timing bytes: a tempo reaches the App (EV_CLOCK_BPM), clamped
    var src = root + "/midi-in"
    var raw = List[UInt8]()
    for _ in range(20):
        raw.append(0xF8)
    write_file_bytes(src, raw)
    s.clock_in(src)
    var got = False
    var v: Float64 = 0.0
    for _ in range(1000):
        var evs = s.poll(log)
        for ev in evs:
            if ev.kind == EV_CLOCK_BPM:
                got = True
                v = ev.value
        if got:
            break
        sleep_ms(2)
    expect(got, "4.2 a clockin tempo is published")
    expect(v >= 20.0 and v <= 400.0, "4.2 clamped to 20..400: " + String(v))
    expect_int(len(log.lines), 0, "eventlog 4: clockin tempo is not logged")


def test_clock_app() raises:
    """4.3 through the App: clockout starts from the App's current bpm; 4.2: a clockin tempo is
    sent to Audio as SetBpm, not logged, and changes neither the timeline nor the App's bpm."""
    var root = String(ROOT) + "/clockapp"
    make_dirs(root)
    var a = fresh(root)
    _ = a.execute_line("bpm 90")
    var dev = root + "/midi-out"
    write_file_text(dev, "")
    _ = a.execute_line("clockout " + dev)
    expect_eq(a.message, "clock → " + dev, "4.1 clockout message")
    expect(a.svc.cout.value().job().start_bpm == 90.0, "4.3 clockout starts from the App's bpm 90")
    var src = root + "/midi-in"
    var raw = List[UInt8]()
    for _ in range(20):
        raw.append(0xF8)
    write_file_bytes(src, raw)
    _ = a.execute_line("clockin " + src)
    _ = a.take_audio()
    var nlines = len(a.log.lines)
    var nrows = len(a.rows)
    var got = False
    var v: Float64 = 0.0
    for _ in range(1000):
        a.service_tick()
        var cmds = a.take_audio()
        for c in cmds:
            if c.kind == A_SET_BPM:
                got = True
                v = c.f
            else:
                raise Error("FAILED: 4.2 only SetBpm is sent, got " + c.name())
        if got:
            break
        sleep_ms(2)
    expect(got, "4.2 the App sends SetBpm for a clockin tempo")
    expect(v >= 20.0 and v <= 400.0, "4.2 the tempo clamped: " + String(v))
    expect_int(len(a.log.lines), nlines, "4.2 not logged")
    expect_int(len(a.rows), nrows, "4.2 the timeline is unchanged")
    expect(a.bpm == 90.0, "4.2 the App's bpm is unchanged")


def main() raises:
    test_llm()
    test_record()
    test_clock()
    test_clock_app()
    print("test_services_live: ok")
