# The overlays (terminal.md 3.8): the help (docs/help.md and the language reference) and the jins
# registry, each a full-screen box of styled lines, clipped and scrolled.

from num import trim_end
from screen import Screen, ATTR_BOLD, ATTR_UNDERLINE, rgb
from score import registry_sorted, jins_color
from tuning import Registry
from draw_layout import BG, ACCENT, DIM, draw_box
from screen_help_doc import help_doc_lines
from command_reference import language_reference_lines
from screen_width import pad_right


@fieldwise_init
struct OvLine(Copyable, Movable):
    """One overlay line: its text after the two-space prefix, in up to two styled parts (the
    jins registry's name and ratios share a color; the second part is empty elsewhere)."""
    var text: String
    var fg: UInt32
    var attr: UInt8
    var text2: String
    var attr2: UInt8


def _l(text: String, fg: UInt32, attr: UInt8) -> OvLine:
    return OvLine(text, fg, attr, String(), 0)


def help_lines() -> List[OvLine]:
    var out = List[OvLine]()
    out.append(_l("maqam-live — README", ACCENT, ATTR_BOLD | ATTR_UNDERLINE))
    out.append(_l("Esc closes, Up/Down scroll", DIM, 0))
    out.append(_l("", ACCENT, 0))
    for raw in help_doc_lines():
        var ln = trim_end(raw)
        if ln == "```":
            continue
        if ln.startswith("!["):
            out.append(_l(ln, DIM, 0))
        elif ln.startswith("### "):
            out.append(_l(String(ln[byte=4:]), ACCENT, ATTR_BOLD))
        elif ln.startswith("## ") or ln.startswith("# "):
            var b = ln.as_bytes()
            var i = 0
            while i < len(b) and (b[i] == 35 or b[i] == 32 or b[i] == 9):
                i += 1
            out.append(_l(trim_end(String(ln[byte=i:])), ACCENT, ATTR_BOLD | ATTR_UNDERLINE))
        elif ln.startswith("- "):
            out.append(_l(ln, DIM, 0))
        else:
            out.append(_l(ln, ACCENT, 0))
    out.append(_l("", ACCENT, 0))
    for ln in language_reference_lines():
        if ln.endswith(":"):
            out.append(_l(ln, ACCENT, ATTR_BOLD | ATTR_UNDERLINE))
        elif ln.startswith("- ") or ln.startswith("  - ") or ln.startswith("  note:"):
            out.append(_l(ln, DIM, 0))
        else:
            out.append(_l(ln, ACCENT, 0))
    return out^


def registry_overlay_lines(reg: Registry) -> List[OvLine]:
    var out = List[OvLine]()
    out.append(_l("maqam-live — jins registry", ACCENT, ATTR_BOLD | ATTR_UNDERLINE))
    out.append(_l("Esc closes, Up/Down scroll", DIM, 0))
    out.append(_l("", ACCENT, 0))
    out.append(_l("audition <Name>|<root> <Name>[, ...]   create <Name> <p/q> …   delete <Name>   ls", rgb(0, 160, 0), 0))
    out.append(_l("", ACCENT, 0))
    for i in registry_sorted(reg):
        ref j = reg.entries[i]
        var c = jins_color(j)
        var ratios = String()
        for k in range(len(j.p)):
            if k > 0:
                ratios += "  "
            ratios += String(j.p[k]) + "/" + String(j.q[k])
        out.append(OvLine(pad_right(j.name, 14), rgb(c.r, c.g, c.b), ATTR_BOLD, ratios, 0))
    return out^


def draw_overlay(mut s: Screen, lines: List[OvLine], scroll: Int):
    var w = s.w
    var h = s.h
    draw_box(s, 0, 0, w, h, ACCENT)
    if w < 3 or h < 3:
        return
    var x1 = w - 1
    for row in range(h - 2):
        var k = scroll + row
        if k >= len(lines):
            break
        ref ln = lines[k]
        var x = s.put(1, 1 + row, "  ", ACCENT, BG, 0, 1, x1)
        x = s.put(x, 1 + row, ln.text, ln.fg, BG, ln.attr, 1, x1)
        if ln.text2.byte_length() > 0:
            _ = s.put(x, 1 + row, ln.text2, ln.fg, BG, ln.attr2, 1, x1)
