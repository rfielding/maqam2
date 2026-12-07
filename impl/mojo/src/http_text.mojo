# Text helpers shared by the HTTP services: nam.md 3.2 (query_encode, percent_decode,
# entity_decode, strip_tags), services.md 3.9 clean(), URL pieces, lossy UTF-8.

from num import tokens, trim, nbytes, byte_at, substr, lower


def bytes_of(s: String) -> List[UInt8]:
    var b = List[UInt8](capacity=nbytes(s))
    for c in s.as_bytes():
        b.append(c)
    return b^


def utf8_lossy(b: List[UInt8]) -> String:
    """UTF-8 decoding with every invalid sequence replaced by U+FFFD (one per maximal invalid
    prefix, as the WHATWG decoder does)."""
    var out = List[UInt8](capacity=len(b))
    var i = 0
    var n = len(b)
    while i < n:
        var c = Int(b[i])
        if c < 0x80:
            out.append(b[i])
            i += 1
            continue
        var need = 0
        var lo = 0x80
        var hi = 0xBF
        if c >= 0xC2 and c <= 0xDF:
            need = 1
        elif c >= 0xE0 and c <= 0xEF:
            need = 2
            if c == 0xE0:
                lo = 0xA0
            elif c == 0xED:
                hi = 0x9F
        elif c >= 0xF0 and c <= 0xF4:
            need = 3
            if c == 0xF0:
                lo = 0x90
            elif c == 0xF4:
                hi = 0x8F
        if need == 0:
            for x in "�".as_bytes():
                out.append(x)
            i += 1
            continue
        var j = 1
        var good = True
        while j <= need:
            if i + j >= n:
                good = False
                break
            var d = Int(b[i + j])
            var l2 = lo if j == 1 else 0x80
            var h2 = hi if j == 1 else 0xBF
            if d < l2 or d > h2:
                good = False
                break
            j += 1
        if good:
            for k in range(need + 1):
                out.append(b[i + k])
            i += need + 1
        else:
            for x in "�".as_bytes():
                out.append(x)
            i += j
    return String(unsafe_from_utf8=Span(out))


def query_encode(s: String) -> String:
    """ASCII letters, digits and -_.~ unchanged; space → +; every other byte → %XX (upper hex)."""
    var hx = "0123456789ABCDEF".as_bytes()
    var out = List[UInt8]()
    for b in s.as_bytes():
        var c = Int(b)
        if (c >= 65 and c <= 90) or (c >= 97 and c <= 122) or (c >= 48 and c <= 57) or c == 45 or c == 95 or c == 46 or c == 126:
            out.append(b)
        elif c == 32:
            out.append(43)
        else:
            out.append(37)
            out.append(hx[c >> 4])
            out.append(hx[c & 15])
    return String(unsafe_from_utf8=Span(out))


def _hexv(c: UInt8) -> Int:
    var x = Int(c)
    if x >= 48 and x <= 57:
        return x - 48
    if x >= 65 and x <= 70:
        return x - 55
    if x >= 97 and x <= 102:
        return x - 87
    return -1


def percent_decode(s: String) -> String:
    """%XX → byte, + → space, other bytes unchanged; then lossy UTF-8. Never fails."""
    var b = s.as_bytes()
    var n = len(b)
    var out = List[UInt8](capacity=n)
    var i = 0
    while i < n:
        var c = b[i]
        if c == 37 and i + 2 < n + 0 and i + 2 <= n - 1 and _hexv(b[i + 1]) >= 0 and _hexv(b[i + 2]) >= 0:
            out.append(UInt8(_hexv(b[i + 1]) * 16 + _hexv(b[i + 2])))
            i += 3
        elif c == 43:
            out.append(32)
            i += 1
        else:
            out.append(c)
            i += 1
    return utf8_lossy(out)


def replace_all(s: String, a: String, b: String) -> String:
    return s.replace(a, b)


def entity_decode(s: String) -> String:
    var r = s.replace("&amp;", "&")
    r = r.replace("&quot;", '"')
    r = r.replace("&#39;", "'")
    r = r.replace("&lt;", "<")
    r = r.replace("&gt;", ">")
    return r^


