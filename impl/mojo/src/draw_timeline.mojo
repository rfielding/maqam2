# T, the timeline box (terminal.md 3.4): the header (title and meter, meter priority), one row per
# timeline entry (guard, id, marker, jump lanes, status, body), and the playing / next / exit rows
# of 3.10.

from std.collections import Dict
from std.math import log10
from num import fixed
from screen import Screen, ATTR_BOLD, ATTR_UNDERLINE, rgb
from screen_width import text_width, pad_right, pad_left
from draw_layout import (
    BG, BORDER, ACCENT, DIM, INACTIVE_GRAY, CURRENT_GREEN, NEXT_BLUE, NEXT_DIFFERENT_BLUE, ROW_GUARD,
    draw_box,
)
from timeline import Row, K_PHRASE, K_JUMP, K_STOP
from score import display_source, rhythm_cells, ratios_text


@fieldwise_init
struct Meter(Copyable, Movable):
    """What the header shows of the audio side (3.4, 3.10)."""
    var underruns: Int
    var lat_us: Int      # smoothed latency in microseconds; 0 unknown
    var in_l: Int        # published raw peaks: floor(min(peak, 4) * 1e6)
    var in_r: Int
    var post: Int
    var nam: String      # none, on, login, downloading, error, bypass

    @staticmethod
    def initial() -> Meter:
        return Meter(0, 0, 0, 0, 0, String("none"))


@fieldwise_init
struct Playback(Copyable, Movable):
    """The published position (3.10): cur index, subdivision, completed plays, and the exit row
    the audio side computed (-1: unknown, computed here)."""
    var cur: Int
    var sub: Int
    var plays: Int
    var exit: Int


def level_text(raw: Int) -> String:
    """3.4: `-∞` for 0, else {:.0} of 20 log10(raw / 1e6)."""
    if raw <= 0:
        return String("-∞")
    return fixed(20.0 * log10(Float64(raw) / 1000000.0), 0)


def latency_text(us: Int) -> String:
    if us <= 0:
        return String("--")
    return fixed(Float64(us) / 1000.0, 1) + "ms"


def meter_text(m: Meter) -> String:
    var x = String()
    if m.underruns >= 1:
        x = "xrun:" + String(m.underruns) + "  "
    var lat = latency_text(m.lat_us)
    return (" " + x + "lat L:" + lat + " R:" + lat + "  in L:" + level_text(m.in_l) + " R:" + level_text(m.in_r)
        + "dB post:" + level_text(m.post) + "dB NAM:" + m.nam + " ")


def title_text(session: String, globals_name: String) -> String:
    if session.byte_length() > 0:
        return " maqam-live " + session + " " + globals_name + " "
    return " maqam-live " + globals_name + " "


def cut_cells(s: String, n: Int) -> String:
    """The first n cells of s (a wide character that does not fit is left out)."""
    var out = String()
    var w = 0
    for cp in s.codepoints():
        var t = String(cp)
        var cw = text_width(t)
        if w + cw > n:
            break
        out += t
        w += cw
    return out^


def draw_header(mut s: Screen, x: Int, y: Int, w: Int, title: String, meter: String):
    if w < 3:
        return
    var L = w - 2
    var tw = text_width(title)
    var mw = text_width(meter)
    var x1 = x + w - 1
    if tw + mw <= L:
        _ = s.put(x + 1, y, title, ACCENT, BG, ATTR_BOLD, x + 1, x1)
        s.fill(x + 1 + tw, y, L - tw - mw, 1, INACTIVE_GRAY, BG)
        _ = s.put(x + 1 + L - mw, y, meter, DIM, BG, 0, x + 1, x1)
        return
    var keep = max(0, L - mw)
    var t = cut_cells(title, keep)
    _ = s.put(x + 1, y, t, ACCENT, BG, ATTR_BOLD, x + 1, x1)
    _ = s.put(x + 1 + keep, y, cut_cells(meter, L), DIM, BG, 0, x + 1, x1)


