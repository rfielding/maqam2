# The NAM capture cache (nam.md 2): location (2.1), names and sanitization (2.2), writing through
# `.part` (2.3) with the 64 MiB and 1 GiB bounds, listing (1.3 `ls`), local import (1.3) and
# resolving a load value (2.5).
#
# Control for "Cache writes stay in the cache" (nam.md 9): every name joined to the cache dir
# here is a `sanitize` result; `cache_path` and `part_path` sanitize again at the join.

from std.os import listdir, getenv, mkdir as os_mkdir
from std.os.path import isfile, isdir, getsize
from std.ffi import external_call, c_int
from std.sys import CompilationTarget
from std.sys._libc_errno import set_errno, ErrNo
from num import nbytes, cbuf, is_ws_cp, short64, trim, substr
from fileio import os_error_text, read_file_bytes
from tuning import bytes_less
from nam import NamModel

comptime CAPTURE_MAX = 67108864        # 64 MiB
comptime CACHE_MAX = 1073741824        # 1 GiB


# ---------------------------------------------------------------- 2.1 location

def cache_dir_from_env() -> String:
    """MAQAM_NAM_CACHE_DIR when set (as given), else `.nam`. The App reads it once at startup."""
    var v = getenv("MAQAM_NAM_CACHE_DIR", "\x00unset")
    if v != "\x00unset":
        return v
    return String(".nam")


# ---------------------------------------------------------------- 2.2 names

def _strip_dot_dash(s: String) -> String:
    var b = s.as_bytes()
    var a = 0
    var e = len(b)
    while a < e and (b[a] == 46 or b[a] == 45):
        a += 1
    while e > a and (b[e - 1] == 46 or b[e - 1] == 45):
        e -= 1
    return String(s[byte=a:e])


def sanitize(s: String) -> String:
    """nam.md 2.2: the result holds only [A-Za-z0-9._-], never starts or ends with . or -,
    at most 64 characters; may be empty."""
    var t = trim(s)
    var out = List[UInt8]()
    for cp in t.codepoints():
        var c = cp.to_u32()
        if (c >= 65 and c <= 90) or (c >= 97 and c <= 122) or (c >= 48 and c <= 57) or c == 45 or c == 95 or c == 46:
            out.append(UInt8(c))
        elif is_ws_cp(c):
            out.append(45)
    var r = _strip_dot_dash(String(unsafe_from_utf8=Span(out)))
    if r.byte_length() > 64:
        r = substr(r, 0, 64)
    return _strip_dot_dash(r)


def name_from_url(url: String) -> String:
    var u = url
    var h = u.find("#")
    if h >= 0:
        u = substr(u, 0, h)
    var q = u.find("?")
    if q >= 0:
        u = substr(u, 0, q)
    while u.byte_length() > 0 and u.endswith("/"):
        u = substr(u, 0, u.byte_length() - 1)
    var last = -1
    var b = u.as_bytes()
    for i in range(len(b)):
        if b[i] == 47:
            last = i
    var seg = String(u[byte=last + 1:u.byte_length()])
    if seg.endswith(".nam"):
        seg = substr(seg, 0, seg.byte_length() - 4)
    return sanitize(seg)


def name_from_path(path: String) -> String:
    """The file's stem, sanitized; `model` when that is empty."""
    var b = path.as_bytes()
    var last = -1
    for i in range(len(b)):
        if b[i] == 47:
            last = i
    var fname = String(path[byte=last + 1:path.byte_length()])
    var fb = fname.as_bytes()
    var dot = -1
    for i in range(len(fb)):
        if fb[i] == 46:
            dot = i
    var stem = fname
    if dot > 0:
        stem = String(fname[byte=0:dot])
    elif dot == 0 and len(fb) > 0:
        stem = fname   # a dot-file has no extension (its stem is the whole name)
    var n = sanitize(stem)
    if n.byte_length() == 0:
        return String("model")
    return n


def is_url(v: String) -> Bool:
    return v.startswith("https://") or v.startswith("http://")


