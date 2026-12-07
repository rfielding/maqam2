# terminal.md 4.1 key decoding and 7 tests 8-12, 20, 21 (the quit flag) through the Editor.

from check import expect, expect_eq, expect_int
from keys import (
    Key, decode_key, KEY_NONE, KEY_CHAR, KEY_ENTER, KEY_TAB, KEY_BACKSPACE, KEY_DELETE, KEY_LEFT,
    KEY_RIGHT, KEY_UP, KEY_DOWN, KEY_HOME, KEY_END, KEY_PAGEUP, KEY_PAGEDOWN, KEY_ESC, KEY_CTRL_C,
    KEY_CTRL_Q, KEY_SHIFT_TAB,
)
from tui_state import Editor
from tui_services import UiStub
from app import App, OVERLAY_NONE, OVERLAY_HELP, OVERLAY_LS


def bytes_of(s: String) -> List[UInt8]:
    var b = List[UInt8]()
    for c in s.as_bytes():
        b.append(c)
    return b^


def one(s: String, kind: Int, used: Int, name: String) raises:
    var k = decode_key(bytes_of(s), 0)
    if k.kind != kind or k.used != used:
        raise Error("FAILED: 4.1 " + name + ": kind " + String(k.kind) + " used " + String(k.used))


def key(k: Int) -> Key:
    return Key(k, String(), 1)


def typ(mut ed: Editor, mut app: App[UiStub], s: String):
    for cp in s.codepoints():
        ed.handle(app, Key(KEY_CHAR, String(cp), 1))


def press(mut ed: Editor, mut app: App[UiStub], k: Int):
    ed.handle(app, key(k))


def fresh() -> App[UiStub]:
    var a = App[UiStub]()
    a.globals_path = String("build/tests/no-such-globals.ml")
    return a^


