# Tab completion of the command input (commands.md 12): edit rows, vcf/sym/nam metadata, phrases
# after the last phrase row, and session paths for save/load.

from num import tokens, trim, lower, nbytes, byte_at, substr, parse_int, alpha_prefix_len, join, compact, all_digits, is_ws_cp
from tuning import parse_pitch, pitch_class, bytes_less, Pitch
from timeline import Row, K_PHRASE
from score import display_source
from app_fs import list_dir


struct Completion(Copyable, Movable):
    var input: String
    var message: String
    var set_message: Bool     # False: the message is unchanged

    def __init__(out self, input: String):
        self.input = input
        self.message = String()
        self.set_message = False


# ------------------------------------------------------------ the metadata tables (12.3)

struct Named(Copyable, Movable):
    var name: String
    var aliases: List[String]
    var values: List[String]
    var bounded: Bool
    var lo: Float64
    var hi: Float64
    var unit: String
    var expects: Bool

    def __init__(out self, name: String, var aliases: List[String]):
        self.name = name
        self.aliases = aliases^
        self.values = List[String]()
        self.bounded = False
        self.lo = 0.0
        self.hi = 0.0
        self.unit = String()
        self.expects = False

    def matches(self, key: String) -> Bool:
        var k = lower(key)
        if k == self.name:
            return True
        for a in self.aliases:
            if k == a:
                return True
        return False

    def prefix(self, partial: String) -> Bool:
        if nbytes(partial) == 0:
            return False
        if self.name.startswith(partial):
            return True
        for a in self.aliases:
            if a.startswith(partial):
                return True
        return False


def _p(name: String, var aliases: List[String], lo: Float64, hi: Float64, unit: String) -> Named:
    var n = Named(name, aliases^)
    n.bounded = True
    n.lo = lo
    n.hi = hi
    n.unit = unit
    n.expects = True
    return n^


def _flag(name: String, var aliases: List[String]) -> Named:
    return Named(name, aliases^)


struct Noun(Copyable, Movable):
    var name: String
    var targets: List[Named]
    var params: List[Named]
    var first: String

    def __init__(out self, name: String, first: String):
        self.name = name
        self.targets = List[Named]()
        self.params = List[Named]()
        self.first = first

    def target(self, key: String) -> Int:
        for i in range(len(self.targets)):
            if self.targets[i].matches(key):
                return i
        return -1

    def param(self, key: String) -> Int:
        for i in range(len(self.params)):
            if self.params[i].matches(key):
                return i
        return -1


def _vcf_noun() -> Noun:
    var n = Noun("vcf", "cut")
    n.targets.append(Named("all", ["mix", "master"]))
    n.targets.append(Named("mic", ["input", "live"]))
    n.targets.append(Named("bass", ["sub", "subbass"]))
    n.targets.append(Named("kanun", ["qanun", "melody"]))
    n.targets.append(Named("drums", ["drum", "kick", "kicks"]))
    n.targets.append(Named("sym", ["tanbura", "tambura", "sympathetics"]))
    n.params.append(_p("cut", ["cutoff", "freq", "frequency"], 10.0, 22000.0, "Hz"))
    n.params.append(_p("res", ["q", "reso", "resonance"], 0.0, 0.98, ""))
    n.params.append(_p("drive", ["drv"], 0.1, 12.0, ""))
    var w = Named("wave", ["wav", "shape"])
    w.values = ["sin", "tri", "squ", "saw", "mic"]
    w.expects = True
    n.params.append(w^)
    n.params.append(_flag("off", List[String]()))
    return n^


def _sym_noun() -> Noun:
    var n = Noun("sym", "decay")
    n.targets.append(Named("all", ["mix", "master"]))
    n.targets.append(Named("mic", ["input", "live"]))
    n.targets.append(Named("kanun", ["qanun", "melody"]))
    n.targets.append(Named("bass", ["sub", "subbass"]))
    n.targets.append(Named("drums", ["drum", "kick", "kicks"]))
    n.params.append(_p("decay", List[String](), 0.9, 0.99999, ""))
    n.params.append(_p("drive", ["gain"], 0.0, 512.0, ""))
    n.params.append(_p("amount", ["amt", "level", "send"], 0.0, 512.0, ""))
    var up = _p("up", ["interval", "transpose"], 0.25, 4.0, "ratio")
    up.values = ["unison", "second", "third", "fourth", "fifth", "sixth", "seventh", "octave"]
    n.params.append(up^)
    n.params.append(_p("mic", ["input", "live"], 0.0, 512.0, ""))
    n.params.append(_p("kanun", ["qanun", "melody"], 0.0, 512.0, ""))
    n.params.append(_p("bass", ["sub", "subbass"], 0.0, 512.0, ""))
    n.params.append(_p("drums", ["drum", "kick", "kicks"], 0.0, 512.0, ""))
    n.params.append(_flag("on", List[String]()))
    n.params.append(_flag("off", List[String]()))
    return n^


