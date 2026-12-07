# A small strict JSON (RFC 8259) reader for .nam files (spec/behavior/nam.md 6.2, 6.11).
#
# The document is stored flat, in pre-order: node i has a kind and a value. A number's value is
# its binary64; a string's value is its index into `strs`; an array's or object's value is the
# index one past its last descendant, so its first child is i + 1 and the child after c is
# `next(c)`. An object's children alternate key (a string node) and value. Nine bytes per node.
#
# Rules from nam.md 6.2: a leading byte order mark is invalid; a repeated key's last occurrence
# wins (`get` scans every pair); arrays and objects nesting to level 128 (the top-level value is
# level 1) fail with "nesting too deep", so recursion never goes deeper than 127. Strings must be
# valid UTF-8 without control characters; a lone surrogate escape is invalid. Numbers follow the
# RFC grammar exactly; J_INT marks an integer literal (optional '-', digits, no fraction, no
# exponent), the only form a count may take.
#
# Errors raise the detail only; the caller adds "failed to parse .nam JSON: ".

from std.collections import List

comptime J_NULL: UInt8 = 0
comptime J_FALSE: UInt8 = 1
comptime J_TRUE: UInt8 = 2
comptime J_NUM: UInt8 = 3
comptime J_INT: UInt8 = 4
comptime J_STR: UInt8 = 5
comptime J_ARR: UInt8 = 6
comptime J_OBJ: UInt8 = 7

comptime JSON_MAX_LEVEL = 128


struct JsonDoc(Movable):
    var kind: List[UInt8]
    var val: List[Float64]
    var strs: List[String]

    def __init__(out self):
        self.kind = List[UInt8]()
        self.val = List[Float64]()
        self.strs = List[String]()

    def count(self) -> Int:
        return len(self.kind)

    def k(self, i: Int) -> UInt8:
        return self.kind[i]

    def is_num(self, i: Int) -> Bool:
        return self.kind[i] == J_NUM or self.kind[i] == J_INT

    def is_null(self, i: Int) -> Bool:
        return self.kind[i] == J_NULL

    def is_bool(self, i: Int) -> Bool:
        return self.kind[i] == J_TRUE or self.kind[i] == J_FALSE

    def is_str(self, i: Int) -> Bool:
        return self.kind[i] == J_STR

    def is_arr(self, i: Int) -> Bool:
        return self.kind[i] == J_ARR

    def is_obj(self, i: Int) -> Bool:
        return self.kind[i] == J_OBJ

    def num(self, i: Int) -> Float64:
        return self.val[i]

    def str(self, i: Int) -> String:
        return self.strs[Int(self.val[i])]

    def next(self, i: Int) -> Int:
        """The node after i's subtree."""
        var kd = self.kind[i]
        if kd == J_ARR or kd == J_OBJ:
            return Int(self.val[i])
        return i + 1

    def end(self, i: Int) -> Int:
        return Int(self.val[i])

    def get(self, obj: Int, key: String) -> Int:
        """The value of the last member named key, or -1."""
        var found = -1
        var c = obj + 1
        var e = Int(self.val[obj])
        while c < e:
            var v = c + 1
            if self.strs[Int(self.val[c])] == key:
                found = v
            c = self.next(v)
        return found

    def arr_len(self, a: Int) -> Int:
        var n = 0
        var c = a + 1
        var e = Int(self.val[a])
        while c < e:
            n += 1
            c = self.next(c)
        return n

    def items(self, a: Int) -> List[Int]:
        """The child nodes of array a (for short arrays: counts, kernels, layer lists)."""
        var out = List[Int]()
        var c = a + 1
        var e = Int(self.val[a])
        while c < e:
            out.append(c)
            c = self.next(c)
        return out^

    def dump(self, i: Int) -> String:
        """Compact JSON text of node i (for error details)."""
        var kd = self.kind[i]
        if kd == J_NULL:
            return "null"
        if kd == J_TRUE:
            return "true"
        if kd == J_FALSE:
            return "false"
        if kd == J_INT:
            var v = self.val[i]
            if abs(v) < 9.0e15:
                return String(Int(v))
            return String(v)
        if kd == J_NUM:
            return String(self.val[i])
        if kd == J_STR:
            return _quote(self.strs[Int(self.val[i])])
        var out = String("[") if kd == J_ARR else String("{")
        var c = i + 1
        var e = Int(self.val[i])
        var first = True
        while c < e:
            if not first:
                out += ","
            first = False
            if kd == J_OBJ:
                out += _quote(self.strs[Int(self.val[c])])
                out += ":"
                c += 1
            out += self.dump(c)
            c = self.next(c)
        out += "]" if kd == J_ARR else "}"
        return out^


