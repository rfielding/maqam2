# timeline.md conformance tests: typed rows, values, the V3/V2/V1 readers and writer, playback
# traces (4.2), start settings (5.1) and cycles (6). The App's commands, views, globals, audition,
# resync, load sequence and LLM rollback (3-9, 11, 12, 14, 15, 17, 30-35, 37, 38, 40-43, 50) are in
# test_commands_timeline.mojo and test_globals.mojo. Skipped: 49 (the command channel belongs to the caller of
# App.take_audio; it is test_cross_channel.mojo). The --render frame counts of 44-46 and 48 are in
# test_hooks.mojo.

from check import expect, expect_eq, expect_int
from num import nbytes
from fileio import read_file_bytes
from settings import VcfBank, FxSettings
from tuning import STARTUP_BASE
from timeline import App, Row, LoadResult, load_session_text, save_session_text, start_settings, cycle_frames, cycle_walk, K_BPM, K_SUS, K_PHRASE, K_JUMP
from record_expand import build_sequence, record_precheck
from engine import Engine, M_NONE, M_PHRASE_START, M_TURNAROUND, M_LOOP_WARNING, M_PHRASE_CHANGE


def load_text(t: String) raises -> List[Row]:
    var data = List[UInt8]()
    for b in t.as_bytes():
        data.append(b)
    var r = load_session_text(data, 120.0, 1.25, VcfBank(), FxSettings(), STARTUP_BASE)
    if not r.ok:
        raise Error("load failed: " + r.err)
    return r.rows.copy()


def load_res(t: String) raises -> LoadResult:
    var data = List[UInt8]()
    for b in t.as_bytes():
        data.append(b)
    var r = load_session_text(data, 120.0, 1.25, VcfBank(), FxSettings(), STARTUP_BASE)
    if not r.ok:
        raise Error("load failed: " + r.err)
    return r^


def next_id(rows: List[Row]) -> Int:
    var m = -1
    for r in rows:
        m = max(m, r.id)
    return m + 1


def load_err(t: String) -> String:
    var data = List[UInt8]()
    for b in t.as_bytes():
        data.append(b)
    var r = load_session_text(data, 120.0, 1.25, VcfBank(), FxSettings(), STARTUP_BASE)
    if r.ok:
        return "loaded"
    return r.err


def trace(text: String, frames: Int) raises -> List[String]:
    """4 Hz, 120 bpm: D = 1 frame per subdivision. One entry per frame: `id`, `idK`, `idS/PS`,
    `C` (control frame) or `-` (silent)."""
    var rows = load_text("MAQAM_SESSION_V3\n" + text)
    var e = Engine(4.0, 64)
    e.load_session(rows)
    var out = List[String]()
    for _ in range(frames):
        e.tick()
        var s = String("-")
        if e.stepped == -2:
            s = "C"
        elif e.stepped >= 0:
            s = String(e.stepped)
            if e.ev:
                s += "K" if e.ev_kick else "S"
            if e.milestone == M_PHRASE_START:
                s += "/PS"
            elif e.milestone == M_TURNAROUND:
                s += "/TA"
            elif e.milestone == M_LOOP_WARNING:
                s += "/CW"
            elif e.milestone == M_PHRASE_CHANGE:
                s += "/PC"
        out.append(s)
    return out^