# ---------------------------------------------------------------- playback state (3.10)

def index_of(rows: List[Row], id: Int) -> Int:
    for i in range(len(rows)):
        if rows[i].id == id:
            return i
    return -1


def counter_of(counters: Dict[Int, Int], id: Int) -> Int:
    return counters.get(id, 0)


def jump_succeeds(r: Row, counter: Int) -> Bool:
    return r.times == 0 or counter + 1 < max(r.times, 1)


def last_repeat(rows: List[Row], cur: Int, plays: Int) -> Bool:
    if len(rows) == 0:
        return True
    ref r = rows[cur]
    var rep = r.repeat if r.kind == K_PHRASE else 1
    return plays + 1 >= max(rep, 1)


def exit_row(rows: List[Row], counters: Dict[Int, Int], cur: Int) -> Int:
    """3.10: the row reached after the current phrase completes all its repeats."""
    var n = len(rows)
    if n == 0:
        return -1
    var i = (cur + 1) % n
    for _ in range(n):
        ref r = rows[i]
        if r.kind == K_PHRASE:
            return i
        if r.kind == K_JUMP:
            if jump_succeeds(r, counter_of(counters, r.id)):
                var t = index_of(rows, r.target)
                i = t if t >= 0 else 0
            elif r.fail >= 0:
                var f = index_of(rows, r.fail)
                i = f if f >= 0 else (i + 1) % n
            else:
                i = (i + 1) % n
            continue
        i = (i + 1) % n
    return cur


def upcoming_jump_row(rows: List[Row], cur: Int) -> Int:
    var n = len(rows)
    if n == 0:
        return -1
    var i = (cur + 1) % n
    for _ in range(n):
        ref r = rows[i]
        if r.kind == K_JUMP:
            return i
        if r.kind == K_PHRASE:
            return -1
        i = (i + 1) % n
    return -1


@fieldwise_init
struct Lane(Copyable, Movable):
    var t: Int
    var s: Int
    var success: Bool


def lanes_of(rows: List[Row]) -> List[Lane]:
    var out = List[Lane]()
    for s in range(len(rows)):
        ref r = rows[s]
        if r.kind != K_JUMP:
            continue
        var t = index_of(rows, r.target)
        if t >= 0 and t != s:
            out.append(Lane(t, s, True))
        if r.fail >= 0:
            var f = index_of(rows, r.fail)
            if f >= 0 and f != s:
                out.append(Lane(f, s, False))
    return out^


def status_width(rows: List[Row]) -> Int:
    var S = 10
    for r in rows:
        var st = String()
        if r.kind == K_PHRASE:
            var rep = max(r.repeat, 1)
            st = "[" + String(rep) + "/" + String(rep) + "]"
        elif r.kind == K_JUMP:
            st = String("[always]") if r.times == 0 else "[" + String(r.times) + "/" + String(r.times) + "]"
        S = max(S, text_width(st))
    return S


# ---------------------------------------------------------------- the box

struct RowWriter:
    var x: Int
    var y: Int
    var x0: Int
    var x1: Int

    def __init__(out self, x: Int, y: Int, x0: Int, x1: Int):
        self.x = x
        self.y = y
        self.x0 = x0
        self.x1 = x1

    def put(mut self, mut s: Screen, text: String, fg: UInt32, attr: UInt8):
        self.x = s.put(self.x, self.y, text, fg, BG, attr, self.x0, self.x1)