def cache_path(cache_dir: String, n: String) -> String:
    return cache_dir + "/" + sanitize(n) + ".nam"


def part_path(cache_dir: String, n: String) -> String:
    return cache_dir + "/" + sanitize(n) + ".nam.part"


# ---------------------------------------------------------------- file primitives (OS error text)

def mkdir_p(path: String) raises:
    """Create path with parents; raises the OS error text."""
    if isdir(path):
        return
    var parts = path.split("/")
    var cur = String()
    if path.startswith("/"):
        cur = String("/")
    for i in range(len(parts)):
        var p = String(parts[i])
        if p.byte_length() == 0:
            continue
        if cur.byte_length() > 0 and not cur.endswith("/"):
            cur += "/"
        cur += p
        if isdir(cur):
            continue
        set_errno(ErrNo(0))
        try:
            os_mkdir(cur, 0o755)
        except:
            if not isdir(cur):
                raise Error(os_error_text())


def unlink_quiet(path: String):
    var c = cbuf(path)
    _ = external_call["unlink", c_int](c.unsafe_ptr())
    _ = c^


def rename_file(a: String, b: String) raises:
    var ca = cbuf(a)
    var cb = cbuf(b)
    set_errno(ErrNo(0))
    var rc = external_call["rename", c_int](ca.unsafe_ptr(), cb.unsafe_ptr())
    _ = ca^
    _ = cb^
    if rc != 0:
        raise Error(os_error_text())


def _o_wronly_creat_trunc() -> c_int:
    comptime if CompilationTarget.is_macos():
        return c_int(0x601)
    else:
        return c_int(0x241)


def open_part(path: String) raises -> c_int:
    """Create or truncate a `.part` file for writing; raises the OS error text."""
    var c = cbuf(path)
    set_errno(ErrNo(0))
    var fd = external_call["creat", c_int](c.unsafe_ptr(), c_int(0o644))
    _ = c^
    if fd < 0:
        raise Error(os_error_text())
    return fd


def write_all(fd: c_int, data: List[UInt8]) raises:
    var off = 0
    while off < len(data):
        set_errno(ErrNo(0))
        var w = external_call["write", Int](fd, Pointer[UInt8, MutAnyOrigin](unsafe_from_address=Int(data.unsafe_ptr()) + off), len(data) - off)
        if w <= 0:
            raise Error(os_error_text())
        off += w


def flush_close(fd: c_int) raises:
    """fsync then close; raises the OS error text."""
    set_errno(ErrNo(0))
    if external_call["fsync", c_int](fd) != 0:
        var t = os_error_text()
        _ = external_call["close", c_int](fd)
        raise Error(t)
    if external_call["close", c_int](fd) != 0:
        raise Error(os_error_text())


# ---------------------------------------------------------------- 2.3 bound

def cache_used_except(cache_dir: String, n: String) -> Int:
    """Bytes of the regular *.nam files in the cache other than {n}.nam."""
    var total = 0
    try:
        var skip = sanitize(n) + ".nam"
        for e in listdir(cache_dir):
            if e.endswith(".nam") and e != skip:
                var p = cache_dir + "/" + e
                if isfile(p):
                    total += getsize(p)
    except:
        pass
    return total


def cache_full_message(cache_dir: String) -> String:
    return "NAM cache " + cache_dir + " is full (1 GiB); delete captures you no longer need"


def cache_has_room(cache_dir: String, n: String, size: Int) -> Bool:
    return cache_used_except(cache_dir, n) + size <= CACHE_MAX


def write_into_cache(cache_dir: String, n: String, data: List[UInt8]) raises:
    """2.3: `.part`, write, flush, rename; the `.part` removed on any failure. Raises the OS
    error text."""
    var part = part_path(cache_dir, n)
    var fd = open_part(part)
    try:
        write_all(fd, data)
    except e:
        _ = external_call["close", c_int](fd)
        unlink_quiet(part)
        raise e^
    try:
        flush_close(fd)
        rename_file(part, cache_path(cache_dir, n))
    except e:
        unlink_quiet(part)
        raise e^


