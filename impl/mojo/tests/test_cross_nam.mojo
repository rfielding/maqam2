# NAM across the App, the live services and the engine: nam.md 11 C16 (session rows and the escape
# counterexample, offline), C18 (tests do not reach out: a session load, `nam login`, `nam search`
# through the offline seam), C21 (one fetch at a time through the App), C22 (the typed commands
# and rows the other tests do not check), C23 (session NAM order, with the engine playing row 0),
# C27 (session NAM lines and the load message); the Fetch branch of the event log (nam.md 8) for a
# load, an import and a failed download on the fake seam; services.md 3.12 / nam.md 2.4 step 5 (a
# capture fetched by a rolled-back LLM edit is cached, not installed). Offline and fake seams
# only; files under build/tests/xnam.

from std.os import setenv, unsetenv, listdir
from std.os.path import exists
from std.memory import ArcPointer
from std.ffi import external_call, c_int
from check import expect, expect_eq, expect_int, expect_near
from num import nbytes, join, substr, cbuf
from fileio import write_file_text, write_file_bytes, read_file_bytes
from eventlog import EventLog
from timeline import AudioCmd, A_ADD_PHRASE, A_SET_NAM_ENABLED, A_SET_NAM_GAIN, A_SET_NAM_INPUT, A_SET_NAM_MODEL
from settings import ROUTE_RIGHT
from engine import Engine
from nam import NamModel
from app import App
from app_fs import make_dirs
from http import Seam, FakeRoute
from http_text import bytes_of
from tone3000 import TokenEnv
from services_live import LiveServices
from nam_cache import part_path

comptime ROOT = "build/tests/xnam"
comptime BENCH = "../../patches/bench-a2.nam"
comptime TOKEN = "t3k-test-token-secret-42"


def sleep_ms(ms: Int):
    _ = external_call["usleep", c_int](UInt32(ms * 1000))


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


def fresh(root: String, offline: Bool) -> App[LiveServices]:
    var a = App[LiveServices]()
    a.globals_path = root + "/globals.ml"
    a.nam_cache_dir = root + "/nam"
    a.log.keep = True
    a.svc.seam = Seam.offline() if offline else Seam.fake()
    a.svc.te = TokenEnv(root + "/no-auth.json")
    return a^


def rows(a: App[LiveServices]) -> String:
    var parts = List[String]()
    for r in a.rows:
        parts.append(String(r.id) + ":" + r.src)
    return join(parts, " | ")


def kinds(cmds: List[AudioCmd]) -> String:
    var out = List[String]()
    for c in cmds:
        out.append(c.name())
    return join(out, " ")


def settle(mut a: App[LiveServices], what: String) raises:
    var n = 0
    while a.svc.busy():
        a.service_tick()
        sleep_ms(5)
        n += 1
        if n > 12000:
            raise Error("FAILED: " + what + ": the services did not finish")
    a.service_tick()


def session(path: String, body: String) raises:
    write_file_text(path, "MAQAM_SESSION_V3\n" + body)


def wavenet(config: String, weights: String) -> String:
    return "{\"version\":\"0.5.4\",\"architecture\":\"WaveNet\",\"config\":" + config + ",\"weights\":" + weights + "}"


def a1(fields: String) -> String:
    return "{\"layers\":[{\"input_size\":1,\"condition_size\":1,\"gated\":false,\"head_bias\":false," + fields + "}],\"head\":null,\"head_scale\":1.0}"


def wts(n: Int) -> String:
    var s = String("[")
    for i in range(n):
        if i > 0:
            s += ","
        s += String(Float64(2 * (i % 18) - 17) / 40.0)
    return s + "]"


def c1_text() -> String:
    return wavenet(a1("\"channels\":1,\"head_size\":1,\"kernel_size\":1,\"dilations\":[1],\"activation\":\"ReLU\""), "[1, 2, 0, 0, 1, 0, 1, 1]")


def c3_text() -> String:
    return wavenet(a1("\"channels\":1,\"head_size\":1,\"kernel_size\":2,\"dilations\":[1],\"activation\":\"Tanh\",\"gated\":true"), wts(13))


