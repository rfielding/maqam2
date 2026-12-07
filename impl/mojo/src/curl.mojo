# The live HTTP transport: the system's libcurl, loaded at run time with dlopen (no link flag,
# no other toolchain). One call is one exchange (nam.md 3.1): HTTP/1.1, TLS with certificate
# verification (libcurl's default), no automatic redirects (http.mojo follows them itself so the
# Authorization rule is exact), an overall time limit, the body into a BodySink.
#
# curl_easy_setopt and curl_easy_getinfo are variadic C functions. On x86-64 (System V) a
# variadic argument travels like a fixed one; on Apple Silicon variadic arguments go on the stack,
# so the value is passed as a ninth argument after six unused register arguments, which places it
# in the first stack slot, where the callee's va_arg reads it.
#
# If libcurl cannot be loaded every request fails as a transport failure with the reason
# `libcurl is not available on this system`.

from std.ffi import external_call, c_int, OwnedDLHandle
from std.sys import CompilationTarget
from num import cbuf, nbytes
from http_types import BodySink, HttpRequest, Exchange

comptime CURLOPT_WRITEDATA = 10001
comptime CURLOPT_URL = 10002
comptime CURLOPT_ERRORBUFFER = 10010
comptime CURLOPT_TIMEOUT = 13
comptime CURLOPT_WRITEFUNCTION = 20011
comptime CURLOPT_HTTPHEADER = 10023
comptime CURLOPT_NOSIGNAL = 99
comptime CURLOPT_HTTP_VERSION = 84
comptime CURLOPT_FOLLOWLOCATION = 52
comptime CURLOPT_POSTFIELDSIZE_LARGE = 30120
comptime CURLOPT_COPYPOSTFIELDS = 10165
comptime CURLOPT_POST = 47
comptime CURLOPT_HTTPGET = 80
comptime CURLOPT_PROTOCOLS_STR = 10318
comptime CURL_HTTP_VERSION_1_1 = 2
comptime CURLINFO_RESPONSE_CODE = 0x200002
comptime CURLINFO_REDIRECT_URL = 0x10001F
comptime CURLINFO_CONTENT_LENGTH_DOWNLOAD_T = 0x60000F
comptime CURLE_WRITE_ERROR = 23


def curl_library_name() -> String:
    comptime if CompilationTarget.is_macos():
        return String("/usr/lib/libcurl.4.dylib")
    else:
        return String("libcurl.so.4")


def curl_available() -> Bool:
    try:
        var h = OwnedDLHandle(curl_library_name())
        _ = h
        return True
    except:
        return False


def _setopt(h: OwnedDLHandle, easy: Int, opt: Int, val: Int) -> Int:
    comptime if CompilationTarget.is_macos():
        return Int(h.call["curl_easy_setopt", c_int](easy, c_int(opt), Int(0), Int(0), Int(0), Int(0), Int(0), Int(0), val))
    else:
        return Int(h.call["curl_easy_setopt", c_int](easy, c_int(opt), val))


def _getinfo(h: OwnedDLHandle, easy: Int, info: Int, out_addr: Int) -> Int:
    comptime if CompilationTarget.is_macos():
        return Int(h.call["curl_easy_getinfo", c_int](easy, c_int(info), Int(0), Int(0), Int(0), Int(0), Int(0), Int(0), out_addr))
    else:
        return Int(h.call["curl_easy_getinfo", c_int](easy, c_int(info), out_addr))


struct _Ctx(Movable):
    var sink_addr: Int
    var easy: Int
    var began: Bool

    def __init__(out self, sink_addr: Int, easy: Int):
        self.sink_addr = sink_addr
        self.easy = easy
        self.began = False


def _status_and_length(easy: Int, mut status: Int, mut length: Int):
    try:
        var h = OwnedDLHandle(curl_library_name())
        var code: Int = 0
        _ = _getinfo(h, easy, CURLINFO_RESPONSE_CODE, Int(Pointer(to=code)))
        var cl: Int = -1
        _ = _getinfo(h, easy, CURLINFO_CONTENT_LENGTH_DOWNLOAD_T, Int(Pointer(to=cl)))
        status = code
        length = cl
    except:
        pass


def _curl_write(ptr: Int, size: Int, nmemb: Int, ud: Int) abi("C") -> Int:
    var c = Pointer[_Ctx, MutAnyOrigin](unsafe_from_address=ud)
    var sink = Pointer[BodySink, MutAnyOrigin](unsafe_from_address=c[].sink_addr)
    var n = size * nmemb
    if not c[].began:
        var st = 0
        var cl = -1
        _status_and_length(c[].easy, st, cl)
        sink[].begin(st, cl)
        c[].began = True
    if n == 0:
        return 0
    if not sink[].put_addr(ptr, n):
        return 0
    return n


