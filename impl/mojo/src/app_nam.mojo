# The App's local NAM work (nam.md 1.3, 2): cache names and their sanitization, the cache path,
# resolving a load value (2.5), writing into the cache through `.part` (2.3, with its bounds), the
# `nam ls` listing and building a model from a file. Downloads, search and TONE3000 are services
# (services_api.mojo).

from std.ffi import external_call, c_int
from std.memory import ArcPointer
from num import cbuf, nbytes, byte_at, substr, find_byte, join, short64
from fileio import read_file_bytes, write_file_bytes
from settings import sanitize_name
from nam import NamModel
from app_fs import list_dir, is_regular_file, is_directory, make_dirs, rename_file, remove_file, base_name

comptime MAX_CAPTURE = 67108864
comptime MAX_CACHE = 1073741824


def is_url(v: String) -> Bool:
    return v.startswith("https://") or v.startswith("http://")


def cache_file(dir: String, n: String) -> String:
    return dir + "/" + n + ".nam"


def url_without_query(url: String) -> String:
    """eventlog.md 2: URLs are logged without query and fragment."""
    var s = url
    var h = find_byte(s, 35)
    if h >= 0:
        s = substr(s, 0, h)
    var q = find_byte(s, 63)
    if q >= 0:
        s = substr(s, 0, q)
    return s^


def url_cache_name(url: String) -> String:
    """nam.md 2.2 name derived from a URL."""
    var s = url_without_query(url)
    while nbytes(s) > 0 and byte_at(s, nbytes(s) - 1) == 47:
        s = substr(s, 0, nbytes(s) - 1)
    var b = s.as_bytes()
    var i = len(b) - 1
    while i >= 0 and b[i] != 47:
        i -= 1
    var last = substr(s, i + 1, len(b))
    if last.endswith(".nam"):
        last = substr(last, 0, nbytes(last) - 4)
    return sanitize_name(last)


def path_cache_name(path: String) -> String:
    """nam.md 2.2 name derived from a file path: the stem, sanitized, else `model`."""
    var f = base_name(path)
    var b = f.as_bytes()
    var dot = -1
    for i in range(len(b)):
        if b[i] == 46:
            dot = i
    var stem = f if dot <= 0 else substr(f, 0, dot)
    var n = sanitize_name(stem)
    if nbytes(n) == 0:
        return String("model")
    return n^


def file_size(path: String) -> Int:
    """The size in bytes, or -1."""
    var p = cbuf(path)
    var m = cbuf("rb")
    var fh = external_call["fopen", Int](p.unsafe_ptr(), m.unsafe_ptr())
    if fh == 0:
        return -1
    _ = external_call["fseek", c_int](fh, Int(0), c_int(2))
    var n = external_call["ftell", Int](fh)
    _ = external_call["fclose", c_int](fh)
    return n


def cache_used(dir: String, except_name: String) -> Int:
    """Sum of the regular *.nam files in the cache other than {except_name}.nam (2.3)."""
    var total = 0
    try:
        for e in list_dir(dir):
            if not e.is_dir and e.name.endswith(".nam") and e.name != except_name + ".nam":
                var s = file_size(dir + "/" + e.name)
                if s > 0:
                    total += s
    except:
        pass
    return total


def cache_write(dir: String, n: String, data: List[UInt8]) -> String:
    """nam.md 2.3 for a local file: `.part`, then rename. Returns "" or the error text (no `✗ `)."""
    try:
        make_dirs(dir)
    except e:
        return "cannot create NAM cache " + dir + ": " + String(e) + "; create ./.nam or set MAQAM_NAM_CACHE_DIR to a writable directory"
    if cache_used(dir, n) + len(data) > MAX_CACHE:
        return "NAM cache " + dir + " is full (1 GiB); delete captures you no longer need"
    var dest = cache_file(dir, n)
    var part = dest + ".part"
    try:
        write_file_bytes(part, data)
    except e:
        remove_file(part)
        return "cannot import NAM model to " + dest + ": " + String(e) + "; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR"
    try:
        rename_file(part, dest)
    except e:
        remove_file(part)
        return "cannot import NAM model to " + dest + ": " + String(e) + "; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR"
    return String()


def not_found_message(v: String) -> String:
    """nam.md 2.5 step 3 (without `✗ `)."""
    var stem = substr(v, 0, nbytes(v) - 4) if v.endswith(".nam") else v
    var n = sanitize_name(stem)
    return "NAM model `" + v + "` not found as a file or cached capture in ./.nam; run `nam search <amp or tone>` to find one, then `nam import URL as " + n + "` to download into ./.nam, or `nam import FILENAME.nam as " + n + "` for a downloaded file"


