# Tuning, ajnas, phrases and rhythm (tuning.md): pitch names (2.1), the D-based oud lattice (2.2),
# frequencies (2.3), snapping (2.4), tuneto (2.5), the jins registry and lookup (3.1-3.3), phrase
# parsing (4), scales (5), waypoints, degrees and events (6), melody evolution (7).

from std.math import log2, floor, isinf
from num import (
    round_half_away, lower, tokens, trim, trim_end, nbytes, byte_at, substr, is_digit, is_alpha,
    all_digits, parse_uint, find_byte, is_ws_cp, join,
)
from rng import Rng

comptime STARTUP_BASE: Float64 = 293.6648
comptime MAX_SPECS = 8
comptime MAX_GROUPS = 64
comptime MAX_REPEAT = 20
comptime MAX_RATIOS = 64
comptime MAX_JINS = 256
comptime UNKNOWN_MAQAM_TAIL = "  (nah bay hij rast kurd saba ajam major minor modes)"


# ---------------------------------------------------------------- pitches (2.1)

struct Pitch(Copyable, Movable):
    var letter: UInt8   # ASCII lower-case letter
    var acc: Int        # -1, 0, +1
    var octave: Int

    def __init__(out self, letter: UInt8, acc: Int, octave: Int):
        self.letter = letter
        self.acc = acc
        self.octave = octave

    def token(self) -> String:
        """The canonical spelling (source token)."""
        var s = String(chr(Int(self.letter)))
        if self.acc == 1:
            s += "+"
        elif self.acc == -1:
            s += "-"
        if self.octave != 4:
            s += String(self.octave)
        return s^


def parse_pitch(tok: String, mut ok: Bool) -> Pitch:
    ok = False
    var t = lower(tok)
    var b = t.as_bytes()
    var n = len(b)
    if n == 0:
        return Pitch(100, 0, 4)
    var c = b[0]
    if not (c == 99 or c == 100 or c == 101 or c == 102 or c == 103 or c == 97 or c == 98):
        return Pitch(100, 0, 4)
    var i = 1
    var acc = 0
    if i < n and (b[i] == 43 or b[i] == 35):
        acc = 1
        i += 1
    elif i < n and b[i] == 45:
        acc = -1
        i += 1
    var octave = 4
    if i < n:
        if is_digit(b[i]):
            octave = Int(b[i] - 48)
        else:
            return Pitch(100, 0, 4)
    ok = True
    return Pitch(c, acc, octave)


# ---------------------------------------------------------------- the lattice (2.2)

def lattice_p() -> List[Int]:
    return [1, 256, 256, 12, 9, 32, 81, 81, 4, 1024, 1024, 3, 128, 128, 27, 27, 16, 1]


def lattice_q() -> List[Int]:
    return [1, 243, 243, 11, 8, 27, 64, 64, 3, 729, 729, 2, 81, 81, 16, 16, 9, 1]


def lattice_names() -> List[String]:
    return ["d", "d+", "e-", "e~", "e", "f", "f+", "g-", "g", "g+", "a-", "a", "a+", "b-", "b", "c-", "c", "c+"]


def pitch_ratio(letter: UInt8, acc: Int) -> Float64:
    var names = lattice_names()
    var ps = lattice_p()
    var qs = lattice_q()
    var want = String(chr(Int(letter)))
    if acc == 1:
        want += "+"
    elif acc == -1:
        want += "-"
    var bare = String(chr(Int(letter)))
    var bare_i = -1
    for i in range(len(names)):
        if names[i] == want:
            return Float64(ps[i]) / Float64(qs[i])
        if names[i] == bare and bare_i < 0:
            bare_i = i
    return Float64(ps[bare_i]) / Float64(qs[bare_i])


def pow2i(k: Int) -> Float64:
    var r: Float64 = 1.0
    if k >= 0:
        for _ in range(k):
            r *= 2.0
    else:
        for _ in range(-k):
            r /= 2.0
    return r


def pitch_hz(base: Float64, p: Pitch) -> Float64:
    """2.3: (B * ratio) * 2^(octave - 4)."""
    return (base * pitch_ratio(p.letter, p.acc)) * pow2i(p.octave - 4)