# ---------------------------------------------------------------- C13, C17 typed in the app

def test_c13_c17() raises:
    var root = String(ROOT) + "/c13"
    sh("rm -rf '" + root + "'")
    make_dirs(root + "/nam")
    var a = fresh(root, True)
    var cache = root + "/nam"
    write_file_text(cache + "/bad.nam", c1_text().replace("[1, 2, 0, 0, 1, 0, 1, 1]", "[1, 2, 0, 0, 1, 0, 1]"))
    _ = a.execute_line("nam bad")
    settle(a, "C13 nam bad")
    expect_eq(a.message, "✗ NAM could not load " + cache + "/bad.nam: weight count mismatch: config implies 8 weights, file has 7; use a supported A1/A2 .nam file", "C13 app message")
    expect_int(len(a.rows), 0, "C13 adds no timeline row")
    expect(not a.nam_has_model, "C13 installs nothing")
    # C17 offline: the pin targets up.nam.part, keeps its row, fails with the offline message
    var b = fresh(root, True)
    _ = b.execute_line("nam pin https://x.test/a.nam as ../up")
    expect_eq(rows(b), "0:nam pin https://x.test/a.nam as up", "C17 row")
    settle(b, "C17 offline")
    expect(b.message.endswith("request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again; check the URL, network connection, or download the .nam file manually and run `nam import FILENAME.nam as up`"), "C17 message: " + b.message)
    expect_int(b.svc.seam.attempts(), 1, "C17 one attempt through the seam")
    var all = join(b.log.lines, "\n")
    expect(all.find("\"name\":\"up\"") >= 0, "C17 the fetch is named up: " + all)
    expect_eq(part_path(cache, "up"), cache + "/up.nam.part", "C17 the fetch's staging file")
    expect(not exists(cache + "/up.nam.part") and not exists(cache + "/up.nam"), "C17 nothing left in the cache")
    # C17 cached: installs C1 without any network attempt
    write_file_text(cache + "/up.nam", c1_text())
    var c = fresh(root, True)
    _ = c.execute_line("nam pin https://x.test/a.nam as ../up")
    settle(c, "C17 cached")
    expect_int(c.svc.seam.attempts(), 0, "C17 cached: no network attempt")
    expect_eq(c.message, "NAM input amp loaded ← " + cache + "/up.nam (48000 Hz model; set your audio device to that rate if it sounds wrong)", "C17 cached message")
    expect(c.nam_has_model, "C17 cached: installed")


# ---------------------------------------------------------------- C16

def test_c16() raises:
    var root = String(ROOT) + "/c16"
    sh("rm -rf '" + root + "'")
    make_dirs(root)
    write_file_text(root + "/auth.json", "{\"access_token\":\"" + TOKEN + "\",\"refresh_token\":null,\"expires_at\":99999999999,\"client_id\":\"c\"}")
    session(root + "/s.mq", "N|0|nam tone3000 41179 as ../../evil\nN|1|nam gain 0.5\nN|2|nam input right\n")
    var a = fresh(root, True)
    a.svc.te = TokenEnv(root + "/auth.json")
    _ = a.execute_line("load " + root + "/s.mq")
    expect_eq(a.message, "loaded session ← " + root + "/s.mq; downloading TONE3000 tone 41179 → evil", "C16 load message")
    var cmds = a.take_audio()
    var gain_ok = False
    var route_ok = False
    for c in cmds:
        if c.kind == A_SET_NAM_GAIN and c.f == 0.5:
            gain_ok = True
        if c.kind == A_SET_NAM_INPUT and c.i == ROUTE_RIGHT:
            route_ok = True
    expect(gain_ok and route_ok, "C16 gain 0.5, route right sent: " + kinds(cmds))
    settle(a, "C16")
    expect_eq(a.message, "✗ request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again", "C16 message")
    expect(a.message.find(TOKEN) < 0, "C16 no token in the message")
    for l in a.log.lines:
        expect(l.find(TOKEN) < 0, "C16 no token in the log")
    expect(not exists(root + "/nam"), "C16 no cache dir, no .part, no file")
    expect(not exists(root + "/evil.nam") and not exists("evil.nam"), "C16 nothing escaped")
    expect(not a.nam_has_model and a.nam_enabled, "C16 enabled, no model")
    expect_eq(a.svc.nam_status_word(), "error", "C16 NAM status error")
    _ = a.execute_line("save " + root + "/out.mq")
    var saved = String(unsafe_from_utf8=read_file_bytes(root + "/out.mq"))
    expect(saved.find("N|0|nam tone3000 41179 as evil\n") >= 0 and saved.find("N|1|nam gain 0.5\n") >= 0 and saved.find("N|2|nam input right\n") >= 0, "C16 save: " + saved)