def _quote(s: String) -> String:
    var out = List[UInt8]()
    out.append(0x22)
    var hx = "0123456789abcdef".as_bytes()
    for b in s.as_bytes():
        var c = Int(b)
        if c == 0x22 or c == 0x5C:
            out.append(0x5C)
            out.append(b)
        elif c < 0x20:
            for x in "\\u00".as_bytes():
                out.append(x)
            out.append(hx[c >> 4])
            out.append(hx[c & 15])
        else:
            out.append(b)
    out.append(0x22)
    return String(unsafe_from_utf8=Span(out))


struct _Parser:
    var data: List[UInt8]
    var n: Int
    var i: Int
    var pow10: List[Float64]

    def __init__(out self, var data: List[UInt8]):
        self.n = len(data)
        self.data = data^
        self.i = 0
        self.pow10 = List[Float64]()
        var v: Float64 = 1.0
        for _ in range(23):
            self.pow10.append(v)
            v *= 10.0

    @always_inline
    def at(self, j: Int) -> Int:
        return Int(self.data.unsafe_ptr()[unsafe_offset=j])

    def ws(mut self):
        while self.i < self.n:
            var c = self.at(self.i)
            if c == 0x20 or c == 0x09 or c == 0x0A or c == 0x0D:
                self.i += 1
            else:
                return

    def where(self) -> String:
        return " at byte " + String(self.i)

    def value(mut self, mut doc: JsonDoc, level: Int) raises:
        self.ws()
        if self.i >= self.n:
            raise Error("unexpected end of input" + self.where())
        var c = self.at(self.i)
        if c == 0x7B or c == 0x5B:  # { [
            var lv = level + 1
            if lv >= JSON_MAX_LEVEL:
                raise Error("nesting too deep" + self.where())
            var me = len(doc.kind)
            doc.kind.append(J_OBJ if c == 0x7B else J_ARR)
            doc.val.append(0.0)
            self.i += 1
            self.ws()
            var close = 0x7D if c == 0x7B else 0x5D
            if self.i < self.n and self.at(self.i) == close:
                self.i += 1
            else:
                while True:
                    if c == 0x7B:
                        self.ws()
                        if self.i >= self.n or self.at(self.i) != 0x22:
                            raise Error("expected a string key" + self.where())
                        self.string(doc)
                        self.ws()
                        if self.i >= self.n or self.at(self.i) != 0x3A:
                            raise Error("expected ':'" + self.where())
                        self.i += 1
                    self.value(doc, lv)
                    self.ws()
                    if self.i >= self.n:
                        raise Error("unexpected end of input" + self.where())
                    var d = self.at(self.i)
                    self.i += 1
                    if d == close:
                        break
                    if d != 0x2C:
                        raise Error("expected ',' or a closing bracket" + self.where())
            doc.val[me] = Float64(len(doc.kind))
            return
        if c == 0x22:
            self.string(doc)
            return
        if c == 0x74:
            self.word("true")
            doc.kind.append(J_TRUE)
            doc.val.append(0.0)
            return
        if c == 0x66:
            self.word("false")
            doc.kind.append(J_FALSE)
            doc.val.append(0.0)
            return
        if c == 0x6E:
            self.word("null")
            doc.kind.append(J_NULL)
            doc.val.append(0.0)
            return
        if c == 0x2D or (c >= 0x30 and c <= 0x39):
            self.number(doc)
            return
        raise Error("unexpected character" + self.where())

    def word(mut self, w: String) raises:
        var b = w.as_bytes()
        for j in range(len(b)):
            if self.i + j >= self.n or self.at(self.i + j) != Int(b[j]):
                raise Error("invalid literal" + self.where())
        self.i += len(b)

    def number(mut self, mut doc: JsonDoc) raises:
        var s = self.i
        var neg = False
        if self.at(self.i) == 0x2D:
            neg = True
            self.i += 1
        if self.i >= self.n:
            raise Error("invalid number" + self.where())
        var m: UInt64 = 0
        var sig = 0
        var e10 = 0
        var isint = True
        var c = self.at(self.i)
        if c == 0x30:
            self.i += 1
        elif c >= 0x31 and c <= 0x39:
            while self.i < self.n:
                c = self.at(self.i)
                if c < 0x30 or c > 0x39:
                    break
                if sig < 19:
                    m = m * 10 + UInt64(c - 0x30)
                    sig += 1
                else:
                    e10 += 1
                    sig += 1
                self.i += 1
        else:
            raise Error("invalid number" + self.where())
        if self.i < self.n and self.at(self.i) == 0x2E:
            isint = False
            self.i += 1
            var nd = 0
            while self.i < self.n:
                c = self.at(self.i)
                if c < 0x30 or c > 0x39:
                    break
                nd += 1
                if m == 0 and c == 0x30:
                    e10 -= 1
                elif sig < 19:
                    m = m * 10 + UInt64(c - 0x30)
                    sig += 1
                    e10 -= 1
                else:
                    sig += 1
                self.i += 1
            if nd == 0:
                raise Error("invalid number" + self.where())
        if self.i < self.n and (self.at(self.i) == 0x65 or self.at(self.i) == 0x45):
            isint = False
            self.i += 1
            var eneg = False
            if self.i < self.n and (self.at(self.i) == 0x2B or self.at(self.i) == 0x2D):
                eneg = self.at(self.i) == 0x2D
                self.i += 1
            var nd = 0
            var ev = 0
            while self.i < self.n:
                c = self.at(self.i)
                if c < 0x30 or c > 0x39:
                    break
                nd += 1
                if ev < 1000000:
                    ev = ev * 10 + (c - 0x30)
                self.i += 1
            if nd == 0:
                raise Error("invalid number" + self.where())
            e10 += -ev if eneg else ev
        var v: Float64
        if m == 0:
            v = 0.0
        elif sig <= 15 and e10 >= -22 and e10 <= 22:
            # Clinger's fast path: both operands exact, one correctly rounded operation.
            v = Float64(m)
            if e10 >= 0:
                v = v * self.pow10[e10]
            else:
                v = v / self.pow10[-e10]
        else:
            var txt = String(unsafe_from_utf8=Span(self.data)[s:self.i])
            v = abs(Float64(txt))
        if neg:
            v = -v
        doc.kind.append(J_INT if isint else J_NUM)
        doc.val.append(v)

    def string(mut self, mut doc: JsonDoc) raises:
        # self.i is at the opening quote.
        self.i += 1
        var s = self.i
        var plain = True
        var bytes = List[UInt8]()
        while True:
            if self.i >= self.n:
                raise Error("unterminated string" + self.where())
            var c = self.at(self.i)
            if c == 0x22:
                break
            if c < 0x20:
                raise Error("control character in string" + self.where())
            if c == 0x5C:
                if plain:
                    plain = False
                    for j in range(s, self.i):
                        bytes.append(self.data[j])
                self.i += 1
                if self.i >= self.n:
                    raise Error("unterminated string" + self.where())
                var e = self.at(self.i)
                self.i += 1
                if e == 0x22 or e == 0x5C or e == 0x2F:
                    bytes.append(UInt8(e))
                elif e == 0x62:
                    bytes.append(8)
                elif e == 0x66:
                    bytes.append(12)
                elif e == 0x6E:
                    bytes.append(10)
                elif e == 0x72:
                    bytes.append(13)
                elif e == 0x74:
                    bytes.append(9)
                elif e == 0x75:
                    var cp = self.hex4()
                    if cp >= 0xD800 and cp <= 0xDBFF:
                        if self.i + 1 < self.n and self.at(self.i) == 0x5C and self.at(self.i + 1) == 0x75:
                            self.i += 2
                            var lo = self.hex4()
                            if lo < 0xDC00 or lo > 0xDFFF:
                                raise Error("invalid surrogate pair" + self.where())
                            cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00)
                        else:
                            raise Error("lone surrogate" + self.where())
                    elif cp >= 0xDC00 and cp <= 0xDFFF:
                        raise Error("lone surrogate" + self.where())
                    _utf8(bytes, cp)
                else:
                    raise Error("invalid escape" + self.where())
                continue
            if c < 0x80:
                if not plain:
                    bytes.append(UInt8(c))
                self.i += 1
                continue
            # Multi-byte UTF-8: validate.
            var need: Int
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
            else:
                raise Error("invalid UTF-8" + self.where())
            if self.i + need >= self.n:
                raise Error("invalid UTF-8" + self.where())
            for j in range(1, need + 1):
                var d = self.at(self.i + j)
                var l2 = lo if j == 1 else 0x80
                var h2 = hi if j == 1 else 0xBF
                if d < l2 or d > h2:
                    raise Error("invalid UTF-8" + self.where())
            if not plain:
                for j in range(need + 1):
                    bytes.append(self.data[self.i + j])
            self.i += need + 1
        var text: String
        if plain:
            text = String(unsafe_from_utf8=Span(self.data)[s:self.i])
        else:
            text = String(unsafe_from_utf8=Span(bytes))
        self.i += 1  # closing quote
        doc.kind.append(J_STR)
        doc.val.append(Float64(len(doc.strs)))
        doc.strs.append(text^)

    def hex4(mut self) raises -> Int:
        var v = 0
        for _ in range(4):
            if self.i >= self.n:
                raise Error("invalid \\u escape" + self.where())
            var c = self.at(self.i)
            var d: Int
            if c >= 0x30 and c <= 0x39:
                d = c - 0x30
            elif c >= 0x61 and c <= 0x66:
                d = c - 0x61 + 10
            elif c >= 0x41 and c <= 0x46:
                d = c - 0x41 + 10
            else:
                raise Error("invalid \\u escape" + self.where())
            v = v * 16 + d
            self.i += 1
        return v


