# tuning.md conformance tests (pitch, lattice, lookup, phrase build, create/delete, evolution,
# tuneto and its globals write, audition, colors, relative-key completion). The Apps of the tuneto
# tests write their globals file under build/tests (never the repository).

from check import expect, expect_eq, expect_int, f4list, ilist
from num import fixed
from tuning import parse_pitch, pitch_hz, snap_lattice, STARTUP_BASE, Registry
from timeline import App
from tuning import Pitch
from app_fs import make_dirs, remove_file
from score import jins_color, rhythm_cells, display_source
from rng import Rng


def scale_of(line: String) raises -> String:
    var a = App()
    _ = a.execute_line(line)
    expect(len(a.rows) == 1, "one row for " + line + " (" + a.message + ")")
    return f4list(a.rows[0].bar.scale)


def degrees_of(line: String) raises -> String:
    var a = App()
    _ = a.execute_line(line)
    expect(len(a.rows) == 1, "one row for " + line)
    return ilist(a.rows[0].bar.degrees)


def waypoints_of(line: String) raises -> String:
    var a = App()
    _ = a.execute_line(line)
    return ilist(a.rows[0].bar.waypoints)


def events_of(a: App) -> String:
    var s = String()
    ref b = a.rows[0].bar
    for i in range(b.total):
        if i > 0:
            s += " "
        s += ("K" if b.ev_kick[i] else "S") + fixed(b.ev_freq[i], 4)
    return s


def peak_of(a: App) -> Int:
    """The zigzag's peak (6.2): the largest waypoint."""
    var m = 0
    for w in a.rows[0].bar.waypoints:
        m = max(m, w)
    return m


def msg_of(line: String) -> String:
    var a = App()
    _ = a.execute_line(line)
    return a.message


