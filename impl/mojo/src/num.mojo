# Numbers and text: the formats of commands.md 1.2 (SHORT64, SHORT32, FIXED), the grammars of
# commands.md 1.3 (FLOAT, UINT, INT, the NAM plain decimal), tuning.md 1 rounding, Unicode
# white space (commands.md 1.1) and ASCII case.

from std.math import inf, nan, isnan, isinf, floor, trunc
from std.ffi import external_call, c_int


# ---------------------------------------------------------------- rounding (tuning.md 1)

def round_half_away(x: Float64) -> Float64:
    """round(x): halves away from zero, exact (x - trunc(x) is exact in binary64)."""
    if isnan(x) or isinf(x):
        return x
    var t = trunc(x)
    var d = x - t
    if d >= 0.5:
        return t + 1.0
    if d <= -0.5:
        return t - 1.0
    return t


def round32_half_away(x: Float32) -> Float32:
    var t = trunc(x)
    var d = x - t
    if d >= 0.5:
        return t + 1.0
    if d <= -0.5:
        return t - 1.0
    return t


def clampf(x: Float32, lo: Float32, hi: Float32) -> Float32:
    """signal-chain.md 0.1 (6): lo if x < lo, hi if x > hi, else x."""
    if x < lo:
        return lo
    if x > hi:
        return hi
    return x


def clampd(x: Float64, lo: Float64, hi: Float64) -> Float64:
    if x < lo:
        return lo
    if x > hi:
        return hi
    return x


# ---------------------------------------------------------------- text helpers

def is_ws_cp(c: UInt32) -> Bool:
    """Unicode White_Space (commands.md 1.1)."""
    if c >= 9 and c <= 13:
        return True
    if c == 32 or c == 0x85 or c == 0xA0 or c == 0x1680:
        return True
    if c >= 0x2000 and c <= 0x200A:
        return True
    return c == 0x2028 or c == 0x2029 or c == 0x202F or c == 0x205F or c == 0x3000


def tokens(s: String) -> List[String]:
    """Maximal runs of non-white-space characters."""
    var out = List[String]()
    var cur = String()
    var have = False
    for cp in s.codepoints():
        if is_ws_cp(cp.to_u32()):
            if have:
                out.append(cur)
                cur = String()
                have = False
        else:
            cur += String(cp)
            have = True
    if have:
        out.append(cur)
    return out^


def trim(s: String) -> String:
    """Remove leading and trailing Unicode white space."""
    var cps = List[String]()
    var ws = List[Bool]()
    for cp in s.codepoints():
        cps.append(String(cp))
        ws.append(is_ws_cp(cp.to_u32()))
    var a = 0
    var b = len(cps)
    while a < b and ws[a]:
        a += 1
    while b > a and ws[b - 1]:
        b -= 1
    var out = String()
    for i in range(a, b):
        out += cps[i]
    return out^


def trim_end(s: String) -> String:
    var cps = List[String]()
    var ws = List[Bool]()
    for cp in s.codepoints():
        cps.append(String(cp))
        ws.append(is_ws_cp(cp.to_u32()))
    var b = len(cps)
    while b > 0 and ws[b - 1]:
        b -= 1
    var out = String()
    for i in range(b):
        out += cps[i]
    return out^


def lower(s: String) -> String:
    """ASCII lowercase (only A..Z change)."""
    var b = List[UInt8]()
    for c in s.as_bytes():
        if c >= 65 and c <= 90:
            b.append(c + 32)
        else:
            b.append(c)
    try:
        return String(from_utf8=Span(b))
    except:
        return s


def nbytes(s: String) -> Int:
    return s.byte_length()


def byte_at(s: String, i: Int) -> UInt8:
    return s.as_bytes()[i]


def substr(s: String, a: Int, b: Int) -> String:
    """Bytes [a, b) of s (callers cut at ASCII boundaries)."""
    if a >= b:
        return String()
    return String(s[byte=a:b])


def is_digit(c: UInt8) -> Bool:
    return c >= 48 and c <= 57


def is_alpha(c: UInt8) -> Bool:
    return (c >= 65 and c <= 90) or (c >= 97 and c <= 122)


