# Conformance tests no other test file checked: tuning.md 16, 19, 21-24 (phrase builds), 39
# (`create` check order and the 256-name limit); timeline.md 22 (reading V1) and 39 (number
# formatting per field in `save`); terminal.md 12-15 (completion), 26 (carpet geometry) and 27 (label title and
# ratios); services.md 41 (the 2-sample float WAV) and 35's "nothing is written" for a recording
# that is too long (through the App with the live services). Files under build/tests/xmisc.

from std.os import listdir
from std.pathlib import cwd
from std.ffi import external_call, c_int
from check import expect, expect_eq, expect_int, expect_near, f4list, ilist
from num import cbuf, fixed
from fileio import write_file_text, read_file_bytes, wav_float_mono
from app import App
from app_fs import make_dirs
from carpet import point, label_title, label_ratios
from http import Seam
from services_live import LiveServices

comptime ROOT = "build/tests/xmisc"


def fresh() -> App[]:
    var a = App()
    a.globals_path = String(ROOT) + "/globals.ml"
    a.nam_cache_dir = String(ROOT) + "/nam"
    return a^


def run(mut a: App[], lines: String):
    for l in lines.split("\n"):
        if String(l).byte_length() > 0:
            _ = a.execute_line(String(l))


def events(a: App[], i: Int) -> String:
    var s = String()
    ref b = a.rows[i].bar
    for k in range(b.total):
        if k > 0:
            s += " "
        s += ("K" if b.ev_kick[k] else "S") + fixed(b.ev_freq[k], 4)
    return s


def boundaries(a: App[], i: Int) -> String:
    """Scale indices where the owning jins changes (tuning.md 6.1 boundaries)."""
    ref o = a.rows[i].bar.owners
    var out = List[Int]()
    for k in range(1, len(o)):
        if o[k] != o[k - 1]:
            out.append(k)
    return ilist(out)


comptime BRIGHT = "create bright 1/1 13/12 12/11 11/10 10/9 9/8 8/7 7/6 6/5 5/4 4/3 3/2"