def _nam_noun() -> Noun:
    var n = Noun("nam", "load")
    var ld = Named("load", List[String]())
    ld.unit = "name/path/url"
    ld.expects = True
    n.params.append(ld^)
    var im = Named("import", ["pull"])
    im.unit = "path/url/name"
    im.expects = True
    n.params.append(im^)
    n.params.append(_flag("ls", ["list"]))
    n.params.append(_p("gain", ["drive"], 0.0, 100.0, ""))
    n.params.append(_flag("off", List[String]()))
    return n^


def _noun_for(head: String, mut found: Bool) -> Noun:
    var h = lower(head)
    found = True
    if h == "vcf" or h == "filter" or h == "filt" or h == "cut" or h == "cutoff" or h == "res" or h == "q" or h == "drive" or h == "drv":
        return _vcf_noun()
    if h == "sym" or h == "sympathetics" or h == "tanbura" or h == "tambura":
        return _sym_noun()
    if h == "nam":
        return _nam_noun()
    found = False
    return _nam_noun()


def _key(t: String) -> String:
    var b = t.as_bytes()
    for i in range(len(b)):
        if b[i] == 61:
            return substr(t, 0, i)
    return t


struct Tok(Copyable, Movable):
    var text: String
    var start: Int

    def __init__(out self, text: String, start: Int):
        self.text = text
        self.start = start


def _toks(s: String, base: Int) -> List[Tok]:
    """Whitespace tokens with their byte offsets (plus base)."""
    var out = List[Tok]()
    var off = 0
    var cur = String()
    var st = -1
    for cp in s.codepoints():
        var c = String(cp)
        if is_ws_cp(cp.to_u32()):
            if st >= 0:
                out.append(Tok(cur, base + st))
                cur = String()
                st = -1
        else:
            if st < 0:
                st = off
            cur += c
        off += c.byte_length()
    if st >= 0:
        out.append(Tok(cur, base + st))
    return out^


def _lead_ws(s: String) -> Int:
    var off = 0
    for cp in s.codepoints():
        if not is_ws_cp(cp.to_u32()):
            return off
        off += String(cp).byte_length()
    return off


def _ends_ws(s: String) -> Bool:
    var last = String()
    for cp in s.codepoints():
        last = String(cp)
    if nbytes(last) == 0:
        return False
    for cp in last.codepoints():
        return is_ws_cp(cp.to_u32())
    return False


def _is_int(s: String) -> Bool:
    var ok = False
    _ = parse_int(s, ok)
    return ok


def _hint(noun: Noun, p: Named) -> String:
    var u = (" " + p.unit) if nbytes(p.unit) > 0 else String()
    if p.bounded:
        return noun.name + " " + p.name + " <" + compact(p.lo) + ".." + compact(p.hi) + u + "|+n|-n|+nt>"
    return noun.name + " " + p.name + " <value" + u + "|+n|-n|+nt>"