def loaded_message(path: String, rate: Float64) -> String:
    return "NAM input amp loaded ← " + path + " (" + short64(rate) + " Hz model; set your audio device to that rate if it sounds wrong)"


struct Built(Movable):
    """A model built from a file (nam.md 2.5, 6), or the failure text."""
    var ok: Bool
    var err: String          # without `✗ `
    var path: String         # the cache path the model is installed from
    var rate: Float64
    var models: List[NamModel]

    def __init__(out self):
        self.ok = False
        self.err = String()
        self.path = String()
        self.rate = 0.0
        self.models = List[NamModel]()


def _build_bytes(var data: List[UInt8], shown: String, mut b: Built):
    try:
        var m = NamModel.from_bytes(data^)
        b.rate = m.sample_rate()
        b.models.append(m^)
        b.ok = True
    except e:
        b.err = "NAM could not load " + shown + ": " + String(e) + "; use a supported A1/A2 .nam file"


def build_cached(dir: String, n: String) -> Built:
    """Build {dir}/{n}.nam."""
    var b = Built()
    var path = cache_file(dir, n)
    b.path = path
    var data: List[UInt8]
    try:
        data = read_file_bytes(path)
    except e:
        b.err = "NAM could not load " + path + ": " + String(e) + "; use a supported A1/A2 .nam file"
        return b^
    _build_bytes(data^, path, b)
    return b^


def resolve_and_build(v: String, dir: String) -> Built:
    """nam.md 2.5 for a value that is not a URL, then the build (section 6)."""
    var b = Built()
    if is_regular_file(v):
        var sz = file_size(v)
        if sz > MAX_CAPTURE:
            b.err = "NAM model file is larger than 64 MiB: " + v
            return b^
        var data: List[UInt8]
        try:
            data = read_file_bytes(v)
        except e:
            b.err = "NAM could not load " + v + ": " + String(e) + "; use a supported A1/A2 .nam file"
            return b^
        var n = path_cache_name(v)
        var dest = cache_file(dir, n)
        var copy = data.copy()
        _build_bytes(data^, v, b)
        if not b.ok:
            return b^
        if dest != v:
            var e = cache_write(dir, n, copy)
            if nbytes(e) > 0:
                b.ok = False
                b.err = e
                _ = b.models.pop()
                return b^
        b.path = dest
        return b^
    var stem = substr(v, 0, nbytes(v) - 4) if v.endswith(".nam") else v
    var n = sanitize_name(stem)
    if nbytes(n) > 0 and is_regular_file(cache_file(dir, n)):
        return build_cached(dir, n)
    b.err = not_found_message(v)
    return b^


def _sorted(var xs: List[String]) -> List[String]:
    from tuning import bytes_less
    for i in range(1, len(xs)):
        var k = i
        while k > 0 and bytes_less(xs[k], xs[k - 1]):
            var t = xs[k]
            xs[k] = xs[k - 1]
            xs[k - 1] = t
            k -= 1
    return xs^


def nam_ls_message(dir: String) -> String:
    """nam.md 1.3 `ls` (a `✗ ` prefix marks a failure)."""
    try:
        make_dirs(dir)
    except e:
        return "✗ cannot list NAM cache " + dir + ": " + String(e) + "; create ./.nam or set MAQAM_NAM_CACHE_DIR"
    var cached = List[String]()
    try:
        for e in list_dir(dir):
            if not e.is_dir and e.name.endswith(".nam") and nbytes(e.name) > 4 and is_regular_file(dir + "/" + e.name):
                cached.append(substr(e.name, 0, nbytes(e.name) - 4))
    except e:
        return "✗ cannot list NAM cache " + dir + ": " + String(e) + "; create ./.nam or set MAQAM_NAM_CACHE_DIR"
    var files = List[String]()
    try:
        for e in list_dir("."):
            if not e.is_dir and e.name.endswith(".nam") and nbytes(e.name) > 4 and is_regular_file(e.name):
                files.append(e.name)
    except e:
        return "✗ cannot list NAM files in current directory: " + String(e) + "; check directory permissions"
    if len(cached) == 0 and len(files) == 0:
        return "no NAM captures found; " + dir + " is ready. Run `nam import URL as name` to download into it, or `nam import FILENAME.nam as name` to cache a local file"
    var parts = List[String]()
    if len(cached) > 0:
        parts.append("cached: " + join(_sorted(cached^), "  "))
    if len(files) > 0:
        parts.append("files: " + join(_sorted(files^), "  "))
    return join(parts, " | ")
