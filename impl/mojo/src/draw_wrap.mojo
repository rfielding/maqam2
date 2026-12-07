# Word wrapping of the response box (terminal.md 3.6): each `\n` starts a new line; a line wider
# than the interior is broken greedily at whitespace; a word longer than the interior starts a
# line of its own and is cut by cell width into pieces that each fill a line, the text after it
# continuing on the line of its last piece; whitespace at a break is dropped, leading whitespace
# of a source line is kept.

from screen_width import cp_width
from num import is_ws_cp


struct Run(Copyable, Movable):
    var text: String
    var width: Int
    var ws: Bool

    def __init__(out self, text: String, width: Int, ws: Bool):
        self.text = text
        self.width = width
        self.ws = ws


def _runs(line: String) -> List[Run]:
    var out = List[Run]()
    for cp in line.codepoints():
        var c = cp.to_u32()
        var ws = is_ws_cp(c)
        var w = cp_width(c)
        if len(out) > 0 and out[len(out) - 1].ws == ws:
            out[len(out) - 1].text += String(cp)
            out[len(out) - 1].width += w
        else:
            out.append(Run(String(cp), w, ws))
    return out^


def wrap_text(text: String, width: Int) -> List[String]:
    var out = List[String]()
    if width <= 0:
        return out^
    for src in text.split("\n"):
        var runs = _runs(String(src))
        var cur = String()
        var cw = 0
        var only_lead = True     # cur holds nothing but the source line's leading whitespace
        var pending = String()   # whitespace before the next word
        var pw = 0
        var first = True
        for r in runs:
            if r.ws:
                if first:
                    cur = r.text
                    cw = r.width
                else:
                    pending = r.text
                    pw = r.width
                first = False
                continue
            first = False
            if cw + pw + r.width <= width:
                cur += pending + r.text
                cw += pw + r.width
                only_lead = False
            elif r.width <= width:
                if not only_lead:
                    out.append(cur)
                cur = r.text
                cw = r.width
                only_lead = False
            else:
                if not only_lead:
                    out.append(cur)
                # cut the long word into pieces by cell width
                var piece = String()
                var piw = 0
                for cp in r.text.codepoints():
                    var w = cp_width(cp.to_u32())
                    if piw + w > width and piw > 0:
                        out.append(piece)
                        piece = String()
                        piw = 0
                    piece += String(cp)
                    piw += w
                cur = piece
                cw = piw
                only_lead = False
            pending = String()
            pw = 0
        if pw > 0 and cw + pw <= width:
            cur += pending
        out.append(cur)
    return out^