def _metadata(input: String, mut out: Completion) -> Bool:
    var lead = _lead_ws(input)
    var w = _toks(substr(input, lead, nbytes(input)), lead)
    if len(w) == 0:
        return False
    var f = lower(substr(w[0].text, 0, alpha_prefix_len(w[0].text)))
    var body_start = lead
    if f == "edit" and lower(w[0].text) == "edit":
        if len(w) < 2 or not _is_int(w[1].text):
            return False
        body_start = w[2].start if len(w) > 2 else nbytes(input)
    elif f == "i":
        if nbytes(w[0].text) > alpha_prefix_len(w[0].text):
            body_start = w[1].start if len(w) > 1 else nbytes(input)
        else:
            if len(w) < 2 or not _is_int(w[1].text):
                return False
            body_start = w[2].start if len(w) > 2 else nbytes(input)
    var body = substr(input, body_start, nbytes(input))
    var bt = _toks(body, 0)
    if len(bt) == 0:
        return False
    var found = False
    var noun = _noun_for(bt[0].text, found)
    if not found:
        return False
    var tk = List[String]()
    for t in bt:
        tk.append(t.text)
    if len(tk) == 1 or _ends_ws(body):
        tk.append(String())
    var current = tk[len(tk) - 1]
    var before = List[String]()
    for i in range(len(tk) - 1):
        before.append(tk[i])
    # (a) value completion
    var skip = len(before) == 2 and noun.target(_key(before[1])) >= 0
    if not skip:
        var pi = noun.param(_key(before[len(before) - 1]))
        if pi >= 0 and noun.params[pi].expects:
            ref p = noun.params[pi]
            if len(p.values) == 0:
                out.message = _hint(noun, p)
                out.set_message = True
                return True
            for v in p.values:
                if v.startswith(current):
                    var parts = List[String]()
                    parts.append(noun.name)
                    for i in range(1, len(before)):
                        parts.append(before[i])
                    parts.append(v)
                    out.input = substr(input, 0, body_start) + join(parts, " ") + " "
                    out.message = String()
                    out.set_message = True
                    return True
    # (b) replacement
    var res = List[String]()
    res.append(noun.name)
    var k = 1
    if len(before) > 1:
        var ti = noun.target(_key(before[1]))
        if ti >= 0:
            res.append(noun.targets[ti].name)
            k = 2
    var trailing = True
    if k == 1 and len(before) == 1:
        var ck = _key(current)
        var ti = noun.target(ck)
        if nbytes(ck) > 0 and ti >= 0:
            res.append(noun.targets[ti].name)
            res.append(noun.first)
        elif nbytes(current) == 0:
            res.append(noun.first)
        else:
            var done = False
            for t in noun.targets:
                if t.prefix(ck):
                    res.append(t.name)
                    res.append(noun.first)
                    done = True
                    break
            if not done:
                for p in noun.params:
                    if p.expects and p.prefix(ck):
                        res.append(p.name)
                        done = True
                        break
            if not done:
                return False
    else:
        var used = List[String]()
        var i = k
        while i < len(before):
            var t = before[i]
            var pi = noun.param(_key(t))
            if pi >= 0:
                var name = noun.params[pi].name
                used.append(name)
                var eq = -1
                var b = t.as_bytes()
                for j in range(len(b)):
                    if b[j] == 61:
                        eq = j
                        break
                if eq >= 0:
                    res.append(name + substr(t, eq, nbytes(t)))
                else:
                    res.append(name)
                    if i + 1 < len(before):
                        var nk = _key(before[i + 1])
                        if noun.param(nk) < 0 and noun.target(nk) < 0:
                            res.append(before[i + 1])
                            i += 1
            else:
                res.append(t)
            i += 1
        var ck = _key(current)
        var cp = noun.param(ck)
        var added = False
        if nbytes(ck) > 0 and cp >= 0:
            res.append(noun.params[cp].name)
            added = True
        else:
            for p in noun.params:
                var isused = False
                for u in used:
                    if u == p.name:
                        isused = True
                if not isused and p.expects and (p.prefix(ck) or nbytes(current) == 0):
                    res.append(p.name)
                    added = True
                    break
        if not added:
            if lower(before[0]) == noun.name:
                return False
            trailing = False
    out.input = substr(input, 0, body_start) + join(res, " ") + (" " if trailing else "")
    out.message = String()
    out.set_message = True
    return True


# ------------------------------------------------------------ 12.2 and 12.4

def _edit_rows(input: String, rows: List[Row], mut out: Completion) -> Bool:
    var t = tokens(trim(input))
    if len(t) != 2 or t[0] != "edit" or not _is_int(t[1]):
        return False
    var ok = False
    var v = parse_int(t[1], ok)
    var id = -1
    if v >= 0:
        id = Int(v)
    else:
        var k = Int(-v) if v > Int64.MIN else Int.MAX
        if k > len(rows):
            out.message = "✗ no phrase id " + t[1]
            out.set_message = True
            return True
        id = rows[len(rows) - k].id
    for r in rows:
        if r.id == id:
            out.input = "edit " + t[1] + " " + display_source(r)
            out.message = String()
            out.set_message = True
            return True
    out.message = "✗ no phrase id " + String(id)
    out.set_message = True
    return True


def _phrase(input: String, rows: List[Row], mut out: Completion) -> Bool:
    var lead = _lead_ws(input)
    var t = tokens(substr(input, lead, nbytes(input)))
    if len(t) != 1:
        return False
    var pok = False
    var p = parse_pitch(t[0], pok)
    if not pok:
        return False
    var last = -1
    for i in range(len(rows)):
        if rows[i].kind == K_PHRASE:
            last = i
    if last < 0:
        return False
    ref r = rows[last]
    var st = tokens(r.src)
    if len(st) == 0:
        return False
    var rok = False
    var root = parse_pitch(st[0], rok)
    if not rok:
        return False
    var delta = (pitch_class(p.letter) + p.acc - pitch_class(root.letter) - root.acc + 36) % 12
    var word = String()
    var j = r.bar.first_jins
    if j == "Bayati" and delta == 10:
        word = String("rast")
    elif (j == "Minor" or j == "Aeolian") and delta == 3:
        word = String("major")
    else:
        return False
    var rh = String()
    for tk in tokens(r.src):
        if all_digits(tk) and nbytes(tk) > 0:
            rh = tk
    if nbytes(rh) == 0:
        return False
    var s = substr(input, 0, lead) + t[0] + " " + word + " " + rh
    if r.repeat > 1:
        s += " r" + String(r.repeat)
    out.input = s
    out.message = String()
    out.set_message = True
    return True


