# LiveServices: the Services of services_api.mojo on top of the service libraries: recording
# (services.md 1, record.mojo), LLM requests (3, llm.mojo), MIDI clock (4, midi.mojo), NAM
# downloads, TONE3000 login and search (nam.md 2.4, 3.4, 4; nam_fetch.mojo, oauth.mojo,
# http_nam_search.mojo). Every method runs on the App's thread and returns at once: the work runs
# on `Worker[T]` threads and its outcome is collected by `poll`, which the App calls at every App
# tick. The environment is read once, at construction (Seam.from_env, LlmEnv.from_env,
# TokenEnv.from_env, tmp_base_from_env, client_id_from_env); tests replace `seam` (and `te`,
# `tmp_base`) right after construction.
#
# Event log (eventlog.md 3, 4): the App writes every line; this object writes the lines of the
# branch steps the services take part in, all on the App's thread (in record_start, llm_start,
# fetch_start and poll): Render; Encode .. RecordDone/RecordFailed; Ask; Commands, Answer,
# Explained, LlmFailed, AskFailed; Download, Model, CacheWrite, Cached, NamCached, CacheFailed,
# DownloadFailed, NamFailed. The App writes Record, Prompt, Fetch before the start call and
# Apply, Applied, RolledBack, NamModel, NamLoaded afterwards.
#
# Positive invariants: every started Record, Prompt and logged Fetch interaction is answered by
# one terminal line once its worker finishes (RecordDone/RecordFailed; Commands then the App's
# Applied/RolledBack, Explained, AskFailed; NamLoaded/NamCached/NamFailed); a downloaded model
# reaches the App (EV_NAM_MODEL) only after its rename into the cache (Cached precedes NamModel).
# Negative requirements and controls: the App thread never waits on the network, a long render
# or an LLM (only the bounded clock replacement of 4.1 and the `ffmpeg -version` check of 1.2
# step 5 run on it); no secret reaches a message, the history or the log (no logged field holds
# a token, the job texts carry none); a fetch abandoned by a session load or rolled back with an
# LLM edit never installs its model; a second recording, LLM request or fetch is refused while
# one runs.

from std.memory import ArcPointer
from std.collections import Optional
from num import nbytes
from eventlog import EventLog, Fields
from timeline import ModelBox
from nam import NamModel
from worker import Worker
from services_api import (
    Services, ServiceEvent, RecordRequest, LlmRequest, FetchRequest, EV_MESSAGE,
    EV_LLM_COMMANDS, EV_NAM_MODEL, EV_CLOCK_BPM,
)
from http import Seam
from http_types import Progress
from record import RecordJob, tmp_base_from_env, record_crash_message
from record_mix import RecordProgress
from record_expand import record_precheck
from ffmpeg import ffmpeg_check
from llm import LlmJob, LlmEnv, llm_start_refusal, asking_message, llm_crash_message
from llm_prompt import system_prompt, edit_prompt
from llm_edit import ChatMessage, history_append, edit_history_result
from midi import ClockInJob, ClockOutJob, ClockShared, clock_open_failed, clock_send_bpm, clock_take_bpm, CLOCK_IN, CLOCK_OUT
from nam_fetch import (
    FetchJob, fetch_start_message, fetch_busy_message, downloaded_message, FETCH_DOWNLOAD_FAILED,
    FETCH_CACHE_FAILED, FETCH_NEEDS_LOGIN,
)
from oauth import LoginJob, client_id_from_env, login_started_message, login_waiting_message, login_finish, login_crash_message
from http_nam_search import SearchJob, search_start_message, search_crash_message
from tone3000 import TokenEnv, has_usable_token_locally, t3k_logout, unix_now
from tui_services import UiServices, Progress as UiProgress

# the NAM status the services add to the App's view (terminal.md 3.10)
comptime NAM_SVC_NONE = 0
comptime NAM_SVC_LOGIN = 1
comptime NAM_SVC_DOWNLOADING = 2
comptime NAM_SVC_ERROR = 3


def _strip_x(s: String) -> String:
    """A rejection text without its `✗ ` (the App adds it back)."""
    if s.startswith("✗ "):
        return String(s[byte=4:])
    return s


