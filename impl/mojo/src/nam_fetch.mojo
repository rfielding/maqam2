# The fetch lifecycle (nam.md 2.4) and the TONE3000 fetch (4.5 steps 2 and 3), as a job a worker
# thread runs (worker.mojo). The App checks the one-fetch rule and shows the start message
# (`fetch_start_message`); the job does steps 2..5 off the UI thread and leaves its outcome in
# its fields; the App installs `model` (SetNamModel) only when `has_model` and the fetch was
# not rolled back (services.md 3.12).
#
# Positive invariant: a capture lands at {cache dir}/{sanitize(n)}.nam only through `.part` and
# rename, and only bytes that built as a model are renamed in (2.4 step 3).
# Negative requirements and controls: no `.part` left on any failure (removed on every failure
# path below); a download over 64 MiB stops (the sink's limit); the bearer token only to https
# TONE3000 hosts (t3k_host_gets_token) and never in a message (model URLs shown without query).

from std.memory import ArcPointer
from std.ffi import external_call, c_int
from worker import Job
from num import nbytes
from fileio import read_file_bytes
from http import Seam, http_request, http_error, transport_message, USER_AGENT
from http_types import BodySink, HttpRequest, Progress
from http_text import url_without_query
from nam import NamModel
from nam_cache import (
    sanitize, cache_path, part_path, mkdir_p, open_part, flush_close, rename_file, unlink_quiet,
    cache_has_room, cache_full_message, cannot_create_cache, loaded_message, CAPTURE_MAX,
)
from tone3000 import TokenEnv, t3k_token, t3k_model_url, t3k_host_gets_token, unix_now

comptime FETCH_OK = 0
comptime FETCH_DOWNLOAD_FAILED = 1   # event log DownloadFailed, NamFailed
comptime FETCH_CACHE_FAILED = 2      # event log CacheFailed, NamFailed (the rename)
comptime FETCH_NEEDS_LOGIN = 3       # 4.5 step 2: the token failed; the App starts a login


def fetch_start_message(n: String, is_tone3000: Bool, tone_id: UInt64) -> String:
    if is_tone3000:
        return "downloading TONE3000 tone " + String(tone_id) + " → " + n
    return "downloading NAM capture → " + n


def fetch_busy_message() -> String:
    return String("✗ NAM download already running; wait for it to finish, then run the command again")


def downloaded_message(n: String) -> String:
    return "NAM capture downloaded: " + n


