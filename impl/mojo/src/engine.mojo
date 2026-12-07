# The audio engine: playback (timeline.md 4), spawning (synthesis.md 3), the per-frame order
# (synthesis.md 9) and the output callback's mix (signal-chain.md 4). Commands are applied between
# blocks (signal-chain.md 7). Everything the frame loop touches is allocated by the constructor
# or by commands applied before the first block; process_block allocates nothing (the onset
# record, used only by the offline render, appends into a list reserved up front).

from std.math import floor
from num import clampf, round_half_away
from rng import Rng
from tuning import Bar
from settings import (
    VcfBank, VcfSetting, FxSettings, SymChange, apply_vcf, apply_fx_into,
    WAVE_MIC, P_FL_RATE, P_FL_DEPTH, P_FL_DELAY, P_FL_FB, P_FL_MIX, P_CH_RATE, P_CH_DEPTH,
    P_CH_DELAY, P_CH_MIX, P_RV_MIX, P_RV_DECAY, P_DL_TIME, P_DL_FB, P_DL_MIX, P_CAB_MIX,
    FX_FLANGER, FX_CHORUS, FX_REVERB, FX_DELAY, FX_CAB, ROUTE_LEFT, ROUTE_RIGHT, NAM_ON, NAM_OFF,
    NAM_GAIN, NAM_INPUT, NAM_LOAD, NAM_PIN, NAM_TONE3000,
)
from timeline import (
    Row, AudioCmd, start_settings, K_PHRASE, K_JUMP, K_BPM, K_SUS, K_VCF, K_FX, K_VOL, K_DRY, K_NAM, K_SYM, K_STOP,
    A_ADD_PHRASE, A_SET_BPM, A_SET_SUSTAIN, A_SET_VCF, A_SET_FX, A_SET_SYMPATHETICS,
    A_SET_SYM_DECAY, A_SET_SYM_GAIN, A_SET_SYMPATHETIC, A_SET_NAM_ENABLED, A_SET_NAM_GAIN,
    A_SET_NAM_INPUT, A_CLEAR, A_INSERT_PHRASE, A_REPLACE_PHRASE, A_REMOVE_PHRASE,
    A_SET_VCF_BANK, A_SET_FX_SETTINGS, A_SET_NAM_MODEL, A_CLEAR_NAM_MODEL, A_RESET_SESSION_STATE,
    A_ROTATE, A_MOVE_PHRASE, A_SET_VOL, A_SET_BUS_VOL, A_SET_DRY, A_SET_PAUSED, A_SET_CUR_PHRASE,
    A_QUEUE_NEXT_PHRASE,
)
from synth import (
    Voice, Pool, SymBank, make_voice, sample_voice, default_gain, V_KANUN, V_BASS, V_KICK,
    V_SNARE, V_CRASH, V_PCT, WAVE_NONE,
)
from dsp import StereoFilter, Flanger, Chorus, PingPong, Reverb, Cabinet, soft_clip
from nam import NamModel
from audio_published import NAM_STATUS_NONE, NAM_STATUS_ON, NAM_STATUS_BYPASS

comptime ROW_CAP = 4096   # timeline.md 8: rows in the timeline

comptime M_NONE = 0
comptime M_PHRASE_START = 1
comptime M_TURNAROUND = 2
comptime M_LOOP_WARNING = 3
comptime M_PHRASE_CHANGE = 4

comptime BUS_DRY = 0
comptime BUS_BASS = 2
comptime BUS_KANUN = 3
comptime BUS_DRUMS = 4

comptime T_ALL = 0
comptime T_MIC = 1
comptime T_BASS = 2
comptime T_KANUN = 3
comptime T_DRUMS = 4
comptime T_SYM = 5


def bus_name(b: Int) -> String:
    if b == BUS_BASS:
        return "bass"
    if b == BUS_KANUN:
        return "kanun"
    if b == BUS_DRUMS:
        return "drums"
    return "dry"


def slot_of(kind: Int) -> Int:
    """The routing slot (synthesis.md 1): kanun, bass, drums (kick), or -1."""
    if kind == V_KANUN:
        return T_KANUN
    if kind == V_BASS:
        return T_BASS
    if kind == V_KICK:
        return T_DRUMS
    return -1


def snap(x: Float64, scale: List[Float64]) -> Float64:
    """synthesis.md 3.2: the nearest octave transposition of a scale tone (ratio distance)."""
    if len(scale) == 0:
        return x
    var best = x
    var bestd: Float64 = 0.0
    var first = True
    for f in scale:
        for k in range(-2, 3):
            var c = f
            if k == -2:
                c = f * 0.25
            elif k == -1:
                c = f * 0.5
            elif k == 1:
                c = f * 2.0
            elif k == 2:
                c = f * 4.0
            var d = max(c / x, x / c)
            if first or d < bestd:
                best = c
                bestd = d
                first = False
    return best


