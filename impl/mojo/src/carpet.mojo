# The recording's three still layers (terminal.md 5.1-5.5; services.md 1.7): the carpet
# background, the centre Gosper overlay and the jump-arrows overlay, as 1280x720 binary PPMs.
# Free tier: compared with the reference by eye. The PPM format and size are exact.
#
# SPEC GAP: the label title's last fallback names "the jins names" of a phrase; the bar keeps only
# its first jins name (tuning.mojo `first_jins`), so that one name is used. The fallback is reached
# only when every source part is digits or `r…` tokens.

from std.math import cos, sin, sqrt, atan2, ceil, floor, trunc
from num import round_half_away, tokens, nbytes, substr
from timeline import Row, K_PHRASE
from record_graph import Geometry

comptime IMG_W = 1280
comptime IMG_H = 720
comptime CXD: Float64 = 640.0
comptime CYD: Float64 = 360.0
comptime TAU: Float64 = 6.283185307179586
comptime R_I: Float64 = 175.0
comptime R_B: Float64 = 214.0
comptime R_L: Float64 = 328.0


@fieldwise_init
struct RGB(Copyable, Movable, ImplicitlyCopyable):
    var r: Int
    var g: Int
    var b: Int


def rnd(x: Float64) -> Int:
    return Int(round_half_away(x))


def palette(id: Int) -> RGB:
    var k = id % 8
    if k < 0:
        k += 8
    if k == 0:
        return RGB(88, 44, 122)
    if k == 1:
        return RGB(32, 110, 78)
    if k == 2:
        return RGB(30, 104, 132)
    if k == 3:
        return RGB(148, 74, 46)
    if k == 4:
        return RGB(132, 105, 42)
    if k == 5:
        return RGB(78, 92, 126)
    if k == 6:
        return RGB(118, 70, 112)
    return RGB(108, 78, 48)


def dark(c: RGB, k: Float64) -> RGB:
    return RGB(rnd(Float64(c.r) * (1.0 - k)), rnd(Float64(c.g) * (1.0 - k)), rnd(Float64(c.b) * (1.0 - k)))


def light(c: RGB, k: Float64) -> RGB:
    return RGB(
        min(255, rnd(Float64(c.r) * (1.0 - k) + 255.0 * k)),
        min(255, rnd(Float64(c.g) * (1.0 - k) + 255.0 * k)),
        min(255, rnd(Float64(c.b) * (1.0 - k) + 255.0 * k)),
    )


def hash32(x0: UInt32) -> UInt32:
    var x = x0
    x ^= x >> 16
    x *= 0x7FEB352D
    x ^= x >> 15
    x *= 0x846CA68B
    x ^= x >> 16
    return x


def hash01(x: UInt32) -> Float64:
    return Float64(hash32(x)) / 4294967295.0


def point(r: Float64, t: Float64, mut x: Float64, mut y: Float64):
    var a = (t - 0.25) * TAU
    x = CXD + r * cos(a)
    y = CYD + r * sin(a)


def angle_of(x: Float64, y: Float64) -> Float64:
    var v = atan2(y - CYD, x - CXD) / TAU + 1.25
    return v - floor(v)