struct FetchJob(Job):
    # inputs
    var seam: Seam
    var url: String
    var is_tone3000: Bool
    var tone_id: UInt64
    var name: String
    var cache_dir: String
    var load_after: Bool
    var te: TokenEnv
    var login_waiting: Bool
    var progress: ArcPointer[Progress]
    # outputs
    var outcome: Int
    var message: String       # the message to show (✗ … on failure)
    var model: NamModel
    var has_model: Bool
    var model_built: Bool     # event log `Model`
    var renamed: Bool         # event log `CacheWrite`, `Cached`
    var shown_url: String

    def __init__(out self, seam: Seam, url: String, name: String, cache_dir: String, load_after: Bool, te: TokenEnv):
        self.seam = seam.copy()
        self.url = url
        self.is_tone3000 = False
        self.tone_id = 0
        self.name = sanitize(name)
        self.cache_dir = cache_dir
        self.load_after = load_after
        self.te = te.copy()
        self.login_waiting = False
        self.progress = ArcPointer(Progress())
        self.outcome = FETCH_OK
        self.message = String()
        self.model = NamModel()
        self.has_model = False
        self.model_built = False
        self.renamed = False
        self.shown_url = url

    @staticmethod
    def tone3000(seam: Seam, tone_id: UInt64, name: String, cache_dir: String, te: TokenEnv, login_waiting: Bool) -> FetchJob:
        var j = FetchJob(seam, String(), name, cache_dir, True, te)
        j.is_tone3000 = True
        j.tone_id = tone_id
        j.login_waiting = login_waiting
        return j^

    def _fail(mut self, outcome: Int, err: String):
        self.outcome = outcome
        self.message = "✗ " + err

    def run(mut self):
        var token = String()
        if self.is_tone3000:
            var tr = t3k_token(self.seam, self.te, unix_now())
            if not tr.ok:
                if self.login_waiting:
                    self._fail(FETCH_DOWNLOAD_FAILED, "TONE3000 login expired; run `nam login`")
                else:
                    self.outcome = FETCH_NEEDS_LOGIN
                return
            token = tr.token
            var err = String()
            var mu = t3k_model_url(self.seam, token, self.tone_id, err)
            if nbytes(err) > 0:
                self._fail(FETCH_DOWNLOAD_FAILED, err)
                return
            self.url = mu
            self.shown_url = url_without_query(mu)
        self.download(token)

    def download(mut self, token: String):
        """2.4 steps 2..5."""
        var n = self.name
        var url = self.url
        var shown = self.shown_url
        var manual = "download the .nam file manually and run `nam import FILENAME.nam as " + n + "`"
        try:
            mkdir_p(self.cache_dir)
        except e:
            self._fail(FETCH_DOWNLOAD_FAILED, cannot_create_cache(self.cache_dir, String(e)))
            return
        if not cache_has_room(self.cache_dir, n, CAPTURE_MAX):
            self._fail(FETCH_DOWNLOAD_FAILED, cache_full_message(self.cache_dir))
            return
        var part = part_path(self.cache_dir, n)
        var fd: c_int
        try:
            fd = open_part(part)
        except e:
            self._fail(FETCH_DOWNLOAD_FAILED, "cannot write NAM download " + part + ": " + String(e) + "; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR")
            return
        var req = HttpRequest("GET", url, 120)
        req.header("User-Agent: " + USER_AGENT)
        if nbytes(token) > 0 and t3k_host_gets_token(url):
            req.header("Authorization: Bearer " + token)
        var sink = BodySink(CAPTURE_MAX)
        sink.fd = fd
        sink.progress = self.progress
        sink.has_progress = True
        var resp = http_request(self.seam, req^, sink)
        if resp.over:
            _ = external_call["close", c_int](fd)
            unlink_quiet(part)
            if sink.streaming():
                self._fail(FETCH_DOWNLOAD_FAILED, "NAM download from " + shown + " exceeds 64 MiB; " + manual)
            else:
                self._fail(FETCH_DOWNLOAD_FAILED, "NAM download failed from " + shown + ": response larger than 4 MiB; check the URL, network connection, or " + manual)
            return
        if nbytes(resp.write_err) > 0:
            _ = external_call["close", c_int](fd)
            unlink_quiet(part)
            self._fail(FETCH_DOWNLOAD_FAILED, "cannot write NAM download " + part + ": " + resp.write_err + "; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR")
            return
        if nbytes(resp.transport_err) > 0 and sink.streaming() and sink.total > 0:
            _ = external_call["close", c_int](fd)
            unlink_quiet(part)
            self._fail(FETCH_DOWNLOAD_FAILED, "NAM download read failed from " + shown + ": " + resp.transport_err + "; check your network connection and try again")
            return
        if not resp.ok():
            _ = external_call["close", c_int](fd)
            unlink_quiet(part)
            self._fail(FETCH_DOWNLOAD_FAILED, "NAM download failed from " + shown + ": " + http_error(resp) + "; check the URL, network connection, or " + manual)
            return
        try:
            flush_close(fd)
        except e:
            unlink_quiet(part)
            self._fail(FETCH_DOWNLOAD_FAILED, "cannot finish NAM download " + part + ": " + String(e) + "; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR")
            return
        # 3: build from the .part bytes; junk never enters the cache
        try:
            var data = read_file_bytes(part)
            self.model = NamModel.from_bytes(data^)
        except e:
            unlink_quiet(part)
            self._fail(FETCH_DOWNLOAD_FAILED, "NAM could not load " + shown + ": " + String(e) + "; use a supported A1/A2 .nam file")
            return
        self.model_built = True
        # 4: rename into the cache
        var dest = cache_path(self.cache_dir, n)
        try:
            rename_file(part, dest)
        except e:
            unlink_quiet(part)
            self._fail(FETCH_CACHE_FAILED, "cannot move NAM download into " + dest + ": " + String(e) + "; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR")
            return
        self.renamed = True
        # 5
        if self.load_after:
            self.has_model = True
            self.message = loaded_message(dest, self.model.sample_rate())
        else:
            self.message = downloaded_message(n)