def snap_lattice(base: Float64, f_in: Float64) -> Float64:
    """2.4: fold into [B, 2B) and take the nearest lattice row (first strictly smallest)."""
    if not (f_in > 0.0) or isinf(f_in):
        return base
    var f = f_in
    while f < base:
        f = f * 2.0
    while f >= 2.0 * base:
        f = f / 2.0
    var r = f / base
    var ps = lattice_p()
    var qs = lattice_q()
    var best = -1
    var bestd: Float64 = 0.0
    for i in range(len(ps)):
        var rr = Float64(ps[i]) / Float64(qs[i])
        var d = abs(log2(rr / r))
        if best < 0 or d < bestd:
            best = i
            bestd = d
    return base * (Float64(ps[best]) / Float64(qs[best]))


def pitch_class(letter: UInt8) -> Int:
    if letter == 99:
        return 0
    if letter == 100:
        return 2
    if letter == 101:
        return 4
    if letter == 102:
        return 5
    if letter == 103:
        return 7
    if letter == 97:
        return 9
    return 11


def tuneto_base(p: Pitch) -> Float64:
    """2.5: B = std(p) / (ratio * 2^(octave - 4))."""
    from std.math import exp2
    var midi = (p.octave + 1) * 12 + pitch_class(p.letter) + p.acc
    var std = 440.0 * exp2(Float64(midi - 69) / 12.0)
    return std / (pitch_ratio(p.letter, p.acc) * pow2i(p.octave - 4))


# ---------------------------------------------------------------- the registry (3)

struct Jins(Copyable, Movable):
    var name: String
    var p: List[UInt32]
    var q: List[UInt32]

    def __init__(out self, name: String):
        self.name = name
        self.p = List[UInt32]()
        self.q = List[UInt32]()

    def ratio(self, i: Int) -> Float64:
        return Float64(self.p[i]) / Float64(self.q[i])

    def ratio_text(self) -> String:
        var parts = List[String]()
        for i in range(len(self.p)):
            parts.append(String(self.p[i]) + "/" + String(self.q[i]))
        return join(parts, " ")

    def same_ratios(self, o: Jins) -> Bool:
        if len(self.p) != len(o.p):
            return False
        for i in range(len(self.p)):
            if self.p[i] != o.p[i] or self.q[i] != o.q[i]:
                return False
        return True


def _mk(name: String, text: String) -> Jins:
    var j = Jins(name)
    for t in tokens(text):
        var s = String(t)
        var k = find_byte(s, 47)
        var ok = False
        j.p.append(UInt32(parse_uint(substr(s, 0, k), ok)))
        j.q.append(UInt32(parse_uint(substr(s, k + 1, nbytes(s)), ok)))
    return j^


def builtin_ajnas() -> List[Jins]:
    var r = List[Jins]()
    r.append(_mk("Ajam", "1/1 9/8 5/4 4/3 3/2"))
    r.append(_mk("Aeolian", "1/1 9/8 32/27 4/3 3/2 128/81 16/9"))
    r.append(_mk("Bayati", "1/1 12/11 32/27 4/3 3/2"))
    r.append(_mk("Diminished", "1/1 9/8 6/5 4/3 64/45 8/5 5/3 15/8"))
    r.append(_mk("Dorian", "1/1 9/8 32/27 4/3 3/2 27/16 16/9"))
    r.append(_mk("Hijaz", "1/1 256/243 81/64 4/3 3/2"))
    r.append(_mk("Ionian", "1/1 9/8 81/64 4/3 3/2 27/16 243/128"))
    r.append(_mk("Jiharkah", "1/1 9/8 5/4 4/3 3/2"))
    r.append(_mk("Kurd", "1/1 256/243 32/27 4/3 3/2"))
    r.append(_mk("Locrian", "1/1 256/243 32/27 4/3 1024/729 128/81 16/9"))
    r.append(_mk("Lydian", "1/1 9/8 81/64 729/512 3/2 27/16 243/128"))
    r.append(_mk("Major", "1/1 9/8 5/4 4/3 3/2 5/3 15/8"))
    r.append(_mk("Minor", "1/1 9/8 32/27 4/3 3/2 27/16 16/9"))
    r.append(_mk("Mixolydian", "1/1 9/8 81/64 4/3 3/2 27/16 16/9"))
    r.append(_mk("Nahawand", "1/1 9/8 32/27 4/3 3/2"))
    r.append(_mk("Nikriz", "1/1 256/243 81/64 4/3 3/2"))
    r.append(_mk("Phrygian", "1/1 256/243 32/27 4/3 3/2 128/81 16/9"))
    r.append(_mk("Rast", "1/1 9/8 27/22 4/3 3/2"))
    r.append(_mk("Saba", "1/1 13/12 32/27 5/4"))
    r.append(_mk("Suznak", "1/1 9/8 27/22 4/3 3/2"))
    r.append(_mk("Zaba", "1/1 12/11 32/27 11/8"))
    r.append(_mk("Zamzam", "1/1 16/15 32/27 6/5"))
    return r^


