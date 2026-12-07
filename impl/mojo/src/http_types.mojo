# Types of one HTTP exchange shared by the seam (http.mojo) and the libcurl transport (curl.mojo):
# the request, the body sink (memory or streaming file, with the body bound and progress) and the
# exchange result.

from std.memory import ArcPointer
from std.atomic import Atomic
from std.ffi import external_call, c_int
from num import nbytes
from fileio import os_error_text


# ---------------------------------------------------------------- progress (shared with the App)

struct Progress(Movable):
    """Download progress a worker publishes and the App reads (nam.md 2.4 step 2, 7.4)."""
    var bytes: Atomic[Int64]
    var length: Atomic[Int64]   # -1 unknown
    var reports: Atomic[Int64]

    def __init__(out self):
        self.bytes = Atomic[Int64](0)
        self.length = Atomic[Int64](-1)
        self.reports = Atomic[Int64](0)


# ---------------------------------------------------------------- the body sink

struct BodySink(Movable):
    """Receives one response body. With a 2xx status and a file descriptor the body streams to
    the file (model downloads); otherwise it is kept in memory. Bytes beyond `limit` stop the
    transfer (`over`)."""
    var status: Int
    var fd: c_int          # -1: memory only
    var mem: List[UInt8]
    var limit: Int
    var total: Int
    var over: Bool
    var write_err: String
    var content_length: Int
    var progress: ArcPointer[Progress]
    var has_progress: Bool

    def __init__(out self, limit: Int):
        self.status = 0
        self.fd = -1
        self.mem = List[UInt8]()
        self.limit = limit
        self.total = 0
        self.over = False
        self.write_err = String()
        self.content_length = -1
        self.progress = ArcPointer(Progress())
        self.has_progress = False

    def begin(mut self, status: Int, content_length: Int):
        """A new response starts (also after a redirect)."""
        self.status = status
        self.mem.clear()
        self.total = 0
        self.content_length = content_length

    def streaming(self) -> Bool:
        return self.fd >= 0 and self.status >= 200 and self.status <= 299

    def put_addr(mut self, addr: Int, n: Int) -> Bool:
        """n bytes at addr; False stops the transfer."""
        if self.total + n > self.limit:
            self.over = True
            return False
        if self.streaming():
            var w = external_call["write", Int](self.fd, Pointer[UInt8, MutAnyOrigin](unsafe_from_address=addr), n)
            if w != n:
                self.write_err = os_error_text()
                return False
        else:
            var p = Pointer[UInt8, MutAnyOrigin](unsafe_from_address=addr)
            for i in range(n):
                self.mem.append(p[i])
        self.total += n
        if self.streaming() and self.has_progress:
            _ = self.progress[].bytes.store(Int64(self.total))
            _ = self.progress[].length.store(Int64(self.content_length))
            _ = self.progress[].reports.fetch_add(1)
        return True

    def put(mut self, data: List[UInt8]) -> Bool:
        return self.put_addr(Int(data.unsafe_ptr()), len(data))


# ---------------------------------------------------------------- requests and answers

struct HttpRequest(Copyable, Movable):
    var method: String
    var url: String
    var headers: List[String]     # "Name: value"
    var body: List[UInt8]
    var timeout_s: Int

    def __init__(out self, method: String, url: String, timeout_s: Int):
        self.method = method
        self.url = url
        self.headers = List[String]()
        self.body = List[UInt8]()
        self.timeout_s = timeout_s

    def header(mut self, h: String):
        self.headers.append(h)


struct Exchange(Movable):
    """What one exchange returns: a status, or a transport failure."""
    var status: Int
    var location: String
    var transport_err: String

    def __init__(out self):
        self.status = 0
        self.location = String()
        self.transport_err = String()