struct Engine(Movable):
    var sr: Float64
    var sr32: Float32
    # playback (timeline.md 4.1)
    var rows: List[Row]
    var passes: List[Int]
    var pos: List[Int]
    var last: List[Int]
    var counters: List[Int]
    var cur: Int
    var queued: Int
    var bpm: Float64
    var sus: Float64
    var paused: Bool
    # settings
    var bank: VcfBank
    var fx: FxSettings
    var fx_scratch: FxSettings
    var rev_was_on: Bool
    var vol: Float32
    var bus_vol: List[Float32]
    var dry_pct: Float32
    # synthesis
    var E: Rng
    var R: Rng
    var pool: Pool
    var sym: SymBank
    var tuned_id: Int
    # signal chain
    var filters: List[StereoFilter]
    var flanger: Flanger
    var chorus: Chorus
    var pingpong: PingPong
    var reverb: Reverb
    var cab: Cabinet
    # NAM (nam.md 7)
    var nam: NamModel
    var nam_loaded: Bool
    var nam_enabled: Bool
    var nam_gain: Float32
    var nam_route: Int
    var nam_buf: List[Float32]
    var has_input: Bool
    var nam_held: Bool        # self.nam holds a built model (loaded, or dropped and not yet handed back)
    var nam_dirty: Bool       # NAM active/status changed since the last publication (8)
    var nam_rows: Bool        # N rows reached in playback change NAM (live; the hooks keep them inert)
    # live: rows released by Clear wait here (moved, never freed in the callback) and are reused
    var live: Bool
    var hold: Bool            # the sequencer not started: no step, no spawn (the priming block, 6.4)
    var spare: List[Row]
    var bank_default: VcfBank
    var fx_default: FxSettings
    # meters (signal-chain.md 8): peaks since the last publication, published every 10 * sr frames
    var peak_l: Float32
    var peak_r: Float32
    var peak_nam: Float32
    var meter_frames: Int
    var meter_period: Int
    var meter_ready: Bool
    var pub_l: Float32
    var pub_r: Float32
    var pub_nam: Float32
    var last_live: Float32
    # look-ahead at the last phrase step and jump counter changes (timeline.md 4.6)
    var pub_next: Int
    var pub_exit: Int
    var jumps_dirty: Bool
    var jump_last_id: Int
    var jump_last_value: Int
    # per frame
    var frame: Int
    var ev: Bool
    var ev_hz: Float64
    var ev_kick: Bool
    var milestone: Int
    var stepped: Int   # id of the phrase row stepped this frame, -2 a control frame, -1 none
    # the onset record (render only)
    var record: Bool
    var on_frame: List[Int]
    var on_kind: List[Int]
    var on_bus: List[Int]
    var on_freq: List[Float64]
    # test seam (signal-chain.md C19, C23, C24 "inject the bus sums"): added to the voices' dry
    # pair and bus pairs of every frame while `inject` is set; never set outside the tests
    var inject: Bool
    var inj_dry_l: Float32
    var inj_dry_r: Float32
    var inj_bus_l: SIMD[DType.float32, 8]
    var inj_bus_r: SIMD[DType.float32, 8]

    def __init__(out self, sr: Float64, max_block: Int):
        self.sr = sr
        self.sr32 = Float32(sr)
        self.rows = List[Row]()
        self.passes = List[Int]()
        self.pos = List[Int]()
        self.last = List[Int]()
        self.counters = List[Int]()
        self.cur = 0
        self.queued = -1
        self.bpm = 120.0
        self.sus = 1.25
        self.paused = False
        self.bank = VcfBank()
        self.fx = FxSettings()
        self.fx_scratch = FxSettings()
        self.rev_was_on = False
        self.vol = 1.0
        self.bus_vol = List[Float32](length=6, fill=1.0)
        self.dry_pct = 0.0
        self.E = Rng()
        self.R = Rng()
        self.pool = Pool()
        self.sym = SymBank(sr)
        self.tuned_id = -2
        self.filters = List[StereoFilter]()
        for _ in range(6):
            self.filters.append(StereoFilter(Float32(sr)))
        self.flanger = Flanger(Float32(sr))
        self.chorus = Chorus(Float32(sr))
        self.pingpong = PingPong(Float32(sr))
        self.reverb = Reverb(sr)
        self.cab = Cabinet(Float32(sr))
        self.nam = NamModel()
        self.nam_loaded = False
        self.nam_enabled = False
        self.nam_gain = 1.0
        self.nam_route = 2
        self.nam_buf = List[Float32](length=max(max_block, 1), fill=0.0)
        self.has_input = False
        self.nam_held = False
        self.nam_dirty = False
        self.nam_rows = False
        self.live = False
        self.hold = False
        self.spare = List[Row]()
        self.bank_default = VcfBank()
        self.fx_default = FxSettings()
        self.peak_l = 0.0
        self.peak_r = 0.0
        self.peak_nam = 0.0
        self.meter_frames = 0
        self.meter_period = max(Int(10.0 * sr), 1)
        self.meter_ready = False
        self.pub_l = 0.0
        self.pub_r = 0.0
        self.pub_nam = 0.0
        self.last_live = 0.0
        self.pub_next = -1
        self.pub_exit = -1
        self.jumps_dirty = False
        self.jump_last_id = -1
        self.jump_last_value = 0
        self.frame = 0
        self.ev = False
        self.ev_hz = 0.0
        self.ev_kick = False
        self.milestone = M_NONE
        self.stepped = -1
        self.record = False
        self.on_frame = List[Int]()
        self.on_kind = List[Int]()
        self.on_bus = List[Int]()
        self.on_freq = List[Float64]()
        self.inject = False
        self.inj_dry_l = 0.0
        self.inj_dry_r = 0.0
        self.inj_bus_l = SIMD[DType.float32, 8](0)
        self.inj_bus_r = SIMD[DType.float32, 8](0)
        self.receive_fx()

    # ------------------------------------------------------------ commands (signal-chain.md 7)

    def receive_fx(mut self):
        """signal-chain.md 2.1: the processors receive the current settings."""
        self.pingpong.set_time(self.fx.v[P_DL_TIME])
        self.reverb.set_decay(self.fx.v[P_RV_DECAY])
        var on = self.fx.on[FX_REVERB]
        if on and not self.rev_was_on:
            self.reverb.clear()
        self.rev_was_on = on
        if self.fx.model != self.cab.model:
            self.cab.build(self.fx.model)
            self.cab.clear_history()

    def set_all_filters(mut self):
        for t in range(6):
            self.filters[t].set(self.bank.s[t].cutoff, self.bank.s[t].res, self.bank.s[t].drive)

    def clear(mut self):
        """Clear: timeline, voices, jump counters and queued dropped. Live, the rows move to
        `spare` (reused by later adds; their memory is released off the audio thread)."""
        if self.live:
            while len(self.rows) > 0:
                self.spare.append(self.rows.pop())
        self.rows.clear()
        self.passes.clear()
        self.pos.clear()
        self.last.clear()
        self.counters.clear()
        self.cur = 0
        self.queued = -1
        self.pool.clear()

    def reset_session_state(mut self):
        """ResetSessionState (signal-chain.md 7), in place: nothing allocated or freed. A dropped
        NAM model stays in self.nam (nam_held) until it is handed back off the audio thread."""
        self.nam_loaded = False
        self.nam_enabled = False
        self.nam_gain = 1.0
        self.nam_route = 2
        self.nam_dirty = True
        self.sym.reset()
        self.tuned_id = -2
        for t in range(6):
            self.bank.s[t] = self.bank_default.s[t].copy()
        self.bank.focus = self.bank_default.focus
        for t in range(6):
            self.filters[t] = StereoFilter(self.sr32)
        self.fx_default.copy_into(self.fx)
        self.flanger.clear()
        self.chorus.clear()
        self.pingpong.clear()
        self.reverb.clear()
        self.rev_was_on = False
        self.receive_fx()
        self.dry_pct = 0.0

    def add_phrase(mut self, var row: Row):
        self.rows.append(row^)
        self.passes.append(0)
        self.pos.append(0)
        self.last.append(-1)
        self.counters.append(0)

    def set_cur_phrase(mut self, p: Int):
        for i in range(len(self.rows)):
            self.passes[i] = 0
            self.pos[i] = 0
            self.last[i] = -1
        self.cur = p

    def set_bank(mut self, b: VcfBank):
        """SetVcfBank: the bank replaced element by element (no allocation); all six filters set."""
        for t in range(min(len(b.s), len(self.bank.s))):
            self.bank.s[t] = b.s[t].copy()
        self.bank.focus = b.focus
        self.set_all_filters()

    def set_fx_settings(mut self, f: FxSettings):
        f.copy_into(self.fx)
        self.receive_fx()

    def apply_vcf_change(mut self, row: Row):
        var err = String()
        var t = apply_vcf(self.bank, row.vcf, err, True)
        if t >= 0:
            self.filters[t].set(self.bank.s[t].cutoff, self.bank.s[t].res, self.bank.s[t].drive)

    def apply_fx_change(mut self, row: Row):
        var err = String()
        if apply_fx_into(self.fx_scratch, self.fx, row.fx, err, True):
            self.fx_scratch.copy_into(self.fx)
            self.receive_fx()

    def set_nam_model(mut self, var m: NamModel):
        """SetNamModel: installs a loaded model; NAM enabled."""
        self.nam = m^
        self.nam.reset()
        self.nam_loaded = True
        self.nam_enabled = True
        self.nam_held = True
        self.nam_dirty = True

    def install_model_swap(mut self, mut m: NamModel):
        """SetNamModel on the audio thread (nam.md 7.1): the model in `m` is installed in O(1) by
        a swap; `m` then holds the previous model (or an empty one), to be handed back."""
        swap(self.nam, m)
        self.nam.reset()
        self.nam_loaded = True
        self.nam_enabled = True
        self.nam_held = True
        self.nam_dirty = True

    def take_dropped_model(mut self, mut dst: NamModel) -> Bool:
        """Moves a model that is no longer loaded (ClearNamModel, ResetSessionState) into `dst`
        (which gives its empty model in exchange); False when there is none."""
        if not self.nam_held or self.nam_loaded:
            return False
        swap(self.nam, dst)
        self.nam_held = False
        return True

    def nam_status(self) -> Int:
        """signal-chain.md 7: 0 no model, 1 enabled, 5 bypassed."""
        if not self.nam_loaded:
            return NAM_STATUS_NONE
        return NAM_STATUS_ON if self.nam_enabled else NAM_STATUS_BYPASS

    # ------------------------------------------------------------ live: rows moved, never copied

    def prepare_live(mut self):
        """Before the device starts: room for ROW_CAP rows in every playing list, and ROW_CAP
        spare rows whose storage AddPhrase swaps the command's row into (so the callback appends
        and removes rows without allocating or freeing)."""
        self.live = True
        self.nam_rows = True
        self.rows.reserve(ROW_CAP + 1)
        self.passes.reserve(ROW_CAP + 1)
        self.pos.reserve(ROW_CAP + 1)
        self.last.reserve(ROW_CAP + 1)
        self.counters.reserve(ROW_CAP + 1)
        self.spare.reserve(ROW_CAP + 1)
        while len(self.spare) + len(self.rows) < ROW_CAP:
            self.spare.append(Row(K_STOP, 0, ""))

    def add_row_swap(mut self, mut row: Row) -> Bool:
        """AddPhrase: `row`'s contents become the new last row; `row` receives a spare row's old
        contents. False (nothing changes) when the timeline is at its bound."""
        if len(self.spare) == 0 or len(self.rows) >= ROW_CAP:
            return False
        var r = self.spare.pop()
        swap(r, row)
        self.rows.append(r^)
        self.passes.append(0)
        self.pos.append(0)
        self.last.append(-1)
        self.counters.append(0)
        return True

    def insert_row_swap(mut self, at: Int, mut row: Row) -> Bool:
        """InsertPhrase(pos, row) (timeline.md 3.3): inserted before index `pos` (the end when
        beyond it); the current row keeps playing."""
        if len(self.spare) == 0 or len(self.rows) >= ROW_CAP:
            return False
        var p = max(0, min(at, len(self.rows)))
        var r = self.spare.pop()
        swap(r, row)
        self.rows.insert(p, r^)
        self.passes.insert(p, 0)
        self.pos.insert(p, 0)
        self.last.insert(p, -1)
        self.counters.insert(p, 0)
        if len(self.rows) > 1 and p <= self.cur:
            self.cur += 1
        return True

    def replace_row_swap(mut self, mut row: Row) -> Bool:
        """ReplacePhrase(row) (timeline.md 3.4): the row with row.id is replaced, `row` receives
        the old contents. Its bar position restarts and its pass count is kept; a phrase moves
        playback to the edited row at pass 0, subdivision 0, dropping a queued `z`."""
        var i = self.index_of(row.id, -1)
        if i < 0:
            return False
        swap(self.rows[i], row)
        self.pos[i] = 0
        self.last[i] = -1
        if self.rows[i].kind == K_PHRASE:
            for j in range(len(self.rows)):
                self.passes[j] = 0
                self.pos[j] = 0
                self.last[j] = -1
            self.cur = i
            self.queued = -1
            self.pub_next = -1
            self.pub_exit = -1
        return True

    def remove_row_swap(mut self, id: Int, mut out_row: Row) -> Bool:
        """RemovePhrase(id) (timeline.md 3.5): `out_row` receives the removed contents. A row
        before the current one keeps the current row playing; removing the current row continues
        at index 0, pass 0, subdivision 0. Other jump counters are kept."""
        var i = self.index_of(id, -1)
        if i < 0:
            return False
        var r = self.rows.pop(i)
        swap(r, out_row)
        self.spare.append(r^)
        _ = self.passes.pop(i)
        _ = self.pos.pop(i)
        _ = self.last.pop(i)
        _ = self.counters.pop(i)
        if i < self.cur:
            self.cur -= 1
        elif i == self.cur:
            for j in range(len(self.rows)):
                self.passes[j] = 0
                self.pos[j] = 0
                self.last[j] = -1
            self.cur = 0
        if self.cur >= len(self.rows):
            self.cur = 0
        return True

    def rotate(mut self):
        """Rotate (timeline.md 3.6): the first row moves to the end; the current row keeps playing."""
        var n = len(self.rows)
        if n < 2:
            return
        var r = self.rows.pop(0)
        self.rows.append(r^)
        var a = self.passes.pop(0)
        self.passes.append(a)
        var b = self.pos.pop(0)
        self.pos.append(b)
        var c = self.last.pop(0)
        self.last.append(c)
        var d = self.counters.pop(0)
        self.counters.append(d)
        self.cur = n - 1 if self.cur == 0 else self.cur - 1

    def move_row(mut self, id: Int, down: Bool):
        """MovePhrase(id, down): swapped with the next / previous row; the current row keeps playing."""
        var i = self.index_of(id, -1)
        if i < 0:
            return
        var j = i + 1 if down else i - 1
        if j < 0 or j >= len(self.rows):
            return
        self.rows.swap_elements(i, j)
        self.passes.swap_elements(i, j)
        self.pos.swap_elements(i, j)
        self.last.swap_elements(i, j)
        self.counters.swap_elements(i, j)
        if self.cur == i:
            self.cur = j
        elif self.cur == j:
            self.cur = i

    def apply_live(mut self, mut c: AudioCmd) -> Bool:
        """The audio callback's apply (signal-chain.md 7): like `apply`, but heap data moves by
        swaps between the command's slot and the engine, so nothing is allocated or freed here;
        whatever is released (a removed or replaced row, the replaced model) is left in `c` for
        the producer to free. SetNamModel and NamLatencyProbe are handled by the caller (it owns
        the hand-back of models and the reply channel). Returns False when the command could not
        be applied without allocating (the timeline at its bound): it is then skipped."""
        var k = c.kind
        if k == A_ADD_PHRASE:
            return self.add_row_swap(c.row)
        elif k == A_INSERT_PHRASE:
            return self.insert_row_swap(c.i, c.row)
        elif k == A_REPLACE_PHRASE:
            return self.replace_row_swap(c.row)
        elif k == A_REMOVE_PHRASE:
            return self.remove_row_swap(c.i, c.row)
        self.apply(c)
        return True
    def apply(mut self, c: AudioCmd):
        var k = c.kind
        if k == A_ADD_PHRASE:
            self.add_phrase(c.row.copy())
        elif k == A_SET_BPM:
            self.set_bpm(c.f)
        elif k == A_SET_SUSTAIN:
            self.sus = c.f
        elif k == A_SET_VCF:
            self.apply_vcf_change(c.row)
        elif k == A_SET_FX:
            self.apply_fx_change(c.row)
        elif k == A_SET_SYMPATHETICS:
            self.sym.on = c.b
        elif k == A_SET_SYM_DECAY:
            self.sym.set_decay(Float32(c.f))
        elif k == A_SET_SYM_GAIN:
            self.sym.set_gain(Float32(c.f))
        elif k == A_SET_SYMPATHETIC:
            self.sym.apply(c.row.sym)
        elif k == A_SET_NAM_ENABLED:
            self.nam_enabled = c.b
            self.nam_dirty = True
        elif k == A_SET_NAM_GAIN:
            self.nam_gain = clampf(Float32(c.f), 0.0, 100.0)
        elif k == A_SET_NAM_INPUT:
            self.nam_route = c.i
        elif k == A_CLEAR:
            self.clear()
        elif k == A_SET_VCF_BANK:
            self.set_bank(c.bank)
        elif k == A_SET_FX_SETTINGS:
            self.set_fx_settings(c.fxs)
        elif k == A_RESET_SESSION_STATE:
            self.reset_session_state()
        elif k == A_CLEAR_NAM_MODEL:
            self.nam_loaded = False
            self.nam_enabled = False
            self.nam_dirty = True
        elif k == A_ROTATE:
            self.rotate()
        elif k == A_MOVE_PHRASE:
            self.move_row(c.i, c.b)
        elif k == A_SET_VOL:
            self.vol = Float32(c.f)
        elif k == A_SET_BUS_VOL:
            if c.i >= 0 and c.i < 6:
                self.bus_vol[c.i] = Float32(c.f)
        elif k == A_SET_DRY:
            self.dry_pct = Float32(c.f)
        elif k == A_SET_PAUSED:
            self.paused = c.b
        elif k == A_SET_CUR_PHRASE:
            self.set_cur_phrase(c.i)
        elif k == A_QUEUE_NEXT_PHRASE:
            self.queued = c.i
        elif k == A_INSERT_PHRASE or k == A_REPLACE_PHRASE or k == A_REMOVE_PHRASE:
            # offline (the hooks): the same effects through a copy of the row
            var r = c.row.copy()
            if self.live:
                return   # live goes through apply_live
            self.prepare_rows_offline()
            if k == A_INSERT_PHRASE:
                _ = self.insert_row_swap(c.i, r)
            elif k == A_REPLACE_PHRASE:
                _ = self.replace_row_swap(r)
            else:
                _ = self.remove_row_swap(c.i, r)

    def prepare_rows_offline(mut self):
        """Offline engines keep one spare row so the swap-based row edits work without the live
        reservation."""
        if len(self.spare) == 0:
            self.spare.append(Row(K_STOP, 0, ""))

    def load_session(mut self, rows: List[Row]):
        """timeline.md 5.5 for the offline hooks: Clear, ResetSessionState, start settings, vol 1,
        every bus vol 1, dry 0, unpaused, (no NAM commands: N rows have no NAM effect in the hooks,
        services.md 2.3), every row, current row 0; then E and R at s0."""
        self.clear()
        self.reset_session_state()
        var st = start_settings(rows)
        self.set_bpm(st.bpm)
        self.sus = st.sus
        self.set_bank(st.bank.copy())
        self.set_fx_settings(st.fx)
        self.vol = 1.0
        for b in range(6):
            self.bus_vol[b] = 1.0
        self.dry_pct = 0.0
        self.paused = False
        for r in rows:
            self.add_phrase(r.copy())
        self.set_cur_phrase(0)
        self.E.reset()
        self.R.reset()

    def set_bpm(mut self, v: Float64):
        """B: bpm, and every phrase row's pos and last reset (passes kept)."""
        self.bpm = v
        for i in range(len(self.rows)):
            self.pos[i] = 0
            self.last[i] = -1

    # ------------------------------------------------------------ playback (timeline.md 4.2)

    def index_of(self, id: Int, dflt: Int) -> Int:
        for i in range(len(self.rows)):
            if self.rows[i].id == id:
                return i
        return dflt

    def apply_control(mut self, i: Int):
        """timeline.md 4.4. N rows have no NAM effect in the offline hooks (services.md 2.3)."""
        ref r = self.rows[i]
        var k = r.kind
        if k == K_BPM:
            self.set_bpm(r.num)
        elif k == K_SUS:
            self.sus = r.num
        elif k == K_VCF:
            var err = String()
            var t = apply_vcf(self.bank, self.rows[i].vcf, err, True)
            if t >= 0:
                self.filters[t].set(self.bank.s[t].cutoff, self.bank.s[t].res, self.bank.s[t].drive)
        elif k == K_FX:
            var err = String()
            if apply_fx_into(self.fx_scratch, self.fx, self.rows[i].fx, err, True):
                self.fx_scratch.copy_into(self.fx)
                self.receive_fx()
        elif k == K_VOL:
            if r.vol_bus < 0:
                self.vol = r.vol
            else:
                self.bus_vol[r.vol_bus] = r.vol
        elif k == K_DRY:
            self.dry_pct = r.dry
        elif k == K_SYM:
            self.sym.apply(self.rows[i].sym)
        elif k == K_NAM and self.nam_rows:
            self.apply_nam_row(i)

    def apply_nam_row(mut self, i: Int):
        """An N row reached in live playback (timeline.md 4.4, nam.md 1.2): off disables, on and
        every model form enable (playback never loads a model), gain and input set the value."""
        ref c = self.rows[i].nam
        if c.kind == NAM_OFF:
            self.nam_enabled = False
            self.nam_dirty = True
        elif c.kind == NAM_ON or c.kind == NAM_LOAD or c.kind == NAM_PIN or c.kind == NAM_TONE3000:
            self.nam_enabled = True
            self.nam_dirty = True
        elif c.kind == NAM_GAIN:
            self.nam_gain = clampf(c.gain, 0.0, 100.0)
        elif c.kind == NAM_INPUT:
            self.nam_route = c.route

    def look_ahead(self) -> Int:
        """timeline.md 4.5: computed (or -1 for none)."""
        var n = len(self.rows)
        if self.queued >= 0:
            return self.index_of(self.queued, -1)
        var p = (self.cur + 1) % n
        for _ in range(n):
            ref r = self.rows[p]
            if r.kind == K_JUMP:
                if r.times == 0 or self.counters[p] + 1 < r.times:
                    p = self.index_of(r.target, 0)
                elif r.fail >= 0:
                    p = self.index_of(r.fail, (p + 1) % n)
                else:
                    p = (p + 1) % n
            elif r.kind == K_PHRASE:
                if p == self.cur:
                    return -1
                return p
            else:
                p = (p + 1) % n
        return -1

    def tick(mut self):
        """One output frame of the sequencer: sets ev, ev_hz, ev_kick and milestone."""
        self.ev = False
        self.milestone = M_NONE
        self.stepped = -1
        var n = len(self.rows)
        if n == 0 or self.hold:
            return
        var found = False
        for _ in range(n + 1):
            if self.cur >= n:
                self.cur = 0
            ref r = self.rows[self.cur]
            var k = r.kind
            if k == K_JUMP:
                if r.times == 0:
                    self.cur = self.index_of(r.target, 0)
                else:
                    var c = self.counters[self.cur] + 1
                    self.jumps_dirty = True
                    self.jump_last_id = r.id
                    if c < r.times:
                        self.counters[self.cur] = c
                        self.jump_last_value = c
                        self.cur = self.index_of(r.target, 0)
                    else:
                        self.counters[self.cur] = 0
                        self.jump_last_value = 0
                        var fi = -1
                        if r.fail >= 0:
                            fi = self.index_of(r.fail, -1)
                        self.cur = fi if fi >= 0 else (self.cur + 1) % n
                continue
            if k == K_STOP:
                self.cur = (self.cur + 1) % n
                continue
            if k != K_PHRASE:
                var i = self.cur
                self.cur = (self.cur + 1) % n
                self.stepped = -2
                self.apply_control(i)
                return
            found = True
            break
        if not found:
            return
        var computed = self.look_ahead()
        var ex = computed if computed >= 0 else self.cur
        var c = self.cur
        self.stepped = self.rows[c].id
        var rep = self.rows[c].repeat
        var nxt = ex if self.passes[c] + 1 >= rep else c
        self.pub_next = nxt
        self.pub_exit = ex
        var T = self.rows[c].bar.total
        var D = self.sr * 60.0 / (2.0 * self.bpm)
        var L = max(Int(round_half_away(D * Float64(T))), 1)
        var k = min(Int(floor(Float64(self.pos[c]) / D)), T - 1)
        if self.last[c] != k:
            self.last[c] = k
            self.ev = True
            self.ev_hz = self.rows[c].bar.ev_freq[k]
            self.ev_kick = self.rows[c].bar.ev_kick[k]
            if self.passes[c] == 0 and k == 0:
                self.milestone = M_PHRASE_START
            elif self.passes[c] + 1 >= rep and k + 1 >= T:
                self.milestone = M_TURNAROUND if nxt != c else M_LOOP_WARNING
        self.pos[c] += 1
        if self.pos[c] >= L:
            self.pos[c] = 0
            self.last[c] = -1
            self.passes[c] += 1
            if not self.rows[c].audition:   # tuning.md 8: the audition row never evolves
                self.rows[c].bar.evolve(self.E)
            if self.passes[c] >= rep:
                self.passes[c] = 0
                var q = -1
                if self.queued >= 0:
                    q = self.index_of(self.queued, -1)
                if q >= 0:
                    self.cur = q
                    self.queued = -1
                else:
                    self.cur = (c + 1) % n
                if self.cur != c and self.milestone == M_NONE:
                    self.milestone = M_PHRASE_CHANGE

    # ------------------------------------------------------------ spawning (synthesis.md 3)

    def spawn(mut self, kind: Int, freq: Float64, sus: Float64, gain: Float32, panned: Bool):
        var pan: Float32 = 0.0
        if panned:
            pan = (self.R.rand_unit() - Float32(0.5)) * Float32(1.8)
        if not self.pool.add(make_voice(kind, freq, sus, gain, pan)):
            return
        if self.record:
            var bus = BUS_DRY
            var s = slot_of(kind)
            if s >= 0 and not self.bank.s[T_ALL].enabled and self.bank.s[s].enabled:
                bus = s
            self.on_frame.append(self.frame)
            self.on_kind.append(kind)
            self.on_bus.append(bus)
            self.on_freq.append(freq)

    def spawn_frame(mut self):
        """Steps 4 and 5 of synthesis.md 9 (spawning only)."""
        if self.paused:
            return
        var n = len(self.rows)
        var root: Float64 = 0.0
        var total = 0
        var repeat = 1
        var has_scale = False
        if n > 0 and self.cur < n and self.rows[self.cur].kind == K_PHRASE:
            root = self.rows[self.cur].bar.root_hz
            total = self.rows[self.cur].bar.total
            repeat = self.rows[self.cur].repeat
            has_scale = True
        elif n > 0:
            root = 293.6648   # synthesis.md 3.2 (G16): a jump or control entry has D4, no scale
        var S = self.sus
        var sub = 60.0 / (self.bpm * 2.0)
        if self.milestone == M_PHRASE_START:
            self.spawn(V_KANUN, root, S * 2.5, 0.22, False)
            self.spawn(V_KANUN, root * 0.5, S * 2.0, 0.14, False)
            var P = min(Float64(total) * sub * Float64(repeat), 3.0)
            var factors = SIMD[DType.float64, 8](1.0, 0.5, 0.25, 0.125, 0.0625, 0.03125, 0, 0)
            var gains = SIMD[DType.float32, 8](0.04, 0.10, 0.15, 0.11, 0.06, 0.02, 0, 0)
            for i in range(6):
                var f = root * factors[i]
                if f < 8.0:
                    break
                self.spawn(V_BASS, f, P, gains[i], False)
        if not self.ev:
            return
        var m = self.milestone
        if m == M_TURNAROUND:
            self.spawn(V_KICK, 35.0, 0.0, default_gain(V_KICK), False)
            self.spawn(V_BASS, ((root * 0.5) * 3.0) / 4.0, sub * 0.5, 0.45, False)
        elif m == M_LOOP_WARNING:
            self.spawn(V_KICK, 60.0, 0.0, default_gain(V_KICK), False)
        elif m == M_PHRASE_START:
            self.spawn(V_CRASH, 400.0, 0.0, default_gain(V_CRASH), False)
        elif m == M_PHRASE_CHANGE:
            self.spawn(V_PCT, 60.0, 0.0, default_gain(V_PCT), False)
        var hz = self.ev_hz
        if self.ev_kick:
            self.spawn(V_KICK, 40.0, 0.0, default_gain(V_KICK), False)
            self.spawn(V_KANUN, hz, S, default_gain(V_KANUN), True)
            if has_scale:
                self.spawn(V_KANUN, snap(root / 8.0, self.rows[self.cur].bar.scale), S * 0.85, 0.1, True)
                self.spawn(V_KANUN, snap(root / 4.0, self.rows[self.cur].bar.scale), S * 0.20, 0.1, True)
            else:
                self.spawn(V_KANUN, root / 8.0, S * 0.85, 0.1, True)
                self.spawn(V_KANUN, root / 4.0, S * 0.20, 0.1, True)
            self.spawn(V_BASS, root * 0.5, sub * 0.95, 0.15, False)
        else:
            self.spawn(V_SNARE, 0.0, 0.0, default_gain(V_SNARE), True)
            self.spawn(V_KANUN, hz, S, default_gain(V_KANUN), True)
            if has_scale:
                self.spawn(V_KANUN, snap(hz * 1.5, self.rows[self.cur].bar.scale), S * 0.50, 0.06, True)
            else:
                self.spawn(V_KANUN, hz * 1.5, S * 0.50, 0.06, True)

    def automation_tick(mut self):
        """signal-chain.md 1.1 and 2 per tick, when an event fires while not paused."""
        self.bank.tick()
        for t in range(6):
            self.filters[t].update(self.bank.s[t].cutoff, self.bank.s[t].res, self.bank.s[t].drive)
        self.fx.tick()
        self.receive_fx()

    def retune_if_needed(mut self):
        var n = len(self.rows)
        if n == 0 or self.cur >= n:
            return
        var id = self.rows[self.cur].id
        if id == self.tuned_id:
            return
        self.tuned_id = id
        if self.rows[self.cur].kind == K_PHRASE:
            self.sym.set_targets(self.rows[self.cur].bar.scale)
        else:
            self.sym.targets.clear()
            self.sym.retune()

    # ------------------------------------------------------------ the block (signal-chain.md 4)

    def process_block(mut self, in_l: List[Float32], in_r: List[Float32], n: Int, mut out_l: List[Float32], mut out_r: List[Float32]):
        """n frames; in_l/in_r are read only when has_input. NAM runs block-wise (substitution:
        its gain and route change only between blocks in the hooks, where N rows have no effect)."""
        if self.has_input and self.nam_loaded:
            for i in range(n):
                self.nam_buf[i] = self.raw_input(in_l[i], in_r[i]) * self.nam_gain
            self.nam.process_block(self.nam_buf, n)
        for i in range(n):
            var raw: Float32 = 0.0
            if self.has_input:
                raw = self.raw_input(in_l[i], in_r[i])
            var modeled: Float32 = 0.0
            if self.has_input and self.nam_loaded:
                modeled = clampf(self.nam_buf[i], -1.0, 1.0)
            elif self.nam_loaded:
                modeled = clampf(self.nam.process(0.0), -1.0, 1.0)
            var l: Float32 = 0.0
            var r: Float32 = 0.0
            self.frame_step(raw, modeled, self.nam_loaded and self.nam_enabled, l, r)
            out_l[i] = l
            out_r[i] = r
            # meters (signal-chain.md 4.2 steps 2 and 8, 8): peaks, published every 10 * sr frames
            if self.has_input:
                self.peak_l = max(self.peak_l, abs(in_l[i]))
                self.peak_r = max(self.peak_r, abs(in_r[i]))
            self.peak_nam = max(self.peak_nam, abs(self.last_live))
            self.meter_frames += 1
            if self.meter_frames >= self.meter_period:
                self.meter_frames = 0
                self.pub_l = self.peak_l
                self.pub_r = self.peak_r
                self.pub_nam = self.peak_nam
                self.meter_ready = True
                self.peak_l = 0.0
                self.peak_r = 0.0
                self.peak_nam = 0.0

    def raw_input(self, a: Float32, b: Float32) -> Float32:
        if self.nam_route == ROUTE_LEFT:
            return a
        if self.nam_route == ROUTE_RIGHT:
            return b
        return (a + b) * Float32(0.5)

    def frame_step(mut self, raw: Float32, modeled: Float32, nam_active: Bool, mut out_l: Float32, mut out_r: Float32):
        # 1-3: tick, control, retune
        self.tick()
        self.retune_if_needed()
        # 4-5: spawning, then the VCF and effect tick
        self.spawn_frame()
        if self.ev and not self.paused:
            self.automation_tick()
        # 6: live input stage (signal-chain.md 4.2)
        var live = modeled if nam_active else raw
        if self.fx.on[FX_CAB]:
            live = self.cab.process(live, self.fx.v[P_CAB_MIX])
        live = clampf(live, -1.0, 1.0)
        self.last_live = live
        # 8: quiet frame (signal-chain.md 4.6)
        var ALL = self.bank.s[T_ALL].enabled
        if (not self.has_input and self.pool.n == 0 and not self.fx.active() and not self.sym.on
                and not ALL and not self.bank.s[T_MIC].enabled and not nam_active
                and not self.sym.has_energy()):
            for t in range(6):
                self.filters[t].reset()
            out_l = 0.0
            out_r = 0.0
            self.frame += 1
            return
        # 9: voices (signal-chain.md 4.3)
        var dl: Float32 = 0.0
        var dr: Float32 = 0.0
        var bl = SIMD[DType.float32, 8](0)   # left of buses by target index
        var br = SIMD[DType.float32, 8](0)
        var sk: Float32 = 0.0
        var sb: Float32 = 0.0
        var sd: Float32 = 0.0
        var dt = 1.0 / self.sr
        for vi in range(self.pool.n):
            ref v = self.pool.v[vi]
            var s = slot_of(v.kind)
            var setting = -1
            if s >= 0 and not ALL and self.bank.s[s].enabled:
                setting = s
            var wave = WAVE_NONE
            if setting >= 0 and self.bank.s[setting].wave != WAVE_MIC:
                wave = self.bank.s[setting].wave
            var o = sample_voice(v, dt, wave, self.R)
            var l = o * v.pl
            var r = o * v.pr
            var mono = (l + r) * Float32(0.5)
            if v.kind == V_KANUN:
                sk += mono
            elif v.kind == V_BASS:
                sb += mono
            elif v.kind == V_KICK or v.kind == V_SNARE or v.kind == V_CRASH:
                sd += mono
            if setting >= 0:
                bl[setting] += l
                br[setting] += r
            else:
                dl += l
                dr += r
        if self.inject:
            dl += self.inj_dry_l
            dr += self.inj_dry_r
            bl += self.inj_bus_l
            br += self.inj_bus_r
        # 10-11: the strings and the mix (signal-chain.md 4.4)
        var sym = self.sym.process(live, sk, sb, sd, self.frame)
        var mic: Float32 = 0.0
        if not ALL:
            mic = live
        else:
            dl += live
            dr += live
        if ALL:
            dl += sym
            dr += sym
        elif self.bank.s[T_SYM].enabled:
            bl[T_SYM] = sym
            br[T_SYM] = sym
        else:
            dl += sym
            dr += sym
        var L = dl
        var R = dr
        var pm_l = mic
        var pm_r = mic
        if not ALL:
            if self.bank.s[T_MIC].enabled:
                pm_l = self.filters[T_MIC].l.process(mic)
                pm_r = self.filters[T_MIC].r.process(mic)
            for t in range(T_BASS, T_SYM + 1):
                if self.bank.s[t].enabled:
                    var fl = self.filters[t].l.process(bl[t])
                    var fr = self.filters[t].r.process(br[t])
                    L = L + fl * self.bus_vol[t]
                    R = R + fr * self.bus_vol[t]
        if self.fx.active():
            if self.fx.on[FX_FLANGER]:
                self.flanger.process(L, R, self.fx.v[P_FL_RATE], self.fx.v[P_FL_DEPTH], self.fx.v[P_FL_DELAY], self.fx.v[P_FL_FB], self.fx.v[P_FL_MIX])
            if self.fx.on[FX_CHORUS]:
                self.chorus.process(L, R, self.fx.v[P_CH_RATE], self.fx.v[P_CH_DEPTH], self.fx.v[P_CH_DELAY], self.fx.v[P_CH_MIX])
            if self.fx.on[FX_DELAY]:
                self.pingpong.process(L, R, self.fx.v[P_DL_FB], self.fx.v[P_DL_MIX])
            if self.fx.on[FX_REVERB]:
                self.reverb.process(L, R, self.fx.v[P_RV_MIX])
        L = soft_clip(L * self.vol)
        R = soft_clip(R * self.vol)
        if ALL:
            var fl = self.filters[T_ALL].l.process(L)
            var fr = self.filters[T_ALL].r.process(R)
            L = clampf(fl * self.bus_vol[T_ALL], -1.0, 1.0)
            R = clampf(fr * self.bus_vol[T_ALL], -1.0, 1.0)
        else:
            L = clampf(L, -1.0, 1.0)
            R = clampf(R, -1.0, 1.0)
            var gm = self.vol * self.bus_vol[T_MIC]
            L = clampf(L + clampf(pm_l, -1.0, 1.0) * gm, -1.0, 1.0)
            R = clampf(R + clampf(pm_r, -1.0, 1.0) * gm, -1.0, 1.0)
        var dd = clampf(self.dry_pct / Float32(100.0), 0.0, 1.0)
        L = clampf(L * (Float32(1.0) - dd) + raw * dd, -1.0, 1.0)
        R = clampf(R * (Float32(1.0) - dd) + raw * dd, -1.0, 1.0)
        out_l = L
        out_r = R
        # 12: remove finished voices
        self.pool.remove_done()
        self.frame += 1