def main() raises:
    # 4.1
    one("\x1b", KEY_ESC, 1, "ESC alone")
    one("\x1b\x1b", KEY_ESC, 2, "ESC ESC")
    one("\x1b[A", KEY_UP, 3, "up")
    one("\x1bOA", KEY_UP, 3, "SS3 up")
    one("\x1b[1;5A", KEY_UP, 6, "ctrl-up")
    one("\x1b[B", KEY_DOWN, 3, "down")
    one("\x1bOB", KEY_DOWN, 3, "SS3 down")
    one("\x1b[C", KEY_RIGHT, 3, "right")
    one("\x1b[D", KEY_LEFT, 3, "left")
    one("\x1b[H", KEY_HOME, 3, "home H")
    one("\x1bOH", KEY_HOME, 3, "home OH")
    one("\x1b[1~", KEY_HOME, 4, "home 1~")
    one("\x1b[7~", KEY_HOME, 4, "home 7~")
    one("\x1b[F", KEY_END, 3, "end F")
    one("\x1bOF", KEY_END, 3, "end OF")
    one("\x1b[4~", KEY_END, 4, "end 4~")
    one("\x1b[8~", KEY_END, 4, "end 8~")
    one("\x1b[3~", KEY_DELETE, 4, "delete")
    one("\x1b[5~", KEY_PAGEUP, 4, "pgup")
    one("\x1b[6~", KEY_PAGEDOWN, 4, "pgdn")
    one("\x1b[Z", KEY_SHIFT_TAB, 3, "shift-tab")
    one("\x1b[15~", KEY_NONE, 5, "F5 consumed whole")
    one("\x1bOP", KEY_NONE, 3, "F1 consumed whole")
    one("\r", KEY_ENTER, 1, "CR")
    one("\t", KEY_TAB, 1, "TAB")
    one("\x7f", KEY_BACKSPACE, 1, "DEL")
    one("\x08", KEY_BACKSPACE, 1, "BS")
    one("\x03", KEY_CTRL_C, 1, "ETX")
    one("\x11", KEY_CTRL_Q, 1, "DC1")
    one("\x01", KEY_NONE, 1, "ctrl-a ignored")
    one("\n", KEY_NONE, 1, "LF ignored")
    var ka = decode_key(bytes_of("\x1bx"), 0)
    expect(ka.kind == KEY_CHAR and ka.ch == "x" and ka.used == 2, "4.1 alt-x is x")
    var ku = decode_key(bytes_of("é!"), 0)
    expect(ku.kind == KEY_CHAR and ku.ch == "é" and ku.used == 2, "4.1 UTF-8 character")
    # a paste: decoded one key at a time
    var paste = bytes_of("ab\x1b[D\r")
    var i = 0
    var kinds = List[Int]()
    while i < len(paste):
        var k = decode_key(paste, i)
        kinds.append(k.kind)
        i += k.used
    expect(len(kinds) == 4 and kinds[2] == KEY_LEFT and kinds[3] == KEY_ENTER, "2.2 paste key by key")

    # 8 editing
    var app = fresh()
    var ed = Editor()
    typ(ed, app, "abc")
    press(ed, app, KEY_LEFT)
    press(ed, app, KEY_LEFT)
    typ(ed, app, "X")
    expect_eq(ed.input(), "aXbc", "8 insert")
    expect_int(ed.cursor, 2, "8 cursor")
    press(ed, app, KEY_HOME)
    press(ed, app, KEY_DELETE)
    expect_eq(ed.input(), "Xbc", "8 home delete")
    expect_int(ed.cursor, 0, "8 cursor 0")
    press(ed, app, KEY_BACKSPACE)
    expect_eq(ed.input(), "Xbc", "8 backspace at 0")
    press(ed, app, KEY_END)
    press(ed, app, KEY_DELETE)
    expect_eq(ed.input(), "Xbc", "8 delete at end")
    press(ed, app, KEY_ESC)

    # 9 history
    var a9 = fresh()
    var e9 = Editor()
    typ(e9, a9, "bpm 100")
    press(e9, a9, KEY_ENTER)
    typ(e9, a9, "bpm 100")
    press(e9, a9, KEY_ENTER)
    typ(e9, a9, " s 1 ")
    press(e9, a9, KEY_ENTER)
    expect(len(e9.history) == 2 and e9.history[0] == "bpm 100" and e9.history[1] == "s 1", "9 history")
    typ(e9, a9, "x")
    press(e9, a9, KEY_UP)
    expect_eq(e9.input(), "s 1", "9 up 1")
    press(e9, a9, KEY_UP)
    expect_eq(e9.input(), "bpm 100", "9 up 2")
    press(e9, a9, KEY_UP)
    expect_eq(e9.input(), "bpm 100", "9 up 3")
    press(e9, a9, KEY_DOWN)
    expect_eq(e9.input(), "s 1", "9 down 1")
    press(e9, a9, KEY_DOWN)
    expect_eq(e9.input(), "x", "9 down 2")
    expect_int(e9.cursor, 1, "9 cursor")

    # 10 Enter repeats
    var a10 = fresh()
    var e10 = Editor()
    typ(e10, a10, "bpm 100")
    press(e10, a10, KEY_ENTER)
    var n0 = len(a10.rows)
    press(e10, a10, KEY_ENTER)
    expect_int(len(a10.rows), n0 + 1, "10 executed again")
    expect_int(len(e10.history), 1, "10 no new history entry")

    # 11 Esc
    var a11 = fresh()
    var e11 = Editor()
    typ(e11, a11, "abc")
    press(e11, a11, KEY_ESC)
    expect(e11.input() == "" and e11.cursor == 0 and a11.message == "", "11 esc")

    # 12 (part) metadata completion through Tab
    var a12 = fresh()
    var e12 = Editor()
    typ(e12, a12, "vcf")
    press(e12, a12, KEY_TAB)
    expect_eq(e12.input(), "vcf cut ", "12 vcf tab")
    expect_int(e12.cursor, 8, "12 cursor at end")
    press(e12, a12, KEY_TAB)
    expect_eq(e12.input(), "vcf cut ", "12 unchanged")
    expect_eq(a12.message, "vcf cut <10..22000 Hz|+n|-n|+nt>", "12 hint")

    # page keys
    press(e12, a12, KEY_PAGEDOWN)
    press(e12, a12, KEY_PAGEDOWN)
    press(e12, a12, KEY_PAGEUP)
    expect_int(e12.msg_scroll, 1, "4.2 message scroll")
    press(e12, a12, KEY_PAGEUP)
    press(e12, a12, KEY_PAGEUP)
    expect_int(e12.msg_scroll, 0, "4.2 scroll not below 0")

    # 20 overlay keys
    var a20 = fresh()
    var e20 = Editor()
    typ(e20, a20, "?")
    press(e20, a20, KEY_ENTER)
    expect_int(a20.overlay, OVERLAY_HELP, "20 help open")
    press(e20, a20, KEY_DOWN)
    press(e20, a20, KEY_DOWN)
    expect_int(e20.ov_scroll, 2, "20 scroll 2")
    press(e20, a20, KEY_HOME)
    expect_int(e20.ov_scroll, 0, "20 home")
    press(e20, a20, KEY_CTRL_C)
    expect(a20.overlay == OVERLAY_NONE and not a20.quit, "20 ctrl-c closes, no quit")
    typ(e20, a20, "ls")
    press(e20, a20, KEY_ENTER)
    expect_int(a20.overlay, OVERLAY_LS, "20 ls open")
    typ(e20, a20, "x")
    expect(a20.overlay == OVERLAY_NONE and e20.input() == "", "20 x closes, inserts nothing")

    # 21 quit keys and commands
    var a21 = fresh()
    var e21 = Editor()
    press(e21, a21, KEY_CTRL_Q)
    expect(a21.quit, "21 ctrl-q")
    var a21b = fresh()
    var e21b = Editor()
    press(e21b, a21b, KEY_CTRL_C)
    expect(a21b.quit, "21 ctrl-c")
    var a21c = fresh()
    var e21c = Editor()
    typ(e21c, a21c, "quit")
    press(e21c, a21c, KEY_ENTER)
    expect(a21c.quit, "21 quit command")
    print("test_keys: ok")