def test_tuning() raises:
    # 16
    var a = fresh()
    run(a, "create tri 1/1 5/4 3/2\nd tri 4444")
    expect_eq(f4list(a.rows[0].bar.scale), "293.6648 367.0810 440.4972", "tuning 16 scale")
    expect(events(a, 0).startswith("K293.6648 S367.0810 S367.0810 S440.4972 K440.4972"), "tuning 16 events: " + events(a, 0))
    # 19
    var b = fresh()
    run(b, "d bayati 4444, a hijaz")
    expect_eq(ilist(b.rows[0].bar.groups), "3 3 2", "tuning 19 groups remembered")
    expect_eq(f4list(b.rows[0].bar.scale), "293.6648 320.3616 348.0472 391.5531 440.4972 464.0629 557.5043 587.3296", "tuning 19 scale")
    expect_eq(ilist(b.last_rhythm), "3 3 2", "tuning 19 remembered afterwards")
    # 21
    var c = fresh()
    run(c, "a hijaz, d hijaz 332332")
    expect_eq(f4list(c.rows[0].bar.scale), "440.4972 464.0629 557.5043 587.3296 660.7458 293.6648 309.3753 371.6695 391.5531", "tuning 21 scale")
    expect_eq(boundaries(c, 0), "5", "tuning 21 boundaries")
    expect_eq(ilist(c.rows[0].bar.waypoints), "0 4 2 4 2 4 0", "tuning 21 W")
    # 22
    var d = fresh()
    run(d, BRIGHT + "\nd bright 864332")
    expect_int(len(d.rows[0].bar.scale), 10, "tuning 22 n")
    expect_eq(f4list(d.rows[0].bar.scale), "293.6648 318.1369 323.0313 330.3729 335.6169 342.6089 352.3978 367.0810 391.5531 440.4972", "tuning 22 scale")
    expect_eq(ilist(d.rows[0].bar.waypoints), "0 4 2 4 2 4 0", "tuning 22 W")
    expect_int(d.rows[0].bar.total, 26, "tuning 22 subdivisions")
    # 23
    var e = fresh()
    run(e, "d bayati 21\n" + BRIGHT + "\nd bright 4444")
    expect_eq(ilist(e.rows[1].bar.waypoints), "0 2 1 2 0", "tuning 23 W")
    # 24
    var f = fresh()
    run(f, "e- kurd 4040")
    expect_eq(ilist(f.rows[0].bar.groups), "4 4", "tuning 24 groups")
    expect_eq(f4list(f.rows[0].bar.scale), "309.3753 325.9262 366.6670 412.5004 464.0629", "tuning 24 scale")
    run(f, "f+ ajam 9")
    expect_int(f.rows[1].repeat, 9, "tuning 24 repeat")
    expect_eq(ilist(f.rows[1].bar.groups), "4 4", "tuning 24 remembered")
    expect_eq(f4list(f.rows[1].bar.scale), "371.6695 418.1282 464.5869 495.5593 557.5043", "tuning 24 ajam scale")
    # 39
    var g = fresh()
    run(g, "create x 0/1")
    expect_eq(g.message, "✗ jins name 'x' must be 2 to 32 letters, digits, - or _, starting with a letter", "tuning 39 name")
    run(g, "create Qq 9/8 x")
    expect_eq(g.message, "✗ bad ratio 'x'", "tuning 39 bad ratio first")
    var many = String("create Qq")
    for _ in range(65):
        many += " 1/1"
    run(g, many)
    expect_eq(g.message, "✗ a jins has at most 64 ratios", "tuning 39 count before ascending")
    var k = 0
    while k < 400:
        var nm = "Zq" + String(k)
        _ = g.execute_line("create " + nm + " 1/1 9/8")
        if g.message.startswith("✗ too many jins"):
            break
        k += 1
    run(g, "create Newname 9/8")
    expect_eq(g.message, "✗ scale must include 1/1", "tuning 39 unison before the limit")
    run(g, "create Newname 1/1")
    expect_eq(g.message, "✗ too many jins (256); delete one first", "tuning 39 limit")
    run(g, "create Rast 1/1 9/8")
    expect_eq(g.message, "created jins Rast", "tuning 39 redefining an existing name")


def test_timeline() raises:
    make_dirs(ROOT)
    # 22: V1
    write_file_text(String(ROOT) + "/v1.mq", "MAQAM_SESSION_V1\ncreate Zx 1/1 9/8 5/4\nbpm 100\nP|3|2|d zx 4444\nJ|7|3|0\nP|1|1|d rast 33\ns 2\n")
    var a = fresh()
    run(a, "load " + String(ROOT) + "/v1.mq")
    expect(a.message.startswith("loaded session ← "), "timeline 22 load: " + a.message)
    expect_int(a.next_id, 8, "timeline 22 next id")
    run(a, "save " + String(ROOT) + "/v1-out.mq")
    var s = String(unsafe_from_utf8=read_file_bytes(String(ROOT) + "/v1-out.mq"))
    expect(s.find("B|0|100\nP|3|2|d zx 4444\nJ|7|3|1\nP|1|1|d rast 33\nS|2|2\n") >= 0, "timeline 22 rows: " + s)
    # 39: number formatting per field
    var b = fresh()
    run(b, "bpm 100")
    run(b, "bpm *1.1")
    expect_eq(b.message, "BPM line → 110.00", "timeline 39 message")
    run(b, "i 0 vol 0.1\ni 0 sym decay 0.9999\nvcf cut 1000.0000001 res *1.1\ni 0 nam gain 0.3")
    run(b, "save " + String(ROOT) + "/fmt.mq")
    var t = String(unsafe_from_utf8=read_file_bytes(String(ROOT) + "/fmt.mq"))
    expect(t.endswith("L|2|vol 0.1\nY|3|sym decay 0.9999\nN|5|nam gain 0.3\nB|0|100\nB|1|110.00000000000001\nV|4|vcf cut 1000.0000001 res *1.1\n"), "timeline 39 save: " + t)