# ------------------------------------------------------------ 12.5

def _is_mq(name: String) -> Bool:
    var b = name.as_bytes()
    var dot = -1
    for i in range(len(b)):
        if b[i] == 46:
            dot = i
    return dot > 0 and substr(name, dot + 1, len(b)) == "mq"


def _walk(dir: String, rel: String, prefix: String, mut out: List[String], mut names: List[String]):
    var es: List[DirEntry]
    try:
        es = list_dir(dir)
    except:
        return
    for e in es:
        if not e.is_dir and _is_mq(e.name) and e.name.startswith(prefix):
            out.append(rel + e.name)
            names.append(e.name)
    for e in es:
        if e.is_dir and not e.name.startswith(".") and e.name != "target":
            _walk(dir + "/" + e.name, rel + e.name + "/", prefix, out, names)


from app_fs import DirEntry


def _sort_unique(var xs: List[String]) -> List[String]:
    for i in range(1, len(xs)):
        var k = i
        while k > 0 and bytes_less(xs[k], xs[k - 1]):
            xs.swap_elements(k, k - 1)
            k -= 1
    var out = List[String]()
    for x in xs:
        if len(out) == 0 or out[len(out) - 1] != x:
            out.append(x)
    return out^


def _common(xs: List[String]) -> String:
    var p = xs[0]
    for x in xs:
        var n = 0
        var a = p.as_bytes()
        var b = x.as_bytes()
        while n < len(a) and n < len(b) and a[n] == b[n]:
            n += 1
        p = substr(p, 0, n)
    return p^


def _paths(input: String, mut out: Completion) -> Bool:
    var lead = _lead_ws(input)
    var rest = substr(input, lead, nbytes(input))
    var word = String()
    if rest.startswith("save"):
        word = String("save")
    elif rest.startswith("load"):
        word = String("load")
    else:
        return False
    var after = substr(rest, 4, nbytes(rest))
    if nbytes(after) > 0 and _lead_ws(after) == 0:
        return False
    var pw = _lead_ws(after)
    var partial = substr(after, pw, nbytes(after))
    var cands = List[String]()
    var names = List[String]()
    var slash = -1
    var pb = partial.as_bytes()
    for i in range(len(pb)):
        if pb[i] == 47:
            slash = i
    var recursive = word == "load" and slash < 0
    if recursive:
        _walk(".", "", partial, cands, names)
    else:
        var dir = String(".")
        var pre = partial
        if slash >= 0:
            dir = substr(partial, 0, slash) if slash > 0 else String("/")
            pre = substr(partial, slash + 1, nbytes(partial))
        var bare = dir == "." or partial.startswith("./") and slash == 1
        if nbytes(pre) > 0:
            try:
                for e in list_dir(dir):
                    if not e.is_dir and _is_mq(e.name) and e.name.startswith(pre):
                        if bare:
                            cands.append(e.name)
                        else:
                            cands.append(substr(partial, 0, slash) + "/" + e.name)
            except:
                pass
        elif slash < 0:
            try:
                for e in list_dir(dir):
                    if not e.is_dir and _is_mq(e.name):
                        cands.append(e.name)
            except:
                pass
    cands = _sort_unique(cands^)
    var head = substr(input, 0, lead + 4) + (substr(after, 0, pw) if pw > 0 else String(" "))
    if len(cands) == 0:
        out.message = String("✗ no .mq matches")
        out.set_message = True
        return True
    if len(cands) == 1:
        out.input = head + cands[0]
        out.message = String()
        out.set_message = True
        return True
    var cp = _common(_sort_unique(names^)) if recursive else _common(cands)
    if nbytes(cp) > nbytes(partial) and not recursive:
        out.input = head + cp
    elif recursive and nbytes(cp) > nbytes(partial):
        out.input = head + cp
    out.message = word + ": " + join(cands, "  ")
    out.set_message = True
    return True


def complete(input: String, rows: List[Row]) -> Completion:
    """commands.md 12.1: the first step that applies decides."""
    var out = Completion(input)
    if _edit_rows(input, rows, out):
        return out^
    if _metadata(input, out):
        return out^
    if _phrase(input, rows, out):
        return out^
    if _paths(input, out):
        return out^
    return out^
