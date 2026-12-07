# The recording's geometry and ffmpeg filter graphs (services.md 1.7, 1.9; terminal.md 5.1, 5.6):
# score ticks on the ring, jump routes, link cells and counter positions, the tick highlights,
# the Gosper rotation expression and the two graphs. Free tier (compared by eye) except the file
# names and the fallback rule, which ffmpeg.mojo applies; this module follows the reference
# exactly, so tests 38 and 39 of services.md 8 hold.

from std.math import cos, sin, ceil, floor
from num import fixed, round32_half_away, nbytes
from timeline import Row, K_PHRASE, K_JUMP
from record_expand import Sequence, REC_SR

comptime CX: Float32 = 640.0
comptime CY: Float32 = 360.0
comptime TAU32: Float32 = 6.2831855
comptime TAU64: Float64 = 6.283185307179586


def ring_point(r: Float32, t: Float32, mut x: Float32, mut y: Float32):
    var a = (t - Float32(0.25)) * TAU32
    x = CX + r * cos(a)
    y = CY + r * sin(a)


def iround(x: Float32) -> Int:
    return Int(round32_half_away(x))


struct Tick(Copyable, Movable):
    var row_pos: Int
    var row_id: Int
    var score_tick: Int
    var kick: Bool
    var start_t: Float32
    var end_t: Float32
    var x: Float32
    var y: Float32

    def __init__(out self, row_pos: Int, row_id: Int, score_tick: Int, kick: Bool):
        self.row_pos = row_pos
        self.row_id = row_id
        self.score_tick = score_tick
        self.kick = kick
        self.start_t = 0.0
        self.end_t = 0.0
        self.x = 0.0
        self.y = 0.0


struct Route(Copyable, Movable):
    var jump_pos: Int
    var jump_id: Int
    var order: Int
    var source_t: Float32
    var target_t: Float32
    var cell_x: List[Float32]
    var cell_y: List[Float32]
    var cell_size: List[Int]
    var counter_x: Float32
    var counter_y: Float32

    def __init__(out self, jump_pos: Int, jump_id: Int, order: Int, source_t: Float32, target_t: Float32):
        self.jump_pos = jump_pos
        self.jump_id = jump_id
        self.order = order
        self.source_t = source_t
        self.target_t = target_t
        self.cell_x = List[Float32]()
        self.cell_y = List[Float32]()
        self.cell_size = List[Int]()
        self.counter_x = 0.0
        self.counter_y = 0.0


struct Geometry(Movable):
    var ticks: List[Tick]
    var routes: List[Route]
    var first_tick: List[Int]     # per row position: index of its first tick, -1 none
    var tick_count: List[Int]     # per row position

    def __init__(out self):
        self.ticks = List[Tick]()
        self.routes = List[Route]()
        self.first_tick = List[Int]()
        self.tick_count = List[Int]()

    def tick_of(self, row_pos: Int, j: Int) -> Int:
        """The tick (row, j mod tick_count(row)), or -1."""
        var n = self.tick_count[row_pos]
        if n == 0:
            return -1
        return self.first_tick[row_pos] + (j % n)


def build_geometry(rows: List[Row]) -> Geometry:
    var g = Geometry()
    for p in range(len(rows)):
        g.first_tick.append(-1)
        g.tick_count.append(0)
        ref r = rows[p]
        if r.kind != K_PHRASE:
            continue
        var st = 0
        g.first_tick[p] = len(g.ticks)
        for gl in r.bar.groups:
            for s in range(gl):
                g.ticks.append(Tick(p, r.id, st, s == 0))
                st += 1
        g.tick_count[p] = st
        if st == 0:
            g.first_tick[p] = -1
    var T = len(g.ticks)
    for k in range(T):
        g.ticks[k].start_t = Float32(k) / Float32(T)
        g.ticks[k].end_t = Float32(k + 1) / Float32(T)
        var x: Float32 = 0.0
        var y: Float32 = 0.0
        ring_point(214.0, (g.ticks[k].start_t + g.ticks[k].end_t) / Float32(2.0), x, y)
        g.ticks[k].x = x
        g.ticks[k].y = y
    # jump routes
    var last_musical = -1
    var first_musical = -1
    for p in range(len(rows)):
        if rows[p].kind == K_PHRASE and g.tick_count[p] > 0 and first_musical < 0:
            first_musical = p
    var order = 0
    for p in range(len(rows)):
        ref r = rows[p]
        if r.kind == K_PHRASE and g.tick_count[p] > 0:
            last_musical = p
            continue
        if r.kind != K_JUMP or last_musical < 0:
            continue
        var tp = -1
        for q in range(len(rows)):
            if rows[q].id == r.target and rows[q].kind == K_PHRASE and g.tick_count[q] > 0:
                tp = q
        if tp < 0:
            for q in range(len(rows)):
                if rows[q].kind == K_PHRASE and g.tick_count[q] > 0 and rows[q].id >= r.target:
                    tp = q
                    break
        if tp < 0:
            tp = first_musical
        var src_last = g.first_tick[last_musical] + g.tick_count[last_musical] - 1
        var source_t = g.ticks[src_last].end_t
        var target_t = g.ticks[g.first_tick[tp]].start_t
        var route = Route(p, r.id, order, source_t, target_t)
        var rad = Float32(max(175 - 22 - 18 * order, 58))
        var t1 = target_t
        while t1 >= source_t:
            t1 -= Float32(1.0)
        var steps = max(Int(ceil(abs(source_t - t1) * Float32(130.0))), 12)
        for step in range(steps + 1):
            var x: Float32 = 0.0
            var y: Float32 = 0.0
            ring_point(rad, source_t + (t1 - source_t) * Float32(step) / Float32(steps), x, y)
            route.cell_x.append(x)
            route.cell_y.append(y)
            route.cell_size.append(7 if step == steps else 5)
        var cx: Float32 = 0.0
        var cy: Float32 = 0.0
        ring_point(Float32(max(175 - 48 - 20 * order, 46)), source_t, cx, cy)
        route.counter_x = cx
        route.counter_y = cy
        g.routes.append(route^)
        order += 1
    return g^


