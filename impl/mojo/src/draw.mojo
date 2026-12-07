# One frame of the screen (terminal.md 3): the four regions T, C, R, P, or an overlay covering the
# whole screen, and where the hardware cursor goes (2.4, 3.5).

from std.math import floor
from num import fixed
from screen import Screen, ATTR_BOLD, rgb
from screen_width import text_width, pad_left
from draw_layout import BG, BORDER, CMD, DIM, ERR, INACTIVE_GRAY, layout, draw_box, draw_title
from draw_timeline import Meter, Playback, draw_timeline, meter_text, title_text
from draw_wrap import wrap_text
from draw_overlay import OvLine, draw_overlay, registry_overlay_lines
from tui_state import Editor
from tui_services import Progress
from app import App, OVERLAY_NONE, OVERLAY_HELP
from services_api import Services


struct Frame(Movable):
    var screen: Screen
    var cursor_on: Bool
    var cx: Int
    var cy: Int

    def __init__(out self, var screen: Screen, cursor_on: Bool, cx: Int, cy: Int):
        self.screen = screen^
        self.cursor_on = cursor_on
        self.cx = cx
        self.cy = cy


def _bar(B: Int, pct: Int) -> String:
    var F = B * pct // 100
    var s = String()
    for _ in range(F):
        s += "="
    if F < B:
        s += ">"
    var n = F + (1 if F < B else 0)
    while n < B:
        s += " "
        n += 1
    return s^


def size_text(n: Int) -> String:
    if n >= 1048576:
        return fixed(Float64(n) / 1048576.0, 1) + " MiB"
    if n >= 1024:
        return fixed(Float64(n) / 1024.0, 0) + " KiB"
    return String(n) + " B"


def draw_progress(mut s: Screen, y: Int, pr: Progress):
    """3.7."""
    var W = s.w
    if pr.recording:
        var pct = min(100, pr.rec_done * 100 // max(pr.rec_total, 1))
        var x = s.put(0, y, "  ◉ rendering [", rgb(200, 80, 80), BG, 0, 0, W)
        x = s.put(x, y, _bar(max(4, W - 22), pct), rgb(0, 200, 100), BG, 0, 0, W)
        _ = s.put(x, y, "] " + pad_left(String(pct), 3) + "%", rgb(160, 160, 180), BG, 0, 0, W)
        return
    if pr.downloading:
        var B = max(4, W - 36)
        var x = s.put(0, y, "  ↓ NAM [", rgb(120, 170, 255), BG, 0, 0, W)
        var action = String("load") if pr.dl_load else String("cache")
        if pr.dl_total > 0:
            var pct = min(100, pr.dl_bytes * 100 // pr.dl_total)
            x = s.put(x, y, _bar(B, pct), rgb(0, 200, 100), BG, 0, 0, W)
            _ = s.put(x, y, "] " + pad_left(String(pct), 3) + "% " + action + " " + pr.dl_name, rgb(160, 160, 180), BG, 0, 0, W)
        else:
            x = s.put(x, y, _bar(B, 0), rgb(0, 200, 100), BG, 0, 0, W)
            _ = s.put(x, y, "] " + size_text(pr.dl_bytes) + " " + action + " " + pr.dl_name, rgb(160, 160, 180), BG, 0, 0, W)
        return
    if pr.last_recording.byte_length() > 0:
        var x = s.put(0, y, "  ◉ ", rgb(200, 80, 80), BG, 0, 0, W)
        _ = s.put(x, y, pr.last_recording, rgb(160, 160, 180), BG, 0, 0, W)
        return
    _ = s.put(0, y, "  m → record cycle to ./maqam-<ts>.mp4", rgb(55, 55, 70), BG, 0, 0, W)


def draw_frame[S: Services](app: App[S], ed: Editor, m: Meter, pb: Playback, pr: Progress,
                            help: List[OvLine], W: Int, H: Int) -> Frame:
    var s = Screen(W, H, INACTIVE_GRAY, BG)
    if app.overlay != OVERLAY_NONE:
        if app.overlay == OVERLAY_HELP:
            draw_overlay(s, help, ed.ov_scroll)
        else:
            draw_overlay(s, registry_overlay_lines(app.reg), ed.ov_scroll)
        return Frame(s^, False, 0, 0)
    var L = layout(H)
    # T
    draw_timeline(s, 0, L.t_y(), W, L.t, app.rows, app.jump_counters, pb,
                  title_text(app.session_name(), app.globals_name()), meter_text(m))
    # C
    var cursor_on = False
    var cx = 0
    var cy = 0
    if L.c > 0:
        var y = L.c_y()
        draw_box(s, 0, y, W, L.c, BORDER)
        draw_title(s, 0, y, W, " cmd ", DIM, 0)
        if L.c >= 3 and W >= 3:
            var x1 = W - 1
            var x = s.put(1, y + 1, "> ", DIM, BG, 0, 1, x1)
            for i in range(len(ed.chars)):
                if i == ed.cursor:
                    x = s.put(x, y + 1, ed.chars[i], BG, CMD, ATTR_BOLD, 1, x1)
                else:
                    x = s.put(x, y + 1, ed.chars[i], CMD, BG, 0, 1, x1)
            if ed.cursor >= len(ed.chars):
                _ = s.put(x, y + 1, " ", BG, CMD, ATTR_BOLD, 1, x1)
            cursor_on = True
            cx = min(3 + text_width(ed.before_cursor()), W - 2)
            cy = y + 1
    # R
    if L.r > 0:
        var y = L.r_y()
        if app.message.byte_length() > 0:
            draw_box(s, 0, y, W, L.r, BORDER)
            draw_title(s, 0, y, W, " response PgUp/PgDn ", DIM, 0)
            if W >= 3 and L.r >= 3:
                var color = ERR if app.message.startswith("✗") else DIM
                var lines = wrap_text(app.message, W - 2)
                for row in range(L.r - 2):
                    var k = ed.msg_scroll + row
                    if k >= len(lines):
                        break
                    _ = s.put(1, y + 1 + row, lines[k], color, BG, 0, 1, W - 1)
        else:
            _ = s.put(0, y, app.status(), DIM, BG, 0, 0, W)
    # P
    if L.p > 0:
        draw_progress(s, L.p_y(), pr)
    return Frame(s^, cursor_on, cx, cy)