def _cstr_at(addr: Int) -> String:
    if addr == 0:
        return String()
    var n = external_call["strlen", Int](addr)
    var p = Pointer[UInt8, MutAnyOrigin](unsafe_from_address=addr)
    var b = List[UInt8](capacity=n)
    for i in range(n):
        b.append(p[i])
    return String(unsafe_from_utf8=Span(b))


def curl_exchange(req: HttpRequest, mut sink: BodySink) -> Exchange:
    var ex = Exchange()
    var h: OwnedDLHandle
    try:
        h = OwnedDLHandle(curl_library_name())
    except:
        ex.transport_err = String("libcurl is not available on this system")
        return ex^
    var easy = h.call["curl_easy_init", Int]()
    if easy == 0:
        ex.transport_err = String("libcurl could not start a request")
        return ex^
    var url = cbuf(req.url)
    var errbuf = List[UInt8](length=512, fill=0)
    var protos = cbuf("http,https")
    var hbufs = List[List[UInt8]]()
    for hd in req.headers:
        hbufs.append(cbuf(hd))
    hbufs.append(cbuf("Expect:"))
    var slist = 0
    for i in range(len(hbufs)):
        slist = h.call["curl_slist_append", Int](slist, hbufs[i].unsafe_ptr())
    var ctx = _Ctx(Int(Pointer(to=sink)), easy)
    _ = _setopt(h, easy, CURLOPT_URL, Int(url.unsafe_ptr()))
    _ = _setopt(h, easy, CURLOPT_ERRORBUFFER, Int(errbuf.unsafe_ptr()))
    _ = _setopt(h, easy, CURLOPT_NOSIGNAL, 1)
    _ = _setopt(h, easy, CURLOPT_FOLLOWLOCATION, 0)
    _ = _setopt(h, easy, CURLOPT_HTTP_VERSION, CURL_HTTP_VERSION_1_1)
    _ = _setopt(h, easy, CURLOPT_TIMEOUT, req.timeout_s)
    _ = _setopt(h, easy, CURLOPT_PROTOCOLS_STR, Int(protos.unsafe_ptr()))
    _ = _setopt(h, easy, CURLOPT_HTTPHEADER, slist)
    # the callback's address (memmove with length 0 returns its destination argument)
    var write_fn = external_call["memmove", Int](_curl_write, Int(0), Int(0))
    _ = _setopt(h, easy, CURLOPT_WRITEFUNCTION, write_fn)
    _ = _setopt(h, easy, CURLOPT_WRITEDATA, Int(Pointer(to=ctx)))
    var body = req.body.copy()
    body.append(0)
    if req.method == "POST":
        _ = _setopt(h, easy, CURLOPT_POST, 1)
        _ = _setopt(h, easy, CURLOPT_POSTFIELDSIZE_LARGE, len(req.body))
        _ = _setopt(h, easy, CURLOPT_COPYPOSTFIELDS, Int(body.unsafe_ptr()))
    else:
        _ = _setopt(h, easy, CURLOPT_HTTPGET, 1)
    var rc = Int(h.call["curl_easy_perform", c_int](easy))
    if not ctx.began:
        var st = 0
        var cl = -1
        _status_and_length(easy, st, cl)
        sink.begin(st, cl)
    var code: Int = 0
    _ = _getinfo(h, easy, CURLINFO_RESPONSE_CODE, Int(Pointer(to=code)))
    var loc_addr: Int = 0
    _ = _getinfo(h, easy, CURLINFO_REDIRECT_URL, Int(Pointer(to=loc_addr)))
    var loc = _cstr_at(loc_addr)
    if rc != 0 and not (rc == CURLE_WRITE_ERROR and (sink.over or nbytes(sink.write_err) > 0)):
        var reason = _cstr_at(Int(errbuf.unsafe_ptr()))
        if nbytes(reason) == 0:
            reason = _cstr_at(h.call["curl_easy_strerror", Int](c_int(rc)))
        ex.transport_err = reason
    else:
        ex.status = code
        ex.location = loc
    h.call["curl_slist_free_all", NoneType](slist)
    h.call["curl_easy_cleanup", NoneType](easy)
    _ = url^
    _ = body^
    _ = errbuf^
    _ = protos^
    _ = hbufs^
    _ = ctx^
    return ex^
