# The screen as a grid of cells (terminal.md 0, 3): each cell holds one character (or the
# continuation of the wide character to its left), a foreground and background color and the
# attributes bold and underlined. A frame is drawn into a Screen; the tests read its visible text,
# the terminal gets it as SGR truecolor escape sequences, one row at a time.

from screen_width import cp_width, is_control_cp

comptime ATTR_BOLD: UInt8 = 1
comptime ATTR_UNDERLINE: UInt8 = 2


def rgb(r: Int, g: Int, b: Int) -> UInt32:
    return (UInt32(r & 255) << 16) | (UInt32(g & 255) << 8) | UInt32(b & 255)


def rgb_r(c: UInt32) -> Int:
    return Int((c >> 16) & 255)


def rgb_g(c: UInt32) -> Int:
    return Int((c >> 8) & 255)


def rgb_b(c: UInt32) -> Int:
    return Int(c & 255)


struct Screen(Movable):
    var w: Int
    var h: Int
    var ch: List[String]      # "" marks the right half of a wide character
    var fg: List[UInt32]
    var bg: List[UInt32]
    var at: List[UInt8]

    def __init__(out self, w: Int, h: Int, fg: UInt32, bg: UInt32):
        """Every cell a space in fg on bg (terminal.md 3.1: the frame starts filled)."""
        self.w = max(w, 0)
        self.h = max(h, 0)
        var n = self.w * self.h
        self.ch = List[String](length=n, fill=String(" "))
        self.fg = List[UInt32](length=n, fill=fg)
        self.bg = List[UInt32](length=n, fill=bg)
        self.at = List[UInt8](length=n, fill=0)

    def _set(mut self, x: Int, y: Int, c: String, fg: UInt32, bg: UInt32, attr: UInt8):
        var i = y * self.w + x
        # never leave half of a wide character behind
        if self.ch[i] == "" and x > 0:
            self.ch[i - 1] = String(" ")
        if x + 1 < self.w and self.ch[i + 1] == "" and self.ch[i] != "":
            self.ch[i + 1] = String(" ")
        self.ch[i] = c
        self.fg[i] = fg
        self.bg[i] = bg
        self.at[i] = attr

    def put(mut self, x: Int, y: Int, text: String, fg: UInt32, bg: UInt32, attr: UInt8, x0: Int, x1: Int) -> Int:
        """Draws text from column x on row y, clipped to columns [x0, x1) and to the screen; text
        that does not fit is cut. Returns the column after the text (as if it were not clipped)."""
        if y < 0 or y >= self.h:
            var cx0 = x
            for cp in text.codepoints():
                cx0 += cp_width(cp.to_u32())
            return cx0
        var lo = max(x0, 0)
        var hi = min(x1, self.w)
        var cx = x
        var cut = False
        var last = -1
        for cp in text.codepoints():
            var c = cp.to_u32()
            var wd = cp_width(c)
            if cut:
                cx += wd
                continue
            if wd == 0:
                if last >= 0:
                    self.ch[y * self.w + last] += String(cp)
                continue
            if cx < lo:
                cx += wd
                last = -1
                continue
            if cx + wd > hi:
                cut = True
                cx += wd
                continue
            var s = String(" ") if is_control_cp(c) else String(cp)
            self._set(cx, y, s, fg, bg, attr)
            if wd == 2:
                var j = y * self.w + cx + 1
                if cx + 2 < self.w and self.ch[j + 1] == "" and self.ch[j] != "":
                    self.ch[j + 1] = String(" ")
                self.ch[j] = String("")
                self.fg[j] = fg
                self.bg[j] = bg
                self.at[j] = attr
            last = cx
            cx += wd
        return cx

    def fill(mut self, x: Int, y: Int, w: Int, h: Int, fg: UInt32, bg: UInt32):
        for yy in range(max(y, 0), min(y + h, self.h)):
            for xx in range(max(x, 0), min(x + w, self.w)):
                self._set(xx, yy, String(" "), fg, bg, 0)

    def text_row(self, y: Int) -> String:
        """The visible characters of row y."""
        var s = String()
        for x in range(self.w):
            s += self.ch[y * self.w + x]
        return s^

    def cell(self, x: Int, y: Int) -> String:
        return self.ch[y * self.w + x]

    def fg_at(self, x: Int, y: Int) -> UInt32:
        return self.fg[y * self.w + x]

    def bg_at(self, x: Int, y: Int) -> UInt32:
        return self.bg[y * self.w + x]

    def attr_at(self, x: Int, y: Int) -> UInt8:
        return self.at[y * self.w + x]

    def col_of(self, y: Int, sub: String) -> Int:
        """The column where `sub` first starts on row y (-1 when absent), counting cells."""
        var row = self.text_row(y)
        var k = row.find(sub)
        if k < 0:
            return -1
        var col = 0
        var off = 0
        for x in range(self.w):
            if off >= k:
                return col
            var c = self.ch[y * self.w + x]
            off += c.byte_length()
            col += 1
        return col

    def row_ansi(self, y: Int) -> String:
        """Row y as escape sequences: cursor to the row's start, then each cell with an SGR
        sequence (reset, bold, underline, truecolor fg and bg) wherever its style changes."""
        var out = "\x1b[" + String(y + 1) + ";1H"
        var have = False
        var cf: UInt32 = 0
        var cb: UInt32 = 0
        var ca: UInt8 = 0
        for x in range(self.w):
            var i = y * self.w + x
            if self.ch[i] == "":
                continue
            if not have or self.fg[i] != cf or self.bg[i] != cb or self.at[i] != ca:
                have = True
                cf = self.fg[i]
                cb = self.bg[i]
                ca = self.at[i]
                out += "\x1b[0"
                if ca & ATTR_BOLD:
                    out += ";1"
                if ca & ATTR_UNDERLINE:
                    out += ";4"
                out += ";38;2;" + String(rgb_r(cf)) + ";" + String(rgb_g(cf)) + ";" + String(rgb_b(cf))
                out += ";48;2;" + String(rgb_r(cb)) + ";" + String(rgb_g(cb)) + ";" + String(rgb_b(cb)) + "m"
            out += self.ch[i]
        return out^