def bytes_less(a: String, b: String) -> Bool:
    """Byte order."""
    var x = a.as_bytes()
    var y = b.as_bytes()
    var n = min(len(x), len(y))
    for i in range(n):
        if x[i] != y[i]:
            return x[i] < y[i]
    return len(x) < len(y)


struct Registry(Copyable, Movable):
    var entries: List[Jins]

    def __init__(out self):
        self.entries = builtin_ajnas()

    def reset(mut self):
        self.entries = builtin_ajnas()

    def find_exact(self, name: String) -> Int:
        for i in range(len(self.entries)):
            if self.entries[i].name == name:
                return i
        return -1

    def lookup(self, s: String) -> Int:
        """3.2: exact, then case-insensitive equal (byte-smallest), then shortest prefix."""
        if nbytes(s) < 2:
            return -1
        var e = self.find_exact(s)
        if e >= 0:
            return e
        var ls = lower(s)
        var best = -1
        for i in range(len(self.entries)):
            if lower(self.entries[i].name) == ls:
                if best < 0 or bytes_less(self.entries[i].name, self.entries[best].name):
                    best = i
        if best >= 0:
            return best
        for i in range(len(self.entries)):
            var ln = lower(self.entries[i].name)
            if nbytes(ln) >= nbytes(ls) and substr(ln, 0, nbytes(ls)) == ls:
                if best < 0:
                    best = i
                else:
                    var a = nbytes(self.entries[i].name)
                    var b = nbytes(self.entries[best].name)
                    if a < b or (a == b and bytes_less(self.entries[i].name, self.entries[best].name)):
                        best = i
        return best

    def create(mut self, j: Jins) -> String:
        """3.3 execution checks 6-8; returns "" on success or the rejection text."""
        var has_unison = False
        for i in range(len(j.p)):
            if j.p[i] == j.q[i]:
                has_unison = True
        if not has_unison:
            return String("scale must include 1/1")
        for i in range(1, len(j.p)):
            if not (j.ratio(i) > j.ratio(i - 1)):
                return String("scale ratios must be strictly ascending")
        var e = self.find_exact(j.name)
        if e >= 0:
            self.entries[e] = j.copy()
            return String()
        if len(self.entries) >= MAX_JINS:
            return String("too many jins (256); delete one first")
        self.entries.append(j.copy())
        return String()

    def delete(mut self, name: String) -> Bool:
        var e = self.find_exact(name)
        if e < 0:
            return False
        _ = self.entries.pop(e)
        return True

    def customs_sorted(self) -> List[Int]:
        """Entries differing from the built-in of the same name, or without one, in byte order."""
        var b = builtin_ajnas()
        var idx = List[Int]()
        for i in range(len(self.entries)):
            var custom = True
            for k in range(len(b)):
                if b[k].name == self.entries[i].name and b[k].same_ratios(self.entries[i]):
                    custom = False
            if custom:
                idx.append(i)
        # insertion sort by name bytes
        for i in range(1, len(idx)):
            var k = i
            while k > 0 and bytes_less(self.entries[idx[k]].name, self.entries[idx[k - 1]].name):
                var t = idx[k]
                idx[k] = idx[k - 1]
                idx[k - 1] = t
                k -= 1
        return idx^


