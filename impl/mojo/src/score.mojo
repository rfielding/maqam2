# What the App shows of its state, as text (the drawing is the TUI's): the display source of a row
# (commands.md 9.5, timeline.md 1), the score view given to the LLM (timeline.md 5.6,
# services.md 3.5), a phrase's rhythm cells and ratios (terminal.md 3.4), the status line
# (terminal.md 3.6), the jins registry listing and its colors (tuning.md 3.4, terminal.md 3.8).

from num import trim_end, lower, nbytes, byte_at, substr, all_digits, fixed, round_half_away, join, tokens
from tuning import Registry, Jins, bytes_less, last_token_start
from settings import VcfBank, FxSettings, target_name, wave_name, cab_name, FX_FLANGER, FX_CHORUS, FX_REVERB, FX_DELAY, FX_CAB
from settings import P_FL_RATE, P_FL_FB, P_FL_MIX, P_CH_RATE, P_CH_DEPTH, P_CH_MIX, P_RV_MIX, P_RV_DECAY, P_DL_TIME, P_DL_FB, P_DL_MIX, P_CAB_MIX
from timeline import Row, K_PHRASE, K_JUMP


def display_source(r: Row) -> String:
    """commands.md 9.5 DISPLAYSRC."""
    if r.kind != K_PHRASE or r.repeat <= 1:
        return r.src
    var s = trim_end(r.src)
    if nbytes(s) == 0:
        return r.src + " r" + String(r.repeat)
    var k = last_token_start(s)
    var last = lower(substr(s, k, nbytes(s)))
    if nbytes(last) >= 2 and byte_at(last, 0) == 114 and all_digits(substr(last, 1, nbytes(last))):
        return r.src
    if last == "r":
        return trim_end(substr(s, 0, k)) + " r" + String(r.repeat)
    return r.src + " r" + String(r.repeat)


def rhythm_cells(r: Row) -> String:
    """terminal.md 3.4: one cell per subdivision, X a kick, . a snare."""
    var s = String()
    for k in r.bar.ev_kick:
        s += "X" if k else "."
    return s^


def ratios_text(r: Row) -> String:
    """terminal.md 3.4: the ratios of each jins joined by ` | `."""
    return join(r.bar.ratio_texts, " | ")


def score_view(rows: List[Row]) -> String:
    """timeline.md 5.6 / services.md 3.5."""
    if len(rows) == 0:
        return String("score is empty; time steps are sounding phrase repeat passes, not timeline rows")
    var lines = List[String]()
    var step = 0
    for r in rows:
        var head = String(r.id) + ": " + display_source(r) + "  ["
        if r.kind == K_JUMP:
            lines.append(head + "jump row; restarts at id " + String(r.target) + " for " + String(r.times) + " passes; consumes no sounding time step]")
        elif r.kind == K_PHRASE:
            var rep = max(r.repeat, 1)
            var g = String()
            for x in r.bar.groups:
                g += String(x)
            lines.append(head + "time steps " + String(step) + ".." + String(step + rep - 1) + "; " + String(rep) + " repeat pass(es); rhythm groups " + g + "; " + String(r.bar.total) + " subdivisions per pass]")
            step += rep
        else:
            lines.append(head + "control row; consumes no sounding time step]")
    return join(lines, "\n")


def _vcf_status(bank: VcfBank, t: Int) -> String:
    ref s = bank.s[t]
    return target_name(t) + ":" + fixed(Float64(s.cutoff), 0) + "/" + fixed(Float64(s.res), 2) + "/" + fixed(Float64(s.drive), 1) + "/" + wave_name(s.wave)