# ---------------------------------------------------------------- C18

def test_c18() raises:
    var root = String(ROOT) + "/c18"
    sh("rm -rf '" + root + "'")
    make_dirs(root)
    var a = fresh(root, True)
    _ = a.execute_line("load ../../patches/nama2.mq")
    var ids = List[Int]()
    for r in a.rows:
        ids.append(r.id)
    expect(13 in ids and 14 in ids and 15 in ids, "C18 rows N 13, 14, 15")
    # nam.md 1.4: the load's NAM detail is the first message of the fetch it starts (here a login)
    expect_eq(a.message, "loaded session ← ../../patches/nama2.mq; TONE3000 login opened in your browser; maqam-live is still running", "C18 load message names the login")
    var cmds = a.take_audio()
    var gain_ok = False
    var route_ok = False
    for c in cmds:
        if c.kind == A_SET_NAM_GAIN and c.f == 0.5:
            gain_ok = True
        if c.kind == A_SET_NAM_INPUT and c.i == ROUTE_RIGHT:
            route_ok = True
    expect(gain_ok and route_ok, "C18 gain 0.5, route right")
    expect_eq(a.svc.nam_status_word(), "login", "C18 a login starts (4.5 step 1)")
    settle(a, "C18 load")
    expect_eq(a.message, "✗ TONE3000 login failed: network disabled (MAQAM_OFFLINE)", "C18 login message")
    expect_eq(a.svc.nam_status_word(), "error", "C18 NAM status error")
    var att = a.svc.seam.attempts()
    expect(att > 0, "C18 the seam counts the attempt")
    expect_int(a.svc.seam.shared[].browser_opens, 0, "C18 no browser")
    _ = a.execute_line("nam login")
    expect_eq(a.message, "TONE3000 login opened in your browser; maqam-live is still running", "C18 nam login starts")
    # nam.md 4.5 step 1 / 8: a tone3000 without a token while a login waits is a Command
    # interaction: its row's AddPhrase, then Shown; no Fetch, nothing fetched
    var before = len(a.log.lines)
    var nrows = len(a.rows)
    _ = a.execute_line("nam tone3000 45896 as mesa")
    expect_eq(a.message, "TONE3000 login is already waiting in the browser", "4.5 login already waiting")
    expect_int(len(a.rows), nrows + 1, "4.5 the row is added like any accepted load")
    var got = List[String]()
    for i in range(before, len(a.log.lines)):
        var l = field(a.log.lines[i], "label")
        if l == "Phrase":
            l = l + ":" + field(a.log.lines[i], "kind")
        got.append(l)
    expect_eq(join(got, " "), "Command Phrase:AddPhrase Shown", "nam.md 8 a Command interaction")
    expect(not a.svc.fetch_busy(), "4.5 nothing fetched")
    settle(a, "C18 login")
    expect_eq(a.message, "✗ TONE3000 login failed: network disabled (MAQAM_OFFLINE)", "C18 nam login")
    _ = a.execute_line("nam search Fender clean")
    expect_eq(a.message, "searching for NAM captures: Fender clean…", "C18 search starts")
    settle(a, "C18 search")
    expect(a.message.startswith("✗ NAM search failed for `Fender clean`: network disabled (MAQAM_OFFLINE)"), "C18 search: " + a.message)
    expect(a.svc.seam.attempts() > att + 1, "C18 every attempt through the seam")