def parse_ratio_token(tok: String, mut ok: Bool, mut p: UInt32, mut q: UInt32):
    """3.3 (3): p/q or p, each an optional + and digits, 1..4294967295."""
    ok = False
    var k = find_byte(tok, 47)
    var ps = tok
    var qs = String("1")
    if k >= 0:
        ps = substr(tok, 0, k)
        qs = substr(tok, k + 1, nbytes(tok))
    var o1 = False
    var o2 = False
    var a = parse_uint(ps, o1)
    var b = parse_uint(qs, o2)
    if not o1 or not o2:
        return
    if a == 0 or b == 0 or a > 4294967295 or b > 4294967295:
        return
    p = UInt32(a)
    q = UInt32(b)
    ok = True


def valid_jins_name(n: String) -> Bool:
    var b = n.as_bytes()
    if len(b) < 2 or len(b) > 32:
        return False
    if not is_alpha(b[0]):
        return False
    for c in b:
        if not (is_alpha(c) or is_digit(c) or c == 45 or c == 95):
            return False
    return True


def parse_create(line: String, mut err: String) -> Jins:
    """3.3 parse checks 1-5 of `create <Name> <ratio>...`."""
    var t = tokens(line)
    if len(t) < 2:
        err = String("usage: create <Name> <ratios…>")
        return Jins("")
    var name = t[1]
    if not valid_jins_name(name):
        err = "jins name '" + name + "' must be 2 to 32 letters, digits, - or _, starting with a letter"
        return Jins("")
    var j = Jins(name)
    for i in range(2, len(t)):
        var ok = False
        var p: UInt32 = 0
        var q: UInt32 = 0
        parse_ratio_token(t[i], ok, p, q)
        if not ok:
            err = "bad ratio '" + t[i] + "'"
            return Jins("")
        j.p.append(p)
        j.q.append(q)
    if len(j.p) == 0:
        err = String("need at least one ratio")
        return Jins("")
    if len(j.p) > MAX_RATIOS:
        err = String("a jins has at most 64 ratios")
        return Jins("")
    err = String()
    return j^


# ---------------------------------------------------------------- phrase parsing (4)

struct Spec(Copyable, Movable):
    var root: Pitch
    var jins: Jins          # copy of the registry entry at build time (canonical name)
    var rhythm: List[Int]   # empty when the spec has none
    var text: String

    def __init__(out self, var root: Pitch, var jins: Jins, var rhythm: List[Int], text: String):
        self.root = root^
        self.jins = jins^
        self.rhythm = rhythm^
        self.text = text


struct ParsedPhrase(Copyable, Movable):
    var source: String
    var repeat: Int
    var specs: List[Spec]

    def __init__(out self):
        self.source = String()
        self.repeat = 1
        self.specs = List[Spec]()


def last_token_start(s: String) -> Int:
    """Byte offset of the last white-space-separated token of s (s non-empty, trimmed)."""
    var off = 0
    var start = 0
    var in_tok = False
    for cp in s.codepoints():
        var w = is_ws_cp(cp.to_u32())
        if not w and not in_tok:
            start = off
            in_tok = True
        elif w:
            in_tok = False
        off += String(cp).byte_length()
    return start