# ---------------------------------------------------------------- 1.9 tick highlights

struct HiKey(Copyable, Movable):
    var layer: Int
    var x: Int
    var y: Int
    var w: Int
    var h: Int
    var colour: String
    var starts: List[Float64]
    var ends: List[Float64]

    def __init__(out self, layer: Int, x: Int, y: Int, w: Int, h: Int, colour: String):
        self.layer = layer
        self.x = x
        self.y = y
        self.w = w
        self.h = h
        self.colour = colour
        self.starts = List[Float64]()
        self.ends = List[Float64]()

    def same(self, layer: Int, x: Int, y: Int, w: Int, h: Int, colour: String) -> Bool:
        return self.layer == layer and self.x == x and self.y == y and self.w == w and self.h == h and self.colour == colour

    def less(self, o: HiKey) -> Bool:
        if self.layer != o.layer:
            return self.layer < o.layer
        if self.x != o.x:
            return self.x < o.x
        if self.y != o.y:
            return self.y < o.y
        if self.w != o.w:
            return self.w < o.w
        if self.h != o.h:
            return self.h < o.h
        var a = self.colour.as_bytes()
        var b = o.colour.as_bytes()
        for i in range(min(len(a), len(b))):
            if a[i] != b[i]:
                return a[i] < b[i]
        return len(a) < len(b)