def all_digits(s: String) -> Bool:
    if nbytes(s) == 0:
        return False
    for c in s.as_bytes():
        if not is_digit(c):
            return False
    return True


def alpha_prefix_len(s: String) -> Int:
    var n = 0
    for c in s.as_bytes():
        if is_alpha(c):
            n += 1
        else:
            break
    return n


def eq_ic(a: String, b: String) -> Bool:
    return lower(a) == lower(b)


def contains_byte(s: String, ch: UInt8) -> Bool:
    for c in s.as_bytes():
        if c == ch:
            return True
    return False


def find_byte(s: String, ch: UInt8) -> Int:
    var i = 0
    for c in s.as_bytes():
        if c == ch:
            return i
        i += 1
    return -1


def join(xs: List[String], sep: String) -> String:
    var out = String()
    for i in range(len(xs)):
        if i > 0:
            out += sep
        out += xs[i]
    return out^


# ---------------------------------------------------------------- integer grammars

def parse_uint(s: String, mut ok: Bool) -> UInt64:
    """UINT: "+"? digits, 0..2^64-1; overflow fails."""
    ok = False
    var b = s.as_bytes()
    var n = len(b)
    var i = 0
    if n > 0 and b[0] == 43:
        i = 1
    if i >= n:
        return 0
    var v: UInt64 = 0
    while i < n:
        var c = b[i]
        if not is_digit(c):
            return 0
        var d = UInt64(c - 48)
        if v > (UInt64.MAX - d) // 10:
            return 0
        v = v * 10 + d
        i += 1
    ok = True
    return v


def parse_int(s: String, mut ok: Bool) -> Int64:
    """INT: ("+"|"-")? digits, -2^63..2^63-1."""
    ok = False
    var b = s.as_bytes()
    var n = len(b)
    var i = 0
    var neg = False
    if n > 0 and (b[0] == 43 or b[0] == 45):
        neg = b[0] == 45
        i = 1
    if i >= n:
        return 0
    var v: UInt64 = 0
    while i < n:
        var c = b[i]
        if not is_digit(c):
            return 0
        var d = UInt64(c - 48)
        if v > (UInt64.MAX - d) // 10:
            return 0
        v = v * 10 + d
        i += 1
    if neg:
        if v > UInt64(9223372036854775808):
            return 0
        ok = True
        if v == UInt64(9223372036854775808):
            return Int64.MIN
        return -Int64(v)
    if v > UInt64(9223372036854775807):
        return 0
    ok = True
    return Int64(v)


# ---------------------------------------------------------------- float grammars

def cbuf(s: String) -> List[UInt8]:
    var l = List[UInt8]()
    for b in s.as_bytes():
        l.append(b)
    l.append(0)
    return l^


def _decimal_shape(b: Span[UInt8, _], start: Int) -> Bool:
    """( digits ( "." digits? )? | "." digits ) ( ("e"|"E") sign? digits )? from start to end."""
    var n = len(b)
    var i = start
    var nd = 0
    while i < n and is_digit(b[i]):
        i += 1
        nd += 1
    var nf = 0
    if i < n and b[i] == 46:
        i += 1
        while i < n and is_digit(b[i]):
            i += 1
            nf += 1
    if nd == 0 and nf == 0:
        return False
    if i < n and (b[i] == 101 or b[i] == 69):
        i += 1
        if i < n and (b[i] == 43 or b[i] == 45):
            i += 1
        var ne = 0
        while i < n and is_digit(b[i]):
            i += 1
            ne += 1
        if ne == 0:
            return False
    return i == n


def _special(s: String, mut neg: Bool) -> Int:
    """0 none, 1 inf, 2 nan (FLOAT words, any case, optional sign)."""
    var t = lower(s)
    neg = False
    var b = t.as_bytes()
    var start = 0
    if len(b) > 0 and (b[0] == 43 or b[0] == 45):
        neg = b[0] == 45
        start = 1
    var w = substr(t, start, len(b))
    if w == "inf" or w == "infinity":
        return 1
    if w == "nan":
        return 2
    return 0


