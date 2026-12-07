# The network seam (nam.md 5, NET-1..3) and HTTP requests (nam.md 3.1, services.md 3.8).
#
# NET-1: every HTTP request, the OAuth loopback listener and every browser launch goes through a
# `Seam`; no other module opens sockets, resolves names or spawns the browser opener.
# NET-2: the offline variant fails every operation immediately with
# `network disabled (MAQAM_OFFLINE)` and counts the attempt.
# A third variant, the fake, serves canned responses for tests (nam.md 11 C19) and records every
# request; the live variant is libcurl (curl.mojo) plus POSIX sockets and posix_spawn.
#
# One exchange is `Seam.exchange` (no redirects); `http_request` adds the redirect rule, the
# Authorization rule (first request only), the success range and the body bounds.

from std.memory import ArcPointer
from std.atomic import Atomic
from std.os import getenv
from std.sys import CompilationTarget
from std.ffi import external_call, c_int
from num import nbytes, trim, cbuf
from http_text import (
    resolve_location, clean, cut_chars, url_without_query, bytes_of, utf8_lossy, find_from,
)
from json_out import json_parse_bytes, jstr
from fileio import os_error_text
from http_types import Progress, BodySink, HttpRequest, Exchange
from curl import curl_exchange
from worker_spawn import run_quiet

comptime SEAM_OFFLINE = 0
comptime SEAM_FAKE = 1
comptime SEAM_LIVE = 2

comptime OFFLINE_REASON = "network disabled (MAQAM_OFFLINE)"
comptime USER_AGENT = "maqam-live/1.1"
comptime MIB = 1048576
comptime BODY_LIMIT = 4 * 1048576          # API and HTML bodies (nam.md 3.1, services.md 3.8)
comptime CAPTURE_LIMIT = 64 * 1048576      # one capture (nam.md 2.3)
comptime MAX_REDIRECTS = 5


struct HttpResponse(Movable):
    var status: Int
    var body: List[UInt8]
    var transport_err: String     # non-empty: DNS, connect, TLS, timeout, redirects, offline
    var over: Bool                # the body exceeded its bound
    var write_err: String         # streaming to the file failed
    var final_url: String

    def __init__(out self):
        self.status = 0
        self.body = List[UInt8]()
        self.transport_err = String()
        self.over = False
        self.write_err = String()
        self.final_url = String()

    def ok(self) -> Bool:
        return nbytes(self.transport_err) == 0 and not self.over and nbytes(self.write_err) == 0 and self.status >= 200 and self.status <= 299

    def text(self) -> String:
        return utf8_lossy(self.body)


# ---------------------------------------------------------------- the fake transport

struct FakeRoute(Copyable, Movable):
    var method: String
    var url: String
    var status: Int
    var location: String
    var chunks: List[List[UInt8]]
    var send_length: Bool
    var transport_err: String

    def __init__(out self, method: String, url: String, status: Int):
        self.method = method
        self.url = url
        self.status = status
        self.location = String()
        self.chunks = List[List[UInt8]]()
        self.send_length = True
        self.transport_err = String()


struct SeamShared(Movable):
    var attempts: Atomic[Int64]
    var routes: List[FakeRoute]
    var log: List[String]          # one entry per exchange: "METHOD url" then "\n" + each header
    var bodies: List[String]
    var browser_opens: Int
    var listens: Int
    var callbacks: List[String]    # fake loopback: requests the "browser" sends, in order
    var responses: List[String]    # fake loopback: what the listener answered

    def __init__(out self):
        self.attempts = Atomic[Int64](0)
        self.routes = List[FakeRoute]()
        self.log = List[String]()
        self.bodies = List[String]()
        self.browser_opens = 0
        self.listens = 0
        self.callbacks = List[String]()
        self.responses = List[String]()


