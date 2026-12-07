# The App (commands.md; timeline.md 2, 3, 5, 7, 9; tuning.md 2.5, 8; eventlog.md; nam.md 1): the
# authoritative timeline and live state, the execution of every command, the audio commands it
# issues (in order, timeline first), the event log of every interaction it takes part in, the
# globals file and session files, and what the terminal shows of it. It is a plain object: the
# TUI or command mode calls execute_line for each submitted line, service_tick and take_audio at
# every App tick, and set_position with what the audio thread publishes. The services (recording,
# LLM, MIDI clock, NAM downloads) are reached through the Services trait (services_api.mojo).

from std.os import getenv
from std.memory import ArcPointer
from std.collections import Dict, Optional
from num import (
    tokens, trim, lower, nbytes, byte_at, substr, short64, short32, fixed, join, parse_int,
)
from tuning import (
    Registry, Bar, Spec, ParsedPhrase, build_bar, resolve_rhythms, STARTUP_BASE, Jins, Pitch,
    tuneto_base, pitch_class,
)
from settings import (
    Change, apply_change64, VcfBank, VcfChange, apply_vcf, vcf_source, describe_vcf, FxSettings,
    FxChange, apply_fx, fx_source, describe_fx, SymChange, sym_plain_source, sym_message,
    sym_source, NamCmd, target_name, sanitize_name, SYM_ON, SYM_OFF, SYM_DECAY, SYM_DRIVE,
    NAM_LOGIN, NAM_LOGOUT, NAM_OFF, NAM_ON, NAM_LS, NAM_SEARCH, NAM_IMPORT, NAM_PIN, NAM_TONE3000,
    NAM_GAIN, NAM_INPUT, NAM_LATENCY, NAM_LOAD, ROUTE_LEFT, ROUTE_RIGHT, ROUTE_STEREO,
)
from timeline import (
    Row, AudioCmd, ModelBox, StartSettings, start_settings, load_session_text, save_session_text,
    jump_source, K_PHRASE, K_JUMP, K_BPM, K_SUS, K_VCF, K_FX, K_VOL, K_DRY, K_NAM, K_SYM, K_STOP,
    MAX_ROWS, MAX_ID, A_ADD_PHRASE, A_SET_BPM, A_SET_SUSTAIN, A_SET_VCF, A_SET_FX,
    A_SET_SYMPATHETICS, A_SET_SYM_DECAY, A_SET_SYM_GAIN, A_SET_SYMPATHETIC, A_SET_NAM_ENABLED,
    A_SET_NAM_GAIN, A_SET_NAM_INPUT, A_CLEAR, A_INSERT_PHRASE, A_REPLACE_PHRASE, A_REMOVE_PHRASE,
    A_ROTATE, A_MOVE_PHRASE, A_SET_VCF_BANK, A_SET_FX_SETTINGS, A_SET_VOL, A_SET_BUS_VOL, A_SET_DRY,
    A_SET_PAUSED, A_SET_CUR_PHRASE, A_QUEUE_NEXT_PHRASE, A_RESET_SESSION_STATE, A_SET_NAM_MODEL,
    A_NAM_LATENCY_PROBE,
)
from command_parse import (
    Cmd, parse_part, C_LLM, C_QUIT, C_HELP, C_CLEAR, C_ROT, C_STOP, C_SYM, C_PAUSE, C_QUEUE,
    C_RECORD, C_JUMP, C_EDIT, C_INSERT, C_UP, C_DOWN, C_BPM, C_SUS, C_TUNETO, C_VCF, C_FX, C_NAM,
    C_VOL, C_DRY, C_X, C_LS, C_AUDITION, C_CREATE, C_DELETE, C_SAVE, C_LOAD, C_PHRASE,
    PROVIDER_CHATGPT,
)
from command_llm import minimize_commands, llm_allowed, llm_nam_refused
from command_reference import language_reference
from command_complete import complete
from eventlog import EventLog, Fields
from globals import Globals, write_globals, read_globals, DEFAULT_GLOBALS
from score import score_view, display_source, status_line, registry_lines
from fileio import read_file_bytes, write_file_text
from app_nam import (
    is_url, cache_file, url_cache_name, url_without_query, Built, build_cached, resolve_and_build,
    nam_ls_message, cache_write, path_cache_name, file_size, MAX_CAPTURE, loaded_message,
)
from app_fs import is_regular_file, base_name
from services_api import (
    Services, NoServices, ServiceEvent, RecordRequest, LlmRequest, FetchRequest, EV_MESSAGE,
    EV_LLM_COMMANDS, EV_NAM_MODEL, EV_CLOCK_BPM, is_edit_request,
)

comptime OVERLAY_NONE = 0
comptime OVERLAY_HELP = 1
comptime OVERLAY_LS = 2

comptime PREVIEW_ID: Int = 4294967296   # the audition row's id: never a timeline id

comptime NAM_STATUS_NONE = "none"


struct PartResult(Copyable, Movable):
    """One interaction of a line: the part as typed, the label of its answer to the Performer
    (`Shown`, `Rejected`, `Loaded`, `LoadFailed`, `SessionSaved`, `Started` for a recording, LLM
    request or fetch that answers later, `Quit`) and the message it left ("" cleared)."""
    var part: String
    var label: String
    var message: String

    def __init__(out self, part: String, label: String, message: String):
        self.part = part
        self.label = label
        self.message = message


struct Outcome(Movable):
    var results: List[PartResult]
    var audio: List[AudioCmd]     # every audio command the line issued, in order
    var message: String           # the message shown after the line
    var quit: Bool

    def __init__(out self):
        self.results = List[PartResult]()
        self.audio = List[AudioCmd]()
        self.message = String()
        self.quit = False


struct Position(Copyable, Movable):
    """What the audio thread publishes (timeline.md 4.6, terminal.md 3.10); -1 is unknown."""
    var cur: Int
    var sub: Int
    var plays: Int
    var next: Int
    var exit: Int
    var latency_ms: Float64

    def __init__(out self):
        self.cur = 0
        self.sub = -1
        self.plays = 0
        self.next = -1
        self.exit = -1
        self.latency_ms = -1.0


struct Snapshot(Movable):
    """timeline.md 5.6 / services.md 3.12: what an LLM rollback restores."""
    var rows: List[Row]
    var next_id: Int
    var last_rhythm: List[Int]
    var bpm: Float64
    var sus: Float64
    var bank: VcfBank
    var fx: FxSettings
    var paused: Bool
    var reg: Registry
    var auditioning: Bool
    var pos: Position

    def __init__(out self, var rows: List[Row], next_id: Int, var last_rhythm: List[Int], bpm: Float64, sus: Float64, var bank: VcfBank, var fx: FxSettings, paused: Bool, var reg: Registry, auditioning: Bool, var pos: Position):
        self.rows = rows^
        self.next_id = next_id
        self.last_rhythm = last_rhythm^
        self.bpm = bpm
        self.sus = sus
        self.bank = bank^
        self.fx = fx^
        self.paused = paused
        self.reg = reg^
        self.auditioning = auditioning
        self.pos = pos^