def parse_phrase(line_in: String, reg: Registry, mut err: String) -> ParsedPhrase:
    """4.1-4.3: repeat suffix, specs, rhythms (not yet resolved)."""
    var out = ParsedPhrase()
    var line = trim(line_in)
    out.source = line
    var body = line
    var t = tokens(line)
    if len(t) > 0:
        var w = lower(t[len(t) - 1])
        var na = 0
        for c in w.as_bytes():
            if is_alpha(c):
                na += 1
            else:
                break
        var a = substr(w, 0, na)
        var d = substr(w, na, nbytes(w))
        var is_rep = False
        var n: UInt64 = 0
        if all_digits(d):
            var ok = False
            n = parse_uint(d, ok)
            if ok and a == "r":
                is_rep = True
            elif ok and nbytes(a) == 0 and n <= 20:
                is_rep = True
        if is_rep:
            if n > 20:
                err = "repeat " + String(n) + " is too many; a phrase repeats at most r20 (use a jump for longer loops)"
                return out^
            out.repeat = 1 if n == 0 else Int(n)
            body = trim_end(substr(line, 0, last_token_start(line)))
            if nbytes(body) == 0:
                err = String("empty phrase")
                return out^
    var pieces = body.split(",")
    if len(pieces) > MAX_SPECS:
        err = String("a phrase stacks at most 8 ajnas")
        return out^
    for pc in pieces:
        var st = tokens(String(pc))
        if len(st) == 0:
            err = String("missing pitch")
            return out^
        var ok = False
        var p = parse_pitch(st[0], ok)
        if not ok:
            err = "unknown pitch '" + st[0] + "'"
            return out^
        if len(st) < 2:
            err = String("missing maqam")
            return out^
        var ji = reg.lookup(st[1])
        if ji < 0:
            err = "unknown maqam '" + st[1] + "'" + UNKNOWN_MAQAM_TAIL
            return out^
        var rh = List[Int]()
        if len(st) >= 3:
            for c in st[2].as_bytes():
                if c >= 49 and c <= 57:
                    rh.append(Int(c - 48))
            if len(rh) == 0:
                err = "rhythm '" + st[2] + "' must be non-zero digits"
                return out^
            if len(rh) > MAX_GROUPS:
                err = "rhythm '" + st[2] + "' has more than 64 groups"
                return out^
        out.specs.append(Spec(p.copy(), reg.entries[ji].copy(), rh^, trim(String(pc))))
    err = String()
    return out^


# ---------------------------------------------------------------- bars (5, 6, 7)

