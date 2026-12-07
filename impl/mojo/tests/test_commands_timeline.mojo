# timeline.md conformance tests that concern the App's commands: 3-9 (ids, insert, x, up/down/rot,
# stop/clear, edit), 11, 12, 14, 15 (save/load commands and the score view), 17 (a failed load),
# 30-35 (z, pause, insert, x, edit and bpm during playback, with the engine fed the App's audio
# commands), 41-43 (resync, load sequence, load message) and 50 (LLM rollback keeps playback).
# Skipped: 49 (the 512-command channel and its pending queue belong to the caller of take_audio:
# the TUI and the audio thread). Files are written under build/tests/cmdtl.

from std.ffi import external_call, c_int
from check import expect, expect_eq, expect_int
from num import nbytes, join, cbuf
from fileio import read_file_bytes, write_file_text
from timeline import AudioCmd
from engine import Engine, M_PHRASE_START, M_TURNAROUND, M_LOOP_WARNING
from app import App
from app_fs import make_dirs, remove_file

comptime DIR = "build/tests/cmdtl"


def fresh() -> App[]:
    var a = App()
    a.globals_path = String(DIR) + "/globals.ml"
    a.nam_cache_dir = String(DIR) + "/nam"
    return a^


def run(mut a: App[], lines: String):
    for l in lines.split("\n"):
        _ = a.execute_line(String(l))


def ids(a: App[]) -> String:
    var p = List[String]()
    for r in a.rows:
        p.append(String(r.id))
    return join(p, " ")


def text(path: String) raises -> String:
    return String(from_utf8=Span(read_file_bytes(path)))


def frame(mut e: Engine) -> String:
    e.tick()
    var s = String("-")
    if e.stepped == -2:
        return String("C")
    if e.stepped >= 0:
        s = String(e.stepped)
        if e.ev:
            s += "K" if e.ev_kick else "S"
        if e.milestone == M_PHRASE_START:
            s += "/PS"
        elif e.milestone == M_TURNAROUND:
            s += "/TA"
        elif e.milestone == M_LOOP_WARNING:
            s += "/CW"
    return s^


def engine_for(mut a: App[]) -> Engine:
    var e = Engine(4.0, 64)
    e.load_session(a.rows)
    _ = a.take_audio()
    return e^


def feed(mut a: App[], mut e: Engine):
    for c in a.take_audio():
        e.apply(c)


def chdir(path: String) raises:
    var p = cbuf(path)
    if external_call["chdir", c_int](p.unsafe_ptr()) != 0:
        raise Error("chdir " + path)


