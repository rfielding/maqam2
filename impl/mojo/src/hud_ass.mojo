# The recording's subtitles, `maqam-live.ass` (services.md 1.8). Free tier, compared by eye; this
# module follows the reference construction line for line so its file is the reference file.

from std.math import floor, trunc
from num import fixed, round_half_away, nbytes
from timeline import Row, K_PHRASE, K_JUMP, K_STOP
from record_expand import Sequence, REC_SR
from record_graph import Geometry
from llm_prompt import display_src


def fmt(s: Float64) -> String:
    var h = Int(trunc(s / 3600.0))
    var m = Int(trunc((s % 3600.0) / 60.0))
    var sec = Int(trunc(s % 60.0))
    var cs = Int(trunc((s % 1.0) * 100.0))
    return String(h) + ":" + _two(m) + ":" + _two(sec) + "." + _two(cs)


def _two(n: Int) -> String:
    if n < 10:
        return "0" + String(n)
    return String(n)


def chars(s: String) -> Int:
    var n = 0
    for b in s.as_bytes():
        if (b & 0xC0) != 0x80:
            n += 1
    return n


def ljust(s: String, w: Int) -> String:
    var out = s
    var n = chars(s)
    while n < w:
        out += " "
        n += 1
    return out^


def rjust(s: String, w: Int) -> String:
    var pad = String()
    var n = chars(s)
    while n < w:
        pad += " "
        n += 1
    return pad + s


def hspace(s: String) -> String:
    var out = String()
    var b = s.as_bytes()
    var start = 0
    for i in range(len(b)):
        if b[i] == 32:
            out += String(unsafe_from_utf8=b[start:i])
            out += "\\h"
            start = i + 1
    out += String(unsafe_from_utf8=b[start:len(b)])
    return out^


comptime ASS_HEADER = """[Script Info]
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720
WrapStyle: 2
[V4+ Styles]
Format: Name,Fontname,Fontsize,PrimaryColour,SecondaryColour,OutlineColour,BackColour,Bold,Italic,Underline,Strikeout,ScaleX,ScaleY,Spacing,Angle,BorderStyle,Outline,Shadow,Alignment,MarginL,MarginR,MarginV,Encoding
Style: Line,DejaVu Sans Mono,24,&H00000000,&H00000000,&H00102004,&H00102004,-1,0,0,0,100,100,0,0,1,0,0,7,20,20,10,1
Style: URL,Arial,20,&H0078DD78,&H0078DD78,&H00102004,&H00102004,-1,0,0,0,110,102,0,0,1,3,1,1,20,20,38,1
Style: JumpCounter,DejaVu Sans Mono,18,&H00909090,&H00909090,&H00102004,&H00102004,-1,0,0,0,100,100,0,0,1,3,1,5,0,0,0,1
[Events]
Format: Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text
"""

comptime C_ACTIVE = "{\\1c&H0000FF00&}"
comptime C_NEXT = "{\\1c&H00FF8080&}"
comptime C_OTHER = "{\\1c&H00909090&}"


def header_text(bpm: Float64, sus: Float64, k: Int, n: Int) -> String:
    var cyc = String()
    if n > 1:
        cyc = "  cycle " + String(k) + "/" + String(n)
    return "   bpm:" + ljust(String(Int(round_half_away(bpm))), 4) + " sus:" + fixed(sus, 1) + "s" + cyc


struct TextRoute(Copyable, Movable):
    var target: Int
    var source: Int
    var jump_id: Int
    var times: Int

    def __init__(out self, target: Int, source: Int, jump_id: Int, times: Int):
        self.target = target
        self.source = source
        self.jump_id = jump_id
        self.times = times


def _pos_of_id(rows: List[Row], id: Int) -> Int:
    for i in range(len(rows)):
        if rows[i].id == id:
            return i
    return -1


def text_routes(rows: List[Row]) -> List[TextRoute]:
    var out = List[TextRoute]()
    for p in range(len(rows)):
        ref r = rows[p]
        if r.kind != K_JUMP:
            continue
        var tp = _pos_of_id(rows, r.target)
        if tp >= 0 and tp != p:
            out.append(TextRoute(tp, p, r.id, r.times))
    return out^


def status_width(rows: List[Row]) -> Int:
    var w = 10
    for r in rows:
        var t = r.times if r.kind == K_JUMP else max(r.repeat, 1)
        w = max(w, chars("[" + String(t) + "/" + String(t) + "]"))
    return w