struct Highlights(Movable):
    var keys: List[HiKey]

    def __init__(out self):
        self.keys = List[HiKey]()

    def add(mut self, layer: Int, x: Int, y: Int, w: Int, h: Int, colour: String, a: Float64, b: Float64):
        for i in range(len(self.keys)):
            if self.keys[i].same(layer, x, y, w, h, colour):
                self.keys[i].starts.append(a)
                self.keys[i].ends.append(b)
                return
        var k = HiKey(layer, x, y, w, h, colour)
        k.starts.append(a)
        k.ends.append(b)
        self.keys.append(k^)

    def add_tick(mut self, t: Tick, outer_layer: Int, outer_col: String, inner_col: String, a: Float64, b: Float64):
        var tx = iround(t.x)
        var ty = iround(t.y)
        var o = 6 if t.kick else 4
        var i = 3 if t.kick else 2
        self.add(outer_layer, tx - o // 2, ty - o // 2, o, o, outer_col, a, b)
        self.add(outer_layer + 1, tx - i // 2, ty - i // 2, i, i, inner_col, a, b)


def highlight_chain(rows: List[Row], seq: Sequence, g: Geometry) -> String:
    var hl = Highlights()
    var bar_total = Float64(seq.bar_frames) / Float64(REC_SR)
    for t in g.ticks:
        hl.add_tick(t, 0, "0x666666@0.72", "0xA0A0A0@0.88", 0.0, bar_total)
    var ne = len(seq.entries)
    for ei in range(ne):
        ref e = seq.entries[ei]
        ref o = seq.occs[e.occ]
        var start_s = Float64(e.start) / Float64(REC_SR)
        var end_s = Float64(e.start + e.bars) / Float64(REC_SR)
        var sub_s = 60.0 / (o.bpm * 2.0)
        var nxt = -1
        for j in range(ei + 1, ne):
            var p = seq.occs[seq.entries[j].occ].pos
            if p != o.pos:
                nxt = p
                break
        if nxt >= 0 and g.tick_count[nxt] > 0:
            for k in range(g.first_tick[nxt], g.first_tick[nxt] + g.tick_count[nxt]):
                hl.add_tick(g.ticks[k], 2, "0x8080FF@0.42", "0xD0D0FF@0.88", start_s, end_s - 0.0001)
        var T = rows[o.pos].bar.total
        for j in range(T):
            var a = start_s + Float64(j) * sub_s
            var b = a + sub_s - 0.0001
            var ti = g.tick_of(o.pos, j)
            if ti >= 0:
                hl.add_tick(g.ticks[ti], 4, "0x44FF88@0.20", "0xD8FFAA@0.82", a, b)
            if j == 0 and e.play == 0 and o.arrived >= 0:
                for rt in g.routes:
                    if rt.jump_id != o.arrived:
                        continue
                    var c = 0
                    while c < len(rt.cell_x):
                        var z = max(rt.cell_size[c] + 3, 8)
                        hl.add(6, iround(rt.cell_x[c]) - z // 2, iround(rt.cell_y[c]) - z // 2, z, z, "0xD8B060@0.70", a, b)
                        c += 7
                    break
    # sort the keys
    var keys = hl.keys.copy()
    for i in range(1, len(keys)):
        var j = i
        while j > 0 and keys[j].less(keys[j - 1]):
            keys.swap_elements(j, j - 1)
            j -= 1
    var filters = List[String]()
    for k in keys:
        var c = 0
        while c < len(k.starts):
            var e = String()
            var stop = min(c + 64, len(k.starts))
            for i in range(c, stop):
                if i > c:
                    e += "+"
                e += "between(t," + fixed(k.starts[i], 6) + "," + fixed(k.ends[i], 6) + ")"
            filters.append("drawbox=x=" + String(k.x) + ":y=" + String(k.y) + ":w=" + String(k.w) + ":h=" + String(k.h) + ":color=" + k.colour + ":t=fill:enable='" + e + "'")
            c = stop
    if len(filters) == 0:
        return String("null")
    var s = String()
    for i in range(len(filters)):
        if i > 0:
            s += ","
        s += filters[i]
    return s^


# ---------------------------------------------------------------- 1.9 Gosper rotation

def rotation_expr(rows: List[Row], seq: Sequence, g: Geometry) -> String:
    var N = seq.cycles
    var ec = max(len(seq.entries) // N, 1)
    ec = min(ec, len(seq.entries))
    var cyc_frames = 0
    for i in range(ec):
        cyc_frames += seq.entries[i].bars
    var cycle_secs = Float64(cyc_frames) / Float64(REC_SR)
    var clock = String("t")
    if N > 1 and cycle_secs > 0.0:
        clock = "mod(t," + fixed(cycle_secs, 6) + ")"
    var terms = List[String]()
    for i in range(ec):
        ref e = seq.entries[i]
        ref o = seq.occs[e.occ]
        var start_s = Float64(e.start) / Float64(REC_SR)
        var sub_s = 60.0 / (o.bpm * 2.0)
        for j in range(rows[o.pos].bar.total):
            var ti = g.tick_of(o.pos, j)
            if ti < 0:
                continue
            var mid = (g.ticks[ti].start_t + g.ticks[ti].end_t) / Float32(2.0)
            var alpha = Float64(mid) * TAU64
            var a = start_s + Float64(j) * sub_s
            var b = a + sub_s - 0.0001
            terms.append(fixed(alpha, 6) + "*between(" + clock + "," + fixed(a, 6) + "," + fixed(b, 6) + ")")
    if len(terms) == 0:
        return String("0")
    while len(terms) > 1:
        var nt = List[String]()
        var i = 0
        while i + 1 < len(terms):
            nt.append("(" + terms[i] + "+" + terms[i + 1] + ")")
            i += 2
        if i < len(terms):
            nt.append(terms[i])
        terms = nt^
    return terms[0]


# ---------------------------------------------------------------- 1.9 graphs

def gosper_chain(rho: String, highlights: String) -> String:
    return ("[2:v]format=rgba,colorkey=0x000000:0.02:0.05,rotate='" + rho + "':ow=iw:oh=ih:c=black@0[gosper];"
        + "[3:v]format=rgba,colorkey=0x000000:0.003:0.02[jumps];[1:v][gosper]overlay=format=auto[carpet0];"
        + "[carpet0][jumps]overlay=format=auto[carpet1];[carpet1]" + highlights + "[carpet]")


comptime WAVES = "[0:a]showwaves=s=1280x360:mode=cline:rate=30:colors=0x20140C,pad=1280:720:0:360:color=black,colorkey=0x000000:0.04:0.25,format=rgba,colorchannelmixer=aa=0.16[wv];"


def graph_with_subtitles(G: String, ass_path: String) -> String:
    return G + ";" + WAVES + "[carpet][wv]overlay=format=auto[base];[base]subtitles=" + ass_path + "[v]"


def graph_plain(G: String) -> String:
    return G + ";" + WAVES + "[carpet][wv]overlay=format=auto[v]"