struct Seam(Copyable, Movable):
    var mode: Int
    var shared: ArcPointer[SeamShared]

    def __init__(out self, mode: Int):
        self.mode = mode
        self.shared = ArcPointer(SeamShared())

    @staticmethod
    def offline() -> Seam:
        return Seam(SEAM_OFFLINE)

    @staticmethod
    def fake() -> Seam:
        return Seam(SEAM_FAKE)

    @staticmethod
    def from_env() -> Seam:
        """NET-2: offline when MAQAM_OFFLINE is non-empty and not `0`, else live. Read once at
        startup by the App."""
        var v = getenv("MAQAM_OFFLINE")
        if nbytes(v) > 0 and v != "0":
            return Seam(SEAM_OFFLINE)
        return Seam(SEAM_LIVE)

    def attempts(self) -> Int:
        return Int(self.shared[].attempts.load())

    def add_route(mut self, var r: FakeRoute):
        self.shared[].routes.append(r^)

    def exchange(self, req: HttpRequest, mut sink: BodySink) -> Exchange:
        """One HTTP exchange, no redirects."""
        var ex = Exchange()
        if self.mode == SEAM_OFFLINE:
            _ = self.shared[].attempts.fetch_add(1)
            ex.transport_err = String(OFFLINE_REASON)
            return ex^
        if self.mode == SEAM_FAKE:
            _ = self.shared[].attempts.fetch_add(1)
            var entry = req.method + " " + req.url
            for h in req.headers:
                entry += "\n" + h
            self.shared[].log.append(entry)
            self.shared[].bodies.append(utf8_lossy(req.body))
            for r in self.shared[].routes:
                if r.method == req.method and r.url == req.url:
                    if nbytes(r.transport_err) > 0:
                        ex.transport_err = r.transport_err
                        return ex^
                    var total = 0
                    for c in r.chunks:
                        total += len(c)
                    sink.begin(r.status, total if r.send_length else -1)
                    ex.status = r.status
                    ex.location = r.location
                    for c in r.chunks:
                        if not sink.put(c):
                            return ex^
                    return ex^
            ex.transport_err = "no fake route for " + req.method + " " + req.url
            return ex^
        return curl_exchange(req, sink)

    def open_browser(self, url: String) -> String:
        """NET-1: the one place the browser opener runs; returns an error text or empty."""
        if self.mode == SEAM_OFFLINE:
            _ = self.shared[].attempts.fetch_add(1)
            return String(OFFLINE_REASON)
        if self.mode == SEAM_FAKE:
            _ = self.shared[].attempts.fetch_add(1)
            self.shared[].browser_opens += 1
            return String()
        var argv = List[String]()
        comptime if CompilationTarget.is_macos():
            argv.append("open")
        else:
            argv.append("xdg-open")
        argv.append(url)
        var r = run_quiet(argv)
        if r != 0:
            return "could not open browser; visit " + url
        return String()


    def listen(self) -> Listener:
        """NET-1: the OAuth loopback listener (nam.md 4.2 step 2), bound on localhost, port 0."""
        var l = Listener(self.mode, self.shared)
        if self.mode == SEAM_OFFLINE:
            _ = self.shared[].attempts.fetch_add(1)
            l.err = String(OFFLINE_REASON)
            return l^
        if self.mode == SEAM_FAKE:
            _ = self.shared[].attempts.fetch_add(1)
            self.shared[].listens += 1
            l.port = 49152
            return l^
        l.open_live()
        return l^


# ---------------------------------------------------------------- the loopback listener

def _sockaddr_loopback(port: Int) -> List[UInt8]:
    var a = List[UInt8](length=16, fill=0)
    comptime if CompilationTarget.is_macos():
        a[0] = 16
        a[1] = 2
    else:
        a[0] = 2
        a[1] = 0
    a[2] = UInt8((port >> 8) & 0xFF)
    a[3] = UInt8(port & 0xFF)
    a[4] = 127
    a[7] = 1
    return a^


struct Listener(Movable):
    var mode: Int
    var shared: ArcPointer[SeamShared]
    var fd: c_int
    var port: Int
    var err: String

    def __init__(out self, mode: Int, shared: ArcPointer[SeamShared]):
        self.mode = mode
        self.shared = shared
        self.fd = -1
        self.port = 0
        self.err = String()

    def open_live(mut self):
        var fd = external_call["socket", c_int](c_int(2), c_int(1), c_int(0))
        if fd < 0:
            self.err = os_error_text()
            return
        var sa = _sockaddr_loopback(0)
        if external_call["bind", c_int](fd, sa.unsafe_ptr(), UInt32(16)) != 0 or external_call["listen", c_int](fd, c_int(8)) != 0:
            self.err = os_error_text()
            _ = external_call["close", c_int](fd)
            return
        var out = List[UInt8](length=16, fill=0)
        var ln: UInt32 = 16
        _ = external_call["getsockname", c_int](fd, out.unsafe_ptr(), Pointer(to=ln))
        self.port = (Int(out[2]) << 8) | Int(out[3])
        self.fd = fd
        _ = sa^

    def _poll(self, fd: c_int, ms: Int) -> Bool:
        var pfd = List[UInt8](length=8, fill=0)
        var f = Int(fd)
        pfd[0] = UInt8(f & 0xFF)
        pfd[1] = UInt8((f >> 8) & 0xFF)
        pfd[2] = UInt8((f >> 16) & 0xFF)
        pfd[3] = UInt8((f >> 24) & 0xFF)
        pfd[4] = 1   # POLLIN
        var r = external_call["poll", c_int](pfd.unsafe_ptr(), UInt64(1), c_int(ms))
        var rev = Int(pfd[6]) | (Int(pfd[7]) << 8)
        _ = pfd^
        return r > 0 and rev != 0

    def accept(mut self, wait_ms: Int, mut conn: c_int, mut request: String) -> Bool:
        """One connection's request (up to 8192 bytes read with a 10 s timeout); False when
        nothing arrived within wait_ms (or, for the fake, no scripted request is left)."""
        if self.mode == SEAM_FAKE:
            if len(self.shared[].callbacks) == 0:
                return False
            request = self.shared[].callbacks.pop(0)
            conn = -1
            return True
        if self.fd < 0 or not self._poll(self.fd, wait_ms):
            return False
        var c = external_call["accept", c_int](self.fd, Int(0), Int(0))
        if c < 0:
            return False
        var buf = List[UInt8]()
        var chunk = List[UInt8](length=8192, fill=0)
        while len(buf) < 8192 and self._poll(c, 10000):
            var n = external_call["read", Int](c, chunk.unsafe_ptr(), 8192 - len(buf))
            if n <= 0:
                break
            for i in range(n):
                buf.append(chunk[i])
            if find_from(utf8_lossy(buf), "\r\n\r\n", 0) >= 0:
                break
        conn = c
        request = utf8_lossy(buf)
        return True

    def respond(mut self, conn: c_int, text: String):
        if self.mode == SEAM_FAKE:
            self.shared[].responses.append(text)
            return
        var b = bytes_of(text)
        _ = external_call["write", Int](conn, b.unsafe_ptr(), len(b))
        _ = external_call["close", c_int](conn)
        _ = b^

    def close(mut self):
        if self.fd >= 0:
            _ = external_call["close", c_int](self.fd)
            self.fd = -1


