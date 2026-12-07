# What the terminal reads of the services beyond the App's Services trait (terminal.md 3.4 NAM
# status, 3.7 progress line; services.md 5.3 waiting in command mode): a recording rendering and
# its progress, a NAM download and its progress, the last finished recording, an LLM request in
# flight, and the services' part of the NAM status. `UiServices` extends `Services` with these
# queries; `UiStub` wraps the App's stub `NoServices` (nothing is ever in progress).

from eventlog import EventLog
from services_api import Services, NoServices, ServiceEvent, RecordRequest, LlmRequest, FetchRequest


@fieldwise_init
struct Progress(Copyable, Movable):
    """One frame's view of the workers (terminal.md 3.7)."""
    var recording: Bool       # a recording is pending or rendering
    var rec_done: Int
    var rec_total: Int
    var downloading: Bool     # a NAM download is in progress
    var dl_bytes: Int
    var dl_total: Int         # 0: unknown
    var dl_load: Bool         # the capture is loaded after download (`load`), else cached
    var dl_name: String
    var last_recording: String   # "" none finished in this run
    var llm_busy: Bool
    var nam_status: String    # "" or `login`, `downloading`, `error` (terminal.md 3.10)

    @staticmethod
    def idle() -> Progress:
        return Progress(False, 0, 0, False, 0, 0, False, String(), String(), False, String())


trait UiServices(Services):
    def progress(mut self) -> Progress: ...


struct UiStub(UiServices):
    """The stub services with nothing in progress."""
    var s: NoServices

    def __init__(out self):
        self.s = NoServices()

    def record_busy(mut self) -> Bool:
        return self.s.record_busy()

    def record_check(mut self, req: RecordRequest) -> String:
        return self.s.record_check(req)

    def record_start(mut self, req: RecordRequest, mut log: EventLog):
        self.s.record_start(req, log)

    def llm_check(mut self, provider: Int, prompt: String, edit: Bool) -> String:
        return self.s.llm_check(provider, prompt, edit)

    def llm_start(mut self, req: LlmRequest, mut log: EventLog) -> String:
        return self.s.llm_start(req, log)

    def llm_applied(mut self, result: String):
        self.s.llm_applied(result)

    def clock_in(mut self, device: String):
        self.s.clock_in(device)

    def clock_out(mut self, device: String, bpm: Float64):
        self.s.clock_out(device, bpm)

    def clock_out_bpm(mut self, bpm: Float64):
        self.s.clock_out_bpm(bpm)

    def fetch_busy(mut self) -> Bool:
        return self.s.fetch_busy()

    def fetch_login_waiting(mut self, req: FetchRequest) -> String:
        return self.s.fetch_login_waiting(req)

    def fetch_start(mut self, req: FetchRequest, mut log: EventLog) -> String:
        return self.s.fetch_start(req, log)

    def abandon_fetches(mut self):
        self.s.abandon_fetches()

    def nam_login(mut self) -> String:
        return self.s.nam_login()

    def nam_logout(mut self) -> String:
        return self.s.nam_logout()

    def nam_search(mut self, query: String) -> String:
        return self.s.nam_search(query)

    def poll(mut self, mut log: EventLog) -> List[ServiceEvent]:
        return self.s.poll(log)

    def progress(mut self) -> Progress:
        return Progress.idle()
