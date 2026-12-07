# commands.md conformance tests (section 18) and the language reference (Appendix A).
# Every App writes its globals and NAM cache under build/tests/cmd (never the repository).
# Skipped: 102 (recording: needs ffmpeg and the recording service; the stub's refusal after the
# App's own checks is tested instead), 147 (the in-flight LLM texts are the services'; the App's
# routing of llm_check is tested with a fake in test_eventlog.mojo).

from std.os import setenv, unsetenv
from std.ffi import external_call, c_int
from check import expect, expect_eq, expect_int
from num import nbytes, short64, short32, cbuf, substr, join
from fileio import write_file_text, read_file_bytes
from settings import USAGE_VCF, USAGE_FX, SYM_TARGET_ALL
from timeline import (
    Row, AudioCmd, K_PHRASE, A_ADD_PHRASE, A_INSERT_PHRASE, A_REPLACE_PHRASE, A_REMOVE_PHRASE,
    A_MOVE_PHRASE, A_SET_BUS_VOL, A_SET_CUR_PHRASE, A_QUEUE_NEXT_PHRASE, A_SET_PAUSED,
    A_SET_SYMPATHETICS, A_SET_NAM_ENABLED, A_SET_NAM_GAIN, A_SET_BPM, A_SET_SUSTAIN, A_SET_VOL,
    A_SET_DRY,
)
from app import App, Outcome
from engine import Engine
from app_fs import make_dirs, remove_file, list_dir
from command_reference import language_reference_lines

comptime ROOT = "build/tests/cmd"


def ints(v: List[Int]) -> String:
    var parts = List[String]()
    for x in v:
        parts.append(String(x))
    return join(parts, ",")


def label_of(line: String) -> String:
    var key = "\"label\":\""
    var i = line.find(key)
    if i < 0:
        return String()
    var st = i + key.byte_length()
    return substr(line, st, line.find("\"", st))


def fresh() raises -> App[]:
    var a = App()
    a.globals_path = String(ROOT) + "/globals.ml"
    a.nam_cache_dir = String(ROOT) + "/nam"
    return a^


def acmd(c: AudioCmd) -> String:
    var n = c.name()
    var k = c.kind
    if k == A_ADD_PHRASE or k == A_REPLACE_PHRASE:
        return n + "(" + (String(c.entry) if c.entry >= 0 else "preview") + ")"
    if k == A_INSERT_PHRASE:
        return n + "(" + String(c.i) + ", row " + String(c.entry) + ")"
    if k == A_REMOVE_PHRASE or k == A_SET_CUR_PHRASE or k == A_QUEUE_NEXT_PHRASE or k == A_MOVE_PHRASE:
        return n + "(" + String(c.i) + ")"
    if k == A_SET_PAUSED or k == A_SET_SYMPATHETICS or k == A_SET_NAM_ENABLED:
        return n + "(" + ("true" if c.b else "false") + ")"
    if k == A_SET_BUS_VOL:
        var names: List[String] = ["all", "mic", "bass", "kanun", "drums", "sym"]
        return n + "(" + names[c.i] + ", " + short32(Float32(c.f)) + ")"
    if k == A_SET_VOL or k == A_SET_DRY or k == A_SET_NAM_GAIN:
        return n + "(" + short32(Float32(c.f)) + ")"
    if k == A_SET_BPM or k == A_SET_SUSTAIN:
        return n + "(" + short64(c.f) + ")"
    return n


def audio(o: Outcome) -> String:
    var parts = List[String]()
    for c in o.audio:
        parts.append(acmd(c))
    return join(parts, " ")


def rows(a: App[]) -> String:
    var parts = List[String]()
    for r in a.rows:
        parts.append(String(r.id) + ":" + r.src)
    return join(parts, " | ")


def run(mut a: App[], lines: String) -> Outcome:
    """Runs each LF-separated line; returns the last line's outcome."""
    var o = Outcome()
    for l in lines.split("\n"):
        o = a.execute_line(String(l))
    return o^


def chk(n: Int, lines: String, msg: String, want_rows: String) raises:
    var a = fresh()
    _ = run(a, lines)
    expect_eq(a.message, msg, "test " + String(n) + " message")
    expect_eq(rows(a), want_rows, "test " + String(n) + " rows")


def case_audio(n: Int, lines: String, msg: String, want_rows: String, want_audio: String) raises:
    var a = fresh()
    var o = run(a, lines)
    expect_eq(a.message, msg, "test " + String(n) + " message")
    expect_eq(rows(a), want_rows, "test " + String(n) + " rows")
    expect_eq(audio(o), want_audio, "test " + String(n) + " audio")


def rej(n: Int, lines: String, err: String, want_rows: String) raises:
    chk(n, lines, "✗ " + err, want_rows)