# ---------------------------------------------------------------- messages shared with the App

def loaded_message(path: String, rate: Float64) -> String:
    return "NAM input amp loaded ← " + path + " (" + short64(rate) + " Hz model; set your audio device to that rate if it sounds wrong)"


def could_not_load(what: String, err: String) -> String:
    return "✗ NAM could not load " + what + ": " + err + "; use a supported A1/A2 .nam file"


def cannot_create_cache(cache_dir: String, e: String) -> String:
    return "cannot create NAM cache " + cache_dir + ": " + e + "; create ./.nam or set MAQAM_NAM_CACHE_DIR to a writable directory"


# ---------------------------------------------------------------- 1.3 ls

def _sorted(var xs: List[String]) -> List[String]:
    for i in range(1, len(xs)):
        var j = i
        while j > 0 and bytes_less(xs[j], xs[j - 1]):
            var t = xs[j]
            xs[j] = xs[j - 1]
            xs[j - 1] = t
            j -= 1
    return xs^


def _dir_error(path: String) -> String:
    """The OS error text of listing a directory, or empty."""
    set_errno(ErrNo(0))
    try:
        _ = listdir(path)
    except:
        return os_error_text()
    return String()


def _ext_nam(name: String) -> Bool:
    """The extension (after the last dot, not a leading one) is exactly `nam`."""
    var b = name.as_bytes()
    var dot = -1
    for i in range(len(b)):
        if b[i] == 46:
            dot = i
    return dot > 0 and String(name[byte=dot + 1:name.byte_length()]) == "nam"


def nam_list(cache_dir: String) -> String:
    """`nam ls` (1.3): creates the cache dir, then lists cached captures and local .nam files."""
    try:
        mkdir_p(cache_dir)
    except e:
        return "✗ " + cannot_create_cache(cache_dir, String(e))
    var ce = _dir_error(cache_dir)
    if ce.byte_length() > 0:
        return "✗ cannot list NAM cache " + cache_dir + ": " + ce + "; create ./.nam or set MAQAM_NAM_CACHE_DIR"
    var cached = List[String]()
    try:
        for e in listdir(cache_dir):
            if _ext_nam(e) and isfile(cache_dir + "/" + e):
                cached.append(String(e[byte=0:e.byte_length() - 4]))
    except:
        pass
    var de = _dir_error(".")
    if de.byte_length() > 0:
        return "✗ cannot list NAM files in current directory: " + de + "; check directory permissions"
    var files = List[String]()
    try:
        for e in listdir("."):
            if _ext_nam(e) and isfile(e):
                files.append(e)
    except:
        pass
    cached = _sorted(cached^)
    files = _sorted(files^)
    if len(cached) == 0 and len(files) == 0:
        return "no NAM captures found; " + cache_dir + " is ready. Run `nam import URL as name` to download into it, or `nam import FILENAME.nam as name` to cache a local file"
    var parts = List[String]()
    if len(cached) > 0:
        var s = String("cached: ")
        for i in range(len(cached)):
            if i > 0:
                s += "  "
            s += cached[i]
        parts.append(s)
    if len(files) > 0:
        var s = String("files: ")
        for i in range(len(files)):
            if i > 0:
                s += "  "
            s += files[i]
        parts.append(s)
    var out = String()
    for i in range(len(parts)):
        if i > 0:
            out += " | "
        out += parts[i]
    return out


# ---------------------------------------------------------------- 1.3 import (local file)

