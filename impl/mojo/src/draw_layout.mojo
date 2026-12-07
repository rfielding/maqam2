# The colors (terminal.md 3.1), the region layout (3.2) and boxes (3.3).

from screen import Screen

comptime BG: UInt32 = 0x000000
comptime BORDER: UInt32 = 0x00FF00      # also ACCENT and CMD
comptime ACCENT: UInt32 = 0x00FF00
comptime CMD: UInt32 = 0x00FF00
comptime DIM: UInt32 = 0x00B400
comptime ERR: UInt32 = 0xFF5050
comptime CURRENT_GREEN: UInt32 = 0x50FF78
comptime NEXT_BLUE: UInt32 = 0x4696FF
comptime NEXT_DIFFERENT_BLUE: UInt32 = 0x5F7DE6
comptime INACTIVE_GRAY: UInt32 = 0x808080
comptime ROW_GUARD: UInt32 = 0x000000


@fieldwise_init
struct Layout(Copyable, Movable):
    """Heights of the regions T, C, R, P, stacked in that order from row 0."""
    var t: Int
    var c: Int
    var r: Int
    var p: Int

    def t_y(self) -> Int:
        return 0

    def c_y(self) -> Int:
        return self.t

    def r_y(self) -> Int:
        return self.t + self.c

    def p_y(self) -> Int:
        return self.t + self.c + self.r


def layout(h: Int) -> Layout:
    """3.2: exact for H >= 11; the tabulated heights below."""
    if h >= 11:
        return Layout(h - 8, 3, 4, 1)
    var ts: List[Int] = [0, 1, 2, 3, 3, 3, 3, 3, 3, 3, 3]
    var cs: List[Int] = [0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3]
    var rs: List[Int] = [0, 0, 0, 0, 1, 0, 1, 1, 2, 2, 3]
    var ps: List[Int] = [0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1]
    var k = max(h, 0)
    return Layout(ts[k], cs[k], rs[k], ps[k])


def draw_box(mut s: Screen, x: Int, y: Int, w: Int, h: Int, border: UInt32):
    """3.3: corners, sides and edges in the border color on BG."""
    if w <= 0 or h <= 0:
        return
    var x1 = x + w
    if w == 1:
        _ = s.put(x, y, "┌", border, BG, 0, x, x1)
        for yy in range(y + 1, y + h - 1):
            _ = s.put(x, yy, "│", border, BG, 0, x, x1)
        if h >= 2:
            _ = s.put(x, y + h - 1, "└", border, BG, 0, x, x1)
        return
    var mid = String()
    for _ in range(w - 2):
        mid += "─"
    _ = s.put(x, y, "┌" + mid + "┐", border, BG, 0, x, x1)
    for yy in range(y + 1, y + h - 1):
        _ = s.put(x, yy, "│", border, BG, 0, x, x1)
        _ = s.put(x + w - 1, yy, "│", border, BG, 0, x, x1)
    if h >= 2:
        _ = s.put(x, y + h - 1, "└" + mid + "┘", border, BG, 0, x, x1)


def draw_title(mut s: Screen, x: Int, y: Int, w: Int, title: String, fg: UInt32, attr: UInt8):
    """3.3: over the top border from x+1, clipped at x+w-2 (never covering the right corner)."""
    if w < 3:
        return
    _ = s.put(x + 1, y, title, fg, BG, attr, x + 1, x + w - 1)