# ---------------------------------------------------------------- C21, the Fetch branch, rollback

def bench_route(url: String) raises -> FakeRoute:
    var r = FakeRoute("GET", url, 200)
    r.chunks.append(read_file_bytes(BENCH))
    return r^


def test_fetch() raises:
    var root = String(ROOT) + "/fetch"
    sh("rm -rf '" + root + "'")
    make_dirs(root)
    # a URL load through the fake seam: the whole Fetch branch
    var a = fresh(root, False)
    a.svc.seam.add_route(bench_route("https://x.test/a.nam"))
    _ = a.execute_line("nam pin https://x.test/a.nam as a")
    expect_eq(a.message, "downloading NAM capture → a", "2.4 step 1 message")
    expect_eq(a.svc.nam_status_word(), "downloading", "2.4 status downloading")
    # C21: a second fetch while one runs (its result is collected only at the next tick)
    _ = a.execute_line("nam pin https://x.test/b.nam as b")
    expect_eq(a.message, "✗ NAM download already running; wait for it to finish, then run the command again", "C21 pin")
    _ = a.execute_line("nam tone3000 5 as t")
    expect_eq(a.message, "✗ NAM download already running; wait for it to finish, then run the command again", "C21 tone3000")
    expect_eq(rows(a), "0:nam pin https://x.test/a.nam as a", "C21 no rows added")
    _ = a.take_audio()
    settle(a, "fetch")
    expect_eq(a.message, "NAM input amp loaded ← " + root + "/nam/a.nam (48000 Hz model; set your audio device to that rate if it sounds wrong)", "2.4 step 5 message")
    expect(exists(root + "/nam/a.nam") and not exists(root + "/nam/a.nam.part"), "2.4 cached, no .part")
    expect_eq(kinds(a.take_audio()), "SetNamModel", "SetNamModel after the rename")
    expect(a.nam_has_model and a.nam_enabled, "installed")
    var lb = labels(a.log)
    expect(lb.startswith("Fetch Phrase Download"), "nam.md 8 Fetch lines: " + lb)
    expect(lb.endswith("Model CacheWrite Cached NamModel NamLoaded"), "nam.md 8 Fetch end: " + lb)
    expect_eq(a.svc.nam_status_word(), "", "status back to the App's view")
    # an import: cached, not loaded
    var b = fresh(root, False)
    b.svc.seam.add_route(bench_route("https://x.test/b.nam"))
    _ = b.execute_line("nam import https://x.test/b.nam as b")
    settle(b, "import")
    expect_eq(b.message, "NAM capture downloaded: b", "import message")
    expect(labels(b.log).endswith("Fetch Download Model CacheWrite Cached NamCached"), "import lines: " + labels(b.log))
    expect_int(len(b.rows), 0, "import adds no row")
    expect(not b.nam_has_model, "import loads nothing")
    # a failed download (no route): DownloadFailed, NamFailed, status error, the row kept
    var c = fresh(root, False)
    _ = c.execute_line("nam pin https://x.test/missing.nam as m")
    settle(c, "failed fetch")
    expect(c.message.startswith("✗ NAM download failed from https://x.test/missing.nam: "), "failure message: " + c.message)
    expect(labels(c.log).endswith("Download DownloadFailed NamFailed"), "failure lines: " + labels(c.log))
    expect_eq(c.svc.nam_status_word(), "error", "failure status")
    expect_int(len(c.rows), 1, "a failed fetch keeps its row")
    expect(not exists(root + "/nam/m.nam.part"), "no .part left")
    # services.md 3.12: a pin started by an edit that is then rolled back is cached, not installed
    _ = setenv("ANTHROPIC_API_KEY", "k-test", True)
    var d = fresh(root, False)
    unsetenv_quiet()
    d.svc.seam.add_route(bench_route("https://x.test/p.nam"))
    var rc = FakeRoute("POST", "https://api.anthropic.com/v1/messages", 200)
    rc.chunks.append(bytes_of("{\"content\":[{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"apply_maqam_commands\",\"input\":{\"commands\":[\"nam pin https://x.test/p.nam as p\",\"edit 999 d major 332\"]}}]}"))
    d.svc.seam.add_route(rc^)
    _ = d.execute_line("claude: add an amp")
    settle(d, "rolled-back pin")
    expect_eq(d.message, "NAM capture downloaded: p", "3.12 cached, not installed")
    expect_int(len(d.rows), 0, "3.12 the row is gone with the edit")
    for cmd in d.take_audio():
        expect(cmd.kind != A_SET_NAM_MODEL, "3.12 nothing installed")
    expect(exists(root + "/nam/p.nam"), "3.12 the capture is in the cache")
    expect(labels(d.log).find("Fetch") < 0 and labels(d.log).find("Download") < 0, "nam.md 8 an edit's fetch logs no Fetch lines")
    # nam.md 1.4: a session load abandons a fetch in flight: its result is never installed
    var e = fresh(root, False)
    e.svc.seam.add_route(bench_route("https://x.test/q.nam"))
    _ = e.execute_line("nam pin https://x.test/q.nam as q")
    session(root + "/empty.mq", "P|0|1|d rast 4\n")
    _ = e.execute_line("load " + root + "/empty.mq")
    settle(e, "abandoned fetch")
    for cmd in e.take_audio():
        expect(cmd.kind != A_SET_NAM_MODEL, "1.4 an abandoned fetch installs nothing")
    expect(not e.nam_has_model, "1.4 no model")
    expect(labels(e.log).find("NamFailed") >= 0, "the abandoned Fetch interaction is answered")


