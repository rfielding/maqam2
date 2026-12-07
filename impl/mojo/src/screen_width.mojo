# Cell widths of text (terminal.md 0): every glyph the specification places is one cell; text from
# the performer, a file or a remote service is laid out by Unicode East-Asian width (a wide
# character takes two cells, a combining mark none), and a control character (C0, DEL, C1) is
# drawn as one space.
#
# SPEC GAP: the specification names East-Asian width without fixing a Unicode version; this table
# covers the wide blocks (Hangul Jamo, CJK, Hangul syllables, fullwidth forms, the emoji blocks)
# and the common combining blocks. Characters outside it are one cell.


def is_control_cp(c: UInt32) -> Bool:
    return c < 0x20 or c == 0x7F or (c >= 0x80 and c <= 0x9F)


def _in(c: UInt32, a: UInt32, b: UInt32) -> Bool:
    return c >= a and c <= b


def is_combining_cp(c: UInt32) -> Bool:
    if c < 0x300:
        return False
    return (_in(c, 0x0300, 0x036F) or _in(c, 0x0483, 0x0489) or _in(c, 0x0591, 0x05BD)
        or c == 0x05BF or _in(c, 0x05C1, 0x05C2) or _in(c, 0x05C4, 0x05C5) or c == 0x05C7
        or _in(c, 0x0610, 0x061A) or _in(c, 0x064B, 0x065F) or c == 0x0670
        or _in(c, 0x06D6, 0x06DC) or _in(c, 0x06DF, 0x06E4) or _in(c, 0x06E7, 0x06E8)
        or _in(c, 0x06EA, 0x06ED) or _in(c, 0x0900, 0x0902) or c == 0x093C
        or _in(c, 0x0941, 0x0948) or c == 0x094D or _in(c, 0x0E31, 0x0E31) or _in(c, 0x0E34, 0x0E3A)
        or _in(c, 0x0E47, 0x0E4E) or _in(c, 0x1AB0, 0x1AFF) or _in(c, 0x1DC0, 0x1DFF)
        or _in(c, 0x200B, 0x200F) or _in(c, 0x202A, 0x202E) or _in(c, 0x2060, 0x2064)
        or _in(c, 0x20D0, 0x20FF) or _in(c, 0xFE00, 0xFE0F) or _in(c, 0xFE20, 0xFE2F)
        or c == 0xFEFF or _in(c, 0xE0100, 0xE01EF))


def is_wide_cp(c: UInt32) -> Bool:
    if c < 0x1100:
        return False
    return (_in(c, 0x1100, 0x115F) or _in(c, 0x231A, 0x231B) or _in(c, 0x2329, 0x232A)
        or _in(c, 0x23E9, 0x23EC) or c == 0x23F0 or c == 0x23F3 or _in(c, 0x25FD, 0x25FE)
        or _in(c, 0x2614, 0x2615) or _in(c, 0x2648, 0x2653) or c == 0x267F or c == 0x2693
        or c == 0x26A1 or _in(c, 0x26AA, 0x26AB) or _in(c, 0x26BD, 0x26BE) or _in(c, 0x26C4, 0x26C5)
        or c == 0x26CE or c == 0x26D4 or c == 0x26EA or _in(c, 0x26F2, 0x26F3) or c == 0x26F5
        or c == 0x26FA or c == 0x26FD or c == 0x2705 or _in(c, 0x270A, 0x270B) or c == 0x2728
        or c == 0x274C or c == 0x274E or _in(c, 0x2753, 0x2755) or c == 0x2757
        or _in(c, 0x2795, 0x2797) or c == 0x27B0 or c == 0x27BF or _in(c, 0x2B1B, 0x2B1C)
        or c == 0x2B50 or c == 0x2B55 or _in(c, 0x2E80, 0x303E) or _in(c, 0x3041, 0x33FF)
        or _in(c, 0x3400, 0x4DBF) or _in(c, 0x4E00, 0x9FFF) or _in(c, 0xA000, 0xA4CF)
        or _in(c, 0xA960, 0xA97F) or _in(c, 0xAC00, 0xD7A3) or _in(c, 0xF900, 0xFAFF)
        or _in(c, 0xFE10, 0xFE19) or _in(c, 0xFE30, 0xFE6F) or _in(c, 0xFF00, 0xFF60)
        or _in(c, 0xFFE0, 0xFFE6) or c == 0x1F004 or c == 0x1F0CF or c == 0x1F18E
        or _in(c, 0x1F191, 0x1F19A) or _in(c, 0x1F200, 0x1F2FF) or _in(c, 0x1F300, 0x1F64F)
        or _in(c, 0x1F680, 0x1F6FF) or _in(c, 0x1F7E0, 0x1F7EB) or _in(c, 0x1F90C, 0x1F9FF)
        or _in(c, 0x1FA70, 0x1FAFF) or _in(c, 0x20000, 0x2FFFD) or _in(c, 0x30000, 0x3FFFD))


def cp_width(c: UInt32) -> Int:
    """Cells a character takes: 1 for a control character (drawn as a space), 0 for a combining
    mark, 2 for a wide character, else 1."""
    if is_control_cp(c):
        return 1
    if is_combining_cp(c):
        return 0
    if is_wide_cp(c):
        return 2
    return 1


def text_width(s: String) -> Int:
    var w = 0
    for cp in s.codepoints():
        w += cp_width(cp.to_u32())
    return w


def chars_of(s: String) -> List[String]:
    """The characters (Unicode scalar values) of s, each as its own string."""
    var out = List[String]()
    for cp in s.codepoints():
        out.append(String(cp))
    return out^


def pad_right(s: String, n: Int) -> String:
    """`{:<n}`: padded with spaces to n cells; longer text is not cut."""
    var out = s
    var w = text_width(s)
    while w < n:
        out += " "
        w += 1
    return out^


def pad_left(s: String, n: Int) -> String:
    """`{:>n}`."""
    var out = String()
    var w = text_width(s)
    while w < n:
        out += " "
        w += 1
    return out + s