struct App[S: Services = NoServices](Movable):
    # the score
    var rows: List[Row]
    var next_id: Int
    var bpm: Float64
    var sus: Float64
    var bank: VcfBank
    var fx: FxSettings
    var last_rhythm: List[Int]
    var reg: Registry
    var paused: Bool
    var session_path: String
    # live settings (the globals file)
    var base: Float64
    var tuneto: String
    var vol: Float32
    var bus_vol: List[Float32]
    var dry: Float32
    var globals_path: String
    # NAM (the App's view; nam.md 1)
    var nam_cache_dir: String
    var nam_has_model: Bool
    var nam_enabled: Bool
    var nam_unresolved: String     # a session's `nam v` that did not resolve (kept for the LLM)
    # what the terminal shows
    var message: String
    var overlay: Int
    var position: Position
    var jump_counters: Dict[Int, Int]
    var auditioning: Bool
    var quit: Bool
    # audio commands issued and not yet taken by the caller (timeline.md 5.7: the caller owns the
    # 512-command channel and the ordered pending queue)
    var sent: List[AudioCmd]
    # the event log and the services
    var log: EventLog
    var svc: Self.S
    # per part
    var part_audio: List[AudioCmd]
    var part_rejected: Bool
    var part_label: String
    var interaction: Int
    var holding: Bool             # an LLM edit is being applied: audio commands are held
    var held: List[AudioCmd]
    var fetch_logged_ts: Int      # the Fetch line's ts when this part became a Fetch interaction

    def __init__(out self):
        """A fresh App (commands.md 6.1). Nothing is read or written; `startup` loads the globals
        and opens the event log."""
        self.rows = List[Row]()
        self.next_id = 0
        self.bpm = 120.0
        self.sus = 1.25
        self.bank = VcfBank()
        self.fx = FxSettings()
        self.last_rhythm = [3, 3, 2]
        self.reg = Registry()
        self.paused = False
        self.session_path = String()
        self.base = STARTUP_BASE
        self.tuneto = String("d")
        self.vol = 1.0
        self.bus_vol = [1.0, 1.0, 1.0, 1.0, 1.0, 1.0]
        self.dry = 0.0
        self.globals_path = getenv("MAQAM_GLOBALS_PATH", DEFAULT_GLOBALS)
        if nbytes(self.globals_path) == 0:
            self.globals_path = String(DEFAULT_GLOBALS)
        self.nam_cache_dir = getenv("MAQAM_NAM_CACHE_DIR", ".nam")
        if nbytes(self.nam_cache_dir) == 0:
            self.nam_cache_dir = String(".nam")
        self.nam_has_model = False
        self.nam_enabled = False
        self.nam_unresolved = String()
        self.message = String("? for help")
        self.overlay = OVERLAY_NONE
        self.position = Position()
        self.jump_counters = Dict[Int, Int]()
        self.auditioning = False
        self.quit = False
        self.sent = List[AudioCmd]()
        self.log = EventLog()
        self.svc = Self.S()
        self.part_audio = List[AudioCmd]()
        self.part_rejected = False
        self.part_label = String()
        self.interaction = 0
        self.holding = False
        self.held = List[AudioCmd]()
        self.fetch_logged_ts = -1

    # ------------------------------------------------------------ startup (commands.md 6.1)

    def startup(mut self):
        """Opens MAQAM_EVENT_LOG, reads the globals file (timeline.md 9) and issues SetVol, the
        SetBusVol of every bus not at 1, and SetDry (not logged: eventlog.md 1)."""
        var lp = getenv("MAQAM_EVENT_LOG")
        if nbytes(lp) > 0:
            self.log = EventLog(lp)
        var gr = read_globals(self.globals_path)
        self.vol = gr.g.vol
        self.bus_vol = gr.g.bus_vol.copy()
        self.dry = gr.g.dry
        if gr.tuned:
            self.base = tuneto_base(gr.pitch)
            self.tuneto = gr.g.tuneto
        if nbytes(gr.err) > 0:
            self.message = "✗ " + gr.err
        var c = AudioCmd(A_SET_VOL)
        c.f = Float64(self.vol)
        self.sent.append(c^)
        for b in range(6):
            if self.bus_vol[b] != 1.0:
                var cb = AudioCmd(A_SET_BUS_VOL)
                cb.i = b
                cb.f = Float64(self.bus_vol[b])
                self.sent.append(cb^)
        var cd = AudioCmd(A_SET_DRY)
        cd.f = Float64(self.dry)
        self.sent.append(cd^)

    # ------------------------------------------------------------ small helpers

    def find_index(self, id: Int) -> Int:
        for i in range(len(self.rows)):
            if self.rows[i].id == id:
                return i
        return -1

    def resolve_ref(self, rf: String, allow_start: Bool, mut ok: Bool) -> Int:
        """commands.md 6.3: an id (existing or not); fails for start on empty / -k out of range."""
        ok = False
        if allow_start and lower(rf) == "start":
            if len(self.rows) == 0:
                return 0
            ok = True
            return self.rows[0].id
        var o = False
        var v = parse_int(rf, o)
        if not o:
            return 0
        if v >= 0:
            ok = True
            return Int(v)
        var k = Int(-v) if v > Int64.MIN else Int.MAX
        if k > len(self.rows):
            return 0
        ok = True
        return self.rows[len(self.rows) - k].id

    def peak_for_append(self) -> Int:
        """tuning.md 6.1."""
        if len(self.rows) == 0:
            return 4
        var s = 0
        for r in self.rows:
            if r.kind == K_PHRASE:
                s += r.bar.total
        var p = (s // len(self.rows)) // 2
        return max(2, min(p, 4))

    def reject(mut self, msg: String):
        self.message = "✗ " + msg
        self.part_rejected = True

    def show(mut self, msg: String):
        self.message = msg
        self.part_rejected = nbytes(msg) > 0 and msg.startswith("✗ ")

    def issue(mut self, var c: AudioCmd):
        self.part_audio.append(c^)

    def issue_kind(mut self, k: Int):
        self.issue(AudioCmd(k))

    def issue_f(mut self, k: Int, f: Float64):
        var c = AudioCmd(k)
        c.f = f
        self.issue(c^)

    def issue_b(mut self, k: Int, b: Bool):
        var c = AudioCmd(k)
        c.b = b
        self.issue(c^)

    def issue_i(mut self, k: Int, i: Int, entry: Int):
        var c = AudioCmd(k)
        c.i = i
        c.entry = entry
        self.issue(c^)

    def issue_row(mut self, k: Int, row: Row, pos: Int):
        var c = AudioCmd(k)
        c.row = row.copy()
        c.i = pos
        c.entry = row.id if not row.audition else -1
        self.issue(c^)

    def can_add(mut self) -> Bool:
        """commands.md 6.2 bound; timeline.md 2.1 ids."""
        if len(self.rows) >= MAX_ROWS:
            self.reject("the timeline holds at most 4096 entries; delete some with x <id> first")
            return False
        if self.next_id > MAX_ID:
            self.reject("out of ids; clear the timeline or load a session")
            return False
        return True

    def take_id(mut self) -> Int:
        var id = self.next_id
        self.next_id += 1
        return id

    def append_row(mut self, var row: Row):
        """A new row at the end (timeline first), then AddPhrase."""
        row.id = self.take_id()
        var copy = row.copy()
        self.rows.append(row^)
        self.issue_row(A_ADD_PHRASE, copy, 0)

    def insert_row(mut self, var row: Row, pos: Int):
        row.id = self.take_id()
        var copy = row.copy()
        self.rows.insert(pos, row^)
        self.issue_row(A_INSERT_PHRASE, copy, pos)

    def replace_row(mut self, var row: Row, idx: Int):
        row.id = self.rows[idx].id
        var copy = row.copy()
        self.rows[idx] = row^
        self.issue_row(A_REPLACE_PHRASE, copy, idx)

    def take_audio(mut self) -> List[AudioCmd]:
        """The audio commands issued since the last call, in order (the caller sends them through
        the channel and its pending queue, timeline.md 5.7)."""
        var out = self.sent^
        self.sent = List[AudioCmd]()
        return out^

    # ------------------------------------------------------------ resync and audition (5.2, 5.4)

    def issue_start_settings(mut self, st: StartSettings):
        self.issue_f(A_SET_BPM, st.bpm)
        self.issue_f(A_SET_SUSTAIN, st.sus)
        var cb = AudioCmd(A_SET_VCF_BANK)
        cb.bank = st.bank.copy()
        self.issue(cb^)
        var cf = AudioCmd(A_SET_FX_SETTINGS)
        cf.fxs = st.fx.copy()
        self.issue(cf^)

    def issue_volumes(mut self):
        self.issue_f(A_SET_VOL, Float64(self.vol))
        for b in range(6):
            var c = AudioCmd(A_SET_BUS_VOL)
            c.i = b
            c.f = Float64(self.bus_vol[b])
            self.issue(c^)
        self.issue_f(A_SET_DRY, Float64(self.dry))

    def resync(mut self):
        """timeline.md 5.2."""
        self.issue_kind(A_CLEAR)
        self.issue_start_settings(start_settings(self.rows))
        self.issue_volumes()
        self.issue_b(A_SET_PAUSED, self.paused)
        for i in range(len(self.rows)):
            var r = self.rows[i].copy()
            self.issue_row(A_ADD_PHRASE, r, 0)
        if len(self.rows) > 0:
            self.issue_i(A_SET_CUR_PHRASE, 0, -1)
        self.auditioning = False
        self.position = Position()

    def commit(mut self):
        """commands.md 2.1: an accepted part (past its checks, before it changes anything) leaves a
        playing audition with a resync."""
        if self.auditioning:
            self.resync()

    # ------------------------------------------------------------ lines and parts (commands.md 2)

    def execute_line(mut self, line: String) -> Outcome:
        var out = Outcome()
        var start = len(self.sent)
        for piece in line.split(";"):
            var part = trim(String(piece))
            if nbytes(part) == 0:
                continue
            var go = self.execute_part(part)
            out.results.append(PartResult(part, self.part_label, self.message))
            if not go:
                break
        for i in range(start, len(self.sent)):
            out.audio.append(self.sent[i].copy())
        out.message = self.message
        out.quit = self.quit
        return out^

    def flush_part_audio(mut self, as_resync: Bool):
        """The part's audio commands: logged (Phrase or Resync, eventlog.md 4) and handed over."""
        for i in range(len(self.part_audio)):
            ref c = self.part_audio[i]
            var f = Fields()
            if not as_resync:
                f.add("kind", c.name())
                if c.entry >= 0:
                    f.add("entry_id", String(c.entry))
            _ = self.log.to_audio(self.interaction, "Resync" if as_resync else "Phrase", f)
            self.sent.append(c.copy())
        self.part_audio.clear()

    def execute_part(mut self, part: String) -> Bool:
        """One interaction: returns False when the line stops here (a parse error)."""
        self.interaction = self.log.begin()
        self.part_rejected = False
        self.part_label = String()
        self.part_audio.clear()
        self.fetch_logged_ts = -1
        var go = True
        # clock commands come before the parser (commands.md 2 step 2.2)
        if part.startswith("clockin ") or part.startswith("clockout ") or part == "clockin" or part == "clockout":
            var cmd_ts = self.command_line(part)
            var is_in = part.startswith("clockin")
            var dev = trim(substr(part, 8 if is_in else 9, nbytes(part)))
            if nbytes(dev) == 0:
                self.reject("usage: clockin <device>" if is_in else "usage: clockout <device>")
                go = False
            elif is_in:
                self.show("clock ← " + dev)
                self.svc.clock_in(dev)
            else:
                self.show("clock → " + dev)
                self.svc.clock_out(dev, self.bpm)
            self.end_command(cmd_ts)
            return go
        var err = String()
        var c = parse_part(part, self.reg, err)
        if nbytes(err) > 0:
            var ts = self.command_line(part)
            self.reject(err)
            self.end_command(ts)
            return False
        if c.kind == C_QUIT:
            _ = self.log.line(self.interaction, "Performer", "App", "Quit", -1)
            _ = self.log.to_audio(self.interaction, "Stop", Fields())
            self.quit = True
            self.part_label = String("Quit")
            return True
        if c.kind == C_SAVE or c.kind == C_LOAD:
            self.session_command(c)
            return True
        if c.kind == C_RECORD:
            self.record(c)
            return True
        if c.kind == C_LLM:
            self.ask_llm(c)
            return True
        # every other command is a Command interaction (a nam fetch turns into a Fetch one)
        self.run(c)
        if self.fetch_logged_ts >= 0:
            self.part_label = String("Started")
            return True
        var ts = self.command_line(part)
        self.end_command(ts)
        return True

    def command_line(mut self, part: String) -> Int:
        var f = Fields()
        f.add("line", part)
        return self.log.line_f(self.interaction, "Performer", "App", "Command", -1, f)

    def end_command(mut self, ts: Int):
        """The Command branch's Phrase lines and its answer (eventlog.md 4)."""
        if self.part_rejected:
            # a rejected part has issued nothing (commands.md 1.1)
            self.part_audio.clear()
            _ = self.log.line(self.interaction, "App", "Performer", "Rejected", ts)
            self.part_label = String("Rejected")
        else:
            self.flush_part_audio(False)
            _ = self.log.line(self.interaction, "App", "Performer", "Shown", ts)
            self.part_label = String("Shown")

    # ------------------------------------------------------------ execution (commands.md 8)

    def run(mut self, c: Cmd):
        """Executes a parsed command of the Command branch (and the commands of an LLM edit)."""
        var k = c.kind
        if k == C_PHRASE:
            self.run_phrase(c)
        elif k == C_STOP:
            if not self.can_add():
                return
            self.commit()
            self.append_row(Row(K_STOP, 0, "stop"))
            self.show("stop line added")
        elif k == C_CLEAR:
            self.commit()
            self.rows.clear()
            self.next_id = 0
            self.jump_counters = Dict[Int, Int]()
            self.position = Position()
            self.issue_kind(A_CLEAR)
            self.show("cleared")
        elif k == C_ROT:
            self.commit()
            if len(self.rows) < 2:
                self.show("nothing to rotate")
                return
            var first = self.rows.pop(0)
            self.rows.append(first^)
            self.issue_kind(A_ROTATE)
            self.show("")
        elif k == C_HELP:
            self.overlay = OVERLAY_HELP
        elif k == C_LS:
            self.overlay = OVERLAY_LS
        elif k == C_PAUSE:
            self.commit()
            self.paused = not self.paused
            if not self.paused:
                self.issue_i(A_SET_CUR_PHRASE, 0, -1)
                self.position = Position()
            self.issue_b(A_SET_PAUSED, self.paused)
            self.show("⏸ paused" if self.paused else "▶ playing")
        elif k == C_QUEUE:
            var ok = False
            var id = self.resolve_ref(c.at_ref, True, ok)
            if not ok:
                self.reject("no phrase id " + c.at_ref)
                return
            if self.find_index(id) < 0:
                self.reject("no phrase id " + String(id))
                return
            self.commit()
            self.issue_i(A_QUEUE_NEXT_PHRASE, id, -1)
            self.show("next → phrase " + String(id))
        elif k == C_JUMP:
            self.run_jump(c, 0, String())
        elif k == C_INSERT:
            self.run_insert(c)
        elif k == C_EDIT:
            self.run_edit(c)
        elif k == C_UP or k == C_DOWN:
            self.run_move(c)
        elif k == C_BPM or k == C_SUS:
            self.run_tempo(c)
        elif k == C_TUNETO:
            self.run_tuneto(c)
        elif k == C_VCF:
            var b = self.bank.copy()
            var err = String()
            var t = apply_vcf(b, c.vcf, err)
            if t < 0:
                self.reject(err)
                return
            if not self.can_add():
                return
            self.commit()
            var row = Row(K_VCF, 0, vcf_source(c.vcf))
            row.vcf = c.vcf.copy()
            self.append_row(row^)
            self.bank = b^
            var ac = AudioCmd(A_SET_VCF)
            ac.row.vcf = c.vcf.copy()
            self.issue(ac^)
            self.show("VCF line → " + describe_vcf(self.bank, t))
        elif k == C_FX:
            var f = self.fx.copy()
            var err = String()
            if not apply_fx(f, c.fx, err):
                self.reject(err)
                return
            if not self.can_add():
                return
            self.commit()
            var row = Row(K_FX, 0, fx_source(c.fx))
            row.fx = c.fx.copy()
            self.append_row(row^)
            self.fx = f^
            var ac = AudioCmd(A_SET_FX)
            ac.row.fx = c.fx.copy()
            self.issue(ac^)
            self.show("FX line → " + describe_fx(self.fx))
        elif k == C_SYM:
            if not self.can_add():
                return
            self.commit()
            var row = Row(K_SYM, 0, sym_plain_source(c.sym))
            row.sym = c.sym.copy()
            self.append_row(row^)
            self.issue_sym(c.sym)
            self.show(sym_message(c.sym))
        elif k == C_NAM:
            self.run_nam(c.nam, 0, -1)
        elif k == C_VOL:
            self.run_vol(c)
        elif k == C_DRY:
            var g = self.current_globals()
            g.dry = c.dry
            var e = write_globals(self.globals_path, g)
            if nbytes(e) > 0:
                self.reject(e)
                return
            self.commit()
            self.dry = c.dry
            self.issue_f(A_SET_DRY, Float64(c.dry))
            self.show("dry → " + fixed(Float64(c.dry), 0) + "%  processed → " + fixed(Float64(100.0 - c.dry), 0) + "%")
        elif k == C_X:
            self.run_delete_rows(c)
        elif k == C_AUDITION:
            self.run_audition(c)
        elif k == C_CREATE:
            var e = self.reg.create(c.jins)
            if nbytes(e) > 0:
                self.reject(e)
                return
            self.show("created jins " + c.jins.name)
        elif k == C_DELETE:
            if self.reg.find_exact(c.name) < 0:
                self.reject("no jins '" + c.name + "'")
                return
            self.commit()
            _ = self.reg.delete(c.name)
            self.show("deleted jins " + c.name)
        else:
            # save, load, record, LLM and quit have their own branches; inside an LLM edit they
            # are refused by the allowlist before anything runs
            self.reject("unsupported command")

    def issue_sym(mut self, ch: SymChange):
        var k = ch.kind()
        var c = AudioCmd(A_SET_SYMPATHETIC)
        if k == SYM_ON or k == SYM_OFF:
            c = AudioCmd(A_SET_SYMPATHETICS)
            c.b = k == SYM_ON
        elif k == SYM_DECAY:
            c = AudioCmd(A_SET_SYM_DECAY)
            c.f = Float64(ch.decay)
        elif k == SYM_DRIVE:
            c = AudioCmd(A_SET_SYM_GAIN)
            c.f = Float64(ch.drive)
        c.row.sym = ch.copy()
        self.issue(c^)

    def build_phrase_row(self, pp: ParsedPhrase, peak: Int, mut rhythm: List[Int]) -> Row:
        var specs = pp.specs.copy()
        rhythm = resolve_rhythms(specs, self.last_rhythm)
        var row = Row(K_PHRASE, 0, pp.source)
        row.repeat = pp.repeat
        row.bar = build_bar(self.base, specs, rhythm, peak)
        return row^

    def run_phrase(mut self, c: Cmd):
        """commands.md 8.8 (append)."""
        if not self.can_add():
            return
        var rh = List[Int]()
        var row = self.build_phrase_row(c.phrase, self.peak_for_append(), rh)
        self.commit()
        self.last_rhythm = rh^
        self.append_row(row^)
        self.show("")

    def jump_row(mut self, jp: Cmd, mode: Int, mut ok: Bool) -> Row:
        """commands.md 8.9 checks 2 and 3 (resolution); mode 0 append, 1 insert, 2 edit."""
        ok = False
        var j = jp.jump.copy()
        var rok = False
        var to = self.resolve_ref(j.to, True, rok)
        var row = Row(K_JUMP, 0, "")
        if not rok:
            self.reject("no phrase id " + j.to)
            return row^
        if self.find_index(to) < 0:
            self.reject("no phrase id " + String(to))
            return row^
        var fail = -1
        if j.has_else:
            var o2 = False
            fail = self.resolve_ref(String(j.fail), False, o2)
            if not o2 or self.find_index(fail) < 0:
                self.reject("no failure phrase id " + String(j.fail))
                return row^
        row.src = jump_source(to, j.has_else, fail, j.times)
        row.target = to
        row.fail = fail
        row.times = j.times
        ok = True
        return row^

    def run_jump(mut self, c: Cmd, mode: Int, ref_text: String):
        if c.jump.times == 1:
            self.reject("jump ×1 is a no-op; use j <id> 2 or omit the jump")
            return
        var ok = False
        var row = self.jump_row(c, 0, ok)
        if not ok:
            return
        if not self.can_add():
            return
        self.commit()
        self.append_row(row^)
        self.show("")

    def run_move(mut self, c: Cmd):
        """commands.md 8.13."""
        var ok = False
        var id = self.resolve_ref(c.at_ref, False, ok)
        if not ok:
            self.reject("no phrase id " + c.at_ref)
            return
        var i = self.find_index(id)
        if i < 0:
            self.reject("no phrase id " + String(id))
            return
        self.commit()
        if c.kind == C_UP:
            if i == 0:
                self.show("id " + String(id) + " is already at top")
                return
            self.rows.swap_elements(i, i - 1)
            var ac = AudioCmd(A_MOVE_PHRASE)
            ac.i = id
            ac.b = False
            ac.entry = id
            self.issue(ac^)
            self.show("moved " + String(id) + " up")
        else:
            if i == len(self.rows) - 1:
                self.show("id " + String(id) + " is already at bottom")
                return
            self.rows.swap_elements(i, i + 1)
            var ac = AudioCmd(A_MOVE_PHRASE)
            ac.i = id
            ac.b = True
            ac.entry = id
            self.issue(ac^)
            self.show("moved " + String(id) + " down")

    def tempo_value(mut self, c: Cmd, mut ok: Bool) -> Float64:
        """commands.md 8.14 / 8.15 value against the App's live copy."""
        ok = False
        var is_bpm = c.kind == C_BPM
        var err = String()
        var v = apply_change64(c.change, self.bpm if is_bpm else self.sus, err)
        if nbytes(err) > 0:
            self.reject(err)
            return 0.0
        if is_bpm:
            if not (v >= 20.0 and v <= 400.0):
                self.reject("bpm " + short64(v) + " out of range")
                return 0.0
        elif not (v >= 0.05 and v <= 10.0):
            self.reject("sustain " + short64(v) + "s out of range")
            return 0.0
        ok = True
        return v

    def tempo_row(self, is_bpm: Bool, v: Float64) -> Row:
        var row = Row(K_BPM if is_bpm else K_SUS, 0, ("bpm " if is_bpm else "s ") + short64(v))
        row.num = v
        return row^

    def run_tempo(mut self, c: Cmd):
        var ok = False
        var v = self.tempo_value(c, ok)
        if not ok:
            return
        if not self.can_add():
            return
        self.commit()
        var is_bpm = c.kind == C_BPM
        self.append_row(self.tempo_row(is_bpm, v))
        if is_bpm:
            self.bpm = v
            self.issue_f(A_SET_BPM, v)
            self.svc.clock_out_bpm(v)
            self.show("BPM line → " + fixed(v, 2))
        else:
            self.sus = v
            self.issue_f(A_SET_SUSTAIN, v)
            self.show("s line → " + fixed(v, 2) + "s")

    def current_globals(self) -> Globals:
        var g = Globals()
        g.vol = self.vol
        g.bus_vol = self.bus_vol.copy()
        g.dry = self.dry
        g.tuneto = self.tuneto
        return g^

    def run_tuneto(mut self, c: Cmd):
        """commands.md 8.16, tuning.md 2.5: the globals file first."""
        var tok = c.pitch.token()
        var g = self.current_globals()
        g.tuneto = tok
        var e = write_globals(self.globals_path, g)
        if nbytes(e) > 0:
            self.reject(e)
            return
        self.commit()
        self.base = tuneto_base(c.pitch)
        self.tuneto = tok
        self.show("tuneto " + tok + " → standard MIDI " + tok)

    def run_vol(mut self, c: Cmd):
        """commands.md 8.17 (live): the globals file first."""
        var g = self.current_globals()
        if c.vol.bus < 0:
            g.vol = c.vol.v
        else:
            g.bus_vol[c.vol.bus] = c.vol.v
        var e = write_globals(self.globals_path, g)
        if nbytes(e) > 0:
            self.reject(e)
            return
        self.commit()
        if c.vol.bus < 0:
            self.vol = c.vol.v
            self.issue_f(A_SET_VOL, Float64(c.vol.v))
            self.show("vol → " + fixed(Float64(c.vol.v), 2))
        else:
            self.bus_vol[c.vol.bus] = c.vol.v
            var ac = AudioCmd(A_SET_BUS_VOL)
            ac.i = c.vol.bus
            ac.f = Float64(c.vol.v)
            self.issue(ac^)
            self.show("vol " + target_name(c.vol.bus) + " → " + fixed(Float64(c.vol.v), 2))

    def run_delete_rows(mut self, c: Cmd):
        """commands.md 8.12: all or nothing, against a working copy."""
        var work = List[Int]()
        for r in self.rows:
            work.append(r.id)
        var deleted = List[Int]()
        var missing = List[String]()
        for rf in c.refs:
            var o = False
            var v = parse_int(rf, o)
            var id = -1
            var resolved = False
            if v >= 0:
                id = Int(v)
                resolved = True
            else:
                var k = Int(-v) if v > Int64.MIN else Int.MAX
                if k <= len(work):
                    id = work[len(work) - k]
                    resolved = True
            var at = -1
            if resolved:
                for i in range(len(work)):
                    if work[i] == id:
                        at = i
            if at < 0:
                var again = False
                if resolved and v >= 0:
                    for d in deleted:
                        if d == id:
                            again = True
                if not again:
                    missing.append(rf)
                continue
            _ = work.pop(at)
            deleted.append(id)
        if len(missing) > 0:
            self.reject("no id " + join(missing, " "))
            return
        self.commit()
        for id in deleted:
            var i = self.find_index(id)
            if i >= 0:
                _ = self.rows.pop(i)
            _ = self.jump_counters.pop(id, 0)
            self.issue_i(A_REMOVE_PHRASE, id, id)
        self.show("")

    # ------------------------------------------------------------ insert and edit (8.10, 8.11)

    def inner(mut self, c: Cmd) -> Cmd:
        var err = String()
        return parse_part(c.inner, self.reg, err)

    def control_row(mut self, ic: Cmd, edit: Bool, mut ok: Bool, mut msg: String) -> Row:
        """The row an inner bpm/s/vcf/fx/vol/dry/sym command makes, with its value checks
        against the App's live copies; msg is the description part of the message."""
        ok = False
        var row = Row(K_STOP, 0, "")
        var k = ic.kind
        if k == C_BPM or k == C_SUS:
            var vok = False
            var v = self.tempo_value(ic, vok)
            if not vok:
                return row^
            row = self.tempo_row(k == C_BPM, v)
            msg = ("bpm " + fixed(v, 2)) if k == C_BPM else ("s " + fixed(v, 2) + "s")
        elif k == C_VCF:
            var b = self.bank.copy()
            var err = String()
            var t = apply_vcf(b, ic.vcf, err)
            if t < 0:
                self.reject(err)
                return row^
            row = Row(K_VCF, 0, vcf_source(ic.vcf))
            row.vcf = ic.vcf.copy()
            msg = describe_vcf(b, t)
        elif k == C_FX:
            var f = self.fx.copy()
            var err = String()
            if not apply_fx(f, ic.fx, err):
                self.reject(err)
                return row^
            row = Row(K_FX, 0, fx_source(ic.fx))
            row.fx = ic.fx.copy()
            msg = describe_fx(f)
        elif k == C_VOL:
            var src = ("vol " + short32(ic.vol.v)) if ic.vol.bus < 0 else ("vol " + target_name(ic.vol.bus) + " " + short32(ic.vol.v))
            row = Row(K_VOL, 0, src)
            row.vol_bus = ic.vol.bus
            row.vol = ic.vol.v
        elif k == C_DRY:
            row = Row(K_DRY, 0, "dry " + short32(ic.dry))
            row.dry = ic.dry
        elif k == C_SYM:
            var src = sym_plain_source(ic.sym)
            if ic.sym.kind() == SYM_DRIVE:
                src = ("sym gain " if edit else "sym drive ") + short32(ic.sym.drive)
            row = Row(K_SYM, 0, src)
            row.sym = ic.sym.copy()
        ok = True
        return row^

    def insert_position(mut self, rf: String, mut ok: Bool) -> Int:
        ok = False
        var rok = False
        var id = self.resolve_ref(rf, False, rok)
        if not rok:
            self.reject("no phrase id " + rf)
            return 0
        var i = self.find_index(id)
        ok = True
        return i if i >= 0 else len(self.rows)

    def run_insert(mut self, c: Cmd):
        var ic = self.inner(c)
        var k = ic.kind
        var ok = False
        if k == C_PHRASE:
            var rh = List[Int]()
            var row = self.build_phrase_row(ic.phrase, 4, rh)
            var pos = self.insert_position(c.at_ref, ok)
            if not ok or not self.can_add():
                return
            self.commit()
            self.last_rhythm = rh^
            self.insert_row(row^, pos)
            self.show("inserted at " + String(pos))
            return
        if k == C_JUMP:
            if ic.jump.times == 1:
                self.reject("jump ×1 is a no-op; insert a phrase/control line or use j <id> 2")
                return
            var row = self.jump_row(ic, 1, ok)
            if not ok:
                return
            var pos = self.insert_position(c.at_ref, ok)
            if not ok or not self.can_add():
                return
            self.commit()
            self.insert_row(row^, pos)
            self.show("")
            return
        if k == C_NAM:
            if not ic.nam.schedulable():
                self.reject("this NAM utility command cannot be scheduled")
                return
            var pos = self.insert_position(c.at_ref, ok)
            if not ok:
                return
            self.run_nam(ic.nam, 1, pos)
            return
        var desc = String()
        var row = self.control_row(ic, False, ok, desc)
        if not ok:
            return
        var pos = self.insert_position(c.at_ref, ok)
        if not ok or not self.can_add():
            return
        self.commit()
        self.insert_row(row^, pos)
        if k == C_BPM:
            self.show("inserted bpm at " + String(pos))
        elif k == C_SUS:
            self.show("inserted sustain at " + String(pos))
        elif k == C_VCF:
            self.show("inserted vcf at " + String(pos))
        elif k == C_FX:
            self.show("inserted " + desc)
        else:
            self.show("inserted control at " + String(pos))

    def edit_target(mut self, rf: String, mut ok: Bool) -> Int:
        """commands.md 8.11: resolve the id; its row must exist. Returns the row's index."""
        ok = False
        var rok = False
        var id = self.resolve_ref(rf, False, rok)
        if not rok:
            self.reject("no phrase id " + rf)
            return -1
        var i = self.find_index(id)
        if i < 0:
            self.reject("no phrase id " + String(id))
            return -1
        ok = True
        return i

    def run_edit(mut self, c: Cmd):
        var ic = self.inner(c)
        var k = ic.kind
        var ok = False
        if k == C_JUMP:
            if ic.jump.times == 1:
                self.reject("jump ×1 is a no-op; edit the row to a phrase/control line or use j <id> 2")
                return
            # order: id, to, else, row
            var rok = False
            var id = self.resolve_ref(c.at_ref, False, rok)
            if not rok:
                self.reject("no phrase id " + c.at_ref)
                return
            var row = self.jump_row(ic, 2, ok)
            if not ok:
                return
            var idx = self.find_index(id)
            if idx < 0:
                self.reject("no phrase id " + String(id))
                return
            self.commit()
            var to = row.target
            var times = row.times
            self.replace_row(row^, idx)
            self.show("edited " + String(id) + " → jump to " + String(to) + " ×" + String(times))
            return
        if k == C_NAM:
            if not ic.nam.schedulable():
                self.reject("this NAM utility command cannot be scheduled")
                return
            var idx = self.edit_target(c.at_ref, ok)
            if not ok:
                return
            self.run_nam(ic.nam, 2, idx)
            return
        var idx = self.edit_target(c.at_ref, ok)
        if not ok:
            return
        var id = self.rows[idx].id
        if k == C_PHRASE:
            var rh = List[Int]()
            var row = self.build_phrase_row(ic.phrase, 4, rh)
            self.commit()
            self.last_rhythm = rh^
            self.replace_row(row^, idx)
            # editing a phrase moves playback to it (commands.md 8.11)
            self.position = Position()
            self.position.cur = idx
            self.position.sub = 0
            self.issue_i(A_SET_CUR_PHRASE, idx, -1)
            self.show("edited " + String(id))
            return
        var desc = String()
        var row = self.control_row(ic, True, ok, desc)
        if not ok:
            return
        self.commit()
        self.replace_row(row^, idx)
        if k == C_BPM or k == C_SUS or k == C_VCF or k == C_FX:
            self.show("edited " + String(id) + " → " + desc)
        else:
            self.show("edited " + String(id) + " → control")

    # ------------------------------------------------------------ audition (8.24, tuning.md 8)

    def run_audition(mut self, c: Cmd):
        var specs = c.phrase.specs.copy()
        var one: List[Int] = [1]
        var rh = resolve_rhythms(specs, one)
        var bar = build_bar(self.base, specs, rh, 4)
        var n = max(len(bar.scale), 1)
        var walk = List[Int]()
        for d in range(n):
            walk.append(d)
            walk.append(d)
        if n > 1:
            var d = n - 2
            while d >= 0:
                walk.append(d)
                walk.append(d)
                d -= 1
        bar.groups = List[Int]()
        bar.degrees = List[Int]()
        bar.ev_freq = List[Float64]()
        bar.ev_kick = List[Bool]()
        bar.waypoints = List[Int]()
        for d in walk:
            bar.groups.append(1)
            bar.degrees.append(d)
            bar.waypoints.append(d)
            bar.ev_freq.append(bar.scale[min(d, len(bar.scale) - 1)])
            bar.ev_kick.append(False)
        bar.waypoints.append(0)
        bar.total = len(walk)
        var srcs = List[String]()
        for s in specs:
            srcs.append(s.text)
        var label = join(srcs, ", ")
        var row = Row(K_PHRASE, PREVIEW_ID, "[preview] " + label)
        row.bar = bar^
        row.audition = True
        self.paused = False
        self.issue_kind(A_CLEAR)
        self.issue_f(A_SET_BPM, self.bpm)
        self.issue_f(A_SET_SUSTAIN, self.sus)
        var cb = AudioCmd(A_SET_VCF_BANK)
        cb.bank = self.bank.copy()
        self.issue(cb^)
        var cf = AudioCmd(A_SET_FX_SETTINGS)
        cf.fxs = self.fx.copy()
        self.issue(cf^)
        self.issue_f(A_SET_VOL, Float64(self.vol))
        self.issue_f(A_SET_DRY, Float64(self.dry))
        self.issue_b(A_SET_PAUSED, False)
        self.issue_row(A_ADD_PHRASE, row, 0)
        self.issue_i(A_SET_CUR_PHRASE, 0, -1)
        self.auditioning = True
        self.show("auditioning " + label)

    # ------------------------------------------------------------ nam (8.22, nam.md 1)

    def nam_place_row(mut self, nc: NamCmd, mode: Int, at: Int) -> Bool:
        """Adds or replaces the command's row (mode 0 append, 1 insert at `at`, 2 replace the row
        at index `at`); returns False when the bound rejected it."""
        var row = Row(K_NAM, 0, nc.src)
        row.nam = nc.copy()
        if mode == 2:
            self.commit()
            self.replace_row(row^, at)
            return True
        if not self.can_add():
            return False
        self.commit()
        if mode == 1:
            self.insert_row(row^, at)
        else:
            self.append_row(row^)
        return True

    def install_model(mut self, var b: Built):
        var c = AudioCmd(A_SET_NAM_MODEL)
        var m = b.models.pop()
        c.model = ArcPointer(ModelBox(m^))
        self.issue(c^)
        self.nam_has_model = True
        self.nam_enabled = True
        self.nam_unresolved = String()

    def start_fetch(mut self, nc: NamCmd, mode: Int, at: Int, url: String, name: String, load_after: Bool, adds_row: Bool):
        """nam.md 2.4: the one-fetch rule, then the row, the Fetch interaction and the worker."""
        if self.svc.fetch_busy():
            self.reject("NAM download already running; wait for it to finish, then run the command again")
            return
        var shown_url = url_without_query(url) if nc.kind != NAM_TONE3000 else "tone3000:" + String(nc.tone_id)
        if adds_row:
            if mode != 2 and len(self.rows) >= MAX_ROWS:
                _ = self.can_add()
                return
        if nc.kind == NAM_TONE3000:
            # nam.md 4.5 step 1: no usable token while a login waits: the row is added like any
            # accepted load and the part is a Command interaction (nam.md 8), nothing fetched
            var probe = FetchRequest()
            probe.tone3000 = True
            probe.tone_id = nc.tone_id
            probe.name = name
            var wm = self.svc.fetch_login_waiting(probe)
            if nbytes(wm) > 0:
                if adds_row:
                    _ = self.nam_place_row(nc, mode, at)
                else:
                    self.commit()
                self.show(wm)
                return
        var logged = not self.holding
        if logged:
            var f = Fields()
            f.add("url", shown_url)
            f.add("name", name)
            self.fetch_logged_ts = self.log.line_f(self.interaction, "Performer", "App", "Fetch", -1, f)
        if adds_row:
            _ = self.nam_place_row(nc, mode, at)
        else:
            self.commit()
        if logged:
            self.flush_part_audio(False)
        var req = FetchRequest()
        req.url = url
        req.name = name
        req.tone3000 = nc.kind == NAM_TONE3000
        req.tone_id = nc.tone_id
        req.load_after = load_after
        req.cache_dir = self.nam_cache_dir
        req.logged = logged
        req.interaction = self.interaction
        req.cause = self.fetch_logged_ts
        self.show(self.svc.fetch_start(req, self.log))

    def run_nam(mut self, nc: NamCmd, mode: Int, at: Int):
        """A nam command: plain (mode 0), inserted at position `at` (1) or replacing the row at
        index `at` (2). Every synchronous check comes before the row (nam.md 1.2)."""
        var k = nc.kind
        if k == NAM_OFF or k == NAM_ON or k == NAM_GAIN or k == NAM_INPUT:
            if not self.nam_place_row(nc, mode, at):
                return
            if k == NAM_OFF:
                self.issue_b(A_SET_NAM_ENABLED, False)
                self.nam_enabled = False
                self.show("NAM input amp off")
            elif k == NAM_ON:
                self.issue_b(A_SET_NAM_ENABLED, True)
                self.nam_enabled = True
                self.show("NAM input amp on" if self.nam_has_model else "NAM input amp on (no model loaded; run `nam <name>`)")
            elif k == NAM_GAIN:
                self.issue_f(A_SET_NAM_GAIN, Float64(nc.gain))
                self.show("NAM input gain " + fixed(Float64(nc.gain), 2))
            else:
                var c = AudioCmd(A_SET_NAM_INPUT)
                c.i = nc.route
                self.issue(c^)
                var rn = String("left") if nc.route == ROUTE_LEFT else (String("right") if nc.route == ROUTE_RIGHT else String("stereo"))
                self.show("NAM input → " + rn)
            return
        if k == NAM_LOGIN:
            self.commit()
            self.show(self.svc.nam_login())
            return
        if k == NAM_LOGOUT:
            self.commit()
            self.show(self.svc.nam_logout())
            return
        if k == NAM_SEARCH:
            self.commit()
            self.show(self.svc.nam_search(nc.value))
            return
        if k == NAM_LS:
            var m = nam_ls_message(self.nam_cache_dir)
            if m.startswith("✗ "):
                self.reject(substr(m, 4, nbytes(m)))
                return
            self.commit()
            self.show(m)
            return
        if k == NAM_LATENCY:
            self.commit()
            var c = AudioCmd(A_NAM_LATENCY_PROBE)
            c.i = nc.route
            self.issue(c^)
            self.show("measuring capture-to-playback device timestamps for " + ("right" if nc.route == ROUTE_RIGHT else "left") + " input…")
            return
        if k == NAM_IMPORT:
            self.run_nam_import(nc)
            return
        # the load kinds: load (URL or local), pin, tone3000
        var url = String()
        var name = String()
        if k == NAM_LOAD and is_url(nc.value):
            url = nc.value
            name = url_cache_name(url)
            if nbytes(name) == 0:
                self.reject("cannot infer a NAM cache name from that URL; run `nam import URL as name`")
                return
        elif k == NAM_PIN or k == NAM_TONE3000:
            url = nc.value
            name = sanitize_name(nc.name)
            if nbytes(name) == 0:
                self.reject("NAM pin name is empty" if k == NAM_PIN else "NAM tone3000 name is empty")
                return
        else:
            var b = resolve_and_build(nc.value, self.nam_cache_dir)
            if not b.ok:
                self.reject(b.err)
                return
            if not self.nam_place_row(nc, mode, at):
                return
            var msg = loaded_message(b.path, b.rate)
            self.install_model(b^)
            self.show(msg)
            return
        # a URL load, pin or tone3000: installed from the cache when it is there, else fetched
        if is_regular_file(cache_file(self.nam_cache_dir, name)):
            var b = build_cached(self.nam_cache_dir, name)
            if not b.ok:
                self.reject(b.err)
                return
            if not self.nam_place_row(nc, mode, at):
                return
            var msg = loaded_message(b.path, b.rate)
            self.install_model(b^)
            self.show(msg)
            return
        self.start_fetch(nc, mode, at, url, name, True, True)

    def run_nam_import(mut self, nc: NamCmd):
        """nam.md 1.3 import: a URL is fetched into the cache (not loaded); a local file is copied."""
        var src = nc.value
        if is_url(src):
            var name = sanitize_name(nc.name) if nc.has_name and nbytes(sanitize_name(nc.name)) > 0 else url_cache_name(src)
            if nbytes(name) == 0:
                self.reject("cannot infer a NAM cache name from that URL; run `nam import URL as name`")
                return
            self.start_fetch(nc, 0, 0, src, name, False, False)
            return
        if not is_regular_file(src):
            self.reject("NAM model file not found: " + src + "; run `nam import URL as name` to download into ./.nam, or `nam import FILENAME.nam as name` for a real local file")
            return
        var name = sanitize_name(nc.name) if nc.has_name and nbytes(sanitize_name(nc.name)) > 0 else path_cache_name(src)
        if file_size(src) > MAX_CAPTURE:
            self.reject("NAM model file is larger than 64 MiB: " + src)
            return
        var data: List[UInt8]
        try:
            data = read_file_bytes(src)
        except e:
            self.reject("NAM could not load " + src + ": " + String(e) + "; use a supported A1/A2 .nam file")
            return
        from nam import NamModel
        try:
            _ = NamModel.from_bytes(data.copy())
        except e:
            self.reject("NAM could not load " + src + ": " + String(e) + "; use a supported A1/A2 .nam file")
            return
        var e = cache_write(self.nam_cache_dir, name, data)
        if nbytes(e) > 0:
            self.reject(e)
            return
        self.commit()
        self.show("NAM capture imported: " + name)

    # ------------------------------------------------------------ save and load (8.26, 7)

    def session_command(mut self, c: Cmd):
        var path = c.path
        if c.kind == C_SAVE:
            if nbytes(path) == 0:
                path = self.session_path
            if nbytes(path) == 0:
                var ts = self.command_line(c.text)
                self.reject("usage: save <path>")
                self.end_command(ts)
                return
        var s = self.log.line(self.interaction, "Performer", "App", "Session", -1)
        var w = self.log.line(self.interaction, "App", "Disk", "ReadOrWrite", s)
        if c.kind == C_SAVE:
            try:
                write_file_text(path, save_session_text(self.rows, self.reg))
            except e:
                _ = self.log.line(self.interaction, "Disk", "App", "Failed", w)
                _ = self.log.line(self.interaction, "App", "Performer", "LoadFailed", s)
                self.reject("save failed: " + String(e))
                self.part_label = String("LoadFailed")
                return
            _ = self.log.line(self.interaction, "Disk", "App", "Done", w)
            self.session_path = path
            self.show("saved session → " + path)
            _ = self.log.line(self.interaction, "App", "Performer", "SessionSaved", s)
            self.part_label = String("SessionSaved")
            return
        var data: List[UInt8]
        try:
            data = read_file_bytes(path)
        except e:
            _ = self.log.line(self.interaction, "Disk", "App", "Failed", w)
            _ = self.log.line(self.interaction, "App", "Performer", "LoadFailed", s)
            self.reject("load failed: " + String(e))
            self.part_label = String("LoadFailed")
            return
        _ = self.log.line(self.interaction, "Disk", "App", "Done", w)
        var lr = load_session_text(data, self.bpm, self.sus, self.bank, self.fx, self.base)
        if not lr.ok:
            _ = self.log.line(self.interaction, "App", "Performer", "LoadFailed", s)
            self.reject("load failed: " + lr.err)
            self.part_label = String("LoadFailed")
            return
        # what a load sets (7.5)
        self.svc.abandon_fetches()
        self.rows = lr.rows.copy()
        var maxid = -1
        for r in self.rows:
            maxid = max(maxid, r.id)
        self.next_id = maxid + 1
        self.reg = lr.reg.copy()
        self.last_rhythm = lr.rhythm.copy()
        self.bpm = lr.bpm
        self.sus = lr.sus
        self.bank = lr.bank.copy()
        self.fx = lr.fx.copy()
        self.paused = False
        self.session_path = path
        self.overlay = OVERLAY_NONE
        self.auditioning = False
        self.jump_counters = Dict[Int, Int]()
        self.position = Position()
        self.nam_has_model = False
        self.nam_enabled = False
        # the audio side (5.5), with the NAM scan of nam.md 1.4
        self.issue_kind(A_CLEAR)
        self.issue_kind(A_RESET_SESSION_STATE)
        self.issue_start_settings(start_settings(self.rows))
        self.issue_volumes()
        self.issue_b(A_SET_PAUSED, False)
        var detail = String()
        var fetch = FetchRequest()
        var want_fetch = False
        self.nam_scan(detail, fetch, want_fetch)
        for i in range(len(self.rows)):
            var r = self.rows[i].copy()
            self.issue_row(A_ADD_PHRASE, r, 0)
        self.issue_i(A_SET_CUR_PHRASE, 0, -1)
        self.flush_part_audio(True)
        if want_fetch:
            # nam.md 1.4: the fetch (or the login it needs) starts with the load; its first
            # message is the load's NAM detail. It belongs to the Session interaction and writes
            # no lines of its own (req.logged is False).
            fetch.interaction = self.interaction
            fetch.cause = s
            detail = self.svc.fetch_start(fetch, self.log)
        var msg = "loaded session ← " + path
        if nbytes(detail) > 0:
            if detail.startswith("✗ "):
                msg = "✗ " + msg + "; " + substr(detail, 4, nbytes(detail))
            else:
                msg = msg + "; " + detail
        self.message = msg
        _ = self.log.line(self.interaction, "App", "Performer", "Loaded", s)
        self.part_label = String("Loaded")

    def nam_scan(mut self, mut detail: String, mut fetch: FetchRequest, mut want_fetch: Bool):
        """nam.md 1.4: one audio command per NAM row in file order; only the last load-type row
        supplies a model."""
        var last_load = -1
        for i in range(len(self.rows)):
            if self.rows[i].kind == K_NAM:
                var k = self.rows[i].nam.kind
                if k == NAM_LOAD or k == NAM_PIN or k == NAM_TONE3000:
                    last_load = i
        for i in range(len(self.rows)):
            if self.rows[i].kind != K_NAM:
                continue
            var nc = self.rows[i].nam.copy()
            var k = nc.kind
            if k == NAM_GAIN:
                self.issue_f(A_SET_NAM_GAIN, Float64(nc.gain))
            elif k == NAM_INPUT:
                var c = AudioCmd(A_SET_NAM_INPUT)
                c.i = nc.route
                self.issue(c^)
            elif k == NAM_ON or k == NAM_OFF:
                self.issue_b(A_SET_NAM_ENABLED, k == NAM_ON)
                self.nam_enabled = k == NAM_ON
            elif i != last_load:
                self.issue_b(A_SET_NAM_ENABLED, True)
                self.nam_enabled = True
            else:
                var installed = False
                if k == NAM_LOAD and not is_url(nc.value):
                    var b = resolve_and_build(nc.value, self.nam_cache_dir)
                    if b.ok:
                        self.install_model(b^)
                        installed = True
                    elif b.err.startswith("NAM model `"):
                        detail = "This score needs a NAM model for “" + nc.value + "”. What amp or tone should it use?"
                        self.nam_unresolved = nc.value
                    else:
                        detail = "✗ " + b.err
                else:
                    var name = url_cache_name(nc.value) if k == NAM_LOAD else sanitize_name(nc.name)
                    if nbytes(name) == 0:
                        if k == NAM_PIN:
                            detail = String("✗ NAM pin name is empty")
                        elif k == NAM_TONE3000:
                            detail = String("✗ NAM tone3000 name is empty")
                        else:
                            detail = String("✗ cannot infer a NAM cache name from that URL; run `nam import URL as name`")
                    elif is_regular_file(cache_file(self.nam_cache_dir, name)):
                        var b = build_cached(self.nam_cache_dir, name)
                        if b.ok:
                            self.install_model(b^)
                            installed = True
                        else:
                            detail = "✗ " + b.err
                    else:
                        want_fetch = True
                        fetch.url = nc.value
                        fetch.name = name
                        fetch.tone3000 = k == NAM_TONE3000
                        fetch.tone_id = nc.tone_id
                        fetch.load_after = True
                        fetch.cache_dir = self.nam_cache_dir
                        fetch.logged = False   # the detail is fetch_start's message (load_session)
                if not installed:
                    self.issue_b(A_SET_NAM_ENABLED, True)
                    self.nam_enabled = True

    # ------------------------------------------------------------ record (8.7, services.md 1)

    def record(mut self, c: Cmd):
        if self.svc.record_busy():
            var ts = self.command_line(c.text)
            self.reject("already rendering")
            self.end_command(ts)
            return
        if len(self.rows) == 0:
            var ts = self.command_line(c.text)
            self.reject("nothing to record; add a phrase first, then run m again")
            self.end_command(ts)
            return
        var req = RecordRequest(c.count, self.rows.copy(), start_settings(self.rows))
        var e = self.svc.record_check(req)
        if nbytes(e) > 0:
            var ts = self.command_line(c.text)
            self.reject(e)
            self.end_command(ts)
            return
        req.interaction = self.interaction
        req.cause = self.log.line(self.interaction, "Performer", "App", "Record", -1)
        self.show("◉ rendering " + String(c.count) + "×…")
        self.svc.record_start(req, self.log)
        self.part_label = String("Started")

    # ------------------------------------------------------------ LLM prompts (8.27, services.md 3)

    def ask_llm(mut self, c: Cmd):
        var edit = is_edit_request(c.prompt)
        var e = self.svc.llm_check(c.provider, c.prompt, edit)
        if nbytes(e) > 0:
            var ts = self.command_line(c.text)
            self.reject(e)
            self.end_command(ts)
            return
        var f = Fields()
        f.add("provider", "openai" if c.provider == PROVIDER_CHATGPT else "anthropic")
        f.add("text", c.prompt)
        var req = LlmRequest()
        req.provider = c.provider
        req.prompt = c.prompt
        req.edit = edit
        req.score = score_view(self.rows)
        req.language_reference = language_reference()
        req.next_id = self.next_id
        req.interaction = self.interaction
        req.cause = self.log.line_f(self.interaction, "Performer", "App", "Prompt", -1, f)
        self.show(self.svc.llm_start(req, self.log))
        self.part_label = String("Started")

    def snapshot(self) -> Snapshot:
        return Snapshot(self.rows.copy(), self.next_id, self.last_rhythm.copy(), self.bpm, self.sus, self.bank.copy(), self.fx.copy(), self.paused, self.reg.copy(), self.auditioning, self.position.copy())

    def restore(mut self, s: Snapshot):
        self.rows = s.rows.copy()
        self.next_id = s.next_id
        self.last_rhythm = s.last_rhythm.copy()
        self.bpm = s.bpm
        self.sus = s.sus
        self.bank = s.bank.copy()
        self.fx = s.fx.copy()
        self.paused = s.paused
        self.reg = s.reg.copy()
        self.auditioning = s.auditioning
        self.position = s.pos.copy()

    def apply_llm_commands(mut self, commands: List[String], interaction: Int, cause: Int) -> String:
        """services.md 3.12 (and 3.13): check every command, then apply them all with their audio
        commands held, or roll back. Logs Apply / Applied / RolledBack; returns the message."""
        var saved_interaction = self.interaction
        self.interaction = interaction
        var msg = String()
        if len(commands) == 0:
            msg = String("✗ the LLM did not return any commands; ask it to return maqam-live commands separated by semicolons or newlines")
            _ = self.log.line(interaction, "App", "Performer", "RolledBack", cause)
            self.message = msg
            self.interaction = saved_interaction
            return msg^
        var cmds = minimize_commands(commands, self.next_id, self.reg)
        for cmd in cmds:
            var err = String()
            var pc = parse_part(trim(cmd), self.reg, err)
            var bad = String()
            if nbytes(err) > 0:
                bad = "✗ LLM returned `" + cmd + "`, which is not valid: " + err + "; ask it to return maqam-live commands only"
            elif llm_nam_refused(pc):
                bad = "✗ LLM returned `" + cmd + "`, but NAM is live input state, not a score edit; import a real .nam file with `nam import FILENAME.nam as name`, then run `nam name` yourself"
            elif not llm_allowed(pc):
                bad = "✗ LLM returned `" + cmd + "`, but LLM edits cannot run save/load/playback/system commands; ask it for score-edit commands only"
            if nbytes(bad) > 0:
                _ = self.log.line(interaction, "App", "Performer", "RolledBack", cause)
                self.message = bad
                self.interaction = saved_interaction
                return bad^
        var snap = self.snapshot()
        self.holding = True
        self.held.clear()
        for cmd in cmds:
            self.part_rejected = False
            self.part_audio.clear()
            var err = String()
            var pc = parse_part(trim(cmd), self.reg, err)
            if nbytes(err) > 0:
                self.reject(err)
            else:
                self.run(pc)
            for i in range(len(self.part_audio)):
                self.held.append(self.part_audio[i].copy())
            self.part_audio.clear()
            if self.part_rejected:
                var e = self.message
                self.restore(snap)
                self.held.clear()
                self.holding = False
                msg = e + "; restored the previous phrases, so ask for a simpler edit or try again"
                self.message = msg
                _ = self.log.line(interaction, "App", "Performer", "RolledBack", cause)
                self.interaction = saved_interaction
                return msg^
        self.holding = False
        for i in range(len(self.held)):
            _ = self.log.to_audio(interaction, "Apply", Fields())
            self.sent.append(self.held[i].copy())
        self.held.clear()
        msg = "LLM applied " + String(len(cmds)) + " edit command(s)"
        self.message = msg
        _ = self.log.line(interaction, "App", "Performer", "Applied", cause)
        self.interaction = saved_interaction
        return msg^

    # ------------------------------------------------------------ the App tick

    def service_tick(mut self):
        """Outcomes of the services since the last tick (call at every App tick, terminal.md 2.3)."""
        var f = self.log.take_failure()
        if nbytes(f) > 0:
            self.message = "✗ " + f
        var evs = self.svc.poll(self.log)
        for ev in evs:
            if ev.kind == EV_MESSAGE:
                self.message = ev.text
            elif ev.kind == EV_LLM_COMMANDS:
                var m = self.apply_llm_commands(ev.commands, ev.interaction, ev.cause)
                self.svc.llm_applied(m)
            elif ev.kind == EV_CLOCK_BPM:
                # services.md 4.2: clockin's tempo goes to Audio as SetBpm, not logged; neither the
                # timeline, nor the App's bpm, nor clockout change
                var c = AudioCmd(A_SET_BPM)
                c.f = ev.value
                self.sent.append(c^)
            elif ev.kind == EV_NAM_MODEL:
                var c = AudioCmd(A_SET_NAM_MODEL)
                c.model = ev.model
                if ev.logged:
                    _ = self.log.to_audio(ev.interaction, "NamModel", Fields())
                self.sent.append(c^)
                self.nam_has_model = True
                self.nam_enabled = True
                self.message = ev.text
                if ev.logged:
                    _ = self.log.line(ev.interaction, "App", "Performer", "NamLoaded", ev.cause)

    # ------------------------------------------------------------ what the audio thread publishes

    def set_position(mut self, p: Position):
        self.position = p.copy()

    def set_jump_counter(mut self, id: Int, value: Int):
        self.jump_counters[id] = value

    # ------------------------------------------------------------ what the terminal shows

    def score(self) -> String:
        """The score view (timeline.md 5.6)."""
        return score_view(self.rows)

    def status(self) -> String:
        """The line shown when there is no message (terminal.md 3.6)."""
        return status_line(self.paused, self.bpm, self.sus, self.bank, self.fx, self.vol, len(self.rows))

    def registry_overlay(self) -> List[String]:
        return registry_lines(self.reg)

    def session_name(self) -> String:
        """terminal.md 3.4: the final path component of the session path ("" none)."""
        return base_name(self.session_path) if nbytes(self.session_path) > 0 else String()

    def globals_name(self) -> String:
        return base_name(self.globals_path)

    def nam_status(self) -> String:
        """terminal.md 3.10 (the App's view; `login`, `downloading` and `error` are the services')."""
        if not self.nam_has_model:
            return String(NAM_STATUS_NONE)
        return String("on") if self.nam_enabled else String("bypass")

    def tab(mut self, input: String) -> String:
        """Tab completion (commands.md 12): returns the new input; sets the message as it says."""
        var c = complete(input, self.rows)
        if c.set_message:
            self.message = c.message
        return c.input