def unsetenv_quiet():
    _ = unsetenv("ANTHROPIC_API_KEY")


# ---------------------------------------------------------------- C22 (the cases no other test checks)

def test_c22() raises:
    var root = String(ROOT) + "/c22"
    sh("rm -rf '" + root + "'")
    make_dirs(root)
    var a = fresh(root, True)
    _ = a.execute_line("nam gain 2.25")
    expect_eq(a.message, "NAM input gain 2.25", "C22 gain 2.25")
    _ = a.execute_line("nam gain 101")
    expect_eq(a.message, "✗ NAM gain 101 out of range 0..100; use nam gain <0..100>", "C22 gain 101")
    _ = a.execute_line("nam gain nan")
    expect_eq(a.message, "✗ bad NAM gain 'nan'; type a number from 0 to 100", "C22 gain nan")
    _ = a.execute_line("nam gain 1e40")
    expect_eq(a.message, "✗ NAM gain inf out of range 0..100; use nam gain <0..100>", "C22 gain 1e40")
    _ = a.execute_line("nam input L")
    expect_eq(a.message, "NAM input → left", "C22 input L")
    _ = a.execute_line("nam off")
    expect_eq(a.message, "NAM input amp off", "C22 off")
    _ = a.execute_line("nam3 off")
    expect_eq(a.message, "NAM input amp off", "C22 nam3 off")
    expect_eq(rows(a), "0:nam gain 2.25 | 1:nam input left | 2:nam off | 3:nam off", "C22 rows")
    var n = len(a.rows)
    _ = a.execute_line("nam")
    expect(a.message.startswith("✗ usage: nam"), "C22 bare nam usage: " + a.message)
    _ = a.execute_line("nam tone3000 12 as")
    expect_eq(a.message, "✗ usage: nam tone3000 <tone-id> as <name>", "C22 tone3000 no name")
    _ = a.execute_line("nam tone3000 x as y")
    expect_eq(a.message, "✗ TONE3000 tone ID must be a number", "C22 tone3000 x")
    _ = a.execute_line("nam pin ftp://a as b")
    expect_eq(a.message, "✗ nam pin requires a direct http(s) model URL", "C22 pin ftp")
    expect_int(len(a.rows), n, "C22 rejected commands add no row")