def test_terminal() raises:
    # 26: tick 0 of N = 6
    var x: Float64 = 0.0
    var y: Float64 = 0.0
    point(214.0, 1.0 / 12.0, x, y)
    expect_near(x, 747.0, 0.05, "terminal 26 x")
    expect_near(y, 174.7, 0.05, "terminal 26 y")
    # 27
    var a = fresh()
    run(a, "d bayati, a hijaz 332\nd rast 4444\nd bayati 4444")
    expect_eq(label_title(a.rows[0]), "D BAYATI+A HIJAZ", "terminal 27 title")
    expect_eq(label_title(a.rows[1]), "D", "terminal 27 single jins")
    expect_eq(label_ratios(a.rows[2]), "12/11 32/27 4/3 3/2", "terminal 27 ratios")
    # 12: metadata completion
    var t = fresh()
    expect_eq(t.tab("vcf"), "vcf cut ", "terminal 12 vcf")
    expect_eq(t.tab("vcf cut "), "vcf cut ", "terminal 12 vcf cut input")
    expect_eq(t.message, "vcf cut <10..22000 Hz|+n|-n|+nt>", "terminal 12 vcf cut message")
    expect_eq(t.tab("vcf k"), "vcf kanun cut ", "terminal 12 vcf k")
    expect_eq(t.tab("filter mic"), "vcf mic cut ", "terminal 12 filter mic")
    expect_eq(t.tab("vcf wave s"), "vcf wave sin ", "terminal 12 vcf wave s")
    expect_eq(t.tab("nam "), "nam load ", "terminal 12 nam")
    expect_eq(t.tab("nam load "), "nam load ", "terminal 12 nam load input")
    expect_eq(t.message, "nam load <value name/path/url|+n|-n|+nt>", "terminal 12 nam load message")
    expect_eq(t.tab("q"), "q", "terminal 12 q input")
    expect_eq(t.message, "vcf res <0..0.98|+n|-n|+nt>", "terminal 12 q message")
    expect_eq(t.tab("sym de"), "sym decay ", "terminal 12 sym de")
    expect_eq(t.tab("sym d"), "sym drums decay ", "terminal 12 sym d: targets first")
    expect_eq(t.tab("vcf cut=800 res 0.5 "), "vcf cut=800 res 0.5 drive ", "terminal 12 =value kept")
    expect_eq(t.tab("nam gain "), "nam gain ", "terminal 12 nam gain input")
    expect_eq(t.message, "nam gain <0..100|+n|-n|+nt>", "terminal 12 nam gain message")
    # 13: edit completion
    var e = fresh()
    run(e, "bpm 120\nbpm 120\nbpm 120\nd bayati 4444 r2")
    expect_int(e.rows[3].id, 3, "terminal 13 row id 3")
    expect_int(e.rows[3].repeat, 2, "terminal 13 repeat 2")
    expect_eq(e.tab("edit 3"), "edit 3 d bayati 4444 r2", "terminal 13 edit 3")
    expect_eq(e.tab("edit 9"), "edit 9", "terminal 13 edit 9 input")
    expect_eq(e.message, "✗ no phrase id 9", "terminal 13 edit 9 message")
    expect_eq(e.tab("edit -5"), "edit -5", "terminal 13 edit -5 input")
    expect_eq(e.message, "✗ no phrase id -5", "terminal 13 edit -5 message")
    # 14: phrase completion from the bottom phrase
    var p = fresh()
    run(p, "e minor 332")
    expect_eq(p.tab("g"), "g major 332", "terminal 14 g")
    var p2 = fresh()
    run(p2, "d bayati 4444 r2")
    expect_eq(p2.tab("c"), "c rast 4444 r2", "terminal 14 c")
    expect_eq(p2.tab("f"), "f", "terminal 14 f unchanged")
    # 15: file completion
    var dir = String(ROOT) + "/files"
    make_dirs(dir + "/sub")
    make_dirs(dir + "/.hid")
    for f in ["a.mq", "ab.mq", "sub/abc.mq", ".hid/x.mq"]:
        write_file_text(dir + "/" + f, "")
    var home = cbuf(String(cwd()))
    _ = external_call["chdir", c_int](cbuf(dir).unsafe_ptr())
    var fc = App()
    var r1 = fc.tab("load a")
    var m1 = fc.message
    var r2 = fc.tab("load abc")
    var m2 = fc.message
    fc.message = String()
    var r2b = fc.tab("load abc")
    var m2b = fc.message
    var r3 = fc.tab("save a")
    var m3 = fc.message
    var r4 = fc.tab("load x")
    var m4 = fc.message
    var r5 = fc.tab("load zz")
    var m5 = fc.message
    _ = external_call["chdir", c_int](home.unsafe_ptr())
    expect_eq(r1, "load a", "terminal 15 load a input")
    expect_eq(m1, "load: a.mq  ab.mq  sub/abc.mq", "terminal 15 load a message")
    expect_eq(r2, "load sub/abc.mq", "terminal 15 load abc")
    expect_eq(r2b, "load sub/abc.mq", "terminal 15 load abc again")
    expect_eq(m2b, "", "terminal 15 load abc: no message")
    _ = m2
    expect_eq(r3, "save a", "terminal 15 save a input")
    expect_eq(m3, "save: a.mq  ab.mq", "terminal 15 save a message")
    expect_eq(r4 + "|" + m4, "load x|✗ no .mq matches", "terminal 15 load x (.hid skipped)")
    expect_eq(r5 + "|" + m5, "load zz|✗ no .mq matches", "terminal 15 load zz")


