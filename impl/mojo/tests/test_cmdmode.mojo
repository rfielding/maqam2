# services.md 8 test 47 (command mode splitting) and the selection of 5.1 and the final line of
# 5.3. Test 48 runs the whole program (App, audio, recorder) and belongs to the App's tests.

from check import expect, expect_eq, expect_int
from cmdmode import select_mode, split_commands, final_stdout_line, echo_line, MODE_TUI, MODE_RENDER, MODE_BENCH, MODE_COMMAND


def main() raises:
    var a: List[String] = ["load", "bayati.mq", "--", "m2"]
    var c = split_commands(a)
    expect_int(len(c), 2, "47 two commands")
    expect_eq(c[0], "load bayati.mq", "47 first")
    expect_eq(c[1], "m2", "47 second")
    var b: List[String] = ["--", "--", "x", "--"]
    var c2 = split_commands(b)
    expect_int(len(c2), 1, "47 one command")
    expect_eq(c2[0], "x", "47 x")
    var d: List[String] = ["d bayati 4444", "--", "--", "m", "--"]
    var c3 = split_commands(d)
    expect_int(len(c3), 2, "terminal 22 two commands")
    expect_eq(c3[0], "d bayati 4444", "terminal 22 first")
    expect_eq(c3[1], "m", "terminal 22 second")
    var one: List[String] = ["d rast 4; bpm 90"]
    expect_eq(split_commands(one)[0], "d rast 4; bpm 90", "5.2 one command")
    expect_int(select_mode(List[String]()), MODE_TUI, "5.1 tui")
    var r: List[String] = ["--render", "s.mq"]
    expect_int(select_mode(r), MODE_RENDER, "5.1 render")
    var be: List[String] = ["--bench"]
    expect_int(select_mode(be), MODE_BENCH, "5.1 bench")
    expect_int(select_mode(a), MODE_COMMAND, "5.1 command")
    expect_eq(echo_line("m"), "> m", "5.3 echo")
    var has = False
    expect_eq(final_stdout_line("./maqam-1.mp4", "✗ x", has), "./maqam-1.mp4", "5.3 recording wins")
    expect(has, "5.3 has line")
    expect_eq(final_stdout_line("", "✗ x", has), "✗ x", "5.3 message")
    _ = final_stdout_line("", "", has)
    expect(not has, "5.3 nothing")
    print("test_cmdmode: ok")