def _counter(snap: List[Int], pos: Int) -> Int:
    if pos < len(snap):
        return snap[pos]
    return 0


def _pass_text(pass_: Int, total: Int) -> String:
    return "[" + String(min(pass_ + 1, max(total, 1))) + "/" + String(total) + "]"


def rhythm(r: Row) -> String:
    var s = String()
    for k in r.bar.ev_kick:
        s += "X" if k else "."
    return s^


def ratios(r: Row) -> String:
    var s = String()
    for i in range(len(r.bar.ratio_texts)):
        if i > 0:
            s += " | "
        s += r.bar.ratio_texts[i]
    return s^


def _first_stop(rows: List[Row]) -> Int:
    for i in range(len(rows)):
        if rows[i].kind == K_STOP:
            return i
    return -1


def build_ass(rows: List[Row], seq: Sequence, g: Geometry) -> String:
    var out = String(ASS_HEADER)
    var nrows = len(rows)
    var W = status_width(rows)
    var routes = text_routes(rows)
    var stop_pos = _first_stop(rows)
    var ne = len(seq.entries)
    var E = max(seq.per_cycle, 1)
    var last_pos = seq.occs[seq.entries[ne - 1].occ].pos if ne > 0 else -1
    var total_secs = Float64(seq.total_frames()) / Float64(REC_SR)
    for i in range(ne):
        ref e = seq.entries[i]
        ref o = seq.occs[e.occ]
        var P = o.pos
        ref prow = rows[P]
        var q = e.play
        var R = max(prow.repeat, 1)
        var start_s = Float64(e.start) / Float64(REC_SR)
        var end_s = Float64(e.start + e.bars) / Float64(REC_SR)
        var t0 = fmt(start_s)
        var t1 = fmt(end_s)
        var sub_s = 60.0 / (o.bpm * 2.0)
        # 1, 2
        out += "Dialogue: 2," + t0 + "," + t1 + ",Line,,0,0,0,,{\\1c&H00A0FF70&}" + header_text(o.bpm, o.sus, i // E + 1, seq.cycles) + "\n"
        out += "Dialogue: 2," + t0 + "," + t1 + ",URL,,0,0,0,,https://github.com/rfielding/maqam\n"
        # 3
        for rt in g.routes:
            var total = rows[rt.jump_pos].times
            var pass_ = _counter(o.snap_counter, rt.jump_pos)
            out += ("Dialogue: 1," + t0 + "," + t1 + ",JumpCounter,,0,0,0,,{\\pos(" + fixed(Float64(rt.counter_x), 0) + ","
                + fixed(Float64(rt.counter_y), 0) + ")}" + _pass_text(pass_, total) + "\n")
        # 4
        var nxt = -1
        for j in range(i + 1, ne):
            var p = seq.occs[seq.entries[j].occ].pos
            if p != P:
                nxt = p
                break
        var is_last = i == ne - 1
        if nxt < 0 and is_last:
            nxt = stop_pos
        var leaving = q + 1 >= R
        var upcoming = -1
        if nrows > 0:
            var d = (P + 1) % nrows
            for _ in range(nrows):
                var k = rows[d].kind
                if k == K_JUMP:
                    upcoming = d
                    break
                if k == K_PHRASE:
                    break
                d = (d + 1) % nrows
        var mv = 30
        for d in range(nrows):
            ref r = rows[d]
            var lanes = String()
            for rt in routes:
                var lo = min(rt.target, rt.source)
                var hi = max(rt.target, rt.source)
                if d < lo or d > hi:
                    lanes += "    "
                elif d == rt.target:
                    lanes += "┌──>" if rt.target < rt.source else "└──>"
                elif d == rt.source and rt.source == upcoming and _counter(o.snap_counter, rt.source) + 1 < max(rt.times, 1) and leaving:
                    lanes += "●   "
                else:
                    lanes += "│   "
            var active = d == P and r.kind != K_JUMP
            var colour = C_ACTIVE if active else (C_NEXT if d == nxt else C_OTHER)
            var marker = String("▶ ") if active else (String("▸ ") if leaving else String("▷ ")) if d == nxt else String("· ")
            var prefix = "•" + colour + rjust(String(r.id), 3) + ": " + marker + lanes
            var src = display_src(r)
            if r.kind == K_JUMP:
                var text = prefix + ljust(_pass_text(_counter(o.snap_counter, d), r.times), W) + " " + src
                if _pos_of_id(rows, r.target) < 0:
                    text += "  [missing target]"
                out += "Dialogue: 2," + t0 + "," + t1 + ",Line,,0,0," + String(mv) + ",," + hspace(text) + "\n"
            elif r.kind != K_PHRASE:
                var status = String("[stop]") if r.kind == K_STOP else String("[settings]")
                out += "Dialogue: 2," + t0 + "," + t1 + ",Line,,0,0," + String(mv) + ",," + hspace(prefix + ljust(status, W) + " " + src) + "\n"
            elif active:
                var ctr = "[" + String(q + 1) + "/" + String(R) + "]"
                var rh = rhythm(r)
                var rat = ratios(r)
                var tail = String("  " + rat) if nbytes(rat) > 0 else String()
                var n = max(r.bar.total, 1)
                var rb = rh.as_bytes()
                for si in range(n):
                    var hi_rh = String()
                    if si < len(rb):
                        hi_rh = (String(unsafe_from_utf8=rb[0:si]) + "{\\1c&H00000000&\\3c&H00FFFFFF&\\bord6\\shad0}"
                            + String(unsafe_from_utf8=rb[si:si + 1]) + "{\\1c&H0000FF00&\\3c&H00000000&\\bord0\\shad0}"
                            + String(unsafe_from_utf8=rb[si + 1:len(rb)]))
                    else:
                        hi_rh = rh
                    var a = start_s + Float64(si) * sub_s
                    var b = min(start_s + Float64(si + 1) * sub_s, end_s)
                    out += ("Dialogue: 2," + fmt(a) + "," + fmt(b) + ",Line,,0,0," + String(mv) + ",,"
                        + hspace(prefix + ljust(ctr, W) + " " + ljust(src, 28) + " " + hi_rh + tail) + "\n")
                var after = start_s + Float64(n) * sub_s
                if after < end_s:
                    out += ("Dialogue: 2," + fmt(after) + "," + t1 + ",Line,,0,0," + String(mv) + ",,"
                        + hspace(prefix + ljust(ctr, W) + " " + ljust(src, 28) + " " + rh + tail) + "\n")
            else:
                var rat = ratios(r)
                var text = prefix + ljust("[1/" + String(max(r.repeat, 1)) + "]", W) + " " + ljust(src, 28) + " " + rhythm(r)
                if nbytes(rat) > 0:
                    text += "  " + rat
                out += "Dialogue: 2," + t0 + "," + t1 + ",Line,,0,0," + String(mv) + ",," + hspace(text) + "\n"
            mv += 26
            if d == last_pos and stop_pos < 0:
                var lanes2 = String()
                for rt in routes:
                    var dd = d + 1
                    var lo = min(rt.target, rt.source)
                    var hi = max(rt.target, rt.source)
                    if dd < lo or dd > hi:
                        lanes2 += "    "
                    elif dd == rt.target:
                        lanes2 += "┌──>" if rt.target < rt.source else "└──>"
                    elif dd == rt.source and rt.source == upcoming and _counter(o.snap_counter, rt.source) + 1 < max(rt.times, 1) and leaving:
                        lanes2 += "●   "
                    else:
                        lanes2 += "│   "
                var c = C_NEXT if is_last else C_OTHER
                var m = String("▸ ") if is_last else String("· ")
                out += ("Dialogue: 2," + t0 + "," + t1 + ",Line,,0,0," + String(mv) + ",,"
                    + hspace("•" + c + "---: " + m + lanes2 + ljust("[stop]", W) + " stop") + "\n")
                mv += 26
    var bars_s = Float64(seq.bar_frames) / Float64(REC_SR)
    if bars_s < total_secs:
        var sid = String("---: ")
        var ssrc = String("stop")
        var sl = String()
        if stop_pos >= 0:
            sid = rjust(String(rows[stop_pos].id), 3) + ": "
            ssrc = display_src(rows[stop_pos])
        for rt in routes:
            if stop_pos < 0:
                sl += "    "
                continue
            var lo = min(rt.target, rt.source)
            var hi = max(rt.target, rt.source)
            if stop_pos == rt.target:
                sl += "┌──>" if rt.target < rt.source else "└──>"
            elif stop_pos >= lo and stop_pos <= hi:
                sl += "│   "
            else:
                sl += "    "
        out += ("Dialogue: 2," + fmt(bars_s) + "," + fmt(total_secs) + ",Line,,0,0," + String(30 + (nrows // 2) * 26) + ",,"
            + hspace("•" + C_ACTIVE + sid + "▶ " + sl + ljust("[stop]", W) + " " + ssrc) + "\n")
    return out^