def main() raises:
    # 1. typed rows and messages
    var a = App()
    _ = a.execute_line("bpm 180")
    expect_eq(a.message, "BPM line → 180.00", "1 bpm message")
    _ = a.execute_line("s 1.5")
    expect_eq(a.message, "s line → 1.50s", "1 s message")
    _ = a.execute_line("d bayati 4444")
    _ = a.execute_line("j 2 3")
    expect(len(a.rows) == 4 and a.rows[0].kind == K_BPM and a.rows[1].kind == K_SUS and a.rows[2].kind == K_PHRASE and a.rows[3].kind == K_JUMP, "1 rows B S P J")
    expect_int(a.next_id, 4, "1 next id")
    # 2. jump rejections consume no id
    _ = a.execute_line("j 2 1")
    expect_eq(a.message, "✗ jump ×1 is a no-op; use j <id> 2 or omit the jump", "2 times 1")
    _ = a.execute_line("j 9 3")
    expect_eq(a.message, "✗ no phrase id 9", "2 no id")
    _ = a.execute_line("j 2 20000")
    expect_eq(a.message, "✗ jump times 20000 is too many; use at most 10000, or always", "2 too many")
    _ = a.execute_line("j 2 else 9 4")
    expect_eq(a.message, "✗ no failure phrase id 9", "2 no failure id")
    _ = a.execute_line("j x 2")
    expect_eq(a.message, "✗ usage: j <pos> [times]", "2 usage")
    _ = a.execute_line("j 2 x")
    expect_eq(a.message, "✗ jump times must be a number or `always`", "2 times not a number")
    expect_int(len(a.rows), 4, "2 no row added")
    expect_int(a.next_id, 4, "2 next id")
    # 10. values
    var v = App()
    _ = v.execute_line("bpm 180")
    _ = v.execute_line("bpm *2")
    expect_eq(v.message, "BPM line → 360.00", "10 bpm *2")
    _ = v.execute_line("bpm +500")
    expect_eq(v.message, "✗ bpm 860 out of range", "10 bpm 860")
    _ = v.execute_line("bpm /0")
    expect_eq(v.message, "✗ division by zero", "10 division by zero")
    _ = v.execute_line("s 0.01")
    expect_eq(v.message, "✗ sustain 0.01s out of range", "10 sustain")
    expect_int(len(v.rows), 2, "10 no rows added")
    # 13. number formatting
    var n = App()
    for l in ["bpm 120", "bpm *1.1", "s *3", "s /4"]:
        _ = n.execute_line(l)
    expect_eq(save_session_text(n.rows, n.reg), "MAQAM_SESSION_V3\nB|0|120\nB|1|132\nS|2|3.75\nS|3|0.9375\n", "13 records")
    # 16. load errors
    var H = String("MAQAM_SESSION_V3\n")
    expect_eq(load_err(H + "P|0|1|d bayati 4444\nP|0|1|d rast 332\n"), "line 3: duplicate id 0", "16 duplicate")
    expect_eq(load_err(H + "\n# c\nB|1|500\n"), "line 4: bpm out of range", "16 bpm range")
    expect_eq(load_err(H + "B|x|120\n"), "line 2: bad id", "16 bad id")
    expect_eq(load_err(H + "Q|1|zz\n"), "line 2: malformed V3 record", "16 malformed")
    expect_eq(load_err(H + "P|1|x|d bayati\n"), "line 2: bad repeat", "16 bad repeat")
    expect_eq(load_err(H + "P|1|1|bpm 120\n"), "line 2: expected phrase command", "16 expected phrase")
    expect_eq(load_err(H + "L|1|vol 3\n"), "line 2: vol 3 out of range 0–2", "16 vol")
    expect_eq(load_err("HELLO\n"), "bad header (expected MAQAM_SESSION_V3, MAQAM_SESSION_V2, or MAQAM_SESSION_V1)", "16 header")
    expect_eq(load_err(""), "empty file", "16 empty")
    expect_eq(load_err(H + "P|1|1|d nope 44\n"), "line 2: unknown maqam 'nope'  (nah bay hij rast kurd saba ajam major minor modes)", "16 unknown maqam")
    expect_eq(load_err(H + "T|2|halt\n"), "line 2: malformed V3 record", "16 T halt")
    expect_eq(load_err(H + "B|1|nan\n"), "line 2: bpm out of range", "16 bpm nan")
    expect_eq(load_err(H + "B|1\n"), "line 2: malformed V3 record", "16 B|1")
    expect_eq(load_err(H + "  MAQAM\n"), "line 2: missing id", "16 missing id")
    expect_eq(load_err(H + "D|1|vol 1\n"), "line 2: expected dry line", "16 expected dry")
    expect_eq(load_err(H + "create Xx 9/8\n"), "line 2: scale must include 1/1", "16 create")
    expect_eq(load_err(H + "P|1|1|d bayati 4444|extra\n"), "line 2: malformed V3 record", "16 extra field")
    expect_eq(load_err(H + "P|1|25|d bayati\n"), "line 2: repeat 25 is too many; a phrase repeats at most r20 (use a jump for longer loops)", "16 repeat 25")
    # 18, 19
    var r18 = load_text(H + "J|1|99|1\nJ|2|99|0\nP|3|0|d bayati 4444\n")
    expect(len(r18) == 3 and r18[0].src == "j 99 1" and r18[1].src == "j 99 always" and r18[2].repeat == 1, "18 oddities")
    expect_int(next_id(r18), 4, "18 next id")
    var t19 = H + "S|1|0.05\nB|2|+20\nB|3| 400 \nP|4|1|d bayati 4444 r3\nP|5|2|d rast 332 r7\n"
    var r19 = load_text(t19)
    var l19 = load_res(t19)
    expect(r19[0].src == "s 0.05" and r19[1].src == "bpm 20" and r19[2].src == "bpm 400", "19 sources")
    expect(r19[3].repeat == 1 and r19[4].repeat == 2, "19 repeats 1 and 2")
    expect(l19.bpm == 400.0 and l19.sus == 0.05, "19 App bpm 400, sustain 0.05")
    expect_eq(save_session_text(r19, App().reg), H + "S|1|0.05\nB|2|20\nB|3|400\nP|4|1|d bayati 4444 r3\nP|5|2|d rast 332 r7\n", "19 save")
    # 20 legacy ids, CRLF
    var r20 = load_text(H + "P|3|1|d bayati 4444\r\nbpm 100\r\ns 2\r\nP|1|1|d rast 33\r\n")
    expect(r20[0].id == 3 and r20[1].id == 0 and r20[2].id == 2 and r20[3].id == 1, "20 legacy ids")
    expect_int(next_id(r20), 4, "20 next id")
    var l20 = load_res(H + "P|3|1|d bayati 4444\r\nbpm 100\r\ns 2\r\nP|1|1|d rast 33\r\n")
    expect(l20.bpm == 100.0 and l20.sus == 2.0, "20 App bpm 100, sustain 2")
    var r20lf = load_text(H + "P|3|1|d bayati 4444\nbpm 100\ns 2\nP|1|1|d rast 33\n")
    expect_eq(save_session_text(r20, App().reg), save_session_text(r20lf, App().reg), "20 CRLF loads identically")
    # 21 V2
    var r21 = load_text("MAQAM_SESSION_V2\nbpm 140\nd bayati 4444\nj 1 always\nclear\nd rast 332\nj 0 3\ns 2\n")
    expect_eq(save_session_text(r21, App().reg), H + "P|0|1|d rast 332\nJ|1|0|3\nS|2|2\n", "21 V2")
    var l21 = load_res("MAQAM_SESSION_V2\nbpm 140\nd bayati 4444\nj 1 always\nclear\nd rast 332\nj 0 3\ns 2\n")
    expect_int(next_id(r21), 3, "21 next id")
    expect(l21.bpm == 140.0 and l21.sus == 2.0, "21 App bpm 140, sustain 2: " + String(l21.bpm) + " " + String(l21.sus))
    expect_eq(load_err("MAQAM_SESSION_V2\nedit 0 d rast\n"), "line 2: unsupported command in session", "21 V2 edit")
    expect_eq(load_err("MAQAM_SESSION_V2\nj -1 2\n"), "line 2: negative ids are only supported in interactive commands", "21 V2 negative id")
    # 23. every bundled session loads and saves back byte for byte (bayati.mq excepted, 7.8)
    var names: List[String] = ["bassbayati", "chorus", "db", "default", "deizel-high-gain", "dg2", "dgrowl", "downwiththetyrants", "fender", "growl", "magiccarpet", "meshuggah", "nama2", "odd", "practice", "rhythm", "slo", "synth", "vocals", "bayati"]
    for nm in names:
        var path = "../../patches/" + nm + ".mq"
        var data = read_file_bytes(path)
        var lr = load_session_text(data, 120.0, 1.25, VcfBank(), FxSettings(), STARTUP_BASE)
        expect(lr.ok, "23 loads " + path + ": " + lr.err)
        if nm != "bayati":
            var orig = String(from_utf8=Span(data))
            expect_eq(save_session_text(lr.rows, lr.reg), orig, "23 round trip " + path)
    # 24. trace with a counted jump
    var t = trace("P|0|2|d bayati 22\nJ|1|0|3\nS|5|2\nP|2|1|g hijaz 22\nJ|4|2|0\n", 30)
    expect_eq(t[0], "0K/PS", "24 frame 0")
    expect_eq(t[7], "0S/CW", "24 frame 7")
    expect_eq(t[8], "0K/PS", "24 frame 8")
    expect_eq(t[15], "0S/CW", "24 frame 15")
    expect_eq(t[23], "0S/TA", "24 frame 23")
    expect_eq(t[24], "C", "24 frame 24")
    expect_eq(t[25], "2K/PS", "24 frame 25")
    expect_eq(t[28], "2S/CW", "24 frame 28")
    expect_eq(t[29], "2K/PS", "24 frame 29")
    # 24: the jump counter of row 1 after each frame, and the frequencies of frames 0 and 25
    var e24 = Engine(4.0, 64)
    e24.load_session(load_text(H + "P|0|2|d bayati 22\nJ|1|0|3\nS|5|2\nP|2|1|g hijaz 22\nJ|4|2|0\n"))
    for f in range(26):
        e24.tick()
        var want = 0 if f <= 7 else (1 if f < 16 else (2 if f < 24 else 0))
        expect_int(e24.counters[1], want, "24 counter of row 1 after frame " + String(f))
        if f == 0:
            expect(abs(e24.ev_hz - 293.6648) < 5e-5, "24 frame 0 plays 293.6648: " + String(e24.ev_hz))
        if f == 25:
            expect(abs(e24.ev_hz - 391.5531) < 5e-5, "24 frame 25 plays 391.5531: " + String(e24.ev_hz))
    # 25. failure target
    var t25 = trace("P|0|1|d bayati 22\nJ|1|0|3|2\nP|2|1|g hijaz 22\nP|3|1|c rast 22\n", 21)
    var w25: List[String] = ["0K/PS", "0S", "0K", "0S/CW", "0K/PS", "0S", "0K", "0S/TA", "3K/PS", "3S", "3K", "3S/TA", "0K/PS"]
    for i in range(len(w25)):
        expect_eq(t25[i], w25[i], "25 frame " + String(i))
    expect_eq(t25[20], "3K/PS", "25 frame 20")
    # 26. jumps that never jump, no control frames
    var t26 = trace("P|0|1|d bayati 22\nJ|1|99|1\nJ|2|99|0\n", 12)
    expect(t26[0] == "0K/PS" and t26[3] == "0S/CW" and t26[4] == "0K/PS" and t26[11] == "0S/CW", "26 trace")
    # 27. nested loops
    var t27 = trace("P|0|1|d bayati 22\nJ|1|0|2\nP|2|1|g hijaz 22\nJ|3|0|2\n", 24)
    expect(t27[0] == "0K/PS" and t27[4] == "0K/PS" and t27[8] == "2K/PS" and t27[12] == "0K/PS" and t27[16] == "0K/PS" and t27[20] == "2K/PS", "27 PS")
    expect(t27[7] == "0S/TA" and t27[11] == "2S/TA" and t27[19] == "0S/TA" and t27[23] == "2S/TA", "27 TA")
    expect(t27[3] == "0S/CW" and t27[15] == "0S/CW", "27 CW")
    # 28. controls and stop
    var t28 = trace("S|5|2\nT|6|stop\nP|0|2|d bayati 22\nS|7|1\nS|8|1.5\n", 13)
    expect(t28[0] == "C" and t28[1] == "0K/PS" and t28[8] == "0S/CW" and t28[9] == "C" and t28[10] == "C" and t28[11] == "C" and t28[12] == "0K/PS", "28 trace")
    # 29. only jumps
    var t29 = trace("J|1|2|0\nJ|2|1|0\n", 5)
    for i in range(5):
        expect_eq(t29[i], "-", "29 silent frame " + String(i))
    # 36. start settings
    var st = start_settings(load_text(H + "B|0|180\nJ|1|3|2\nS|2|2\nP|3|1|d bayati 22\nB|4|90\n"))
    expect(st.bpm == 180.0 and st.sus == 2.0, "36 start settings")
    # 44, 45, 46, 47, 48. cycles
    var db = load_session_text(read_file_bytes("../../patches/db.mq"), 120.0, 1.25, VcfBank(), FxSettings(), STARTUP_BASE)
    expect_int(cycle_frames(db.rows, 8000.0), 207548769, "44 db Lc 8 kHz")
    expect_int(cycle_frames(db.rows, 48000.0), 1245312012, "44 db Lc 48 kHz")
    var w44 = cycle_walk(db.rows, 8000.0)
    expect(w44.steps == 19469 and w44.controls == 12 and w44.visits == 9729 and w44.jumps == 9728, "44 19469 steps: 12 control, 9729 visits, 9728 jumps")
    expect(record_precheck(db.rows, 1, False).startswith("✗ recording too long: "), "44 m on db.mq is too long")
    var df = load_session_text(read_file_bytes("../../patches/default.mq"), 120.0, 1.25, VcfBank(), FxSettings(), STARTUP_BASE)
    expect_int(cycle_frames(df.rows, 8000.0), 2048052, "45 default Lc 8 kHz")
    expect_int(cycle_frames(df.rows, 48000.0), 12288084, "45 default Lc 48 kHz")
    var w45 = cycle_walk(df.rows, 8000.0)
    expect(w45.visits == 60 and w45.controls == 84, "45 60 visits, 84 control steps: " + String(w45.visits) + ", " + String(w45.controls))
    var passes = 0
    var seq45 = build_sequence(df.rows, 1)
    for en in seq45.entries:
        expect_int(df.rows[seq45.occs[en.occ].pos].bar.total, 16, "45 16 subdivisions a pass")
        passes += 1
    expect_int(passes, 96, "45 96 passes")
    expect(df.rows[len(df.rows) - 1].kind != K_PHRASE, "45 ends at the stop row")
    var r46 = load_text(H + "B|0|120\nP|1|2|d bayati 22\nJ|2|1|2\nP|4|1|g hijaz 22\nT|3|stop\n")
    expect_int(cycle_frames(r46, 48000.0), 240001, "46 Lc")
    # 46: frame by frame at 48 kHz (D = 12000): 0 control, row 1 from 1 (16 subdivisions: two
    # visits of two passes, the last starting at 180001), row 4 from 192001, control at 240001
    var e46 = Engine(48000.0, 64)
    e46.load_session(r46.copy())
    var marks = List[String]()
    for f in range(240002):
        e46.tick()
        if e46.stepped == -2 or e46.ev:
            marks.append(String(f) + ":" + String(e46.stepped))
    var want46 = List[String]()
    want46.append("0:-2")
    for k in range(16):
        want46.append(String(1 + k * 12000) + ":1")
    for k in range(4):
        want46.append(String(192001 + k * 12000) + ":4")
    want46.append("240001:-2")
    expect_int(len(marks), len(want46), "46 steps")
    for i in range(len(want46)):
        expect_eq(marks[i], want46[i], "46 step " + String(i))
    # 46: m2 plays the cycle's three visits twice
    var seq46 = build_sequence(r46, 2)
    expect_int(len(seq46.occs), 3, "46 three visits a cycle")
    var visits46 = 0
    for en in seq46.entries:
        if en.play == 0:
            visits46 += 1
    expect_int(visits46, 6, "46 m2 six visits")
    expect_int(cycle_frames(load_text(H + "J|0|1|3\nJ|1|0|3\nP|2|1|d bayati 22\n"), 4.0), 5, "47 Lc")
    var t47 = trace("J|0|1|3\nJ|1|0|3\nP|2|1|d bayati 22\n", 7)
    expect(t47[0] == "-" and t47[1] == "2K/PS" and t47[4] == "2S/CW" and t47[5] == "-" and t47[6] == "2K/PS", "47 trace")
    var r48 = load_text(H + "J|1|2|0\nJ|2|1|0\n")
    var w48 = cycle_walk(r48, 48000.0)
    expect(w48.frames == 0 and w48.visits == 0 and w48.steps == 10000000, "48 10 000 000 steps, no visit, Lc 0")
    expect_eq(record_precheck(r48, 1, False), "✗ no musical phrases to render; add a non-control phrase first, then run m again", "48 m")
    print("test_timeline: all expectations met")
