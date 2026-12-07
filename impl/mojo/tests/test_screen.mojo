# terminal.md 7, the screen: layout (1, 2), header (3, 4, 5), status line (6), the response box
# (7), rows (16, 17), progress (18, 19), message wrapping (3.6), tiny terminals (3.9), and the
# embedded help document against docs/help.md (3.8).

from std.collections import Dict
from check import expect, expect_eq, expect_int
from app import App, OVERLAY_HELP, OVERLAY_LS
from screen import Screen, rgb, ATTR_BOLD, ATTR_UNDERLINE
from draw import Frame, draw_frame, draw_progress
from draw_layout import layout, INACTIVE_GRAY, BG, DIM, ERR, ACCENT
from draw_timeline import Meter, Playback, level_text, latency_text
from draw_wrap import wrap_text
from draw_overlay import OvLine, help_lines
from tui_state import Editor
from tui_services import Progress, UiStub
from screen_help_doc import help_doc_lines
from timeline import Row, K_JUMP
from fileio import read_file_bytes
from num import trim_end


def fresh() -> App[UiStub]:
    var a = App[UiStub]()
    a.globals_path = String(".globals.ml")
    return a^


def frame(app: App[UiStub], ed: Editor, m: Meter, pb: Playback, pr: Progress, W: Int, H: Int) -> Frame:
    var help = List[OvLine]()
    return draw_frame(app, ed, m, pb, pr, help, W, H)


def basic(app: App[UiStub], W: Int, H: Int) -> Frame:
    return frame(app, Editor(), Meter.initial(), Playback(0, -1, 0, -1), Progress.idle(), W, H)


def inner(row: String) -> String:
    """The row without its right border, trailing spaces removed."""
    var t = trim_end(row)
    if t.endswith("│"):
        t = trim_end(String(t[byte=0 : t.byte_length() - 3]))
    return t^


def run(mut app: App[UiStub], line: String) raises:
    _ = app.execute_line(line)