def status_line(paused: Bool, bpm: Float64, sus: Float64, bank: VcfBank, fx: FxSettings, vol: Float32, rows: Int) -> String:
    """terminal.md 3.6: the line shown when the App holds no message (unclipped)."""
    from num import short64
    var vcf = String()
    if bank.s[0].enabled:
        vcf = _vcf_status(bank, 0)
    else:
        var parts = List[String]()
        for t in range(1, 6):
            if bank.s[t].enabled:
                parts.append(_vcf_status(bank, t))
        vcf = join(parts, " ") if len(parts) > 0 else String("off")
    var fxp = List[String]()
    if fx.on[FX_FLANGER]:
        fxp.append("flg:" + fixed(Float64(fx.v[P_FL_RATE]), 2) + "/" + fixed(Float64(fx.v[P_FL_FB]), 2) + "/" + fixed(Float64(fx.v[P_FL_MIX]), 2))
    if fx.on[FX_CHORUS]:
        fxp.append("chr:" + fixed(Float64(fx.v[P_CH_RATE]), 2) + "/" + fixed(Float64(fx.v[P_CH_DEPTH]), 2) + "/" + fixed(Float64(fx.v[P_CH_MIX]), 2))
    if fx.on[FX_REVERB]:
        fxp.append("rev:" + fixed(Float64(fx.v[P_RV_MIX]), 2) + "/" + fixed(Float64(fx.v[P_RV_DECAY]), 2))
    if fx.on[FX_DELAY]:
        fxp.append("delay:" + fixed(Float64(fx.v[P_DL_TIME]), 2) + "/" + fixed(Float64(fx.v[P_DL_FB]), 2) + "/" + fixed(Float64(fx.v[P_DL_MIX]), 2))
    if fx.on[FX_CAB]:
        fxp.append("cab:" + cab_name(fx.model) + "/" + fixed(Float64(fx.v[P_CAB_MIX]), 2))
    var fxs = join(fxp, " ") if len(fxp) > 0 else String("off")
    var p = String("⏸ PAUSED  ") if paused else String()
    return "  " + p + "BPM:" + short64(bpm) + " sus:" + fixed(sus, 1) + "s vcf:" + vcf + " fx:" + fxs + " vol:" + fixed(Float64(vol), 2) + " phrases:" + String(rows) + "  [?] help  [z] sound  [z id] jump"


struct Rgb(Copyable, Movable):
    var r: Int
    var g: Int
    var b: Int

    def __init__(out self, r: Int, g: Int, b: Int):
        self.r = r
        self.g = g
        self.b = b


def _c(x: Float64) -> Int:
    var v = Int(round_half_away(x))
    return max(0, min(v, 255))


def jins_color(j: Jins) -> Rgb:
    """tuning.md 3.4."""
    var key = String()
    for i in range(len(j.p)):
        if i > 0:
            key += "|"
        key += String(j.p[i]) + "/" + String(j.q[i])
    var h: UInt32 = 2166136261
    for b in key.as_bytes():
        h = h * 16777619
        h = h ^ UInt32(b)
    var pr: List[Int] = [188, 58, 72, 188, 120, 48, 196, 150]
    var pg: List[Int] = [72, 136, 116, 136, 86, 154, 92, 124]
    var pb: List[Int] = [84, 92, 184, 52, 188, 154, 44, 60]
    var i = Int(h % 8)
    var bump = Float64(Int((h >> 8) % 23) - 11)
    return Rgb(_c(Float64(pr[i]) + bump), _c(Float64(pg[i]) - bump * 0.4), _c(Float64(pb[i]) + bump * 0.2))


def registry_sorted(reg: Registry) -> List[Int]:
    """Entry indices sorted by name in byte order (tuning.md 3.4)."""
    var idx = List[Int]()
    for i in range(len(reg.entries)):
        idx.append(i)
    for i in range(1, len(idx)):
        var k = i
        while k > 0 and bytes_less(reg.entries[idx[k]].name, reg.entries[idx[k - 1]].name):
            var t = idx[k]
            idx[k] = idx[k - 1]
            idx[k - 1] = t
            k -= 1
    return idx^


def registry_lines(reg: Registry) -> List[String]:
    """terminal.md 3.8 jins registry overlay text, without colors (line 6 onwards: name padded to
    14 then the ratios joined by two spaces)."""
    var out = List[String]()
    out.append(String("  maqam-live — jins registry"))
    out.append(String("  Esc closes, Up/Down scroll"))
    out.append(String())
    out.append(String("  audition <Name>|<root> <Name>[, ...]   create <Name> <p/q> …   delete <Name>   ls"))
    out.append(String())
    for i in registry_sorted(reg):
        ref j = reg.entries[i]
        var name = j.name
        while nbytes(name) < 14:
            name += " "
        var parts = List[String]()
        for k in range(len(j.p)):
            parts.append(String(j.p[k]) + "/" + String(j.q[k]))
        out.append("  " + name + join(parts, "  "))
    return out^
