# Recording to MP4, the score side (services.md 1.1-1.4): parsing `m`/`m<N>`, the preconditions
# the App checks before a worker starts (1.2 steps 1-4; step 5 is ffmpeg.mojo), the start
# settings (1.3) and the expansion of one cycle into occurrences and the sequence of entries
# (1.4), with the bar lengths that fix the WAV's frame count (1.5).

from std.math import floor
from num import nbytes, trim, lower, tokens, parse_uint, round_half_away, fixed
from timeline import Row, start_settings, K_PHRASE, K_JUMP, K_BPM, K_SUS, K_VCF, K_FX, K_STOP
from settings import VcfBank, FxSettings, apply_vcf, apply_fx

comptime REC_SR = 44100
comptime REC_MAX_SAMPLES = 26460000     # 600 s at 44100 Hz
comptime EXPAND_MAX_STEPS = 10000000


# ---------------------------------------------------------------- 1.1 parsing

def record_cycles(line: String, mut is_record: Bool) -> Int:
    """1.1: N for a record command (is_record), N = 0 → 1; `ma…` is not a record command."""
    var t = trim(line)
    is_record = False
    if t == "m":
        is_record = True
        return 1
    var tk = tokens(t)
    if len(tk) == 0:
        return 1
    var t0 = lower(tk[0])
    if not t0.startswith("m") or t0.startswith("ma"):
        return 1
    is_record = True
    var ns = String(t0[byte=1:nbytes(t0)]) if nbytes(t0) > 1 else (tk[1] if len(tk) > 1 else String())
    var ok = False
    var n = parse_uint(ns, ok)
    if not ok or nbytes(ns) == 0:
        return 1
    if n == 0:
        return 1
    if n > 1000000:
        return 1000000
    return Int(n)


def rendering_message(n: Int) -> String:
    return "◉ rendering " + String(n) + "×…"


# ---------------------------------------------------------------- 1.4 expansion

struct Occurrence(Copyable, Movable):
    var pos: Int
    var bpm: Float64
    var sus: Float64
    var bank: VcfBank
    var fx: FxSettings
    var vcf_gen: Int
    var fx_gen: Int
    var arrived: Int            # jump id, -1 none
    var snap_counter: List[Int] # per row position (jump rows meaningful)

    def __init__(out self, pos: Int, bpm: Float64, sus: Float64, var bank: VcfBank, var fx: FxSettings, vg: Int, fg: Int, arrived: Int, var snap: List[Int]):
        self.pos = pos
        self.bpm = bpm
        self.sus = sus
        self.bank = bank^
        self.fx = fx^
        self.vcf_gen = vg
        self.fx_gen = fg
        self.arrived = arrived
        self.snap_counter = snap^


def _pos_of(rows: List[Row], id: Int, missing: Int) -> Int:
    for i in range(len(rows)):
        if rows[i].id == id:
            return i
    return missing


def expand_cycle(rows: List[Row]) -> List[Occurrence]:
    var out = List[Occurrence]()
    var n = len(rows)
    if n == 0:
        return out^
    var st = start_settings(rows)
    var bpm = st.bpm
    var sus = st.sus
    var bank = st.bank.copy()
    var fx = st.fx.copy()
    var vg = 0
    var fg = 0
    var counters = List[Int](length=n, fill=0)
    var arrived = -1
    var cur = 0
    var steps = 0
    while steps < EXPAND_MAX_STEPS and len(out) < n * 512 + 1:
        steps += 1
        if cur >= n:
            break
        ref r = rows[cur]
        if r.kind == K_JUMP:
            var T = min(_pos_of(rows, r.target, 0), n - 1)
            if r.times == 0:
                cur = T
                arrived = r.id
                continue
            var c = counters[cur] + 1
            if c < max(r.times, 1):
                counters[cur] = c
                cur = T
                arrived = r.id
            else:
                counters[cur] = 0
                var f = _pos_of(rows, r.fail, -1) if r.fail >= 0 else -1
                cur = f if f >= 0 else cur + 1
            continue
        if r.kind != K_PHRASE:
            if r.kind == K_STOP:
                break
            var err = String()
            if r.kind == K_BPM:
                bpm = r.num
            elif r.kind == K_SUS:
                sus = r.num
            elif r.kind == K_VCF:
                var b = bank.copy()
                if apply_vcf(b, r.vcf, err, True) >= 0:
                    bank = b^
                    vg += 1
            elif r.kind == K_FX:
                if apply_fx(fx, r.fx, err):
                    fg += 1
            cur += 1
            continue
        out.append(Occurrence(cur, bpm, sus, bank.copy(), fx.copy(), vg, fg, arrived, counters.copy()))
        arrived = -1
        cur += 1
    return out^