def main() raises:
    # 1. pitch tokens
    var ok = False
    var p = parse_pitch("d", ok)
    expect(ok and p.letter == 100 and p.acc == 0 and p.octave == 4, "1 d")
    p = parse_pitch("c", ok)
    expect(ok and p.letter == 99 and p.acc == 0 and p.octave == 4, "1 c")
    p = parse_pitch("D#3", ok)
    expect(ok and p.letter == 100 and p.acc == 1 and p.octave == 3, "1 D#3")
    p = parse_pitch("b-", ok)
    expect(ok and p.letter == 98 and p.acc == -1 and p.octave == 4, "1 b-")
    p = parse_pitch("e45", ok)
    expect(ok and p.letter == 101 and p.acc == 0 and p.octave == 4, "1 e45")
    for t in ["h", "dx", "d+-"]:
        _ = parse_pitch(t, ok)
        expect(not ok, "1 not a pitch: " + t)
    # 2. hz
    var toks: List[String] = ["d4", "D#3", "b-4", "c4", "c+4", "e+4", "a5", "d0", "g-2"]
    var want: List[String] = ["293.6648", "154.6876", "464.0629", "522.0708", "293.6648", "330.3729", "880.9944", "18.3541", "92.9174"]
    for i in range(len(toks)):
        var q = parse_pitch(toks[i], ok)
        expect_eq(fixed(pitch_hz(STARTUP_BASE, q), 4), want[i], "2 hz " + toks[i])
    # 3. snap
    var xs: List[Float64] = [300.0, 580.0, 100.0, 1000.0, 311.0, 415.0]
    var sw: List[String] = ["293.6648", "522.0708", "391.5531", "495.5593", "309.3753", "412.5004"]
    for i in range(len(xs)):
        expect_eq(fixed(snap_lattice(STARTUP_BASE, xs[i]), 4), sw[i], "3 snap " + String(xs[i]))
    # 9. lookup
    var reg = Registry()
    var names: List[String] = ["ba", "ma", "mi", "za", "zam"]
    var full: List[String] = ["Bayati", "Major", "Minor", "Zaba", "Zamzam"]
    for i in range(len(names)):
        var k = reg.lookup(names[i])
        expect(k >= 0 and reg.entries[k].name == full[i], "9 lookup " + names[i])
    expect_eq(msg_of("d b 44"), "✗ unknown maqam 'b'  (nah bay hij rast kurd saba ajam major minor modes)", "9 unknown maqam")
    # 10. worked example
    expect_eq(scale_of("d bayati 4444"), "293.6648 320.3616 348.0472 391.5531 440.4972", "10 scale")
    var a10 = App()
    _ = a10.execute_line("d bayati 4444")
    expect_eq(a10.rows[0].bar.ratio_texts[0], "1/1 12/11 32/27 4/3 3/2", "10 ratio text")
    expect_eq(ilist(a10.rows[0].bar.waypoints), "0 2 1 2 0", "10 W (6.4)")
    expect_eq(ilist(a10.rows[0].bar.degrees), "0 1 1 2 2 2 2 1 1 1 2 2 2 2 1 1", "10 degrees (6.4)")
    expect_eq(events_of(a10), "K293.6648 S320.3616 S320.3616 S348.0472 K348.0472 S348.0472 S348.0472 S320.3616 K320.3616 S320.3616 S348.0472 S348.0472 K348.0472 S348.0472 S320.3616 S320.3616", "10 events (6.4)")
    expect_eq(rhythm_cells(a10.rows[0]), "X...X...X...X...", "10 rhythm display")
    # 11
    var a11 = App()
    _ = a11.execute_line("d bayati, a nahawand 332")
    expect_eq(f4list(a11.rows[0].bar.scale), "293.6648 320.3616 348.0472 391.5531 440.4972 495.5593 522.0708 587.3296", "11 scale")
    expect_eq(ilist(a11.rows[0].bar.waypoints), "0 4 2 0", "11 W")
    expect_eq(ilist(a11.rows[0].bar.degrees), "0 1 3 4 3 3 2 1", "11 degrees")
    expect_eq(events_of(a11), "K293.6648 S320.3616 S391.5531 K440.4972 S391.5531 S391.5531 K348.0472 S320.3616", "11 events")
    # 12-14
    expect_eq(scale_of("g hijaz 4444"), "391.5531 412.5004 495.5593 522.0708 587.3296", "12 scale")
    expect_eq(degrees_of("g hijaz 4444"), degrees_of("d bayati 4444"), "12 degrees")
    expect_eq(scale_of("c rast 332332"), "522.0708 587.3296 640.7232 696.0943 783.1061", "13 scale")
    expect_eq(waypoints_of("c rast 332332"), "0 2 1 2 1 2 0", "13 W")
    expect_eq(degrees_of("c rast 332332"), "0 1 1 2 2 1 1 2 2 2 1 1 1 2 2 1", "13 degrees")
    var a13 = App()
    _ = a13.execute_line("c rast 332332")
    expect_eq(rhythm_cells(a13.rows[0]), "X..X..X.X..X..X.", "13 rhythm")
    expect_eq(scale_of("d saba, b- saba 664"), "293.6648 318.1369 348.0472 367.0810 464.0629 502.7348 550.0005 580.0786", "14 scale")
    expect_eq(degrees_of("d saba, b- saba 664"), "0 1 1 2 3 3 4 4 3 3 3 2 2 2 1 1", "14 degrees")
    # 15 create
    var a15 = App()
    _ = a15.execute_line("create bayati2 8/9 1/1 12/11 32/27 4/3 3/2")
    expect_eq(a15.message, "created jins bayati2", "15 message")
    _ = a15.execute_line("d bayati2 44422")
    expect_eq(f4list(a15.rows[0].bar.scale), "293.6648 320.3616 348.0472 391.5531 440.4972 261.0354", "15 scale")
    expect_eq(ilist(a15.rows[0].bar.degrees), "0 1 2 2 3 3 2 2 1 2 2 3 3 2 1 1", "15 degrees")
    expect_eq(ilist(a15.rows[0].bar.waypoints), "0 3 1 3 1 0", "15 W")
    # 17, 18
    var a17 = App()
    _ = a17.execute_line("d bayati 4")
    expect_int(a17.rows[0].repeat, 4, "17 repeat")
    expect_eq(ilist(a17.rows[0].bar.groups), "3 3 2", "17 groups")
    expect_eq(ilist(a17.rows[0].bar.degrees), "0 1 1 2 2 1 1 1", "17 degrees")
    expect_eq(a17.rows[0].src, "d bayati 4", "17 source (the display form adds r4 in the TUI)")
    expect_int(len(a17.rows), 1, "17 one row")
    expect_eq(ilist(a17.rows[0].bar.waypoints), "0 2 1 0", "17 W")
    expect_eq(display_source(a17.rows[0]), "d bayati 4 r4", "17 display source")
    var a18 = App()
    _ = a18.execute_line("d bayati 1111")
    expect_eq(events_of(a18), "S293.6648 S348.0472 S320.3616 S348.0472", "18 events")
    expect_eq(ilist(a18.rows[0].bar.groups), "1 1 1 1", "18 groups")
    expect_eq(ilist(a18.rows[0].bar.degrees), "0 2 1 2", "18 degrees")
    expect_eq(rhythm_cells(a18.rows[0]), "....", "18 rhythm")
    # 20
    var a20 = App()
    _ = a20.execute_line("d bayati, a hijaz 4444")
    expect_eq(ilist(a20.rows[0].bar.waypoints), "0 4 2 4 0", "20 W")
    expect_eq(ilist(a20.last_rhythm), "4 4 4 4", "20 remembered")
    expect_eq(ilist(a20.rows[0].bar.groups), "4 4 4 4", "20 groups")
    expect_eq(ilist(a20.rows[0].bar.degrees), "0 1 2 3 4 4 3 3 2 3 3 4 4 3 2 1", "20 degrees")
    # 25, 26
    expect_eq(scale_of("D4 BAYATI 4444"), scale_of("d bayati 4444"), "25 case")
    expect_eq(scale_of("c+ rast 4444"), "293.6648 330.3729 360.4068 391.5531 440.4972", "25 c+")
    expect_eq(scale_of("d4 major 1234567"), "293.6648 330.3729 367.0810 391.5531 440.4972 489.4413 550.6215", "26 scale")
    expect_eq(waypoints_of("d4 major 1234567"), "0 3 1 3 1 3 1 0", "26 W")
    var a26 = App()
    _ = a26.execute_line("d4 major 1234567")
    expect_eq(ilist(a26.rows[0].bar.groups), "1 2 3 4 5 6 7", "26 groups")
    expect_eq(rhythm_cells(a26.rows[0]), ".X.X..X...X....X.....X......", "26 rhythm")
    # 27, 28
    var a27 = App()
    _ = a27.execute_line("create Drone 1/1")
    _ = a27.execute_line("d drone 44")
    expect_eq(ilist(a27.rows[0].bar.waypoints), "0 0 0", "27 W")
    expect_eq(a27.message, "", "27 no error")
    expect_eq(f4list(a27.rows[0].bar.scale), "293.6648", "27 scale")
    expect_int(peak_of(a27), 0, "27 peak 0")
    expect_eq(events_of(a27), "K293.6648 S293.6648 S293.6648 S293.6648 K293.6648 S293.6648 S293.6648 S293.6648", "27 events")
    var a28 = App()
    _ = a28.execute_line("create Pair 1/1 3/2")
    _ = a28.execute_line("d pair 4444")
    expect_eq(ilist(a28.rows[0].bar.degrees), "0 0 1 1 1 1 1 1 1 1 1 1 1 1 1 0", "28 degrees")
    expect_eq(f4list(a28.rows[0].bar.scale), "293.6648 440.4972", "28 scale")
    expect_int(peak_of(a28), 1, "28 peak 1")
    expect_eq(ilist(a28.rows[0].bar.waypoints), "0 1 1 1 0", "28 W")
    # 29 rejections
    expect_eq(msg_of("h bayati"), "✗ unknown pitch 'h'", "29 h")
    expect_eq(msg_of("d"), "✗ missing maqam", "29 d")
    expect_eq(msg_of("d bayati,"), "✗ missing pitch", "29 comma")
    expect_eq(msg_of("r3"), "✗ empty phrase", "29 r3")
    expect_eq(msg_of("d bayati x"), "✗ rhythm 'x' must be non-zero digits", "29 x")
    expect_eq(msg_of("d bayati 4444 r25"), "✗ repeat 25 is too many; a phrase repeats at most r20 (use a jump for longer loops)", "29 r25")
    expect_eq(msg_of("5"), "✗ empty phrase", "29 5")
    expect_eq(msg_of("25"), "✗ unknown pitch '25'", "29 25")
    expect_eq(msg_of("r25"), "✗ repeat 25 is too many; a phrase repeats at most r20 (use a jump for longer loops)", "29 r25 alone")
    var a29 = App()
    _ = a29.execute_line("d bayati 4444")
    for l in ["h bayati", "d", "d bayati,", "r3", "5", "25", "d bayati x", "d bayati 4444 r25", "r25"]:
        _ = a29.execute_line(l)
        expect_int(len(a29.rows), 1, "29 no row added: " + l)
        expect_eq(ilist(a29.last_rhythm), "4 4 4 4", "29 remembered rhythm unchanged: " + l)
    # 30 repeats
    var a30 = App()
    _ = a30.execute_line("d bayati 4444 3")
    expect(a30.rows[0].repeat == 3 and a30.rows[0].src == "d bayati 4444 3", "30 repeat 3")
    expect_eq(display_source(a30.rows[0]), "d bayati 4444 3 r3", "30 display")
    _ = a30.execute_line("d bayati 4444 r0")
    expect_int(a30.rows[1].repeat, 1, "30 r0 repeat 1")
    _ = a30.execute_line("d bayati 4444 21")
    expect_int(a30.rows[2].repeat, 1, "30 21 repeat 1")
    _ = a30.execute_line("d bayati 000")
    expect_int(a30.rows[3].repeat, 1, "30 000 repeat 1")
    expect_eq(ilist(a30.rows[3].bar.groups), "4 4 4 4", "30 000 plays the remembered rhythm")
    # 31, 32
    expect_eq(msg_of("create Qq 9/8 4/3"), "✗ scale must include 1/1", "31 unison")
    expect_eq(msg_of("create Qq 1/1 1/1"), "✗ scale ratios must be strictly ascending", "31 ascending")
    expect_eq(msg_of("create Qq 1/0"), "✗ bad ratio '1/0'", "31 1/0")
    expect_eq(msg_of("create x 1/1"), "✗ jins name 'x' must be 2 to 32 letters, digits, - or _, starting with a letter", "31 name")
    expect_eq(msg_of("create Qq 0/1 1/1"), "✗ bad ratio '0/1'", "31 0/1")
    expect_eq(msg_of("create Qq"), "✗ need at least one ratio", "31 no ratio")
    expect_eq(msg_of("create"), "✗ usage: create <Name> <ratios…>", "31 usage")
    expect_eq(msg_of("create wide 1/1 3/1"), "created jins wide", "31 wide")
    # 38 repeats without a sign
    var a38 = App()
    _ = a38.execute_line("d bayati r+3")
    expect(len(a38.rows) == 1 and a38.rows[0].repeat == 1, "38 r+3 one row, repeat 1")
    expect_eq(ilist(a38.rows[0].bar.groups), "3", "38 r+3 is the rhythm")
    _ = a38.execute_line("d bayati 4444 +5")
    expect_int(a38.rows[1].repeat, 1, "38 +5 ignored")
    _ = a38.execute_line("d bayati 4444 R2")
    expect_int(a38.rows[2].repeat, 2, "38 R2 repeat 2")
    expect_eq(a38.rows[2].src, "d bayati 4444 R2", "38 R2 source")
    expect_eq(display_source(a38.rows[2]), "d bayati 4444 R2", "38 R2 display")
    var a32 = App()
    _ = a32.execute_line("delete Rast")
    expect_eq(a32.message, "deleted jins Rast", "32 delete")
    _ = a32.execute_line("d rast 332")
    expect_eq(a32.message, "✗ unknown maqam 'rast'  (nah bay hij rast kurd saba ajam major minor modes)", "32 after delete")
    # 33 custom entry with a built-in's name
    var a33 = App()
    _ = a33.execute_line("create bayati 1/1 9/8 5/4")
    _ = a33.execute_line("d bayati 4444")
    _ = a33.execute_line("d Bayati 4444")
    expect_eq(f4list(a33.rows[0].bar.scale), "293.6648 330.3729 367.0810", "33 custom")
    expect_eq(f4list(a33.rows[1].bar.scale), "293.6648 320.3616 348.0472 391.5531 440.4972", "33 built-in")
    # 35 evolution from process start
    var a35 = App()
    _ = a35.execute_line("d bayati 4444 r4")
    var e = Rng()
    var b = a35.rows[0].bar.copy()
    for i in range(3):
        expect_eq(ilist(b.waypoints), "0 2 1 2 0", "35 play " + String(i + 1))
        b.evolve(e)
    expect_eq(ilist(b.waypoints), "0 3 1 2 0", "35 play 4")
    # 4-8: tuneto (the globals file under build/tests)
    make_dirs("build/tests/tuning")
    var gp = String("build/tests/tuning/globals.ml")
    var t4 = App()
    t4.globals_path = gp
    _ = t4.execute_line("tuneto a")
    expect_eq(t4.message, "tuneto a → standard MIDI a", "4 message")
    expect_eq(fixed(pitch_hz(t4.base, Pitch(100, 0, 4)), 4), "293.3333", "4 hz(d4)")
    expect_eq(fixed(pitch_hz(t4.base, Pitch(97, 0, 4)), 4), "440.0000", "4 hz(a4)")
    var t5 = App()
    t5.globals_path = gp
    _ = t5.execute_line("tuneto c")
    expect_eq(fixed(t5.base, 4), "147.1644", "5 base")
    _ = t5.execute_line("g hijaz 4444")
    expect_eq(f4list(t5.rows[0].bar.scale), "196.2192 206.7165 248.3399 261.6256 294.3288", "5 scale")
    var t6 = App()
    t6.globals_path = gp
    _ = t6.execute_line("tuneto b-")
    expect_eq(fixed(t6.base, 4), "294.9943", "6 base b-")
    _ = t6.execute_line("c rast 4444")
    expect_eq(f4list(t6.rows[0].bar.scale), "524.4342 589.9885 643.6238 699.2456 786.6513", "6 scale")
    _ = t6.execute_line("tuneto c+5")
    expect_eq(fixed(t6.base, 4), "277.1826", "6 base c+5")
    expect_eq(t6.message, "tuneto c+5 → standard MIDI c+5", "6 message c+5")
    _ = t6.execute_line("tuneto e+")
    expect_eq(fixed(t6.base, 4), "310.4251", "6 base e+")
    var t7 = App()
    t7.globals_path = gp
    _ = t7.execute_line("tuneto h")
    expect_eq(t7.message, "✗ unknown pitch 'h'; type a pitch like c, d, a, or b- after tuneto", "7 unknown")
    _ = t7.execute_line("tuneto")
    expect_eq(t7.message, "✗ type a pitch after tuneto, like tuneto c or tuneto b-", "7 missing")
    var t8 = App()
    t8.globals_path = gp
    _ = t8.execute_line("tuneto d")
    _ = t8.execute_line("d bayati 4444")
    expect_eq(f4list(t8.rows[0].bar.scale), "293.6648 320.3616 348.0471 391.5530 440.4972", "8 scale")
    remove_file(gp)
    # 40: the globals file cannot be written
    var t40 = App()
    t40.globals_path = String("/nonexistent-dir/g.ml")
    _ = t40.execute_line("tuneto a")
    expect_eq(t40.message, "✗ could not write /nonexistent-dir/g.ml; check directory permissions, then try the command again: No such file or directory", "40 message")
    expect_eq(fixed(pitch_hz(t40.base, Pitch(100, 0, 4)), 4), "293.6648", "40 hz(d4)")
    _ = t40.execute_line("d bayati 4444")
    expect_eq(f4list(t40.rows[0].bar.scale), "293.6648 320.3616 348.0472 391.5531 440.4972", "40 scale")
    # 34: audition
    var t34 = App()
    var o34 = t34.execute_line("audition bayati")
    expect_eq(t34.message, "auditioning d Bayati", "34 message")
    var pv = o34.audio[8].row.bar.copy()
    expect_eq(f4list(pv.ev_freq), "293.6648 293.6648 320.3616 320.3616 348.0472 348.0472 391.5531 391.5531 440.4972 440.4972 391.5531 391.5531 348.0472 348.0472 320.3616 320.3616 293.6648 293.6648", "34 events")
    for k in pv.ev_kick:
        expect(not k, "34 all snares")
    _ = t34.execute_line("audition xx")
    expect_eq(t34.message, "✗ unknown maqam 'xx'", "34 unknown")
    _ = t34.execute_line("audition d saba, b- saba")
    expect_eq(t34.message, "auditioning d saba, b- saba", "34 stacked")
    # 36: colors
    var reg36 = Registry()
    var names36: List[String] = ["Bayati", "Hijaz", "Major"]
    var want36: List[String] = ["59,150,156", "52,138,91", "68,118,183"]
    for i in range(3):
        var c = jins_color(reg36.entries[reg36.find_exact(names36[i])])
        expect_eq(String(c.r) + "," + String(c.g) + "," + String(c.b), want36[i], "36 color " + names36[i])
    # 37: relative-key completion
    var t37 = App()
    _ = t37.execute_line("d bayati 4444 r2")
    expect_eq(t37.tab("c"), "c rast 4444 r2", "37 bayati")
    var t37b = App()
    _ = t37b.execute_line("d hijaz 4444")
    expect_eq(t37b.tab("c"), "c", "37 hijaz")
    print("test_tuning: all expectations met")