def nam_import_local(src: String, name: String, cache_dir: String) -> String:
    """`nam import <file> [as name]` for a local file; the message to show. Nothing is loaded."""
    if not isfile(src):
        return "✗ NAM model file not found: " + src + "; run `nam import URL as name` to download into ./.nam, or `nam import FILENAME.nam as name` for a real local file"
    var n = sanitize(name) if name.byte_length() > 0 else String()
    if n.byte_length() == 0:
        n = name_from_path(src)
    var size = 0
    try:
        size = getsize(src)
    except:
        pass
    if size > CAPTURE_MAX:
        return "✗ NAM model file is larger than 64 MiB: " + src
    var data: List[UInt8]
    try:
        data = read_file_bytes(src)
    except e:
        return could_not_load(src, "could not read " + src + ": " + String(e))
    try:
        _ = NamModel.from_bytes(data.copy())
    except e:
        return could_not_load(src, String(e))
    try:
        mkdir_p(cache_dir)
    except e:
        return "✗ " + cannot_create_cache(cache_dir, String(e))
    if not cache_has_room(cache_dir, n, len(data)):
        return "✗ " + cache_full_message(cache_dir)
    var dest = cache_path(cache_dir, n)
    try:
        write_into_cache(cache_dir, n, data)
    except e:
        return "✗ cannot import NAM model to " + dest + ": " + String(e) + "; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR"
    return "NAM capture imported: " + n


# ---------------------------------------------------------------- 2.5 resolve and load

struct NamLoad(Movable):
    """The outcome of a synchronous load (cached name or local file): a built model and the
    message to show, or a failure message (beginning with ✗)."""
    var ok: Bool
    var message: String
    var path: String
    var model: NamModel

    def __init__(out self):
        self.ok = False
        self.message = String()
        self.path = String()
        self.model = NamModel()


def not_found_message(v: String, n: String) -> String:
    return "✗ NAM model `" + v + "` not found as a file or cached capture in ./.nam; run `nam search <amp or tone>` to find one, then `nam import URL as " + n + "` to download into ./.nam, or `nam import FILENAME.nam as " + n + "` for a downloaded file"


def load_cached(cache_dir: String, n: String) -> NamLoad:
    """Build {cache dir}/{n}.nam (1.3 pin/tone3000 when cached; 2.5 step 2)."""
    var r = NamLoad()
    r.path = cache_path(cache_dir, n)
    try:
        r.model = NamModel.load(r.path)
    except e:
        r.message = could_not_load(r.path, String(e))
        return r^
    r.ok = True
    r.message = loaded_message(r.path, r.model.sample_rate())
    return r^


def nam_resolve_load(v: String, cache_dir: String) -> NamLoad:
    """`nam v` / `nam load v` with v not a URL (2.5)."""
    var stem = v
    if stem.endswith(".nam"):
        stem = substr(stem, 0, stem.byte_length() - 4)
    var n2 = sanitize(stem)
    if isfile(v):
        var r = NamLoad()
        var size = 0
        try:
            size = getsize(v)
        except:
            pass
        if size > CAPTURE_MAX:
            r.message = "✗ NAM model file is larger than 64 MiB: " + v
            return r^
        var n = name_from_path(v)
        var dest = cache_path(cache_dir, n)
        if dest == v:
            return load_cached(cache_dir, n)
        r.path = dest
        var data: List[UInt8]
        try:
            data = read_file_bytes(v)
        except e:
            r.message = could_not_load(v, "could not read " + v + ": " + String(e))
            return r^
        # SPEC GAP: 2.5 step 1 copies, then loads the copy; the bytes are built first so a file
        # that does not build never enters the cache (the rule of 2.4 step 3 and 10.5).
        try:
            r.model = NamModel.from_bytes(data.copy())
        except e:
            r.message = could_not_load(dest, String(e))
            return r^
        try:
            mkdir_p(cache_dir)
        except e:
            r.message = "✗ " + cannot_create_cache(cache_dir, String(e))
            return r^
        if not cache_has_room(cache_dir, n, len(data)):
            r.message = "✗ " + cache_full_message(cache_dir)
            return r^
        try:
            write_into_cache(cache_dir, n, data)
        except e:
            r.message = "✗ cannot import NAM model to " + dest + ": " + String(e) + "; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR"
            return r^
        r.ok = True
        r.message = loaded_message(dest, r.model.sample_rate())
        return r^
    if n2.byte_length() > 0 and isfile(cache_path(cache_dir, n2)):
        return load_cached(cache_dir, n2)
    var r = NamLoad()
    r.message = not_found_message(v, n2)
    return r^