# ---------------------------------------------------------------- redirects, bounds, errors

def _is_redirect(code: Int) -> Bool:
    return code == 301 or code == 302 or code == 303 or code == 307 or code == 308


def http_request(seam: Seam, var req: HttpRequest, mut sink: BodySink) -> HttpResponse:
    """nam.md 3.1: GET follows 301/302/303/307/308, POST only 303 (as a GET); at most 5
    redirects, then `too many redirects`; Authorization only on the first request."""
    var resp = HttpResponse()
    var redirects = 0
    while True:
        var ex = seam.exchange(req, sink)
        resp.final_url = req.url
        if nbytes(ex.transport_err) > 0:
            resp.transport_err = ex.transport_err
            resp.over = sink.over
            return resp^
        if sink.over:
            resp.status = ex.status
            resp.over = True
            return resp^
        if nbytes(sink.write_err) > 0:
            resp.status = ex.status
            resp.write_err = sink.write_err
            return resp^
        var follow = _is_redirect(ex.status) and nbytes(ex.location) > 0
        if follow and req.method == "POST" and ex.status != 303:
            follow = False
        if not follow:
            resp.status = ex.status
            if not sink.streaming():
                resp.body = sink.mem.copy()
            return resp^
        if redirects >= MAX_REDIRECTS:
            resp.transport_err = String("too many redirects")
            return resp^
        redirects += 1
        var nxt = HttpRequest("GET" if ex.status == 303 else req.method, resolve_location(req.url, ex.location), req.timeout_s)
        if nxt.method == req.method:
            nxt.body = req.body.copy()
        for h in req.headers:
            if not h.lower().startswith("authorization:"):
                nxt.headers.append(h)
        req = nxt^


def body_error_detail(body: List[UInt8]) -> String:
    """The body's JSON string at /error/message, else /error/error/message, else the body text
    trimmed (not yet cleaned)."""
    try:
        var doc = json_parse_bytes(body)
        var ok = False
        var m = jstr(doc, 0, "/error/message", ok)
        if ok:
            return m
        m = jstr(doc, 0, "/error/error/message", ok)
        if ok:
            return m
    except:
        pass
    return trim(utf8_lossy(body))


def transport_message(reason: String) -> String:
    return "request failed: " + reason + "; check your network connection and try again"


def http_error(resp: HttpResponse) -> String:
    """nam.md 3.1 `{http error}`."""
    if nbytes(resp.transport_err) > 0:
        return transport_message(resp.transport_err)
    if resp.over:
        return String("response larger than 4 MiB")
    return "HTTP " + String(resp.status) + ": " + cut_chars(clean(body_error_detail(resp.body)), 200)


def get_text(seam: Seam, url: String, headers: List[String], timeout_s: Int) -> HttpResponse:
    """A GET whose body (API or HTML) is kept in memory up to 4 MiB."""
    var req = HttpRequest("GET", url, timeout_s)
    for h in headers:
        req.header(h)
    req.header("User-Agent: " + USER_AGENT)
    var sink = BodySink(BODY_LIMIT)
    return http_request(seam, req^, sink)


def post_body(seam: Seam, url: String, headers: List[String], body: String, timeout_s: Int) -> HttpResponse:
    var req = HttpRequest("POST", url, timeout_s)
    for h in headers:
        req.header(h)
    req.header("User-Agent: " + USER_AGENT)
    req.body = bytes_of(body)
    var sink = BodySink(BODY_LIMIT)
    return http_request(seam, req^, sink)
