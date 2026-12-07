# The seam between the App and the services (services.md: recording, LLM requests, MIDI clock;
# nam.md: downloads, search, TONE3000 login). The App parses and validates every command itself
# (commands.md) and calls a Services implementation only for the parts that need a worker, a
# process, a device or the network. `NoServices` is the stub the App uses until the real services
# are plugged in: it reports "not available" and behaves as the offline network seam (nam.md 5).
#
# Threading contract: every method is called on the App's thread and must not block. Work that
# takes time runs on the implementation's own workers; its outcomes come back through `poll`,
# which the App calls at every App tick (`App.service_tick`). The implementation logs the lines of
# its own branch steps (Render, Encode, Ask, Download, Cached, ... of eventlog.md 4) through the
# EventLog it is handed, under the interaction number and cause ts in the request; the App logs
# the branch's first line (Record, Prompt, Fetch) before the start call and the lines it takes
# part in afterwards (Apply, Applied, RolledBack, NamModel, NamLoaded).

from std.os import getenv
from std.memory import ArcPointer
from std.collections import Optional
from num import lower, nbytes
from eventlog import EventLog, Fields
from timeline import Row, StartSettings, ModelBox

comptime EV_MESSAGE = 0        # text: the new message (a `✗ ` prefix is an error)
comptime EV_LLM_COMMANDS = 1   # commands: an edit's returned commands (services.md 3.11), to check and apply
comptime EV_NAM_MODEL = 2      # model, path, rate: a fetched capture to install (load_after)
comptime EV_CLOCK_BPM = 3      # value: a tempo a running clockin measured (services.md 4.2): the
                               # App sends SetBpm(value) to Audio, not logged, nothing else changes


struct RecordRequest(Copyable, Movable):
    var count: Int                 # cycles (services.md 1.1)
    var rows: List[Row]            # a copy of the timeline
    var start: StartSettings       # services.md 1.3
    var interaction: Int
    var cause: Int                 # ts of the Record line

    def __init__(out self, count: Int, var rows: List[Row], var start: StartSettings):
        self.count = count
        self.rows = rows^
        self.start = start^
        self.interaction = 0
        self.cause = -1


struct LlmRequest(Copyable, Movable):
    var provider: Int              # 0 chatgpt, 1 claude
    var prompt: String             # the prompt after its prefix (services.md 3.1)
    var edit: Bool                 # services.md 3.2
    var score: String              # the score context (services.md 3.5) at this moment
    var language_reference: String # commands.md Appendix A
    var next_id: Int               # for 3.13 minimizing
    var interaction: Int
    var cause: Int                 # ts of the Prompt line

    def __init__(out self):
        self.provider = 0
        self.prompt = String()
        self.edit = False
        self.score = String()
        self.language_reference = String()
        self.next_id = 0
        self.interaction = 0
        self.cause = -1


struct FetchRequest(Copyable, Movable):
    var url: String                # the URL as typed ("" for tone3000)
    var name: String               # the sanitized cache name
    var tone3000: Bool
    var tone_id: UInt64
    var load_after: Bool           # install when cached (load, pin, tone3000) or only cache (import)
    var cache_dir: String
    var logged: Bool               # a Fetch interaction (false: started by a session load or an LLM edit)
    var interaction: Int
    var cause: Int                 # ts of the Fetch line

    def __init__(out self):
        self.url = String()
        self.name = String()
        self.tone3000 = False
        self.tone_id = 0
        self.load_after = True
        self.cache_dir = String()
        self.logged = True
        self.interaction = 0
        self.cause = -1


struct ServiceEvent(Copyable, Movable):
    var kind: Int
    var text: String
    var commands: List[String]
    var model: Optional[ArcPointer[ModelBox]]
    var path: String
    var interaction: Int
    var cause: Int
    var logged: Bool
    var value: Float64

    def __init__(out self, kind: Int, text: String):
        self.kind = kind
        self.text = text
        self.commands = List[String]()
        self.model = None
        self.path = String()
        self.interaction = 0
        self.cause = -1
        self.logged = False
        self.value = 0.0