struct LiveServices(UiServices):
    # the environment, read once
    var seam: Seam
    var llm_env: LlmEnv
    var te: TokenEnv
    var tmp_base: String
    var client_id_env: String
    # recording (services.md 1)
    var rec: Optional[Worker[RecordJob]]
    var rec_progress: ArcPointer[RecordProgress]
    var rec_interaction: Int
    var rec_m: Int                 # ts of Record
    var rec_r: Int                 # ts of Render
    var last_recording: String     # the path of the last recording saved in this run
    # LLM (services.md 3)
    var llm: Optional[Worker[LlmJob]]
    var llm_interaction: Int
    var llm_p: Int                 # ts of Prompt
    var llm_q: Int                 # ts of Ask
    var llm_sent: String           # the sent prompt, for the history (3.6)
    var history: List[ChatMessage]
    var edit_cmds: List[String]
    var edit_waiting: Bool         # commands handed to the App, llm_applied not yet called
    var edit_fetch: Bool           # a fetch started while the App applied those commands
    # MIDI clock (services.md 4)
    var cin: Optional[Worker[ClockInJob]]
    var cin_shared: ArcPointer[ClockShared]
    var cin_seq: Int64
    var cout: Optional[Worker[ClockOutJob]]
    var cout_shared: ArcPointer[ClockShared]
    # NAM fetch (nam.md 2.4, 4.5)
    var fetch: Optional[Worker[FetchJob]]
    var fetch_req: FetchRequest
    var fetch_g: Int               # ts of Download
    var fetch_rolled_back: Bool
    var fetch_progress: ArcPointer[Progress]
    var abandoned: List[Worker[FetchJob]]
    var nam_state: Int
    # TONE3000 login (nam.md 4.2) and the fetch waiting for it (4.5 step 1)
    var login: Optional[Worker[LoginJob]]
    var login_abandoned: Bool
    var old_logins: List[Worker[LoginJob]]
    var waiting: Optional[FetchRequest]
    var waiting_g: Int
    var dropped: List[FetchRequest]   # logged fetches ended without a result, answered at poll
    var dropped_g: List[Int]
    # search (nam.md 1.3)
    var search: Optional[Worker[SearchJob]]
    # outcomes not yet polled
    var pending: List[ServiceEvent]

    def __init__(out self):
        self.seam = Seam.from_env()
        self.llm_env = LlmEnv.from_env()
        self.te = TokenEnv.from_env()
        self.tmp_base = tmp_base_from_env()
        self.client_id_env = client_id_from_env()
        self.rec = None
        self.rec_progress = ArcPointer(RecordProgress())
        self.rec_interaction = 0
        self.rec_m = -1
        self.rec_r = -1
        self.last_recording = String()
        self.llm = None
        self.llm_interaction = 0
        self.llm_p = -1
        self.llm_q = -1
        self.llm_sent = String()
        self.history = List[ChatMessage]()
        self.edit_cmds = List[String]()
        self.edit_waiting = False
        self.edit_fetch = False
        self.cin = None
        self.cin_shared = ArcPointer(ClockShared())
        self.cin_seq = 0
        self.cout = None
        self.cout_shared = ArcPointer(ClockShared())
        self.fetch = None
        self.fetch_req = FetchRequest()
        self.fetch_g = -1
        self.fetch_rolled_back = False
        self.fetch_progress = ArcPointer(Progress())
        self.abandoned = List[Worker[FetchJob]]()
        self.nam_state = NAM_SVC_NONE
        self.login = None
        self.login_abandoned = False
        self.old_logins = List[Worker[LoginJob]]()
        self.waiting = None
        self.waiting_g = -1
        self.dropped = List[FetchRequest]()
        self.dropped_g = List[Int]()
        self.search = None
        self.pending = List[ServiceEvent]()

    def __del__(deinit self):
        # The clocks end with the process (4.1): stop them (clockout writes 0xFC) and wait the
        # bounded loop sleep. Other running workers are abandoned (services.md 1.11): detached.
        if self.cin:
            _ = self.cin_shared[].stop.store(1)
            self.cin.value().join()
        if self.cout:
            _ = self.cout_shared[].stop.store(1)
            self.cout.value().join()
        if self.rec:
            self.rec.value().detach()
        if self.llm:
            self.llm.value().detach()
        if self.fetch:
            self.fetch.value().detach()
        if self.login:
            self.login.value().detach()
        if self.search:
            self.search.value().detach()
        for i in range(len(self.abandoned)):
            self.abandoned[i].detach()
        for i in range(len(self.old_logins)):
            self.old_logins[i].detach()

    # ------------------------------------------------------------ what the TUI shows of the services

    def record_progress(self, mut done: Int, mut total: Int) -> Bool:
        """terminal.md 3.7: True while a recording runs, with its mix progress."""
        if not self.rec:
            return False
        done = Int(self.rec_progress[].done.load())
        total = Int(self.rec_progress[].total.load())
        return True

    def download_progress(self, mut bytes: Int, mut length: Int) -> Bool:
        """nam.md 7.4: True while a fetch runs, with (downloaded bytes, Content-Length or -1)."""
        if not self.fetch:
            return False
        bytes = Int(self.fetch_progress[].bytes.load())
        length = Int(self.fetch_progress[].length.load())
        return True

    def nam_status_word(self) -> String:
        """terminal.md 3.10: `login`, `downloading` or `error` when the services set the NAM
        status, else "" (the App's own view, App.nam_status, applies)."""
        if self.nam_state == NAM_SVC_LOGIN:
            return String("login")
        if self.nam_state == NAM_SVC_DOWNLOADING:
            return String("downloading")
        if self.nam_state == NAM_SVC_ERROR:
            return String("error")
        return String()

    def progress(mut self) -> UiProgress:
        """terminal.md 3.7 / 3.10 / services.md 5.3: one frame's view of the workers."""
        var p = UiProgress.idle()
        var d = 0
        var t = 0
        if self.record_progress(d, t):
            p.recording = True
            p.rec_done = d
            p.rec_total = t
        var b = 0
        var l = 0
        if self.download_progress(b, l):
            p.downloading = True
            p.dl_bytes = b
            p.dl_total = l if l > 0 else 0
            p.dl_load = self.fetch_req.load_after and not self.fetch_rolled_back
            p.dl_name = self.fetch_req.name
        p.last_recording = self.last_recording
        p.llm_busy = Bool(self.llm) or self.edit_waiting
        p.nam_status = self.nam_status_word()
        return p^

    def history_len(self) -> Int:
        return len(self.history)

    def history_at(self, i: Int) -> ChatMessage:
        return self.history[i].copy()

    def busy(self) -> Bool:
        """Any worker other than the clocks still running (tests wait on this)."""
        return Bool(self.rec) or Bool(self.llm) or Bool(self.fetch) or Bool(self.login) or Bool(self.search) or len(self.abandoned) > 0

    # ------------------------------------------------------------ recording (services.md 1)

    def record_busy(mut self) -> Bool:
        return Bool(self.rec)

    def record_check(mut self, req: RecordRequest) -> String:
        var e = record_precheck(req.rows, req.count, False)
        if nbytes(e) > 0:
            return _strip_x(e)
        return _strip_x(ffmpeg_check())

    def record_start(mut self, req: RecordRequest, mut log: EventLog):
        self.rec_interaction = req.interaction
        self.rec_m = req.cause
        self.rec_r = log.line(req.interaction, "App", "Recorder", "Render", req.cause)
        var job = RecordJob(req.rows.copy(), req.count, self.tmp_base)
        self.rec_progress = job.progress
        var w = Worker[RecordJob](job^)
        if not w.start():
            # 1.11: a recorder that cannot run is a failure like any other
            _ = log.line(req.interaction, "Recorder", "App", "RenderFailed", self.rec_r)
            _ = log.line(req.interaction, "App", "Performer", "RecordFailed", self.rec_m)
            self.pending.append(ServiceEvent(EV_MESSAGE, record_crash_message()))
            return
        self.rec = w^

    def _record_done(mut self, mut log: EventLog):
        var w = self.rec.take()
        w.join()
        ref j = w.job()
        var I = self.rec_interaction
        var e_ts = -1
        var mp_ts = -1
        for name in j.events:
            if name == "Encode":
                e_ts = log.line(I, "Recorder", "Ffmpeg", "Encode", self.rec_r)
            elif name == "Encoded" or name == "EncodeFailed":
                _ = log.line(I, "Ffmpeg", "Recorder", name, e_ts)
            elif name == "WriteMp4":
                mp_ts = log.line(I, "Recorder", "Disk", "WriteMp4", self.rec_r)
            elif name == "Written" or name == "WriteFailed":
                _ = log.line(I, "Disk", "Recorder", name, mp_ts)
            elif name == "Saved":
                self.last_recording = j.path
                var f = Fields()
                f.add("path", j.path)
                _ = log.line_f(I, "Recorder", "App", "Saved", self.rec_r, f)
            elif name == "RenderFailed":
                _ = log.line(I, "Recorder", "App", "RenderFailed", self.rec_r)
            elif name == "RecordDone" or name == "RecordFailed":
                _ = log.line(I, "App", "Performer", name, self.rec_m)
        var msg = j.message
        if nbytes(msg) == 0:
            # the job ended without a result (1.11: stopped unexpectedly)
            _ = log.line(I, "Recorder", "App", "RenderFailed", self.rec_r)
            _ = log.line(I, "App", "Performer", "RecordFailed", self.rec_m)
            msg = record_crash_message()
        self.pending.append(ServiceEvent(EV_MESSAGE, msg))

    # ------------------------------------------------------------ LLM (services.md 3)

    def llm_check(mut self, provider: Int, prompt: String, edit: Bool) -> String:
        return _strip_x(llm_start_refusal(provider, edit, Bool(self.llm) or self.edit_waiting, self.llm_env))

    def llm_start(mut self, req: LlmRequest, mut log: EventLog) -> String:
        self.llm_interaction = req.interaction
        self.llm_p = req.cause
        self.llm_sent = edit_prompt(req.prompt) if req.edit else req.prompt
        self.llm_q = log.line(req.interaction, "App", "Llm", "Ask", req.cause)
        var job = LlmJob(self.seam, self.te, req.provider, self.llm_env, system_prompt(req.score), self.history, self.llm_sent, req.edit)
        var w = Worker[LlmJob](job^)
        if not w.start():
            _ = log.line(req.interaction, "Llm", "App", "LlmFailed", self.llm_q)
            _ = log.line(req.interaction, "App", "Performer", "AskFailed", self.llm_p)
            self.pending.append(ServiceEvent(EV_MESSAGE, llm_crash_message()))
            return asking_message(req.provider, req.edit)
        self.llm = w^
        return asking_message(req.provider, req.edit)

    def llm_applied(mut self, result: String):
        """3.6: the edit's exchange, with the App's application result; 3.12: a rolled-back edit
        installs no capture its `nam pin`/`nam tone3000` started."""
        if not self.edit_waiting:
            return
        self.edit_waiting = False
        history_append(self.history, self.llm_sent, edit_history_result(self.edit_cmds, result))
        if self.edit_fetch and result.startswith("✗"):
            self.fetch_rolled_back = True
        self.edit_fetch = False

    def _llm_done(mut self, mut log: EventLog):
        var w = self.llm.take()
        w.join()
        ref j = w.job()
        var I = self.llm_interaction
        if not j.ok:
            _ = log.line(I, "Llm", "App", "LlmFailed", self.llm_q)
            _ = log.line(I, "App", "Performer", "AskFailed", self.llm_p)
            self.pending.append(ServiceEvent(EV_MESSAGE, ("✗ " + j.err) if nbytes(j.err) > 0 else llm_crash_message()))
            return
        if not j.is_edit:
            _ = log.line(I, "Llm", "App", "Answer", self.llm_q)
            _ = log.line(I, "App", "Performer", "Explained", self.llm_p)
            history_append(self.history, self.llm_sent, j.answer)
            self.pending.append(ServiceEvent(EV_MESSAGE, j.answer))
            return
        var f = Fields()
        f.add("count", String(len(j.commands)))
        _ = log.line_f(I, "Llm", "App", "Commands", self.llm_q, f)
        self.edit_cmds = j.commands.copy()
        self.edit_waiting = True
        self.edit_fetch = False
        var ev = ServiceEvent(EV_LLM_COMMANDS, String())
        ev.commands = j.commands.copy()
        ev.interaction = I
        ev.cause = self.llm_p
        self.pending.append(ev^)

    # ------------------------------------------------------------ MIDI clock (services.md 4)

    def clock_in(mut self, device: String):
        if self.cin:
            _ = self.cin_shared[].stop.store(1)
            var old = self.cin.take()
            old.join()
        var job = ClockInJob(device)
        self.cin_shared = job.shared
        self.cin_seq = 0
        var w = Worker[ClockInJob](job^)
        if not w.start():
            self.pending.append(ServiceEvent(EV_MESSAGE, clock_open_failed(CLOCK_IN, device, "could not start the clock thread")))
            return
        self.cin = w^

    def clock_out(mut self, device: String, bpm: Float64):
        if self.cout:
            # 4.1: the old worker writes 0xFC and exits (within one 2 ms loop sleep) before the
            # new one opens its device
            _ = self.cout_shared[].stop.store(1)
            var old = self.cout.take()
            old.join()
        # 4.3: bpm = max(App's current bpm, 1)
        var job = ClockOutJob(device, max(bpm, 1.0))
        self.cout_shared = job.shared
        var w = Worker[ClockOutJob](job^)
        if not w.start():
            self.pending.append(ServiceEvent(EV_MESSAGE, clock_open_failed(CLOCK_OUT, device, "could not start the clock thread")))
            return
        self.cout = w^

    def clock_out_bpm(mut self, bpm: Float64):
        """4.3: the value of an executed `bpm <value>` command, to a running clockout."""
        if self.cout:
            clock_send_bpm(self.cout_shared, bpm)

    def _clock_poll(mut self):
        if self.cin:
            var bpm: Float64 = 0.0
            if clock_take_bpm(self.cin_shared, self.cin_seq, bpm):
                var ev = ServiceEvent(EV_CLOCK_BPM, String())
                ev.value = bpm   # already clamped to 20..400 by the worker (4.2)
                self.pending.append(ev^)
            if self.cin.value().done():
                # opening failed, or end of file / a read error stopped it silently (4.1)
                var w = self.cin.take()
                w.join()
                if w.job().shared[].opened.load() < 0:
                    self.pending.append(ServiceEvent(EV_MESSAGE, clock_open_failed(CLOCK_IN, w.job().device, w.job().open_err)))
        if self.cout and self.cout.value().done():
            var w = self.cout.take()
            w.join()
            if w.job().shared[].opened.load() < 0:
                self.pending.append(ServiceEvent(EV_MESSAGE, clock_open_failed(CLOCK_OUT, w.job().device, w.job().open_err)))

    # ------------------------------------------------------------ NAM fetch (nam.md 2.4, 4.5)

    def fetch_busy(mut self) -> Bool:
        return Bool(self.fetch)

    def fetch_login_waiting(mut self, req: FetchRequest) -> String:
        """nam.md 4.5 step 1: a `tone3000` without a usable token while a login waits."""
        if req.tone3000 and Bool(self.login) and not self.login_abandoned and not has_usable_token_locally(self.te, unix_now()):
            return login_waiting_message()
        return String()

    def _drop(mut self, req: FetchRequest, g: Int):
        """A logged fetch that ends without a download result: answered DownloadFailed (when its
        Download was written) and NamFailed at the next poll."""
        if req.logged:
            self.dropped.append(req.copy())
            self.dropped_g.append(g)

    def _run_fetch(mut self, req: FetchRequest, g: Int) -> String:
        """2.4 step 1 for a fetch whose Download line (if logged) is g."""
        var login_waits = Bool(self.login) and not self.login_abandoned
        var job = FetchJob.tone3000(self.seam, req.tone_id, req.name, req.cache_dir, self.te, login_waits) if req.tone3000 else FetchJob(self.seam, req.url, req.name, req.cache_dir, req.load_after, self.te)
        self.fetch_progress = job.progress
        self.fetch_req = req.copy()
        self.fetch_g = g
        self.fetch_rolled_back = False
        var w = Worker[FetchJob](job^)
        if not w.start():
            self._drop(req, g)
            self.nam_state = NAM_SVC_ERROR
            var url = req.url if not req.tone3000 else "tone3000:" + String(req.tone_id)
            return "✗ NAM download failed from " + url + ": the download stopped unexpectedly; check the URL, network connection, or download the .nam file manually and run `nam import FILENAME.nam as " + req.name + "`"
        self.fetch = w^
        self.nam_state = NAM_SVC_DOWNLOADING
        return fetch_start_message(req.name, req.tone3000, req.tone_id)

    def fetch_start(mut self, req: FetchRequest, mut log: EventLog) -> String:
        if self.edit_waiting and not req.logged:
            self.edit_fetch = True
        if self.fetch:
            # the App checks the one-fetch rule first (a session load does not)
            self._drop(req, -1)
            return fetch_busy_message()
        if req.tone3000 and not has_usable_token_locally(self.te, unix_now()):
            if self.login and not self.login_abandoned:
                # the App asks fetch_login_waiting first (a Command interaction, nam.md 8); a
                # logged request reaching here is still answered NamFailed at the next poll
                self._drop(req, -1)
                return login_waiting_message()
            var g = -1
            if req.logged:
                g = log.line(req.interaction, "App", "Web", "Download", req.cause)
            self.waiting = req.copy()
            self.waiting_g = g
            return self._start_login()
        var g = -1
        if req.logged:
            g = log.line(req.interaction, "App", "Web", "Download", req.cause)
        return self._run_fetch(req, g)

    def abandon_fetches(mut self):
        """nam.md 1.4: a session load abandons a fetch in flight and a login wait; a late result is
        never installed (a file may still land in the cache)."""
        if self.fetch:
            var w = self.fetch.take()
            var fr = self.fetch_req.copy()
            self._drop(fr, self.fetch_g)
            self.abandoned.append(w^)
        self._drop_waiting()
        if self.login:
            self.login_abandoned = True
        self.nam_state = NAM_SVC_NONE

    def _fetch_done(mut self, mut log: EventLog):
        var w = self.fetch.take()
        w.join()
        ref j = w.job()
        var req = self.fetch_req.copy()
        var I = req.interaction
        var n = req.cause
        var g = self.fetch_g
        if j.outcome == FETCH_NEEDS_LOGIN:
            # 4.5 step 2: the fetch becomes the one waiting for login; its Download is written
            self.waiting = req.copy()
            self.waiting_g = g
            self.pending.append(ServiceEvent(EV_MESSAGE, self._start_login()))
            return
        if j.outcome == FETCH_DOWNLOAD_FAILED or nbytes(j.message) == 0:
            if req.logged:
                _ = log.line(I, "Web", "App", "DownloadFailed", g)
                _ = log.line(I, "App", "Performer", "NamFailed", n)
            self.nam_state = NAM_SVC_ERROR
            self.pending.append(ServiceEvent(EV_MESSAGE, j.message if nbytes(j.message) > 0 else "✗ NAM download failed from " + req.url + ": the download stopped unexpectedly; check the URL, network connection, or download the .nam file manually and run `nam import FILENAME.nam as " + req.name + "`"))
            return
        var k = -1
        if req.logged:
            _ = log.line(I, "Web", "App", "Model", g)
            k = log.line(I, "App", "Disk", "CacheWrite", n)
        if j.outcome == FETCH_CACHE_FAILED:
            if req.logged:
                _ = log.line(I, "Disk", "App", "CacheFailed", k)
                _ = log.line(I, "App", "Performer", "NamFailed", n)
            self.nam_state = NAM_SVC_ERROR
            self.pending.append(ServiceEvent(EV_MESSAGE, j.message))
            return
        if req.logged:
            _ = log.line(I, "Disk", "App", "Cached", k)
        self.nam_state = NAM_SVC_NONE
        if j.has_model and not self.fetch_rolled_back:
            var m = NamModel()
            swap(m, j.model)
            var ev = ServiceEvent(EV_NAM_MODEL, j.message)
            ev.model = ArcPointer(ModelBox(m^))
            ev.interaction = I
            ev.cause = n
            ev.logged = req.logged
            self.pending.append(ev^)
            return
        if req.load_after:
            # 2.4 step 5: rolled back with its LLM edit: cached, nothing installed
            self.pending.append(ServiceEvent(EV_MESSAGE, downloaded_message(req.name)))
            return
        if req.logged:
            _ = log.line(I, "App", "Performer", "NamCached", n)
        self.pending.append(ServiceEvent(EV_MESSAGE, j.message))

    # ------------------------------------------------------------ TONE3000 login (nam.md 4.2, 4.4)

    def _start_login(mut self) -> String:
        if self.login:
            # an abandoned login still waiting on its listener: forget it
            var old = self.login.take()
            self.old_logins.append(old^)
        self.login_abandoned = False
        var w = Worker[LoginJob](LoginJob(self.seam, self.client_id_env, self.te.auth_file))
        if not w.start():
            self.nam_state = NAM_SVC_ERROR
            self._drop_waiting()
            return login_crash_message()
        self.login = w^
        self.nam_state = NAM_SVC_LOGIN
        return login_started_message()

    def _drop_waiting(mut self):
        if self.waiting:
            var r = self.waiting.take()
            self._drop(r, self.waiting_g)

    def nam_login(mut self) -> String:
        if self.login and not self.login_abandoned:
            return login_waiting_message()
        return self._start_login()

    def nam_logout(mut self) -> String:
        """4.4: drop a fetch waiting for login, then delete the credentials file."""
        self._drop_waiting()
        return t3k_logout(self.te.auth_file)

    def _login_done(mut self, mut log: EventLog):
        var w = self.login.take()
        w.join()
        var msg = login_finish(w.job())   # saves the credentials on success
        if self.login_abandoned:
            self.login_abandoned = False
            return
        if msg.startswith("✗"):
            self.nam_state = NAM_SVC_ERROR
            self._drop_waiting()
            self.pending.append(ServiceEvent(EV_MESSAGE, msg))
            return
        self.nam_state = NAM_SVC_NONE
        if self.waiting:
            var r = self.waiting.take()
            if self.fetch:
                # SPEC GAP: another fetch started while the login waited; the one-fetch rule
                # drops the waiting one.
                self._drop(r, self.waiting_g)
                self.pending.append(ServiceEvent(EV_MESSAGE, fetch_busy_message()))
                return
            self.pending.append(ServiceEvent(EV_MESSAGE, self._run_fetch(r, self.waiting_g)))
            return
        self.pending.append(ServiceEvent(EV_MESSAGE, msg))

    # ------------------------------------------------------------ search (nam.md 1.3, 3.4)

    def nam_search(mut self, query: String) -> String:
        if self.search:
            # SPEC GAP: one search at a time; a second is refused while one runs.
            return String("✗ NAM search already running; wait for it to finish, then search again")
        var w = Worker[SearchJob](SearchJob(self.seam, self.te, query))
        if not w.start():
            return "✗ " + search_crash_message(query)
        self.search = w^
        return search_start_message(query)

    # ------------------------------------------------------------ the App tick

    def poll(mut self, mut log: EventLog) -> List[ServiceEvent]:
        for i in range(len(self.dropped)):
            ref r = self.dropped[i]
            if self.dropped_g[i] >= 0:
                _ = log.line(r.interaction, "Web", "App", "DownloadFailed", self.dropped_g[i])
            _ = log.line(r.interaction, "App", "Performer", "NamFailed", r.cause)
        self.dropped.clear()
        self.dropped_g.clear()
        if self.rec and self.rec.value().done():
            self._record_done(log)
        if self.llm and self.llm.value().done():
            self._llm_done(log)
        if self.fetch and self.fetch.value().done():
            self._fetch_done(log)
        if self.login and self.login.value().done():
            self._login_done(log)
        if self.search and self.search.value().done():
            var w = self.search.take()
            w.join()
            self.pending.append(ServiceEvent(EV_MESSAGE, w.job().message()))
        var i = 0
        while i < len(self.abandoned):
            if self.abandoned[i].done():
                var w = self.abandoned.pop(i)
                w.join()
            else:
                i += 1
        i = 0
        while i < len(self.old_logins):
            if self.old_logins[i].done():
                var w = self.old_logins.pop(i)
                w.join()
            else:
                i += 1
        self._clock_poll()
        var out = List[ServiceEvent]()
        swap(out, self.pending)
        return out^