def is_float_text(s: String) -> Bool:
    var neg = False
    if _special(s, neg) != 0:
        return True
    var b = s.as_bytes()
    var start = 0
    if len(b) > 0 and (b[0] == 43 or b[0] == 45):
        start = 1
    return _decimal_shape(b, start)


def parse_f64(s: String, mut ok: Bool) -> Float64:
    """FLOAT64: the FLOAT grammar, correctly rounded."""
    ok = False
    var neg = False
    var sp = _special(s, neg)
    if sp == 1:
        ok = True
        return -inf[DType.float64]() if neg else inf[DType.float64]()
    if sp == 2:
        ok = True
        return nan[DType.float64]()
    if not is_float_text(s):
        return 0.0
    var c = cbuf(s)
    var v = external_call["strtod", Float64](c.unsafe_ptr(), Int(0))
    ok = True
    return v


def parse_f32(s: String, mut ok: Bool) -> Float32:
    """FLOAT32: the FLOAT grammar, rounded directly from the decimal text."""
    ok = False
    var neg = False
    var sp = _special(s, neg)
    if sp == 1:
        ok = True
        return -inf[DType.float32]() if neg else inf[DType.float32]()
    if sp == 2:
        ok = True
        return nan[DType.float32]()
    if not is_float_text(s):
        return 0.0
    var c = cbuf(s)
    var v = external_call["strtof", Float32](c.unsafe_ptr(), Int(0))
    ok = True
    return v


def parse_plain_decimal_f32(s: String, mut ok: Bool) -> Float32:
    """nam.md 1.1: [+-]?([0-9]+(\\.[0-9]*)?|\\.[0-9]+)([eE][+-]?[0-9]+)? rounded to 32 bits."""
    ok = False
    var b = s.as_bytes()
    var start = 0
    if len(b) > 0 and (b[0] == 43 or b[0] == 45):
        start = 1
    if not _decimal_shape(b, start):
        return 0.0
    var c = cbuf(s)
    var v = external_call["strtof", Float32](c.unsafe_ptr(), Int(0))
    ok = True
    return v


# ---------------------------------------------------------------- SHORT64, SHORT32

def _positional(r: String) -> String:
    """Rewrite Mojo's shortest repr (1e+20, 1.5e-05, 120.0, -0.0) positionally, no trailing .0."""
    if r == "inf" or r == "-inf":
        return r
    if r == "nan" or r == "-nan":
        return String("NaN")
    var neg = False
    var t = r
    if nbytes(t) > 0 and byte_at(t, 0) == 45:
        neg = True
        t = substr(t, 1, nbytes(t))
    var e = find_byte(t, 101)
    var mant = t
    var exp10 = 0
    if e >= 0:
        mant = substr(t, 0, e)
        var ok = False
        exp10 = Int(parse_int(substr(t, e + 1, nbytes(t)), ok))
    var dot = find_byte(mant, 46)
    var ip = mant
    var fp = String()
    if dot >= 0:
        ip = substr(mant, 0, dot)
        fp = substr(mant, dot + 1, nbytes(mant))
    var digits = ip + fp
    var point = nbytes(ip) + exp10
    # strip leading zeros (keep track of point)
    var lead = 0
    while lead < nbytes(digits) - 1 and byte_at(digits, lead) == 48:
        lead += 1
    digits = substr(digits, lead, nbytes(digits))
    point -= lead
    var out = String()
    if point <= 0:
        out = String("0.")
        for _ in range(-point):
            out += "0"
        out += digits
    elif point >= nbytes(digits):
        out = digits
        for _ in range(point - nbytes(digits)):
            out += "0"
    else:
        out = substr(digits, 0, point) + "." + substr(digits, point, nbytes(digits))
    # trailing zeros after the point, and a trailing point
    if find_byte(out, 46) >= 0:
        var n = nbytes(out)
        while n > 0 and byte_at(out, n - 1) == 48:
            n -= 1
        if n > 0 and byte_at(out, n - 1) == 46:
            n -= 1
        out = substr(out, 0, n)
    if nbytes(out) == 0:
        out = String("0")
    if neg:
        return "-" + out
    return out^


def short64(x: Float64) -> String:
    return _positional(String(x))


def short32(x: Float32) -> String:
    return _positional(String(x))