trait Services(Movable, Deinitable):
    def __init__(out self): ...

    # recording (services.md 1). record_busy is check 1 of 1.2; record_check checks 3 to 5 and
    # returns the rejection text (without `✗ `) or ""; record_start starts the worker after the App
    # has shown `◉ rendering {N}×…` and logged Record.
    def record_busy(mut self) -> Bool: ...
    def record_check(mut self, req: RecordRequest) -> String: ...
    def record_start(mut self, req: RecordRequest, mut log: EventLog): ...

    # LLM (services.md 3.3): llm_check is steps 1 and 2 (in flight, credentials), returning the
    # rejection text (without `✗ `) or ""; llm_start runs steps 3 to 5, logs Ask and returns the
    # message (`asking {provider}...`). An edit's commands come back as EV_LLM_COMMANDS; the App
    # then reports the application result through llm_applied (for the history, 3.6).
    def llm_check(mut self, provider: Int, prompt: String, edit: Bool) -> String: ...
    def llm_start(mut self, req: LlmRequest, mut log: EventLog) -> String: ...
    def llm_applied(mut self, result: String): ...

    # MIDI clock (services.md 4): the App has already shown `clock ← {device}` / `clock → {device}`.
    # clock_out is handed the App's current bpm (4.3); clock_out_bpm the value of each executed
    # `bpm <value>` command.
    def clock_in(mut self, device: String): ...
    def clock_out(mut self, device: String, bpm: Float64): ...
    def clock_out_bpm(mut self, bpm: Float64): ...

    # NAM network parts (nam.md 2.4, 3, 4): fetch_busy is the one-fetch rule; fetch_start starts a
    # download (the App has logged Fetch and the row's Phrase lines when req.logged) and returns
    # its first message (`downloading NAM capture → {n}`).
    def fetch_busy(mut self) -> Bool: ...
    # nam.md 4.5 step 1: for a `tone3000` fetch, the message to show instead of fetching when there
    # is no usable token and a login is already waiting (a Command interaction, nam.md 8), else "".
    def fetch_login_waiting(mut self, req: FetchRequest) -> String: ...
    def fetch_start(mut self, req: FetchRequest, mut log: EventLog) -> String: ...
    def abandon_fetches(mut self): ...
    def nam_login(mut self) -> String: ...
    def nam_logout(mut self) -> String: ...
    def nam_search(mut self, query: String) -> String: ...

    # outcomes of the workers, in order, since the last poll
    def poll(mut self, mut log: EventLog) -> List[ServiceEvent]: ...


def is_edit_request(prompt: String) -> Bool:
    """services.md 3.2."""
    var p = lower(_lstrip(prompt))
    var finds: List[String] = ["find ", "search ", "look up ", "lookup ", "browse "]
    var heres: List[String] = ["set it here", "use it here", "load it here", "apply it here", "set that here", "use that here", "load that here", "apply that here"]
    for f in finds:
        if p.startswith(f):
            for h in heres:
                if p.find(h) >= 0:
                    return True
    var acts: List[String] = ["let's ", "lets ", "i need ", "we need ", "i want ", "we want ", "please ", "can you ", "make ", "add ", "do ", "put ", "use ", "enable ", "turn on ", "set ", "create ", "change ", "replace ", "insert ", "delete "]
    for a in acts:
        if p.startswith(a):
            return True
    if p.startswith("what ") or p.startswith("why ") or p.find("valid value") >= 0 or p.find("explain") >= 0:
        return False
    var hows: List[String] = ["how do i get ", "how do i add ", "how do i use ", "how do i enable ", "how do i turn on ", "how can i get ", "how can i add ", "how can i use ", "how can i enable ", "how can i turn on "]
    for h in hows:
        if p.startswith(h):
            return True
    return False


def _lstrip(s: String) -> String:
    var i = 0
    var b = s.as_bytes()
    while i < len(b) and (b[i] == 32 or b[i] == 9 or b[i] == 10 or b[i] == 13 or b[i] == 11 or b[i] == 12):
        i += 1
    return String(s[byte=i:])


def llm_key_message(provider: Int, edit: Bool) -> String:
    """services.md 3.3 step 2 texts."""
    if provider == 0:
        if edit:
            return String("environment variable OPENAI_API_KEY needs to be set to ask chatgpt to edit")
        return String("environment variable OPENAI_API_KEY needs to be set to talk to chatgpt")
    if edit:
        return String("environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to ask claude to edit")
    return String("environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to talk to claude")