def u32(d: List[UInt8], at: Int) -> Int:
    return Int(d[at]) | (Int(d[at + 1]) << 8) | (Int(d[at + 2]) << 16) | (Int(d[at + 3]) << 24)


def u16(d: List[UInt8], at: Int) -> Int:
    return Int(d[at]) | (Int(d[at + 1]) << 8)


def tag(d: List[UInt8], at: Int) -> String:
    var s = String()
    for i in range(4):
        s += chr(Int(d[at + i]))
    return s^


def test_services() raises:
    # 41
    var w = wav_float_mono([Float32(0.5), Float32(-1.0)], 48000)
    expect_int(len(w), 66, "41 length")
    expect_eq(tag(w, 0), "RIFF", "41 RIFF")
    expect_int(u32(w, 4), 58, "41 riff size")
    expect_int(u16(w, 20), 3, "41 float")
    expect_int(u16(w, 22), 1, "41 mono")
    expect_int(u32(w, 24), 48000, "41 rate")
    expect_int(u32(w, 28), 192000, "41 byte rate")
    expect_int(u16(w, 32), 4, "41 align")
    expect_int(u16(w, 34), 32, "41 bits")
    expect_int(u16(w, 36), 0, "41 cbSize")
    expect_eq(tag(w, 38), "fact", "41 fact")
    expect_int(u32(w, 42), 4, "41 fact size")
    expect_int(u32(w, 46), 2, "41 frames")
    expect_eq(tag(w, 50), "data", "41 data")
    expect_int(u32(w, 54), 8, "41 data size")
    expect_int(u32(w, 58), 0x3F000000, "41 0.5")
    expect_int(u32(w, 62), 0xBF800000, "41 -1.0")
    # 35: too long, through the App with the live services: rejected, nothing written
    var root = String(ROOT) + "/long"
    make_dirs(root)
    var a = App[LiveServices]()
    a.globals_path = root + "/globals.ml"
    a.nam_cache_dir = root + "/nam"
    a.svc.seam = Seam.offline()
    a.svc.tmp_base = root
    _ = a.execute_line("bpm 20")
    _ = a.execute_line("d rast 4444 r20")
    _ = a.execute_line("m40")
    expect(a.message.startswith("✗ recording too long: "), "35 too long: " + a.message)
    expect(a.message.endswith(" s exceeds the 600 s limit; record fewer cycles or shorter phrases, then run m again"), "35 message tail")
    expect(not a.svc.busy(), "35 no worker")
    for n in listdir(root):
        expect(n == "globals.ml", "35 nothing written: " + n)


def main() raises:
    make_dirs(ROOT)
    test_tuning()
    test_timeline()
    test_terminal()
    test_services()
    print("test_cross_misc: ok")