def draw_timeline(mut s: Screen, x: Int, y: Int, w: Int, h: Int, rows: List[Row], counters: Dict[Int, Int],
                  pb: Playback, title: String, meter: String):
    if h <= 0:
        return
    draw_box(s, x, y, w, h, BORDER)
    draw_header(s, x, y, w, title, meter)
    if w < 3 or h < 3:
        return
    var n = len(rows)
    if n == 0:
        return
    var cur = pb.cur % n if pb.cur >= 0 else 0
    var last = last_repeat(rows, cur, pb.plays)
    var ex = pb.exit if pb.exit >= 0 and pb.exit < n else exit_row(rows, counters, cur)
    var nxt = ex if last else cur
    var up = upcoming_jump_row(rows, cur)
    var lanes = lanes_of(rows)
    var S = status_width(rows)
    var x0 = x + 1
    var x1 = x + w - 1
    for i in range(min(n, h - 2)):
        ref r = rows[i]
        var playing = i == cur
        var color = INACTIVE_GRAY
        var marker = String("· ")
        if playing:
            color = CURRENT_GREEN
            marker = String("▶ ")
        elif i == nxt:
            color = NEXT_BLUE
            marker = String("▸ ")
        elif i == ex:
            color = NEXT_DIFFERENT_BLUE
            marker = String("▷ ") if last else String("◇ ")
        var wr = RowWriter(x0, y + 1 + i, x0, x1)
        wr.put(s, "•", ROW_GUARD, 0)
        wr.put(s, pad_left(String(r.id), 3) + ": ", color, 0)
        wr.put(s, marker, color, ATTR_BOLD)
        for ln in lanes:
            var lo = min(ln.t, ln.s)
            var hi = max(ln.t, ln.s)
            if i < lo or i > hi:
                wr.put(s, "    ", INACTIVE_GRAY, 0)
                continue
            ref src = rows[ln.s]
            var ok = jump_succeeds(src, counter_of(counters, src.id))
            var will = ln.s == up and (ok if ln.success else not ok)
            if i == ln.t:
                wr.put(s, "┌──>" if ln.t < ln.s else "└──>", NEXT_DIFFERENT_BLUE if will else INACTIVE_GRAY, 0)
            elif i == ln.s and will and last:
                wr.put(s, "●   ", NEXT_BLUE, 0)
            else:
                wr.put(s, "│   ", INACTIVE_GRAY, 0)
        if r.kind == K_PHRASE:
            var rep = max(r.repeat, 1)
            var p = min(pb.plays + 1, rep) if playing else 1
            var st = "[" + String(p) + "/" + String(rep) + "]"
            wr.put(s, pad_right(st, S) + " ", color, ATTR_BOLD if playing else 0)
            wr.put(s, pad_right(display_source(r), 28), color, 0)
            wr.put(s, " ", INACTIVE_GRAY, 0)
            var cells = rhythm_cells(r)
            var k = 0
            for cp in cells.codepoints():
                var a: UInt8 = 0
                if playing and k == pb.sub:
                    a = ATTR_BOLD | ATTR_UNDERLINE
                wr.put(s, String(cp), color, a)
                k += 1
            var rt = ratios_text(r)
            if rt.byte_length() > 0:
                wr.put(s, "  " + rt, DIM, 0)
        elif r.kind == K_JUMP:
            var c = counter_of(counters, r.id)
            var st = String("[always]") if r.times == 0 else "[" + String(min(c + 1, r.times)) + "/" + String(r.times) + "]"
            var missing = index_of(rows, r.target) < 0 or (r.fail >= 0 and index_of(rows, r.fail) < 0)
            if missing:
                wr.put(s, pad_right(st, S) + " ", rgb(255, 120, 120), ATTR_BOLD)
                wr.put(s, r.src, rgb(255, 80, 80), ATTR_BOLD)
                wr.put(s, "  [missing target]", rgb(255, 100, 100), ATTR_BOLD)
            else:
                wr.put(s, pad_right(st, S) + " ", color, ATTR_BOLD)
                wr.put(s, r.src, color, ATTR_BOLD)
        else:
            var st = String("[stop]") if r.kind == K_STOP else String("[settings]")
            wr.put(s, pad_right(st, S) + " ", color, 0)
            wr.put(s, r.src, color, ATTR_BOLD)