def collapse_lines(s: String) -> String:
    """services.md 3.9 clean(): lines (LF, a CR before it removed), whitespace runs collapsed
    to one space and trimmed, empty lines dropped, joined with LF."""
    var out = List[String]()
    for piece in s.split("\n"):
        var line = String(piece)
        var t = tokens(line)
        if len(t) == 0:
            continue
        var j = String()
        for i in range(len(t)):
            if i > 0:
                j += " "
            j += t[i]
        out.append(j^)
    var r = String()
    for i in range(len(out)):
        if i > 0:
            r += "\n"
        r += out[i]
    return r^


def clean(s: String) -> String:
    return collapse_lines(s)


def strip_tags(s: String) -> String:
    """Drop `<` through the next `>` (a `<` with no later `>` drops the rest), entity_decode,
    collapse whitespace per line, drop empty lines."""
    var b = s.as_bytes()
    var out = List[UInt8]()
    var i = 0
    var n = len(b)
    while i < n:
        if b[i] == 60:
            var j = i + 1
            while j < n and b[j] != 62:
                j += 1
            if j >= n:
                break
            i = j + 1
        else:
            out.append(b[i])
            i += 1
    return collapse_lines(entity_decode(utf8_lossy(out)))


def find_from(s: String, needle: String, start: Int) -> Int:
    """Byte offset of needle in s at or after start, or -1."""
    var hb = s.as_bytes()
    var nb = needle.as_bytes()
    var n = len(hb)
    var m = len(nb)
    if m == 0:
        return start if start <= n else -1
    var i = start
    while i + m <= n:
        var ok = True
        for k in range(m):
            if hb[i + k] != nb[k]:
                ok = False
                break
        if ok:
            return i
        i += 1
    return -1


def starts_with(s: String, p: String) -> Bool:
    return s.startswith(p)


def cut_chars(s: String, n: Int) -> String:
    """The first n Unicode scalar values."""
    var out = String()
    var k = 0
    for cp in s.codepoints():
        if k >= n:
            break
        out += String(cp)
        k += 1
    return out^


def url_without_query(u: String) -> String:
    """A URL without its query and fragment (nam.md 2.4: signed URLs never shown)."""
    var e = nbytes(u)
    var q = find_from(u, "?", 0)
    var h = find_from(u, "#", 0)
    if q >= 0 and q < e:
        e = q
    if h >= 0 and h < e:
        e = h
    return substr(u, 0, e)


def url_scheme_host(u: String) -> String:
    """`scheme://host[:port]` of an absolute URL, or empty."""
    var p = find_from(u, "://", 0)
    if p < 0:
        return String()
    var s = p + 3
    var e = s
    var b = u.as_bytes()
    while e < len(b) and b[e] != 47 and b[e] != 63 and b[e] != 35:
        e += 1
    return substr(u, 0, e)


def url_host(u: String) -> String:
    """The host of an absolute URL, lower-cased, without userinfo and port."""
    var sh = url_scheme_host(u)
    var p = find_from(sh, "://", 0)
    if p < 0:
        return String()
    var h = substr(sh, p + 3, nbytes(sh))
    var at = -1
    var hb = h.as_bytes()
    for i in range(len(hb)):
        if hb[i] == 64:
            at = i
    if at >= 0:
        h = substr(h, at + 1, nbytes(h))
    var c = find_from(h, ":", 0)
    if c >= 0:
        h = substr(h, 0, c)
    return lower(h)


def resolve_location(base: String, loc: String) -> String:
    """A redirect target: absolute as is; `//x` → base scheme + x; `/p` → base origin + p."""
    if loc.startswith("https://") or loc.startswith("http://"):
        return loc
    if loc.startswith("//"):
        var p = find_from(base, "://", 0)
        return substr(base, 0, p + 1) + loc
    if loc.startswith("/"):
        return url_scheme_host(base) + loc
    # relative path: replace the last segment
    var sh = url_scheme_host(base)
    var path = substr(base, nbytes(sh), nbytes(url_without_query(base)))
    var last = -1
    var pb = path.as_bytes()
    for i in range(len(pb)):
        if pb[i] == 47:
            last = i
    if last < 0:
        return sh + "/" + loc
    return sh + substr(path, 0, last + 1) + loc