def main() raises:
    # 1, 2: layout
    var l = layout(24)
    expect(l.t == 16 and l.c == 3 and l.r == 4 and l.p == 1, "1 layout 80x24")
    expect_int(l.p_y(), 23, "1 P row")
    var l8 = layout(8)
    expect(l8.t == 3 and l8.c == 2 and l8.r == 2 and l8.p == 1, "2 H=8")
    var l4 = layout(4)
    expect(l4.t == 3 and l4.c == 0 and l4.r == 1 and l4.p == 0, "2 H=4")
    var l3 = layout(3)
    expect(l3.t == 3 and l3.c == 0 and l3.r == 0 and l3.p == 0, "2 H=3")
    var l11 = layout(11)
    expect(l11.t == 3 and l11.c == 3 and l11.r == 4 and l11.p == 1, "2 H=11")

    # 3: header at 80
    var app = fresh()
    var f = basic(app, 80, 24)
    expect_eq(f.screen.text_row(0), "┌ maqam-live .globals.ml      lat L:-- R:--  in L:-∞ R:-∞dB post:-∞dB NAM:none ┐", "3 header")
    expect(f.screen.fg_at(2, 0) == rgb(0, 255, 0) and (f.screen.attr_at(2, 0) & ATTR_BOLD) != 0, "3 title bold green")
    expect(f.screen.fg_at(40, 0) == rgb(0, 180, 0) and f.screen.attr_at(40, 0) == 0, "3 meter dim")
    # 4: underruns
    var m3 = Meter.initial()
    m3.underruns = 3
    var f4 = frame(app, Editor(), m3, Playback(0, -1, 0, -1), Progress.idle(), 80, 24)
    expect_eq(f4.screen.text_row(0), "┌ maqam-live .globals xrun:3  lat L:-- R:--  in L:-∞ R:-∞dB post:-∞dB NAM:none ┐", "4 header xrun")
    # 5: levels and latency
    expect_eq(level_text(500000), "-6", "5 raw 500000")
    expect_eq(level_text(1000000), "0", "5 raw 1000000")
    expect_eq(level_text(990000), "-0", "5 raw 990000")
    expect_eq(level_text(0), "-∞", "5 raw 0")
    expect_eq(latency_text(2500), "2.5ms", "5 latency")

    # 7: the initial message
    expect_eq(f.screen.text_row(19), "┌ response PgUp/PgDn " + String("─") * 58 + "┐", "7 response title")
    expect_eq(trim_end(f.screen.text_row(20)), "│? for help" + String(" ") * 68 + "│", "7 message")
    expect(f.screen.fg_at(1, 20) == DIM, "7 message dim")
    app.message = String("✗ bad")
    var f7 = basic(app, 80, 24)
    expect(f7.screen.fg_at(1, 20) == ERR, "7 error color")
    # the command box and the cursor
    expect_eq(f.screen.text_row(16), "┌ cmd " + String("─") * 73 + "┐", "C title")
    expect_eq(f.screen.text_row(17), "│>" + String(" ") * 77 + "│", "C prompt")
    expect(f.screen.bg_at(3, 17) == rgb(0, 255, 0), "C cursor inverted")
    expect(f.cursor_on and f.cx == 3 and f.cy == 17, "C hardware cursor")
    # P: the hint
    expect_eq(trim_end(f.screen.text_row(23)), "  m → record cycle to ./maqam-<ts>.mp4", "P hint")
    expect(f.screen.fg_at(2, 23) == rgb(55, 55, 70), "P hint color")

    # 6: the status line
    app.message = String()
    var f6 = basic(app, 80, 24)
    expect_eq(f6.screen.text_row(19), "  BPM:120 sus:1.2s vcf:off fx:off vol:1.00 phrases:0  [?] help  [z] sound  [z id", "6 status line")
    expect(f6.screen.fg_at(2, 19) == DIM, "6 status dim")
    app.paused = True
    var f6p = basic(app, 80, 24)
    expect(f6p.screen.text_row(19).startswith("  ⏸ PAUSED  BPM:120"), "6 paused")
    app.paused = False

    # 16: rows
    var a16 = fresh()
    run(a16, "bpm 180")
    run(a16, "g hijaz 4444")
    run(a16, "j 1 4")
    expect_int(len(a16.rows), 3, "16 three rows")
    var f16 = frame(a16, Editor(), Meter.initial(), Playback(1, 2, 0, -1), Progress.idle(), 80, 24)
    expect_eq(inner(f16.screen.text_row(1)), "│•  0: ·     [settings] bpm 180", "16 control row")
    expect(f16.screen.text_row(2).startswith("│•  1: ▶ ┌──>[1/1]      g hijaz 4444"), "16 phrase row: " + f16.screen.text_row(2))
    var c = f16.screen.col_of(2, "┌──>")
    expect(f16.screen.fg_at(c, 2) == rgb(95, 125, 230), "16 arrow color")
    var r0 = f16.screen.col_of(2, "X...X...")
    expect(r0 > 0, "16 rhythm present")
    expect(f16.screen.attr_at(r0 + 2, 2) == (ATTR_BOLD | ATTR_UNDERLINE), "16 current subdivision")
    expect(f16.screen.attr_at(r0 + 1, 2) == 0, "16 other subdivision")
    expect_eq(inner(f16.screen.text_row(3)), "│•  2: · ●   [1/4]      j 1 4", "16 jump row")
    var cdot = f16.screen.col_of(3, "●")
    expect(f16.screen.fg_at(cdot, 3) == rgb(70, 150, 255), "16 dot color")
    expect(f16.screen.fg_at(1, 1) == rgb(0, 0, 0), "16 guard black")
    var a16b = fresh()
    run(a16b, "d rast 211")
    var f16b = basic(a16b, 80, 24)
    expect(f16b.screen.text_row(1).find(" X...") > 0, "16 rhythm 211")

    # 17: missing target
    var a17 = fresh()
    var j7 = Row(K_JUMP, 0, "j 7 2")
    j7.target = 7
    j7.times = 2
    a17.rows.append(j7^)
    var f17 = basic(a17, 80, 24)
    expect_eq(inner(f17.screen.text_row(1)), "│•  0: ▶ [1/2]      j 7 2  [missing target]", "17 missing target")
    var cs = f17.screen.col_of(1, "j 7 2")
    expect(f17.screen.fg_at(cs, 1) == rgb(255, 80, 80), "17 source color")

    # 18, 19: the progress line
    var s18 = Screen(40, 1, INACTIVE_GRAY, BG)
    var p18 = Progress.idle()
    p18.recording = True
    p18.rec_done = 50
    p18.rec_total = 100
    draw_progress(s18, 0, p18)
    expect_eq(trim_end(s18.text_row(0)), "  ◉ rendering [=========>        ]  50%", "18 half")
    p18.rec_done = 100
    var s18b = Screen(40, 1, INACTIVE_GRAY, BG)
    draw_progress(s18b, 0, p18)
    expect_eq(trim_end(s18b.text_row(0)), "  ◉ rendering [==================] 100%", "18 full")
    var s19 = Screen(40, 1, INACTIVE_GRAY, BG)
    var p19 = Progress.idle()
    p19.downloading = True
    p19.dl_bytes = 1572864
    p19.dl_load = True
    p19.dl_name = String("amp")
    draw_progress(s19, 0, p19)
    expect_eq(trim_end(s19.text_row(0)), "  ↓ NAM [>   ] 1.5 MiB load amp", "19 download")

    # 3.6 wrapping
    var w = wrap_text("ab cdefghij k", 4)
    expect(len(w) == 4 and w[0] == "ab" and w[1] == "cdef" and w[2] == "ghij" and w[3] == "k", "3.6 wrap example")
    var w2 = wrap_text("one\n  two", 10)
    expect(len(w2) == 2 and w2[1] == "  two", "3.6 newline and leading whitespace")
    var w3 = wrap_text("aa bb cc", 5)
    expect(len(w3) == 2 and w3[0] == "aa bb" and w3[1] == "cc", "3.6 greedy at whitespace")

    # 3.9 tiny terminals: every size draws without error
    var tiny = fresh()
    run(tiny, "d bayati 4444")
    for H in range(0, 12):
        for W in range(0, 6):
            _ = basic(tiny, W, H)
    var f3 = basic(tiny, 20, 3)
    expect(not f3.cursor_on, "3.9 H=3 no cursor")

    # wide and control characters in performer text
    var aw = fresh()
    aw.message = String("日本\tx")
    var fw = basic(aw, 80, 24)
    expect_eq(trim_end(fw.screen.text_row(20)), "│日本 x" + String(" ") * 72 + "│", "0 wide and control text")

    # overlays: help lines and the embedded document
    var data = read_file_bytes("../../docs/help.md")
    var doc = String(unsafe_from_utf8=data)
    var want = List[String]()
    for ln in doc.split("\n"):
        want.append(String(ln))
    if len(want) > 0 and want[len(want) - 1] == "":
        _ = want.pop()
    var got = help_doc_lines()
    expect_int(len(got), len(want), "3.8 help doc line count (regenerate src/screen_help_doc.mojo)")
    for i in range(len(got)):
        expect_eq(got[i], want[i], "3.8 help doc line " + String(i + 1))
    var hl = help_lines()
    expect_eq(hl[0].text, "maqam-live — README", "3.8 help line 1")
    expect(hl[0].attr == (ATTR_BOLD | ATTR_UNDERLINE), "3.8 heading attrs")
    expect_eq(hl[3].text, "maqam-live", "3.8 '# ' heading")
    var ah = fresh()
    ah.overlay = OVERLAY_HELP
    var fh = draw_frame(ah, Editor(), Meter.initial(), Playback(0, -1, 0, -1), Progress.idle(), hl, 80, 24)
    expect_eq(trim_end(fh.screen.text_row(1)), "│  maqam-live — README" + String(" ") * 57 + "│", "3.8 help first line")
    expect(fh.screen.attr_at(1, 1) == 0 and fh.screen.attr_at(3, 1) == (ATTR_BOLD | ATTR_UNDERLINE), "3.8 prefix plain")
    expect(not fh.cursor_on, "3.8 cursor hidden")
    var al = fresh()
    al.overlay = OVERLAY_LS
    var fl = basic(al, 100, 30)
    expect_eq(trim_end(fl.screen.text_row(1)), "│  maqam-live — jins registry" + String(" ") * 70 + "│", "3.8 registry title")
    expect(fl.screen.fg_at(3, 4) == rgb(0, 160, 0), "3.8 registry usage color")
    # the escape sequences of a row (free tier, but the frame must carry the cells' styles)
    var sa = Screen(3, 1, INACTIVE_GRAY, BG)
    _ = sa.put(0, 0, "a", rgb(0, 255, 0), BG, ATTR_BOLD | ATTR_UNDERLINE, 0, 3)
    expect_eq(sa.row_ansi(0), "\x1b[1;1H\x1b[0;1;4;38;2;0;255;0;48;2;0;0;0ma\x1b[0;38;2;128;128;128;48;2;0;0;0m  ", "0 SGR truecolor row")
    var sw = Screen(4, 1, INACTIVE_GRAY, BG)
    _ = sw.put(0, 0, "日x", INACTIVE_GRAY, BG, 0, 0, 4)
    _ = sw.put(1, 0, "y", INACTIVE_GRAY, BG, 0, 0, 4)
    expect_eq(sw.text_row(0), " yx ", "0 no half wide character left")
    print("test_screen: ok")