struct NoServices(Services):
    """The stub: no recorder, no LLM client, no MIDI, and the offline network seam."""
    var has_openai: Bool
    var has_claude: Bool
    var pending: List[ServiceEvent]
    var pending_fetch: List[FetchRequest]
    var download_ts: List[Int]
    var network_attempts: Int

    def __init__(out self):
        # read once, at construction (credentials are checked, never stored)
        self.has_openai = nbytes(getenv("OPENAI_API_KEY")) > 0
        self.has_claude = nbytes(getenv("ANTHROPIC_API_KEY")) > 0 or nbytes(getenv("CLAUDE_API_KEY")) > 0
        self.pending = List[ServiceEvent]()
        self.pending_fetch = List[FetchRequest]()
        self.download_ts = List[Int]()
        self.network_attempts = 0

    def record_busy(mut self) -> Bool:
        return False

    def record_check(mut self, req: RecordRequest) -> String:
        # SPEC GAP: the stub has no recorder; it rejects after the App's own checks.
        return String("recording is not available in this build")

    def record_start(mut self, req: RecordRequest, mut log: EventLog):
        pass

    def llm_check(mut self, provider: Int, prompt: String, edit: Bool) -> String:
        var has = self.has_openai if provider == 0 else self.has_claude
        if not has:
            return llm_key_message(provider, edit)
        # SPEC GAP: the stub has no LLM client.
        return String("LLM requests are not available in this build")

    def llm_start(mut self, req: LlmRequest, mut log: EventLog) -> String:
        return String("✗ LLM requests are not available in this build")

    def llm_applied(mut self, result: String):
        pass

    def clock_in(mut self, device: String):
        self.pending.append(ServiceEvent(EV_MESSAGE, "✗ clockin: cannot open " + device + ": MIDI clock is not available in this build"))

    def clock_out(mut self, device: String, bpm: Float64):
        self.pending.append(ServiceEvent(EV_MESSAGE, "✗ clockout: cannot open " + device + ": MIDI clock is not available in this build"))

    def clock_out_bpm(mut self, bpm: Float64):
        pass

    def fetch_busy(mut self) -> Bool:
        return len(self.pending_fetch) > 0

    def fetch_login_waiting(mut self, req: FetchRequest) -> String:
        return String()   # the stub never starts a login

    def fetch_start(mut self, req: FetchRequest, mut log: EventLog) -> String:
        self.network_attempts += 1
        var t = -1
        if req.logged:
            t = log.line(req.interaction, "App", "Web", "Download", req.cause)
        self.pending_fetch.append(req.copy())
        self.download_ts.append(t)
        if req.tone3000:
            return "downloading TONE3000 tone " + String(req.tone_id) + " → " + req.name
        return "downloading NAM capture → " + req.name

    def abandon_fetches(mut self):
        pass

    def nam_login(mut self) -> String:
        self.network_attempts += 1
        return String("✗ TONE3000 login failed: network disabled (MAQAM_OFFLINE)")

    def nam_logout(mut self) -> String:
        # SPEC GAP: the stub keeps no credentials file.
        return String("TONE3000 credentials removed")

    def nam_search(mut self, query: String) -> String:
        self.network_attempts += 1
        return "✗ NAM search failed: request failed: network disabled (MAQAM_OFFLINE)"

    def poll(mut self, mut log: EventLog) -> List[ServiceEvent]:
        var out = self.pending.copy()
        self.pending.clear()
        for i in range(len(self.pending_fetch)):
            ref r = self.pending_fetch[i]
            var url = r.url if not r.tone3000 else "tone3000:" + String(r.tone_id)
            var msg = "✗ NAM download failed from " + url + ": request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again; check the URL, network connection, or download the .nam file manually and run `nam import FILENAME.nam as " + r.name + "`"
            if r.logged:
                _ = log.line(r.interaction, "Web", "App", "DownloadFailed", self.download_ts[i])
                _ = log.line(r.interaction, "App", "Performer", "NamFailed", r.cause)
            out.append(ServiceEvent(EV_MESSAGE, msg))
        self.pending_fetch.clear()
        self.download_ts.clear()
        return out^