# ---------------------------------------------------------------- C23, C27

def test_sessions() raises:
    var root = String(ROOT) + "/c23"
    sh("rm -rf '" + root + "'")
    make_dirs(root + "/nam")
    write_file_text(root + "/nam/a.nam", c1_text())
    write_file_text(root + "/nam/b.nam", c3_text())
    session(root + "/s.mq", "N|0|nam a\nN|1|nam b\nN|2|nam off\n")
    var a = fresh(root, True)
    _ = a.execute_line("load " + root + "/s.mq")
    expect_eq(a.message, "loaded session ← " + root + "/s.mq", "C23 message")
    expect(not a.nam_enabled and a.nam_has_model, "C23 enabled false")
    expect_eq(a.nam_status(), "bypass", "C23 status bypass")
    var cmds = a.take_audio()
    var models = 0
    var e = Engine(48000.0, 64)
    for c in cmds:
        if c.kind == A_SET_NAM_MODEL:
            # the audio callback's install (audio_core.drain): the model moves in by a swap
            models += 1
            var box = c.model.value()
            e.install_model_swap(box[].models[0])
        else:
            e.apply(c)
    expect_int(models, 1, "C23 one model installed")
    expect(not e.nam_enabled, "C23 engine disabled after the load")
    # C3's output on X: the installed model is b
    var probe = NamModel.from_bytes(read_file_bytes(root + "/nam/b.nam"))
    probe.reset()
    e.nam.reset()
    expect_near(Float64(e.nam.process(0.5)), Float64(probe.process(0.5)), 1e-9, "C23 the model is b")
    expect_near(Float64(probe.process(-0.25)), -0.001159187, 1e-6, "C23 C3 output")
    # playing from the first row enables it at row 0 without switching the model
    e.nam_rows = True
    e.apply_control(0)
    expect(e.nam_enabled, "C23 row 0 enables")
    e.nam.reset()
    probe.reset()
    expect_near(Float64(e.nam.process(0.75)), Float64(probe.process(0.75)), 1e-9, "C23 model unchanged")

    # C27
    var root2 = String(ROOT) + "/c27"
    sh("rm -rf '" + root2 + "'")
    make_dirs(root2 + "/nam")
    session(root2 + "/bad.mq", "nam ls\n")
    var b = fresh(root2, True)
    _ = b.execute_line("load " + root2 + "/bad.mq")
    expect_eq(b.message, "✗ load failed: line 2: NAM lines in .mq files can load, bypass, or set gain only; run import/search/list interactively", "C27 bare nam ls")
    expect_int(len(b.rows), 0, "C27 nothing changes")
    write_file_text(root2 + "/nam/a.nam", c1_text())
    session(root2 + "/g.mq", "N|0|nam a\nN|1|nam gain 0.5\n")
    _ = b.take_audio()
    _ = b.execute_line("load " + root2 + "/g.mq")
    expect_eq(b.message, "loaded session ← " + root2 + "/g.mq", "C27 cached install adds no detail")
    var k = List[String]()
    for c in b.take_audio():
        if c.kind == A_SET_NAM_MODEL or c.kind == A_SET_NAM_GAIN:
            k.append(c.name())
    expect_eq(join(k, " "), "SetNamModel SetNamGain", "C27 SetNamModel then SetNamGain")
    expect(labels(b.log).endswith("Loaded"), "C27 Loaded")
    session(root2 + "/n.mq", "N|0|nam nothere\n")
    _ = b.execute_line("load " + root2 + "/n.mq")
    expect_eq(b.message, "loaded session ← " + root2 + "/n.mq; This score needs a NAM model for “nothere”. What amp or tone should it use?", "C27 nothere")


def main() raises:
    make_dirs(ROOT)
    _ = unsetenv("TONE3000_ACCESS_TOKEN")
    _ = unsetenv("ANTHROPIC_API_KEY")
    test_c16()
    test_c18()
    test_fetch()
    test_c22()
    test_c13_c17()
    test_sessions()
    print("test_cross_nam: ok")