def main() raises:
    make_dirs(DIR)

    # 3, 4
    var a = fresh()
    run(a, "d bayati 22\nj start 2")
    expect_eq(a.rows[1].src, "j 0 2", "3 start")
    run(a, "j -1 2")
    expect_int(a.rows[2].id, 2, "3 id")
    expect_eq(a.rows[2].src, "j 1 2", "3 -1")
    a = fresh()
    run(a, "j start 2")
    expect_eq(a.message, "✗ no phrase id start", "4")

    # 5
    a = fresh()
    run(a, "d bayati 22\ng hijaz 22\ni 1 c rast 332")
    expect_eq(a.message, "inserted at 1", "5 message")
    expect_eq(ids(a), "0 2 1", "5 order")
    run(a, "i 99 d rast 22")
    expect_eq(a.message, "inserted at 3", "5 append")
    run(a, "i 1 bpm 90")
    expect_eq(a.message, "inserted bpm at 2", "5 bpm")
    run(a, "i 1 j 0 1")
    expect_eq(a.message, "✗ jump ×1 is a no-op; insert a phrase/control line or use j <id> 2", "5 jump")
    run(a, "i -9 bpm 90")
    expect_eq(a.message, "✗ no phrase id -9", "5 -9")
    run(a, "i start bpm 90")
    expect_eq(a.message, "✗ usage: i <pos> <phrase|j target times|bpm n|s n>", "5 start")

    # 6, 7, 8
    a = fresh()
    run(a, "d bayati 22\ng hijaz 22\nx 1 99")
    expect_eq(a.message, "✗ no id 99", "6 message")
    expect_int(len(a.rows), 2, "6 rows")
    run(a, "x 1")
    expect_eq(a.message, "", "6 x")
    expect_int(len(a.rows), 1, "6 one row")
    a = fresh()
    run(a, "d bayati 22\ng hijaz 22\nup 0")
    expect_eq(a.message, "id 0 is already at top", "7 top")
    run(a, "down 1")
    expect_eq(a.message, "id 1 is already at bottom", "7 bottom")
    run(a, "up 1")
    expect_eq(a.message, "moved 1 up", "7 up")
    expect_eq(ids(a), "1 0", "7 order")
    run(a, "rot")
    expect_eq(ids(a), "0 1", "7 rot")
    run(a, "x 1\nrot")
    expect_eq(a.message, "nothing to rotate", "7 one row")
    a = fresh()
    run(a, "create Qq 1/1 9/8\nstop")
    expect_eq(a.message, "stop line added", "8 stop")
    run(a, "clear")
    expect_eq(a.message, "cleared", "8 clear")
    expect_int(len(a.rows), 0, "8 empty")
    run(a, "d qq 4")
    expect_int(a.rows[0].id, 0, "8 id 0")
    expect_eq(a.rows[0].bar.first_jins, "Qq", "8 custom kept")

    # 9
    a = fresh()
    run(a, "bpm 180\ns 1.5\nd bayati 4444\nj 2 3\nedit 2 d hijaz 4444 r2")
    expect_eq(a.message, "edited 2", "9 phrase")
    expect_int(a.rows[2].id, 2, "9 id")
    expect_int(a.rows[2].repeat, 2, "9 repeat")
    run(a, "edit 0 bpm 100")
    expect_eq(a.message, "edited 0 → bpm 100.00", "9 bpm")
    run(a, "edit 3 j 2 5")
    expect_eq(a.message, "edited 3 → jump to 2 ×5", "9 jump")
    run(a, "edit 9 bpm 100")
    expect_eq(a.message, "✗ no phrase id 9", "9 missing")
    run(a, "edit 2 xyz")
    expect_eq(a.message, "✗ unknown pitch 'xyz'", "9 xyz")

    # 11, 12
    var home = String(".")
    chdir(DIR)
    a = fresh()
    a.globals_path = String("globals.ml")
    run(a, "create Hijaz2 1/1 15/14 6/5 4/3 3/2\nbpm 180\ns 1.5\nd bayati 4444 r2\na hijaz2, d hijaz 332\nj 2 3\nf saba 62332 r\nstop\ni 3 bpm 90\nj 3 else 5 always\nedit 6 j 2 else 3 2\nup 7\nrot\nsave s.mq")
    expect_eq(a.message, "saved session → s.mq", "11 message")
    expect_eq(text("s.mq"), "MAQAM_SESSION_V3\ncreate Hijaz2 1/1 15/14 6/5 4/3 3/2\nS|1|1.5\nB|7|90\nP|2|2|d bayati 4444 r2\nP|3|1|a hijaz2, d hijaz 332\nJ|4|2|3\nP|5|1|f saba 62332 r\nJ|6|2|3|2\nJ|8|3|5|0\nB|0|180\n", "11 text")
    var sv = a.score().split("\n")
    expect_eq(String(sv[0]), "1: s 1.5  [control row; consumes no sounding time step]", "12 line 1")
    expect_eq(String(sv[2]), "2: d bayati 4444 r2  [time steps 0..1; 2 repeat pass(es); rhythm groups 4444; 16 subdivisions per pass]", "12 line 3")
    expect_eq(String(sv[7]), "8: j 3 always  [jump row; restarts at id 3 for 0 passes; consumes no sounding time step]", "12 line 8")

    # 14, 15
    a = fresh()
    a.globals_path = String("globals.ml")
    run(a, "d bayati 4444 |x\nd rast 332 back\\slash\nsave e.mq")
    expect_eq(text("e.mq"), "MAQAM_SESSION_V3\nP|0|1|d bayati 4444 \\|x\nP|1|1|d rast 332 back\\\\slash\n", "14 records")
    var b = fresh()
    run(b, "save")
    expect_eq(b.message, "✗ usage: save <path>", "15 no path")
    run(b, "load e.mq")
    expect_eq(b.rows[0].src, "d bayati 4444 |x", "14 source back")
    expect_eq(b.rows[1].src, "d rast 332 back\\slash", "14 source back 2")
    write_file_text("e.mq", "")
    run(b, "save")
    expect_eq(b.message, "saved session → e.mq", "15 save to session path")
    expect(nbytes(text("e.mq")) > 0, "15 written")

    # 17
    a = fresh()
    run(a, "create Qq 1/1 9/8\nd bayati 22\nd qq 22\nd rast 22")
    write_file_text("bad.mq", "MAQAM_SESSION_V3\nP|0|1|d bayati 4444\nQ|1|zz\n")
    run(a, "load bad.mq")
    expect_eq(a.message, "✗ load failed: line 3: malformed V3 record", "17 message")
    expect_eq(ids(a), "0 1 2", "17 rows")
    expect_int(a.next_id, 3, "17 next id")
    expect(a.reg.find_exact("Qq") >= 0, "17 registry")

    # 41: resync on leaving an audition, as Phrase lines
    a = fresh()
    a.log.keep = True
    run(a, "d bayati 22\ng hijaz 22")
    a.log.lines.clear()
    run(a, "audition bayati")
    var ph = 0
    for l in a.log.lines:
        if l.find("\"label\":\"Phrase\"") >= 0:
            ph += 1
            expect(l.find("SetBusVol") < 0, "41 no SetBusVol on entry")
    expect_int(ph, 10, "41 entry Phrase lines")
    a.log.lines.clear()
    run(a, "bpm 999\nsave x.mq")
    for l in a.log.lines:
        expect(l.find("\"label\":\"Phrase\"") < 0, "41 no Phrase while rejected or saving")
    a.log.lines.clear()
    run(a, "bpm 100")
    var kinds = List[String]()
    for l in a.log.lines:
        if l.find("\"label\":\"Phrase\"") >= 0:
            var k = l.find("\"kind\":\"") + 8
            var e2 = l.find("\"", k)
            var s = String(l[byte=k:e2])
            var ei = l.find("\"entry_id\":\"")
            if ei >= 0:
                s += "(" + String(l[byte=ei + 12:l.find("\"", ei + 12)]) + ")"
            kinds.append(s)
    expect_eq(join(kinds, " "), "Clear SetBpm SetSustain SetVcfBank SetFxSettings SetVol SetBusVol SetBusVol SetBusVol SetBusVol SetBusVol SetBusVol SetDry SetPaused AddPhrase(0) AddPhrase(1) SetCurPhrase AddPhrase(2) SetBpm", "41 resync")
    expect(a.log.lines[len(a.log.lines) - 1].find("\"label\":\"Shown\"") >= 0, "41 Shown")
    remove_file("x.mq")

    # 42: the load sequence of patches/default.mq
    a = fresh()
    a.log.keep = True
    var o = a.execute_line("load ../../../../../patches/default.mq")
    expect_eq(a.message, "loaded session ← ../../../../../patches/default.mq", "42 message")
    expect_int(len(o.audio), 38, "42 Resync count")
    expect_int(len(a.log.lines), 3 + 38 + 1, "42 lines")

    # 43
    make_dirs("nc")
    write_file_text("nc/bad.nam", "not a model")
    write_file_text("n.mq", "MAQAM_SESSION_V3\nN|0|nam bad\n")
    a = fresh()
    a.nam_cache_dir = String("nc")
    a.log.keep = True
    run(a, "load n.mq")
    expect(a.message.startswith("✗ loaded session ← n.mq; NAM could not load nc/bad.nam: "), "43 message: " + a.message)
    expect(a.message.endswith("; use a supported A1/A2 .nam file"), "43 suffix")
    expect_int(len(a.rows), 1, "43 row")
    expect(a.log.lines[len(a.log.lines) - 1].find("\"label\":\"Loaded\"") >= 0, "43 Loaded")
    write_file_text("n.mq", "MAQAM_SESSION_V3\nnam ls\n")
    run(a, "load n.mq")
    expect_eq(a.message, "✗ load failed: line 2: NAM lines in .mq files can load, bypass, or set gain only; run import/search/list interactively", "43 nam ls")
    expect_int(len(a.rows), 1, "43 nothing changes")
    for f in ["nc/bad.nam", "n.mq", "s.mq", "e.mq", "bad.mq"]:
        remove_file(String(f))
    chdir("../../..")

    # 30: z during playback
    a = fresh()
    run(a, "d bayati 22\ng hijaz 22\nc rast 22")
    var e = engine_for(a)
    var tr = List[String]()
    tr.append(frame(e))
    tr.append(frame(e))
    run(a, "z 2")
    expect_eq(a.message, "next → phrase 2", "30 message")
    feed(a, e)
    for _ in range(7):
        tr.append(frame(e))
    expect_eq(tr[3], "0S/TA", "30 frame 3")
    expect_eq(tr[4], "2K/PS", "30 frame 4")
    expect_eq(tr[8], "0K/PS", "30 frame 8")
    run(a, "z 99")
    expect_eq(a.message, "✗ no phrase id 99", "30 z 99")

    # 31: pause and play restart at index 0, pass 0
    run(a, "z\nz")
    feed(a, e)
    expect_int(e.cur, 0, "31 index 0")
    expect_eq(frame(e), "0K/PS", "31 restarts")

    # 32: insert keeps the current row
    a = fresh()
    run(a, "d bayati 22\ng hijaz 22\nbpm 120\nx 2\nd rast 22\nd rast 22\nd rast 22\nx 3\nx 4\ne rast 22")
    expect_eq(ids(a), "0 1 5 6", "32 setup")
    e = engine_for(a)
    while e.cur != 2:
        _ = frame(e)
    _ = frame(e)
    var sub = e.pos[2]
    var pas = e.passes[2]
    run(a, "i 0 bpm 90")
    feed(a, e)
    expect_int(e.cur, 3, "32 index")
    expect_int(e.pos[3], sub, "32 subdivision")
    expect_int(e.passes[3], pas, "32 pass")

    # 33: deleting the current row
    run(a, "x 5")
    feed(a, e)
    expect_int(e.cur, 0, "33 index")
    expect_int(e.pos[0], 0, "33 subdivision")
    expect_int(e.passes[0], 0, "33 pass")

    # 34: editing a phrase moves playback
    a = fresh()
    run(a, "d bayati 22\ng hijaz 22\nc rast 22\nf rast 22")
    e = engine_for(a)
    _ = frame(e)
    run(a, "edit 3 d rast 22")
    feed(a, e)
    expect_int(a.position.cur, 3, "34 published index")
    expect_int(e.cur, 3, "34 engine index")
    expect_eq(frame(e), "3K/PS", "34 next frame")

    # 35: a live bpm in the middle of a pass restarts the bar, pass count kept
    a = fresh()
    run(a, "d bayati 22 r2")
    e = engine_for(a)
    for _ in range(6):
        _ = frame(e)
    var p35 = e.passes[0]
    run(a, "bpm 140")
    feed(a, e)
    expect_int(e.passes[0], p35, "35 pass kept")
    expect_eq(frame(e), "0K", "35 subdivision 0 again")

    # 50: an LLM rollback sends nothing and keeps playback
    a = fresh()
    run(a, "d bayati 22\ng hijaz 22")
    e = engine_for(a)
    while e.cur != 1:
        _ = frame(e)
    a.position.cur = 1
    a.set_jump_counter(0, 0)
    var cmds: List[String] = ["e minor 332", "edit 999 d major 332"]
    _ = a.apply_llm_commands(cmds, 1, -1)
    expect(a.message.endswith("; restored the previous phrases, so ask for a simpler edit or try again"), "50 message")
    expect_int(len(a.take_audio()), 0, "50 no audio")
    expect_int(a.position.cur, 1, "50 position kept")
    expect_eq(ids(a), "0 1", "50 rows")
    expect_int(a.next_id, 2, "50 next id")

    print("test_commands_timeline: all expectations met")