struct Image(Movable):
    var px: List[UInt8]

    def __init__(out self):
        self.px = List[UInt8](length=IMG_W * IMG_H * 3, fill=0)

    def blend(mut self, x: Int, y: Int, c: RGB, a0: Float64):
        if x < 0 or y < 0 or x >= IMG_W or y >= IMG_H:
            return
        var a = min(max(a0, 0.0), 1.0)
        var i = (y * IMG_W + x) * 3
        self.px[i] = UInt8(rnd(Float64(self.px[i]) * (1.0 - a) + Float64(c.r) * a))
        self.px[i + 1] = UInt8(rnd(Float64(self.px[i + 1]) * (1.0 - a) + Float64(c.g) * a))
        self.px[i + 2] = UInt8(rnd(Float64(self.px[i + 2]) * (1.0 - a) + Float64(c.b) * a))

    def line(mut self, x0: Int, y0: Int, x1: Int, y1: Int, c: RGB, a: Float64):
        var dx = abs(x1 - x0)
        var dy = -abs(y1 - y0)
        var sx = 1 if x0 < x1 else -1
        var sy = 1 if y0 < y1 else -1
        var err = dx + dy
        var x = x0
        var y = y0
        while True:
            self.blend(x, y, c, a)
            if x == x1 and y == y1:
                break
            var e2 = 2 * err
            if e2 >= dy:
                err += dy
                x += sx
            if e2 <= dx:
                err += dx
                y += sy

    def thick(mut self, x0: Int, y0: Int, x1: Int, y1: Int, t: Int, c: RGB, a: Float64):
        var h = max(t, 1) // 2
        for o in range(-h, h + 1):
            self.line(x0 + o, y0, x1 + o, y1, c, a)
            self.line(x0, y0 + o, x1, y1 + o, c, a)

    def dot(mut self, cx: Int, cy: Int, r0: Int, c: RGB, a: Float64):
        var r = max(r0, 1)
        var rr = Float64(r * r)
        for dy in range(-r, r + 1):
            for dx in range(-r, r + 1):
                var d2 = dx * dx + dy * dy
                if d2 <= r * r:
                    self.blend(cx + dx, cy + dy, c, a * (0.35 + 0.65 * (1.0 - sqrt(Float64(d2) / rr))))

    def arc(mut self, r: Float64, t0: Float64, t1: Float64, thick: Int, c: RGB, a: Float64, ccw: Bool):
        var span: Float64
        if ccw:
            var end = t1
            while end >= t0:
                end -= 1.0
            span = t0 - end
        else:
            var end = t1 + 1.0 if t1 < t0 else t1
            span = end - t0
        var steps = max(8, Int(ceil(180.0 * abs(span))))
        var px: Float64 = 0.0
        var py: Float64 = 0.0
        point(r, t0, px, py)
        for i in range(1, steps + 1):
            var t = t0 - span * Float64(i) / Float64(steps) if ccw else t0 + span * Float64(i) / Float64(steps)
            var x: Float64 = 0.0
            var y: Float64 = 0.0
            point(r, t, x, y)
            self.thick(rnd(px), rnd(py), rnd(x), rnd(y), thick, c, a)
            px = x
            py = y

    def chevrons(mut self, r: Float64, t0: Float64, t1: Float64, scale: Float64, ccw: Bool, c: RGB, a: Float64):
        var span: Float64
        if ccw:
            var end = t1
            while end >= t0:
                end -= 1.0
            span = t0 - end
        else:
            var end = t1 + 1.0 if t1 < t0 else t1
            span = end - t0
        var steps = max(3, Int(ceil(70.0 * span)))
        for i in range(1, steps):
            var t = t0 - span * Float64(i) / Float64(steps) if ccw else t0 + span * Float64(i) / Float64(steps)
            var px: Float64 = 0.0
            var py: Float64 = 0.0
            point(r, t, px, py)
            var an = (t - 0.25) * TAU
            var dx = -sin(an)
            var dy = cos(an)
            if ccw:
                dx = sin(an)
                dy = -cos(an)
            var nx = -dy
            var ny = dx
            var tipx = px + dx * scale
            var tipy = py + dy * scale
            var bx = px - dx * 0.8 * scale
            var by = py - dy * 0.8 * scale
            self.thick(rnd(bx + nx * 0.65 * scale), rnd(by + ny * 0.65 * scale), rnd(tipx), rnd(tipy), 2, c, a)
            self.thick(rnd(bx - nx * 0.65 * scale), rnd(by - ny * 0.65 * scale), rnd(tipx), rnd(tipy), 2, c, a)

    def text(mut self, s: String, x: Int, y: Int, scale: Int, c: RGB, a: Float64):
        var cx = x
        for b in s.as_bytes():
            var g = glyph(b)
            for row in range(len(g)):
                for col in range(5):
                    if (g[row] >> (4 - col)) & 1 == 1:
                        for yy in range(scale):
                            for xx in range(scale):
                                self.blend(cx + col * scale + xx, y + row * scale + yy, c, a)
            cx += 6 * scale

    def ppm(self) -> List[UInt8]:
        var out = List[UInt8](capacity=len(self.px) + 20)
        for b in "P6\n1280 720\n255\n".as_bytes():
            out.append(b)
        out.extend(self.px.copy())
        return out^