# ---------------------------------------------------------------- FIXED (exact decimal expansion)

def _exact_decimal(x: Float64, mut point: Int) -> String:
    """Digits of |x| exactly (no leading zeros except a lone 0); value = 0.DIGITS * 10^point."""
    var bits = UInt64(x.to_bits())
    var expb = Int((bits >> 52) & 0x7FF)
    var mant = bits & 0xFFFFFFFFFFFFF
    var e: Int
    if expb == 0:
        e = -1074
    else:
        mant = mant | (UInt64(1) << 52)
        e = expb - 1075
    if mant == 0:
        point = 1
        return String("0")
    # base 1e9 little-endian limbs
    var limbs = List[UInt64]()
    var m = mant
    while m > 0:
        limbs.append(m % 1000000000)
        m = m // 1000000000
    var mul: UInt64 = 2 if e >= 0 else 5
    var times = e if e >= 0 else -e
    for _ in range(times):
        var carry: UInt64 = 0
        for i in range(len(limbs)):
            var v = limbs[i] * mul + carry
            limbs[i] = v % 1000000000
            carry = v // 1000000000
        if carry > 0:
            limbs.append(carry)
    var s = String(limbs[len(limbs) - 1])
    var i = len(limbs) - 2
    while i >= 0:
        var part = String(limbs[i])
        for _ in range(9 - nbytes(part)):
            s += "0"
        s += part
        i -= 1
    if e >= 0:
        point = nbytes(s)
    else:
        point = nbytes(s) - times
    return s^


def fixed(x: Float64, n: Int) -> String:
    """FIXED(x, n): exact binary value rounded to n decimals, ties to even; -0.00 kept."""
    if isnan(x):
        return String("NaN")
    if isinf(x):
        return String("-inf") if x < 0 else String("inf")
    var neg = (UInt64(x.to_bits()) >> 63) == 1
    var point = 0
    var d = _exact_decimal(x, point)
    # build integer digit list of round(|x| * 10^n)
    var digits = List[UInt8]()
    var keep = point + n   # number of digits of d that are kept
    if point < 0:
        # leading zeros: digits index from the point
        pass
    var kept = List[UInt8]()
    var db = d.as_bytes()
    var nd = len(db)
    for k in range(max(keep, 0)):
        if k < nd:
            kept.append(db[k] - 48)
        else:
            kept.append(0)
    # rounding
    var round_up = False
    if keep >= 0 and keep < nd:
        var first = db[keep] - 48
        var rest_nonzero = False
        for k in range(keep + 1, nd):
            if db[k] != 48:
                rest_nonzero = True
                break
        if first > 5 or (first == 5 and rest_nonzero):
            round_up = True
        elif first == 5:
            var last = kept[len(kept) - 1] if len(kept) > 0 else 0
            round_up = last % 2 == 1
    elif keep < 0:
        round_up = False
    if round_up:
        var k = len(kept) - 1
        var carry = True
        while k >= 0 and carry:
            if kept[k] == 9:
                kept[k] = 0
                k -= 1
            else:
                kept[k] += 1
                carry = False
        if carry:
            kept.insert(0, 1)
    # kept represents round(|x|*10^n); ensure at least n+1 digits
    while len(kept) < n + 1:
        kept.insert(0, 0)
    var ip_len = len(kept) - n
    # strip leading zeros of integer part (keep one)
    var start = 0
    while start < ip_len - 1 and kept[start] == 0:
        start += 1
    var out = String()
    if neg:
        out += "-"
    for k in range(start, ip_len):
        out += String(Int(kept[k]))
    if n > 0:
        out += "."
        for k in range(ip_len, len(kept)):
            out += String(Int(kept[k]))
    _ = digits^
    return out^


def compact(x: Float64) -> String:
    """COMPACT(x): FIXED(x, 5) without trailing zeros and point."""
    var s = fixed(x, 5)
    if find_byte(s, 46) >= 0:
        var n = nbytes(s)
        while n > 0 and byte_at(s, n - 1) == 48:
            n -= 1
        if n > 0 and byte_at(s, n - 1) == 46:
            n -= 1
        s = substr(s, 0, n)
    return s^