struct Entry(Copyable, Movable):
    var occ: Int        # index into the cycle's occurrences
    var cycle: Int      # 0-based cycle number
    var play: Int       # 0 … repeat−1
    var start: Int      # first sample (sum of the bar lengths before it)
    var bars: Int       # bar length bs in samples
    var sub: Float64    # subdivision length in samples

    def __init__(out self, occ: Int, cycle: Int, play: Int, start: Int, bars: Int, sub: Float64):
        self.occ = occ
        self.cycle = cycle
        self.play = play
        self.start = start
        self.bars = bars
        self.sub = sub


def sub_samples(bpm: Float64) -> Float64:
    return Float64(REC_SR) * 60.0 / (bpm * 2.0)


def bar_samples(bpm: Float64, total_subdivs: Int) -> Int:
    return max(1, Int(round_half_away(sub_samples(bpm) * Float64(total_subdivs))))


struct Sequence(Movable):
    var occs: List[Occurrence]
    var entries: List[Entry]
    var per_cycle: Int        # entries per cycle (E)
    var cycles: Int
    var bar_frames: Int       # sum of the bar lengths
    var tail_frames: Int
    var tail_sus: Float64

    def __init__(out self):
        self.occs = List[Occurrence]()
        self.entries = List[Entry]()
        self.per_cycle = 0
        self.cycles = 1
        self.bar_frames = 0
        self.tail_frames = 0
        self.tail_sus = 1.25

    def total_frames(self) -> Int:
        return self.bar_frames + self.tail_frames


def build_sequence(rows: List[Row], n_cycles: Int) -> Sequence:
    """The sequence for N cycles and its lengths (stops counting at the 600 s bound + 1 so a
    huge N cannot run away; the precondition then rejects it)."""
    var s = Sequence()
    s.occs = expand_cycle(rows)
    s.cycles = n_cycles
    if len(s.occs) == 0:
        return s^
    s.tail_sus = s.occs[len(s.occs) - 1].sus
    s.tail_frames = Int(floor(Float64(REC_SR) * (s.tail_sus + 1.0)))
    var pos = 0
    for c in range(n_cycles):
        for oi in range(len(s.occs)):
            ref o = s.occs[oi]
            ref r = rows[o.pos]
            var reps = max(r.repeat, 1)
            var bs = bar_samples(o.bpm, r.bar.total)
            for q in range(reps):
                s.entries.append(Entry(oi, c, q, pos, bs, sub_samples(o.bpm)))
                pos += bs
            if pos + s.tail_frames > REC_MAX_SAMPLES:
                s.bar_frames = pos
                if c == 0:
                    s.per_cycle = len(s.entries)
                return s^
        if c == 0:
            s.per_cycle = len(s.entries)
    s.bar_frames = pos
    return s^


# ---------------------------------------------------------------- 1.2 preconditions 1-4

def record_precheck(rows: List[Row], n_cycles: Int, busy: Bool) -> String:
    """The rejection message of 1.2 steps 1-4, or empty."""
    if busy:
        return String("✗ already rendering")
    if len(rows) == 0:
        return String("✗ nothing to record; add a phrase first, then run m again")
    var seq = build_sequence(rows, n_cycles)
    if len(seq.occs) == 0:
        return String("✗ no musical phrases to render; add a non-control phrase first, then run m again")
    var L = seq.total_frames()
    if L > REC_MAX_SAMPLES:
        return "✗ recording too long: " + fixed(too_long_seconds(rows, n_cycles), 1) + " s exceeds the 600 s limit; record fewer cycles or shorter phrases, then run m again"
    return String()


def too_long_seconds(rows: List[Row], n_cycles: Int) -> Float64:
    """L/44100 for the full N cycles (computed arithmetically, never materialized)."""
    var occs = expand_cycle(rows)
    var per = 0
    for o in occs:
        ref r = rows[o.pos]
        per += max(r.repeat, 1) * bar_samples(o.bpm, r.bar.total)
    var tail = Int(floor(Float64(REC_SR) * (occs[len(occs) - 1].sus + 1.0)))
    return Float64(per * n_cycles + tail) / Float64(REC_SR)