comptime GLYPHS = "A14,17,17,31,17,17,17 B30,17,17,30,17,17,30 C14,17,16,16,16,17,14 D30,17,17,17,17,17,30 E31,16,16,30,16,16,31 F31,16,16,30,16,16,16 G14,17,16,23,17,17,14 H17,17,17,31,17,17,17 I14,4,4,4,4,4,14 J7,2,2,2,18,18,12 K17,18,20,24,20,18,17 L16,16,16,16,16,16,31 M17,27,21,21,17,17,17 N17,25,21,19,17,17,17 O14,17,17,17,17,17,14 P30,17,17,30,16,16,16 Q14,17,17,17,21,18,13 R30,17,17,30,20,18,17 S15,16,16,14,1,1,30 T31,4,4,4,4,4,4 U17,17,17,17,17,17,14 V17,17,17,17,17,10,4 W17,17,17,21,21,21,10 X17,17,10,4,10,17,17 Y17,17,10,4,4,4,4 Z31,1,2,4,8,16,31 014,17,19,21,25,17,14 14,12,4,4,4,4,14 214,17,1,2,4,8,31 330,1,1,14,1,1,30 42,6,10,18,31,2,2 531,16,16,30,1,1,30 614,16,16,30,17,17,14 731,1,2,4,8,8,8 814,17,17,14,17,17,14 914,17,17,15,1,1,14 /1,1,2,4,8,16,16 -0,0,0,31,0,0,0 +0,4,4,31,4,4,0"


def glyph(ch0: UInt8) -> List[Int]:
    var ch = ch0
    if ch >= 97 and ch <= 122:
        ch -= 32
    for entry in GLYPHS.split(" "):
        var e = String(entry)
        var eb = e.as_bytes()
        if eb[0] != ch:
            continue
        var rows = List[Int]()
        for part in substr(e, 1, nbytes(e)).split(","):
            var v = 0
            for d in String(part).as_bytes():
                v = v * 10 + Int(d) - 48
            rows.append(v)
        return rows^
    return List[Int]()


# ---------------------------------------------------------------- 5.5 labels

def _only_digits(t: String) -> Bool:
    if nbytes(t) == 0:
        return False
    for b in t.as_bytes():
        if b < 48 or b > 57:
            return False
    return True


def label_title(r: Row) -> String:
    var parts = List[String]()
    for part in r.src.split(","):
        var kept = List[String]()
        for tk in tokens(String(part)):
            if _only_digits(tk) or tk.startswith("r"):
                continue
            kept.append(tk)
        if len(kept) >= 2:
            parts.append(kept[0].upper() + " " + kept[1].upper())
        elif len(kept) == 1:
            parts.append(kept[0].upper())
    var s = String()
    for i in range(len(parts)):
        if i > 0:
            s += "+"
        s += parts[i]
    if nbytes(s) > 0:
        return s^
    if nbytes(r.bar.first_jins) > 0:
        return r.bar.first_jins.upper()
    var n = 0
    for tk in tokens(r.src):
        if _only_digits(tk):
            continue
        if n > 0:
            s += " "
        s += tk.upper()
        n += 1
        if n == 3:
            break
    return s^


def label_ratios(r: Row) -> String:
    var s = String()
    for rt in r.bar.ratio_texts:
        for tk in tokens(rt):
            if tk == "1/1":
                continue
            if nbytes(s) > 0:
                s += " "
            s += tk
    return s^


def _clamp_lo(v: Int, lo: Int, hi: Int) -> Int:
    if hi < lo:
        return lo
    return min(max(v, lo), hi)