def chdir(path: String) raises:
    var p = cbuf(path)
    if external_call["chdir", c_int](p.unsafe_ptr()) != 0:
        raise Error("chdir " + path)


def getcwd() -> String:
    var buf = List[UInt8](length=4096, fill=0)
    _ = external_call["getcwd", Int](buf.unsafe_ptr(), 4096)
    var s = List[UInt8]()
    for i in range(4096):
        if buf[i] == 0:
            break
        s.append(buf[i])
    try:
        return String(from_utf8=Span(s))
    except:
        return String(".")


def clean_dir(path: String) raises:
    make_dirs(path)
    for e in list_dir(path):
        if not e.is_dir:
            remove_file(path + "/" + e.name)


def main() raises:
    make_dirs(ROOT)
    remove_file(String(ROOT) + "/globals.ml")
    _ = unsetenv("MAQAM_EVENT_LOG")

    # tempo, sustain
    case_audio(1, "bpm 140", "BPM line → 140.00", "0:bpm 140", "AddPhrase(0) SetBpm(140)")
    chk(2, "bpm 140\nbpm +10", "BPM line → 150.00", "0:bpm 140 | 1:bpm 150")
    chk(3, "bpm *1.5", "BPM line → 180.00", "0:bpm 180")
    rej(4, "bpm /7", "bpm 17.142857142857142 out of range", "")
    rej(5, "bpm /0", "division by zero", "")
    rej(6, "bpm 401", "bpm 401 out of range", "")
    rej(7, "bpm 1e2", "usage: bpm <tempo|*k|/k|+n|-n>", "")
    rej(8, "bpm120", "usage: bpm <tempo|*k|/k|+n|-n>", "")
    chk(9, "bpm +2t", "BPM line → 120.00", "0:bpm 120")
    case_audio(10, "s 2", "s line → 2.00s", "0:s 2", "AddPhrase(0) SetSustain(2)")
    rej(11, "sus 0.01", "sustain 0.01s out of range", "")

    # vol, dry
    var a = fresh()
    var o = run(a, "vol 0.7")
    expect_eq(a.message, "vol → 0.70", "test 12 message")
    expect_eq(audio(o), "SetVol(0.7)", "test 12 audio")
    expect_eq(rows(a), "", "test 12 rows")
    var g = read_file_bytes(String(ROOT) + "/globals.ml")
    expect(len(g) > 0, "test 12 globals written")
    remove_file(String(ROOT) + "/globals.ml")
    rej(13, "vol 3", "vol 3 out of range 0–2", "")
    a = fresh()
    o = run(a, "vol mic 0.25")
    expect_eq(a.message, "vol mic → 0.25", "test 14 message")
    expect_eq(audio(o), "SetBusVol(mic, 0.25)", "test 14 audio")
    chk(15, "vol kick 2", "vol drums → 2.00", "")
    rej(16, "vol foo 1", "unknown volume target 'foo'; use all, mic, bass, kanun, drums, or sym", "")
    rej(17, "vol 1 2 3", "usage: vol <0..2> | vol <all|mic|bass|kanun|drums|sym> <0..2>", "")
    a = fresh()
    _ = run(a, "vol 0.5\nvol")
    expect_eq(a.message, "vol → 1.00", "test 18 message")
    expect(a.vol == 1.0, "test 18 vol")
    rej(19, "vol nan", "vol NaN out of range 0–2", "")
    case_audio(20, "dry 25%", "dry → 25%  processed → 75%", "", "SetDry(25)")
    rej(21, "dry 101", "dry 101 out of range 0–100", "")
    rej(22, "dry abc%", "bad dry percentage 'abc%'", "")
    remove_file(String(ROOT) + "/globals.ml")

    # vcf
    chk(23, "vcf", "VCF line → vcf all cut 1200.0 Hz  res 0.35  drive 1.50  sin", "0:vcf")
    a = fresh()
    _ = run(a, "vcf bass 900 0.65 3.5")
    expect_eq(a.message, "VCF line → vcf bass cut 900.0 Hz  res 0.65  drive 3.50  sin", "test 24 message")
    expect_eq(rows(a), "0:vcf bass cut 900 res 0.65 drive 3.5", "test 24 rows")
    expect_int(a.bank.focus, 2, "test 24 focus")
    expect(not a.bank.s[0].enabled, "test 24 all disabled")
    rej(25, "vcf bass", USAGE_VCF, "")
    chk(26, "vcf off", "VCF line → vcf off", "0:vcf off")
    chk(27, "vcf mic off", "VCF line → vcf mic off", "0:vcf mic off")
    rej(28, "vcf cut 25000", "vcf cutoff 25000 Hz out of range 10..22000", "")
    chk(29, "vcf kanun cut 800 wave saw\nvcf kanun cut=+100", "VCF line → vcf kanun cut 900.0 Hz  res 0.35  drive 1.50  saw", "0:vcf kanun cut 800 wave saw | 1:vcf kanun cut +100")
    chk(30, "vcf mic cut 800 wave saw", "VCF line → vcf mic cut 800.0 Hz  res 0.35  drive 1.50  mic", "0:vcf mic cut 800")
    rej(31, "vcf kanun foo=3", "unknown vcf parameter 'foo'", "")
    rej(32, "vcf kanun cut 800 res", USAGE_VCF, "")
    chk(33, "vcf kanun cut 800 drive", "VCF line → vcf kanun cut 800.0 Hz  res 0.35  drive 1.50  sin", "0:vcf kanun cut 800")
    rej(34, "Q", USAGE_VCF, "")
    a = fresh()
    o = run(a, "q")
    expect(a.quit and o.quit, "test 34 q quits")
    chk(35, "res 0.5", "VCF line → vcf all cut 1200.0 Hz  res 0.50  drive 1.50  sin", "0:vcf res 0.5")
    a = fresh()
    _ = run(a, "vcf cut +2t")
    expect_eq(rows(a), "0:vcf cut +2t", "test 36 rows")
    expect(a.bank.s[0].cutoff == 1200.0, "test 36 cutoff")
    expect(a.bank.s[0].cut_step == 2.0, "test 36 the all partition's cutoff step 2")
    expect_int(a.bank.focus, 0, "test 36 focus all")
    chk(37, "vcf cut -0", a.message if False else "VCF line → vcf all cut 1200.0 Hz  res 0.35  drive 1.50  sin", "0:vcf cut +0")

    # effects
    chk(38, "reverb mix 0.3", "FX line → flanger off chorus off rev 0.30/0.65 delay off cab off", "0:reverb mix 0.3")
    a = fresh()
    _ = run(a, "rev on")
    expect_eq(rows(a), "0:reverb", "test 39 rows")
    rej(40, "reverb decay 0.99", "reverb decay 0.99 out of range 0..0.98", "")
    chk(41, "fx off", "FX line → flanger off chorus off rev off delay off cab off", "0:fx off")
    rej(42, "fx on", USAGE_FX, "")
    chk(43, "cab 4x12 mix 0.5", "FX line → flanger off chorus off rev off delay off cab vintage 0.50", "0:cab vintage mix 0.5")
    rej(44, "cab bogus", "unknown cabinet 'bogus'; use vintage, modern, or open", "")
    rej(45, "cab MIX 0.5", "unknown cabinet 'MIX'; use vintage, modern, or open", "")
    rej(46, "flanger speed 9", "flanger rate 9Hz out of range 0.01..8", "")
    chk(47, "pingpong t=0.5", "FX line → flanger off chorus off rev off delay 0.50s/0.42/0.22 cab off", "0:delay time 0.5")
    rej(48, "chorus wobble 1", "unknown fx parameter 'wobble'", "")
    rej(49, "chorus wobble x", USAGE_FX, "")

    # sym
    case_audio(50, "sym", "sympathetic strings on", "0:sym on", "AddPhrase(0) SetSympathetics(true)")
    chk(51, "SYM off", "sympathetic strings off", "0:sym off")
    chk(52, "sym decay 0.999", "sym decay 0.99900", "0:sym decay 0.999")
    chk(53, "sym drive 4", "sym gain 4.00", "0:sym gain 4")
    rej(54, "sym decay 0.5", "sym decay out of range 0.9..0.99999", "")
    a = fresh()
    _ = run(a, "sym mic decay 0.9999 gain 8 amt 1.5")
    expect_eq(rows(a), "0:sym mic decay 0.9999 drive 8 amount 1.5", "test 55 rows")
    expect_eq(a.message, "sym mic decay 0.9999 drive 8 amount 1.5", "test 55 message")
    a = fresh()
    _ = run(a, "sym mic 0.5")
    expect_eq(rows(a), "0:sym mic 0.5", "test 56 rows")
    a = fresh()
    _ = run(a, "sym interval 7/4")
    expect_eq(rows(a), "0:sym up 1.75000", "test 57 rows")
    a = fresh()
    _ = run(a, "sym down fifth")
    expect_eq(rows(a), "0:sym down fifth", "test 58 rows")
    rej(59, "sym interval 5", "sym interval ratio out of range 1/4..4/1", "")
    a = fresh()
    _ = run(a, "sym harmony root third fourth octave")
    expect_eq(rows(a), "0:sym harmony root 1.00 third 1.00 fourth 1.00 octave 1.00", "test 60 rows")
    rej(61, "sym harmony root root root root root root root root root", "sym harmony can contain at most 8 intervals", "")
    a = fresh()
    _ = run(a, "sym on up fifth")
    expect_eq(rows(a), "0:sym on", "test 62 rows")

    # phrases
    a = fresh()
    _ = run(a, "d bayati 332")
    expect_eq(rows(a), "0:d bayati 332", "test 63 rows")
    expect_eq(a.message, "", "test 63 message")
    expect_eq(String(a.last_rhythm[0]) + String(a.last_rhythm[1]) + String(a.last_rhythm[2]), "332", "test 63 rhythm")
    a = fresh()
    _ = run(a, "d bayati 4")
    expect_int(a.rows[0].repeat, 4, "test 64 repeat")
    expect_eq(a.tab("edit 0"), "edit 0 d bayati 4 r4", "test 64 tab")
    expect_eq(ints(a.rows[0].bar.groups), "3,3,2", "test 64 rhythm")
    a = fresh()
    _ = run(a, "d nah 332,   a hij 44 r3")
    expect_eq(rows(a), "0:d nah 332,   a hij 44 r3", "test 65 rows")
    expect_int(a.rows[0].repeat, 3, "test 65 repeat")
    expect_eq(ints(a.last_rhythm), "4,4", "test 65 last rhythm")
    a = fresh()
    _ = run(a, "d mi 44")
    expect_eq(a.rows[0].bar.first_jins, "Minor", "test 66 jins")
    rej(67, "d foo", "unknown maqam 'foo'  (nah bay hij rast kurd saba ajam major minor modes)", "")
    rej(68, "h bayati", "unknown pitch 'h'", "")
    rej(69, "d", "missing maqam", "")
    rej(70, "d bayati,", "missing pitch", "")
    rej(71, "d bayati abc", "rhythm 'abc' must be non-zero digits", "")
    rej(72, "r3", "empty phrase", "")
    chk(73, "stop", "stop line added", "0:stop")

    # jumps
    chk(74, "d bayati 44\nd hijaz 44\nj 0 2", "", "0:d bayati 44 | 1:d hijaz 44 | 2:j 0 2")
    rej(75, "d bayati 44\nj 0", "jump ×1 is a no-op; use j <id> 2 or omit the jump", "0:d bayati 44")
    rej(76, "d bayati 44\nj 9 2", "no phrase id 9", "0:d bayati 44")
    rej(77, "d bayati 44\nj 0 else 9 3", "no failure phrase id 9", "0:d bayati 44")
    chk(78, "d bayati 44\nj -1 always", "", "0:d bayati 44 | 1:j 0 always")
    rej(79, "d bayati 44\nj 0 x", "jump times must be a number or `always`", "0:d bayati 44")

    # insert
    a = fresh()
    o = run(a, "d bayati 44\nd hijaz 44\ni 1 bpm 100")
    expect_eq(rows(a), "0:d bayati 44 | 2:bpm 100 | 1:d hijaz 44", "test 80 rows")
    expect_eq(a.message, "inserted bpm at 1", "test 80 message")
    expect_eq(audio(o), "InsertPhrase(1, row 2)", "test 80 audio")
    expect(a.bpm == 120.0, "test 80 bpm")
    chk(81, "d bayati 44\ni 99 d hijaz 44", "inserted at 1", "0:d bayati 44 | 1:d hijaz 44")
    a = fresh()
    _ = run(a, "d bayati 44\ni -5 bpm 100")
    expect_eq(a.message, "✗ no phrase id -5", "test 82 message")
    expect_int(a.next_id, 1, "test 82 next id")
    rej(83, "d bayati 44\ni 0 stop", "unsupported command after insert", "0:d bayati 44")
    rej(84, "d bayati 44\ni  0 bpm 100", "usage: i <pos> <phrase|j target times|bpm n|s n>", "0:d bayati 44")
    a = fresh()
    o = run(a, "d bayati 44\ni0 vol mic 0.25")
    expect_eq(rows(a), "1:vol mic 0.25 | 0:d bayati 44", "test 85 rows")
    expect_eq(a.message, "inserted control at 0", "test 85 message")
    expect_eq(audio(o), "InsertPhrase(0, row 1)", "test 85 audio")
    a = fresh()
    _ = run(a, "d bayati 4\nd bayati 4\nd bayati 4\nd bayati 4\nd bayati 4\ni 4 sym drive 64")
    expect_int(a.rows[4].id, 5, "test 86 id")
    expect_eq(a.rows[4].src, "sym drive 64", "test 86 source")

    # edit
    case_audio(87, "d bayati 44\nedit 0 d hijaz 44", "edited 0", "0:d hijaz 44", "ReplacePhrase(0) SetCurPhrase(0)")
    chk(88, "d bayati 44\nedit 0 bpm 90", "edited 0 → bpm 90.00", "0:bpm 90")
    rej(89, "d bayati 44\nedit 9 bpm 900", "no phrase id 9", "0:d bayati 44")
    rej(90, "d bayati 44\ni 9 bpm 900", "bpm 900 out of range", "0:d bayati 44")
    chk(91, "d bayati 44\nedit 0 sym gain 96", "edited 0 → control", "0:sym gain 96")
    rej(92, "d bayati 44\nedit 0 tuneto a", "unsupported command after edit", "0:d bayati 44")
    rej(93, "d bayati 44\nedit 0", "usage: edit <id> <phrase|j target [times]|bpm n|s n>", "0:d bayati 44")

    # x, up, down, rot, z
    rej(94, "d bayati 44\nd hijaz 44\nx 0 9", "no id 9", "0:d bayati 44 | 1:d hijaz 44")
    case_audio(95, "d bayati 44\nd hijaz 44\nd rast 44\nx -1 -1", "", "0:d bayati 44", "RemovePhrase(2) RemovePhrase(1)")
    rej(96, "x bayati", "bad id 'bayati'", "")
    a = fresh()
    _ = run(a, "d bayati 44\nup 0")
    expect_eq(a.message, "id 0 is already at top", "test 97 top")
    _ = run(a, "d hijaz 44\ndown 0")
    expect_eq(rows(a), "1:d hijaz 44 | 0:d bayati 44", "test 97 rows")
    expect_eq(a.message, "moved 0 down", "test 97 message")
    chk(98, "rot", "nothing to rotate", "")
    a = fresh()
    _ = run(a, "z")
    expect_eq(a.message, "⏸ paused", "test 99 paused")
    o = run(a, "z")
    expect_eq(a.message, "▶ playing", "test 99 playing")
    expect_eq(audio(o), "SetCurPhrase(0) SetPaused(false)", "test 99 audio")
    rej(100, "start", "no phrase id start", "")
    case_audio(101, "d bayati 44\nd hijaz 44\nz 1", "next → phrase 1", "0:d bayati 44 | 1:d hijaz 44", "QueueNextPhrase(1)")
    # 102: the App's own checks; the recorder itself is a service
    rej(102, "m3", "nothing to record; add a phrase first, then run m again", "")

    # tuneto, registry
    a = fresh()
    _ = run(a, "tuneto a4")
    expect_eq(a.message, "tuneto a → standard MIDI a", "test 103 message")
    expect_eq(rows(a), "", "test 103 rows")
    remove_file(String(ROOT) + "/globals.ml")
    rej(104, "tuneto h", "unknown pitch 'h'; type a pitch like c, d, a, or b- after tuneto", "")
    a = fresh()
    _ = run(a, "create Zz 1/1 9/8 5/4")
    expect_eq(a.message, "created jins Zz", "test 105 message")
    _ = run(a, "d zz 44")
    expect_eq(a.rows[0].bar.first_jins, "Zz", "test 105 jins")
    rej(106, "create Zz 9/8 5/4", "scale must include 1/1", "")
    rej(107, "create Zz 1/1 5/4 9/8", "scale ratios must be strictly ascending", "")
    rej(108, "create Zz 1/0", "bad ratio '1/0'", "")
    rej(108, "create Zz", "need at least one ratio", "")
    a = fresh()
    _ = run(a, "create Zz 1/1\nd zz 4")
    expect_eq(rows(a), "0:d zz 4", "test 109 rows")
    ref zb = a.rows[0].bar
    expect(len(zb.ev_freq) > 0, "test 109 events")
    for f in zb.ev_freq:
        expect(f == zb.root_hz, "test 109 every subdivision plays the root: " + String(f) + " vs " + String(zb.root_hz))
    _ = run(a, "d bayati r21")
    expect_eq(a.message, "✗ repeat 21 is too many; a phrase repeats at most r20 (use a jump for longer loops)", "test 109 r21")
    expect_int(a.next_id, 1, "test 109 next id")
    a = fresh()
    _ = run(a, "delete Hijaz")
    expect_eq(a.message, "deleted jins Hijaz", "test 110 deleted")
    _ = run(a, "delete Hijaz")
    expect_eq(a.message, "✗ no jins 'Hijaz'", "test 110 again")
    rej(111, "save", "usage: save <path>", "")
    rej(111, "load", "usage: load <path>", "")
    rej(112, "claude:", "type a question after the colon, like chatgpt: how do i set a vcf filter?", "")
    chk(113, "clockin foo", "clock ← foo", "")
    a = fresh()
    o = run(a, "d bayati 44\nbpm 100\nclear")
    expect_eq(rows(a), "", "test 114 rows")
    expect_int(a.next_id, 0, "test 114 next id")
    expect_eq(a.message, "cleared", "test 114 message")
    expect_eq(audio(o), "Clear", "test 114 audio")
    chk(115, "bpm 100; bpm 999; bpm 110", "BPM line → 110.00", "0:bpm 100 | 1:bpm 110")
    rej(116, "bpm 100; bpm; bpm 110", "usage: bpm <tempo|*k|/k|+n|-n>", "0:bpm 100")
    rej(117, "QUIT", "unknown pitch 'QUIT'", "")
    rej(118, "nam gain x", "bad NAM gain 'x'; type a number from 0 to 100", "")
    rej(119, "nam gain 150", "NAM gain 150 out of range 0..100; use nam gain <0..100>", "")
    rej(120, "d bayati 44\ni 0 nam ls", "this NAM utility command cannot be scheduled", "0:d bayati 44")

    # tab completion (121-134)
    a = fresh()
    expect_eq(a.tab("vcf"), "vcf cut ", "test 121")
    expect_eq(a.tab("vcf m"), "vcf all cut ", "test 122")
    expect_eq(a.tab("vcf mic"), "vcf mic cut ", "test 123")
    expect_eq(a.tab("vcf kanun wave "), "vcf kanun wave sin ", "test 124")
    expect_eq(a.tab("vcf kanun cut "), "vcf kanun cut ", "test 125 input")
    expect_eq(a.message, "vcf cut <10..22000 Hz|+n|-n|+nt>", "test 125 message")
    expect_eq(a.tab("sym mic "), "sym mic decay ", "test 126")
    expect_eq(a.tab("sym decay 0.999 "), "sym decay 0.999 drive ", "test 127")
    expect_eq(a.tab("nam "), "nam load ", "test 128")
    expect_eq(a.tab("nam gain "), "nam gain ", "test 129 input")
    expect_eq(a.message, "nam gain <0..100|+n|-n|+nt>", "test 129 message")
    expect_eq(a.tab("i 3 tanbura"), "i 3 sym decay ", "test 130")
    _ = run(a, "d bayati 332")
    expect_eq(a.tab("c"), "c rast 332", "test 131")
    a = fresh()
    expect_eq(a.tab("edit 9"), "edit 9", "test 132 input")
    expect_eq(a.message, "✗ no phrase id 9", "test 132 message")
    var home = getcwd()
    var dir = home + "/" + ROOT + "/tabdir"
    clean_dir(dir)
    chdir(dir)
    a = App()
    expect_eq(a.tab("load x"), "load x", "test 133 input")
    expect_eq(a.message, "✗ no .mq matches", "test 133 message")
    write_file_text("a1.mq", "")
    write_file_text("a2.mq", "")
    expect_eq(a.tab("save a"), "save a", "test 134 input")
    expect_eq(a.message, "save: a1.mq  a2.mq", "test 134 message")
    remove_file("a1.mq")
    remove_file("a2.mq")
    write_file_text("abc.mq", "")
    expect_eq(a.tab("load a"), "load abc.mq", "test 134 load")
    expect_eq(a.message, "", "test 134 load message")
    remove_file("abc.mq")
    chdir(home)

    # clock
    rej(135, "clockin", "usage: clockin <device>", "")
    rej(135, "clockout   ", "usage: clockout <device>", "")
    rej(135, "clockin; bpm 100", "usage: clockin <device>", "")
    rej(135, "Clockin x", "unknown pitch 'Clockin'", "")

    # 136: the globals file cannot be written
    a = fresh()
    a.globals_path = String(ROOT) + "/no-such-dir/globals.ml"
    a.log.keep = True
    for l in ["vol 0.7", "vol mic 0.5", "dry 25", "tuneto a"]:
        var before = len(a.log.lines)
        o = a.execute_line(l)
        var labs = List[String]()
        for i in range(before, len(a.log.lines)):
            labs.append(label_of(a.log.lines[i]))
        expect_eq(join(labs, " "), "Command Rejected", "test 136 " + l + " event log")
        expect(a.message.startswith("✗ could not write "), "test 136 " + l + " prefix: " + a.message)
        expect(a.message.endswith(": No such file or directory"), "test 136 " + l + " suffix: " + a.message)
        expect_int(len(o.audio), 0, "test 136 " + l + " audio")
    expect(a.vol == 1.0 and a.bus_vol[1] == 1.0 and a.dry == 0.0, "test 136 values")
    expect_eq(a.tuneto, "d", "test 136 tuneto")
    var b = fresh()
    _ = a.execute_line("d bayati 44")
    _ = b.execute_line("d bayati 44")
    expect(a.rows[0].bar.scale[0] == b.rows[0].bar.scale[0], "test 136 frequencies")

    # NAM
    case_audio(137, "nam on", "NAM input amp on (no model loaded; run `nam <name>`)", "0:nam on", "AddPhrase(0) SetNamEnabled(true)")
    clean_dir(String(ROOT) + "/nam")
    var nf = "NAM model `nosuch` not found as a file or cached capture in ./.nam; run `nam search <amp or tone>` to find one, then `nam import URL as nosuch` to download into ./.nam, or `nam import FILENAME.nam as nosuch` for a downloaded file"
    rej(138, "nam nosuch", nf, "")
    rej(138, "nam3 nosuch", nf, "")
    rej(138, "d bayati 44\ni 0 nam nosuch", nf, "0:d bayati 44")
    a = fresh()
    _ = run(a, "nam pin https://example.com/amp.nam as My Amp!")
    expect_eq(rows(a), "0:nam pin https://example.com/amp.nam as My-Amp", "test 139 rows")
    a.service_tick()
    expect(a.message.startswith("✗ NAM download failed from https://example.com/amp.nam"), "test 139 failure: " + a.message)
    expect_eq(rows(a), "0:nam pin https://example.com/amp.nam as My-Amp", "test 139 row stays")
    rej(140, "nam gain inf", "bad NAM gain 'inf'; type a number from 0 to 100", "")
    case_audio(140, "nam gain 1e1", "NAM input gain 10.00", "0:nam gain 10", "AddPhrase(0) SetNamGain(10)")

    # registry bounds
    rej(141, "create Zz 1/1 3/x", "bad ratio '3/x'", "")
    rej(141, "create Zz 0/1 1/1", "bad ratio '0/1'", "")
    rej(141, "create Zz 1/1 3/", "bad ratio '3/'", "")
    rej(141, "create 9z 1/1", "jins name '9z' must be 2 to 32 letters, digits, - or _, starting with a letter", "")
    var many = String("create Zz")
    for i in range(1, 66):
        many += " " + String(i) + "/1"
    rej(141, many, "a jins has at most 64 ratios", "")
    chk(141, "create Zz 1/1 3", "created jins Zz", "")
    a = fresh()
    _ = run(a, "create minor 1/1 9/8 6/5 4/3 3/2 8/5 9/5")
    expect_eq(a.message, "created jins minor", "test 142 message")
    _ = run(a, "d minor 44\nd Minor 44\nd MINOR 44")
    expect_eq(a.rows[0].bar.first_jins, "minor", "test 142 custom")
    expect_eq(a.rows[1].bar.first_jins, "Minor", "test 142 builtin")
    expect_eq(a.rows[2].bar.first_jins, "Minor", "test 142 builtin upper")
    a = fresh()
    _ = run(a, "d bayati r+3")
    expect_eq(rows(a), "0:d bayati r+3", "test 143 rows")
    expect_int(a.rows[0].repeat, 1, "test 143 repeat")
    expect_eq(ints(a.rows[0].bar.groups), "3", "test 143 rhythm")
    rej(144, "d ba, d ba, d ba, d ba, d ba, d ba, d ba, d ba, d ba", "a phrase stacks at most 8 ajnas", "")
    var tok = String()
    for _ in range(65):
        tok += "1"
    rej(144, "d bayati " + tok, "rhythm '" + tok + "' has more than 64 groups", "")

    # 145: audition and the resync that leaves it
    chdir(dir)
    a = App()
    a.globals_path = home + "/" + ROOT + "/globals.ml"
    o = a.execute_line("audition bayati")
    expect_eq(a.message, "auditioning d Bayati", "test 145 message")
    expect_eq(audio(o), "Clear SetBpm(120) SetSustain(1.25) SetVcfBank SetFxSettings SetVol(1) SetDry(0) SetPaused(false) AddPhrase(preview) SetCurPhrase(0)", "test 145 audio")
    expect_int(o.audio[8].row.bar.total, 18, "test 145 subdivisions")
    o = a.execute_line("bpm 999")
    expect_eq(a.message, "✗ bpm 999 out of range", "test 145 rejected")
    expect_int(len(o.audio), 0, "test 145 rejected audio")
    expect(a.auditioning, "test 145 still auditioning")
    o = a.execute_line("save a.mq")
    expect_eq(a.message, "saved session → a.mq", "test 145 save")
    expect_int(len(o.audio), 0, "test 145 save audio")
    expect(a.auditioning, "test 145 still auditioning after save")
    o = a.execute_line("bpm 140")
    expect_eq(audio(o), "Clear SetBpm(120) SetSustain(1.25) SetVcfBank SetFxSettings SetVol(1) SetBusVol(all, 1) SetBusVol(mic, 1) SetBusVol(bass, 1) SetBusVol(kanun, 1) SetBusVol(drums, 1) SetBusVol(sym, 1) SetDry(0) SetPaused(false) AddPhrase(0) SetBpm(140)", "test 145 resync")
    expect_eq(rows(a), "0:bpm 140", "test 145 rows")
    expect(not a.auditioning, "test 145 finished")
    remove_file("a.mq")

    # 146: load, and a NAM row whose cached capture does not build
    write_file_text("s.mq", "MAQAM_SESSION_V3\nP|0|1|d bayati 44\n")
    a = App()
    a.nam_cache_dir = String("nc")
    _ = a.execute_line("load s.mq")
    expect_eq(a.message, "loaded session ← s.mq", "test 146 message")
    make_dirs("nc")
    write_file_text("nc/bad.nam", "not a model")
    write_file_text("s.mq", "MAQAM_SESSION_V3\nP|0|1|d bayati 44\nN|1|nam bad\n")
    a = App()
    a.nam_cache_dir = String("nc")
    a.log.keep = True
    o = a.execute_line("load s.mq")
    expect(a.message.startswith("✗ loaded session ← s.mq; NAM could not load "), "test 146 nam message: " + a.message)
    expect_int(len(a.rows), 2, "test 146 rows")
    expect(a.log.lines[len(a.log.lines) - 1].find("\"label\":\"Loaded\"") >= 0, "test 146 Loaded")
    remove_file("nc/bad.nam")
    remove_file("s.mq")
    chdir(home)

    # 148
    a = fresh()
    _ = run(a, "res 0.123456789012")
    expect_eq(rows(a), "0:vcf res 0.123456789012", "test 148 res")
    a = fresh()
    _ = run(a, "d bayati 44\ni0 vol 0.123456789012")
    expect_eq(a.rows[0].src, "vol 0.12345679", "test 148 vol")

    # 149 (the App's side; the engine applies the change, synthesis.md 7.1): `sym all off` is a
    # sym change naming all four partitions, not the master enable
    a = fresh()
    o = run(a, "sym on\nsym all off")
    expect_eq(rows(a), "0:sym on | 1:sym all off", "test 149 rows")
    expect_eq(audio(o), "AddPhrase(1) SetSympathetic", "test 149 all off audio")
    expect_int(o.audio[1].row.sym.target, SYM_TARGET_ALL, "test 149 all target")
    expect(o.audio[1].row.sym.has_enabled and not o.audio[1].row.sym.enabled, "test 149 all off enabled")
    o = run(a, "sym off")
    expect_eq(audio(o), "AddPhrase(2) SetSympathetics(false)", "test 149 master off")
    o = run(a, "sym all decay 0.99")
    expect_eq(audio(o), "AddPhrase(3) SetSympathetic", "test 149 all decay audio")
    expect_eq(a.message, "sym all decay 0.99", "test 149 all decay message")
    expect_int(o.audio[1].row.sym.target, SYM_TARGET_ALL, "test 149 all decay target")
    # the engine's side: the same lines applied to an Engine
    a = fresh()
    var e = Engine(48000.0, 64)
    for c in run(a, "sym on").audio:
        e.apply(c)
    for c in run(a, "sym all off").audio:
        e.apply(c)
    expect(e.sym.on, "test 149 master still on after sym all off")
    for i in range(4):
        expect(not e.sym.parts[i].enabled, "test 149 partition " + String(i) + " disabled")
    for c in run(a, "sym all on").audio:
        e.apply(c)
    var en = List[Bool]()
    for i in range(4):
        en.append(e.sym.parts[i].enabled)
    for c in run(a, "sym off").audio:
        e.apply(c)
    expect(not e.sym.on, "test 149 sym off: master off")
    for i in range(4):
        expect(e.sym.parts[i].enabled == en[i], "test 149 sym off: partition " + String(i) + " unchanged")
    for c in run(a, "sym all decay 0.99").audio:
        e.apply(c)
    for i in range(4):
        expect(e.sym.parts[i].decay == Float32(0.99), "test 149 partition " + String(i) + " decay 0.99: " + String(e.sym.parts[i].decay))

    # Appendix A: the language reference, line by line from the spec
    var spec = String(from_utf8=Span(read_file_bytes("../../spec/behavior/commands.md")))
    var at = spec.find("## Appendix A.")
    var fence = spec.find("```", at)
    var start = spec.find("\n", fence) + 1
    var end = spec.find("```", start)
    var want = substr(spec, start, end).split("\n")
    var got = language_reference_lines()
    expect_int(len(got), len(want) - 1, "appendix A line count")
    for i in range(len(got)):
        expect_eq(got[i], String(want[i]), "appendix A line " + String(i + 1))

    print("test_commands: all expectations met")