def _utf8(mut out: List[UInt8], cp: Int):
    if cp < 0x80:
        out.append(UInt8(cp))
    elif cp < 0x800:
        out.append(UInt8(0xC0 | (cp >> 6)))
        out.append(UInt8(0x80 | (cp & 0x3F)))
    elif cp < 0x10000:
        out.append(UInt8(0xE0 | (cp >> 12)))
        out.append(UInt8(0x80 | ((cp >> 6) & 0x3F)))
        out.append(UInt8(0x80 | (cp & 0x3F)))
    else:
        out.append(UInt8(0xF0 | (cp >> 18)))
        out.append(UInt8(0x80 | ((cp >> 12) & 0x3F)))
        out.append(UInt8(0x80 | ((cp >> 6) & 0x3F)))
        out.append(UInt8(0x80 | (cp & 0x3F)))


def json_parse(var data: List[UInt8]) raises -> JsonDoc:
    """Parse one JSON text. Raises the detail of the first syntax error."""
    var doc = JsonDoc()
    var n = len(data)
    if n >= 3 and Int(data[0]) == 0xEF and Int(data[1]) == 0xBB and Int(data[2]) == 0xBF:
        raise Error("byte order mark at byte 0")
    var ps = _Parser(data^)
    ps.value(doc, 0)
    ps.ws()
    if ps.i != n:
        raise Error("trailing characters" + ps.where())
    return doc^