def draw_label(mut img: Image, x: Int, y: Int, title: String, ratios: String):
    var tw = max(6 * 2 * nbytes(title), 6 * nbytes(ratios), 48)
    var bw = tw + 16
    var bh = 42
    var x0 = _clamp_lo(x - bw // 2, 74, IMG_W - bw - 74)
    var y0 = _clamp_lo(y - bh // 2, 58, IMG_H - bh - 58)
    for yy in range(y0, y0 + bh):
        for xx in range(x0, x0 + bw):
            img.blend(xx, yy, RGB(0, 0, 0), 0.96)
    var ec = RGB(48, 36, 18)
    img.thick(x0, y0, x0 + bw, y0, 2, ec, 0.82)
    img.thick(x0, y0 + bh, x0 + bw, y0 + bh, 2, ec, 0.82)
    img.thick(x0, y0, x0, y0 + bh, 2, ec, 0.82)
    img.thick(x0 + bw, y0, x0 + bw, y0 + bh, 2, ec, 0.82)
    img.text(title, x0 + 8, y0 + 7, 2, RGB(150, 112, 54), 0.78)
    img.text(ratios, x0 + 8, y0 + 26, 1, RGB(118, 88, 42), 0.72)


# ---------------------------------------------------------------- 5.3 background

def _hilbert_xy(n: Int, d: Int, mut x: Int, mut y: Int):
    x = 0
    y = 0
    var t = d
    var s = 1
    while s < n:
        var rx = 1 & (t // 2)
        var ry = 1 & (t ^ rx)
        if ry == 0:
            if rx == 1:
                x = s - 1 - x
                y = s - 1 - y
            var tmp = x
            x = y
            y = tmp
        x += s * rx
        y += s * ry
        t //= 4
        s *= 2


def background(rows: List[Row], g: Geometry) -> Image:
    var img = Image()
    # weave phrases: positions with ticks, in order
    var phrases = List[Int]()
    for p in range(len(rows)):
        if rows[p].kind == K_PHRASE:
            phrases.append(p)
    # 1 base weave
    for y in range(IMG_H):
        var weft = 1.04 if y % 4 < 2 else 0.96
        for x in range(IMG_W):
            var n = hash01((UInt32(x) * 73856093) ^ (UInt32(y) * 19349663))
            var warp = 1.08 if x % 4 < 2 else 0.92
            var i = (y * IMG_W + x) * 3
            img.px[i] = UInt8(Int(trunc(6.0 * warp * weft + 3.0 * n)))
            img.px[i + 1] = UInt8(Int(trunc(5.0 * warp * weft + 2.5 * n)))
            img.px[i + 2] = UInt8(Int(trunc(4.0 * warp * weft + 2.0 * n)))
    # 2 outer Hilbert curve
    var scale = min(2560.0 / 63.0, 1440.0 / 63.0)
    var ox = -640.0 + (2560.0 - 63.0 * scale) / 2.0
    var oy = -360.0 + (1440.0 - 63.0 * scale) / 2.0
    var P = len(phrases)
    var hx = 0
    var hy = 0
    _hilbert_xy(64, 0, hx, hy)
    var prevx = ox + Float64(hx) * scale
    var prevy = oy + Float64(hy) * scale
    for d in range(1, 4096):
        _hilbert_xy(64, d, hx, hy)
        var x = ox + Float64(hx) * scale
        var y = oy + Float64(hy) * scale
        var mx = (prevx + x) / 2.0
        var my = (prevy + y) / 2.0
        var inside = mx >= 64.0 and mx <= 1216.0 and my >= 50.0 and my <= 670.0
        var dc = sqrt((mx - CXD) * (mx - CXD) + (my - CYD) * (my - CYD))
        if inside and dc > 248.0:
            var id = 0
            if P > 0:
                var k = min(Int(floor(angle_of(mx, my) * Float64(P))), P - 1)
                id = rows[phrases[k]].id
            var c = dark(palette(id), 0.55)
            img.thick(rnd(prevx), rnd(prevy), rnd(x), rnd(y), 5, dark(c, 0.75), 0.24)
            img.thick(rnd(prevx), rnd(prevy), rnd(x), rnd(y), 3, c, 0.42)
        prevx = x
        prevy = y
    # 3 ring
    img.dot(640, 360, 189, RGB(0, 0, 0), 0.78)
    img.dot(640, 360, 171, RGB(6, 5, 4), 0.64)
    for p in phrases:
        if g.tick_count[p] == 0:
            continue
        var t0 = Float64(g.ticks[g.first_tick[p]].start_t)
        var t1 = Float64(g.ticks[g.first_tick[p] + g.tick_count[p] - 1].end_t)
        var lane = dark(palette(rows[p].id), 0.34)
        img.arc(R_I, t0, t1, 13, lane, 0.84, False)
        img.arc(R_I - 16.0, t0, t1, 4, RGB(22, 17, 12), 0.68, False)
        img.chevrons(R_I, t0, t1, 6.0, False, light(lane, 0.18), 0.54)
    for t in g.ticks:
        var x = rnd(Float64(t.x))
        var y = rnd(Float64(t.y))
        img.dot(x, y, 4 if t.kick else 3, RGB(6, 4, 3), 0.96)
        var c = RGB(194, 142, 80) if t.kick else light(dark(palette(t.row_id), 0.20), 0.08)
        img.dot(x, y, 3 if t.kick else 2, c, 0.90)
    # 4 labels
    for p in phrases:
        if g.tick_count[p] == 0:
            continue
        var t0 = Float64(g.ticks[g.first_tick[p]].start_t)
        var t1 = Float64(g.ticks[g.first_tick[p] + g.tick_count[p] - 1].end_t)
        var m = (t0 + t1) / 2.0
        m -= floor(m)
        var lx: Float64 = 0.0
        var ly: Float64 = 0.0
        point(R_L, m, lx, ly)
        draw_label(img, rnd(lx), rnd(ly), label_title(rows[p]), label_ratios(rows[p]))
    # 5 frame
    var fc = RGB(84, 70, 52)
    var x = 24
    while x < 1256:
        var ln = 15 + Int(trunc(18.0 * hash01(UInt32(x))))
        img.line(x, 28, x + Int(trunc(12.0 * hash01(UInt32(x + 7)) - 6.0)), 28 - ln, fc, 0.58)
        img.line(x, 692, x + Int(trunc(12.0 * hash01(UInt32(x + 13)) - 6.0)), 692 + ln, fc, 0.58)
        x += 8
    var y = 36
    while y < 684:
        var ln = 12 + Int(trunc(16.0 * hash01(UInt32(y + 99))))
        img.line(38, y, 38 - ln, y + Int(trunc(12.0 * hash01(UInt32(y + 3)) - 6.0)), fc, 0.50)
        img.line(1242, y, 1242 + ln, y + Int(trunc(12.0 * hash01(UInt32(y + 5)) - 6.0)), fc, 0.50)
        y += 8
    var bc = RGB(50, 34, 22)
    img.thick(52, 40, 1228, 40, 8, bc, 0.62)
    img.thick(52, 680, 1228, 680, 8, bc, 0.62)
    img.thick(52, 40, 52, 680, 8, bc, 0.62)
    img.thick(1228, 40, 1228, 680, 8, bc, 0.62)
    return img^


# ---------------------------------------------------------------- 5.4 overlays

def gosper_overlay(rows: List[Row]) -> Image:
    var img = Image()
    var thread = RGB(122, 84, 42)
    for r in rows:
        if r.kind == K_PHRASE:
            thread = light(dark(palette(r.id), 0.36), 0.18)
            break
    var s = String("A")
    for _ in range(4):
        var n = String()
        for b in s.as_bytes():
            if b == 65:
                n += "A-B--B+A++AA+B-"
            elif b == 66:
                n += "+A-BB--B-A++A+B"
            else:
                n += chr(Int(b))
        s = n^
    var xs = List[Float64]()
    var ys = List[Float64]()
    var x = 0.0
    var y = 0.0
    var h = 0.0
    xs.append(x)
    ys.append(y)
    for b in s.as_bytes():
        if b == 65 or b == 66:
            x += cos(h)
            y += sin(h)
            xs.append(x)
            ys.append(y)
        elif b == 43:
            h += TAU / 6.0
        elif b == 45:
            h -= TAU / 6.0
    var minx = xs[0]
    var maxx = xs[0]
    var miny = ys[0]
    var maxy = ys[0]
    for i in range(len(xs)):
        minx = min(minx, xs[i])
        maxx = max(maxx, xs[i])
        miny = min(miny, ys[i])
        maxy = max(maxy, ys[i])
    var sc = max(0.001, 2.0 * (145.0 - 8.0) / max(maxx - minx, maxy - miny, 0.001))
    var mx = (minx + maxx) / 2.0
    var my = (miny + maxy) / 2.0
    for i in range(1, len(xs)):
        var ax = CXD + (xs[i - 1] - mx) * sc
        var ay = CYD + (ys[i - 1] - my) * sc
        var bx = CXD + (xs[i] - mx) * sc
        var by = CYD + (ys[i] - my) * sc
        var cx = (ax + bx) / 2.0 - CXD
        var cy = (ay + by) / 2.0 - CYD
        if sqrt(cx * cx + cy * cy) > 153.0:
            continue
        img.thick(rnd(ax), rnd(ay), rnd(bx), rnd(by), 9, RGB(0, 0, 0), 0.74)
        img.thick(rnd(ax), rnd(ay), rnd(bx), rnd(by), 5, thread, 0.82)
    return img^


def jumps_overlay(g: Geometry) -> Image:
    var img = Image()
    for rt in g.routes:
        var k = rt.order
        var r = max(58.0, 153.0 - 18.0 * Float64(k))
        var c = RGB(170, 126, 72) if k % 2 == 0 else RGB(150, 104, 60)
        var s0 = Float64(rt.source_t)
        var t0 = Float64(rt.target_t)
        img.arc(r, s0, t0, 8, RGB(5, 4, 3), 0.76, True)
        img.arc(r, s0, t0, 4, c, 0.66, True)
        img.chevrons(r, s0, t0, 7.5, True, light(c, 0.24), 0.58)
        var tm = t0 - floor(t0)
        var dx: Float64 = 0.0
        var dy: Float64 = 0.0
        point(R_B, tm, dx, dy)
        img.dot(rnd(dx), rnd(dy), 5, c, 0.88)
    return img^