def zigzag(n_groups: Int, peak_in: Int, mut w: List[Int]):
    """6.2 / synthesis.md 4: waypoints into w (resized to n_groups + 1)."""
    var peak = min(peak_in, 4)
    w.clear()
    if n_groups == 0:
        w.append(0)
        return
    for _ in range(n_groups + 1):
        w.append(0)
    for i in range(1, n_groups):
        if i % 2 == 1:
            w[i] = peak
        else:
            w[i] = max(peak // 2, 1)
    if n_groups == 1:
        w[1] = peak
    w[n_groups] = 0


def zigzag_inplace(n_groups: Int, peak_in: Int, mut w: List[Int]):
    """The same without changing the list's length (evolution never allocates)."""
    var peak = min(peak_in, 4)
    if n_groups == 0:
        w[0] = 0
        return
    for i in range(1, n_groups):
        if i % 2 == 1:
            w[i] = peak
        else:
            w[i] = max(peak // 2, 1)
    w[0] = 0
    w[n_groups] = 0


struct Bar(Copyable, Movable):
    var groups: List[Int]
    var scale: List[Float64]
    var owners: List[Int]
    var waypoints: List[Int]
    var degrees: List[Int]
    var ev_freq: List[Float64]
    var ev_kick: List[Bool]
    var root_hz: Float64
    var total: Int
    var ratio_texts: List[String]
    var first_jins: String

    def __init__(out self):
        self.groups = List[Int]()
        self.scale = List[Float64]()
        self.owners = List[Int]()
        self.waypoints = List[Int]()
        self.degrees = List[Int]()
        self.ev_freq = List[Float64]()
        self.ev_kick = List[Bool]()
        self.root_hz = 0.0
        self.total = 0
        self.ratio_texts = List[String]()
        self.first_jins = String()

    def expand(mut self):
        """6.3, 6.4: degrees and events from the waypoints (lengths never change after build)."""
        var n = len(self.scale)
        var t = 0
        for gi in range(len(self.groups)):
            var g = self.groups[gi]
            var frm = self.waypoints[gi] if gi < len(self.waypoints) else 0
            var to = self.waypoints[gi + 1] if gi + 1 < len(self.waypoints) else frm
            for s in range(g):
                var deg = frm
                if s > 0:
                    var v = round_half_away(Float64(frm) + (Float64(s) / Float64(g)) * Float64(to - frm))
                    deg = min(Int(v), 7)
                self.degrees[t] = deg
                self.ev_freq[t] = self.scale[min(deg, n - 1)]
                self.ev_kick[t] = s == 0 and g >= 2
                t += 1

    def evolve(mut self, mut e: Rng):
        """7.2 / synthesis.md 4 with draws from E exactly where written."""
        var m = len(self.waypoints)
        var n = len(self.scale)
        if m < 2 or n == 0:
            return
        var mid = max(n // 2, 1)
        var r = e.rand_unit()
        if r < Float32(0.08):
            var pk = e.rand_range(UInt64(max(mid - 1, 0)), UInt64(min(mid + 2, n - 1)))
            zigzag_inplace(len(self.groups), Int(pk), self.waypoints)
        elif r < Float32(0.20):
            for i in range(1, m - 1):
                if self.waypoints[i] > 0:
                    self.waypoints[i] = min(self.waypoints[i] + 1, n - 1)
        else:
            for i in range(1, m - 1):
                if self.waypoints[i] > 0:
                    if e.rand_bool(Float32(0.15)):
                        var shift = 1 if e.rand_bool(Float32(0.5)) else -1
                        self.waypoints[i] = max(1, min(self.waypoints[i] + shift, n - 1))
        self.waypoints[0] = 0
        self.waypoints[m - 1] = 0
        if m >= 3:
            if e.rand_bool(Float32(0.5)):
                self.waypoints[m - 2] = mid
        self.expand()


def build_bar(base: Float64, specs: List[Spec], rhythm: List[Int], peak_degree: Int) -> Bar:
    """5 and 6: the scale of the specs, then the walk of `rhythm` at peak degree P."""
    var bar = Bar()
    var k = len(specs)
    var roots = List[Float64]()
    for i in range(k):
        roots.append(snap_lattice(base, pitch_hz(base, specs[i].root)))
    var U = 2.0 * roots[0]
    var T = (50.0 / 1200.0) if k > 1 else (23.0 / 1200.0)
    var kept = List[Float64]()
    var owner = List[Int]()
    for i in range(k):
        var j = specs[i].jins.copy()
        for r in range(len(j.p)):
            var f = (roots[i] * Float64(j.p[r])) / Float64(j.q[r])
            if f > U * 1.001:
                continue
            if i < k - 1 and abs(log2(f / roots[i + 1])) < 70.0 / 1200.0:
                continue
            var keep = True
            for g in kept:
                if not (abs(log2(f / g)) > T):
                    keep = False
                    break
            if keep:
                kept.append(f)
                owner.append(i)
    # stable insertion sort
    for i in range(1, len(kept)):
        var a = i
        while a > 0 and kept[a] < kept[a - 1]:
            var tf = kept[a]
            kept[a] = kept[a - 1]
            kept[a - 1] = tf
            var to = owner[a]
            owner[a] = owner[a - 1]
            owner[a - 1] = to
            a -= 1
    var rot = 0
    for i in range(len(kept)):
        if abs(log2(kept[i] / roots[0])) < 1.0 / 1200.0:
            rot = i
            break
    var n = len(kept)
    for i in range(n):
        bar.scale.append(kept[(i + rot) % n])
        bar.owners.append(owner[(i + rot) % n])
    for i in range(k):
        bar.ratio_texts.append(specs[i].jins.ratio_text())
    bar.first_jins = specs[0].jins.name
    bar.root_hz = roots[0]
    for g in rhythm:
        bar.groups.append(g)
    var total = 0
    for g in rhythm:
        total += g
    bar.total = total
    var lo = min(2, n - 1)
    var p = (peak_degree * n) // 8
    if p < lo:
        p = lo
    if p > n - 1:
        p = n - 1
    zigzag(len(rhythm), p, bar.waypoints)
    for _ in range(total):
        bar.degrees.append(0)
        bar.ev_freq.append(0.0)
        bar.ev_kick.append(False)
    bar.expand()
    return bar^


def resolve_rhythms(mut specs: List[Spec], remembered: List[Int]) -> List[Int]:
    """4.4: right to left; returns the last spec's resolved rhythm (it shapes the bar)."""
    var carry = remembered.copy()
    var i = len(specs) - 1
    while i >= 0:
        if len(specs[i].rhythm) == 0:
            specs[i].rhythm = carry.copy()
        else:
            carry = specs[i].rhythm.copy()
        i -= 1
    return specs[len(specs) - 1].rhythm.copy()
