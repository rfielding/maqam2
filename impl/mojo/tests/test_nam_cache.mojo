# The NAM capture cache and the fetch lifecycle: nam.md 11 C13 (app message), C15, C17, C19, C22
# (not-found), 1.3 ls/import, 2.5. Offline and fake seams only; a fresh temporary directory.

from std.ffi import external_call, c_int
from std.os.path import isfile, exists
from std.os import listdir
from num import cbuf
from fileio import write_file_text, read_file_bytes
from http import Seam, FakeRoute
from http_text import bytes_of
from nam_cache import (
    sanitize, name_from_url, name_from_path, nam_list, nam_import_local, nam_resolve_load,
    load_cached, cache_path, not_found_message, mkdir_p,
)
from nam_fetch import FetchJob, FETCH_OK, FETCH_DOWNLOAD_FAILED, fetch_start_message, fetch_busy_message
from tone3000 import TokenEnv


def expect(cond: Bool, what: String) raises:
    if not cond:
        raise Error("FAIL: " + what)


def expect_eq(got: String, want: String, what: String) raises:
    if got != want:
        raise Error("FAIL: " + what + "\n  got:  " + repr(got) + "\n  want: " + repr(want))


def c1_text() -> String:
    return "{\"version\":\"0.5.4\",\"architecture\":\"WaveNet\",\"config\":{\"layers\":[{\"input_size\":1,\"condition_size\":1,\"gated\":false,\"head_bias\":false,\"channels\":1,\"head_size\":1,\"kernel_size\":1,\"dilations\":[1],\"activation\":\"ReLU\"}],\"head\":null,\"head_scale\":1.0},\"weights\":[1, 2, 0, 0, 1, 0, 1, 1]}"


def bad_text() -> String:
    return "{\"version\":\"0.5.4\",\"architecture\":\"WaveNet\",\"config\":{\"layers\":[{\"input_size\":1,\"condition_size\":1,\"gated\":false,\"head_bias\":false,\"channels\":1,\"head_size\":1,\"kernel_size\":1,\"dilations\":[1],\"activation\":\"ReLU\"}],\"head\":null,\"head_scale\":1.0},\"weights\":[1, 2, 0, 0, 1, 0, 1]}"


def make_temp() -> String:
    var t = cbuf("/tmp/maqam-a3-test-XXXXXX")
    var p = external_call["mkdtemp", Int](t.unsafe_ptr())
    expect_ok(p != 0)
    var s = List[UInt8]()
    for i in range(len(t) - 1):
        s.append(t[i])
    return String(unsafe_from_utf8=Span(s))


def expect_ok(c: Bool):
    if not c:
        print("mkdtemp failed")


def chdir(p: String):
    var c = cbuf(p)
    _ = external_call["chdir", c_int](c.unsafe_ptr())
    _ = c^


def main() raises:
    # C15
    var ins: List[String] = ["Mesa Boogie", "../../etc/passwd", "..", "  amp  ", ".hidden", "-.x", "a..b", "My Amp (clean) v2", "Ünïcødé amp", "a/b\\c", "tone 3000\ttest", "...---..."]
    var outs: List[String] = ["Mesa-Boogie", "etcpasswd", "", "amp", "hidden", "x", "a..b", "My-Amp-clean-v2", "ncd-amp", "abc", "tone-3000-test", ""]
    for i in range(len(ins)):
        expect_eq(sanitize(ins[i]), outs[i], "sanitize " + ins[i])
    var x70 = String()
    var x64 = String()
    for i in range(70):
        x70 += "x"
        if i < 64:
            x64 += "x"
    expect_eq(sanitize(x70), x64, "sanitize 70")
    expect_eq(name_from_url("https://example.com/caps/Mesa%20IIC.nam?dl=1#x"), "Mesa20IIC", "url 1")
    expect_eq(name_from_url("https://h/x/amp.nam/"), "amp", "url 2")
    expect_eq(name_from_url("https://h/"), "h", "url 3")
    expect_eq(name_from_url("https://h/a/b.NAM"), "b.NAM", "url 4")
    expect_eq(name_from_url("https://h/dl?id=3"), "dl", "url 5")
    expect_eq(name_from_url("http://h/a/.nam"), "", "url 6")
    expect_eq(name_from_path("./x/Amp One.nam"), "Amp-One", "path 1")
    expect_eq(name_from_path("./x/....nam"), "model", "path 2")

    var tmp = make_temp()
    chdir(tmp)
    var cache = tmp + "/cache"
    # ls on an empty cache creates it
    expect_eq(nam_list(cache), "no NAM captures found; " + cache + " is ready. Run `nam import URL as name` to download into it, or `nam import FILENAME.nam as name` to cache a local file", "ls empty")
    expect(exists(cache), "ls creates the cache dir")

    # import a local file, then ls
    write_file_text(tmp + "/Amp One.nam", c1_text())
    expect_eq(nam_import_local("Amp One.nam", "", cache), "NAM capture imported: Amp-One", "import local")
    expect(isfile(cache + "/Amp-One.nam") and not exists(cache + "/Amp-One.nam.part"), "import via part")
    expect_eq(nam_list(cache), "cached: Amp-One | files: Amp One.nam", "ls both")
    expect_eq(nam_import_local("missing.nam", "m", cache), "✗ NAM model file not found: missing.nam; run `nam import URL as name` to download into ./.nam, or `nam import FILENAME.nam as name` for a real local file", "C22 import missing")
    write_file_text(tmp + "/junk.nam", "<html>")
    expect(nam_import_local("junk.nam", "j", cache).startswith("✗ NAM could not load junk.nam: failed to parse .nam JSON: "), "import junk")
    expect(not exists(cache + "/j.nam"), "junk not cached")

    # 2.5 resolution
    var r1 = nam_resolve_load("Amp-One", cache)
    expect(r1.ok, "resolve cached")
    expect_eq(r1.message, "NAM input amp loaded ← " + cache + "/Amp-One.nam (48000 Hz model; set your audio device to that rate if it sounds wrong)", "load message")
    var r2 = nam_resolve_load("nothere", cache)
    expect_eq(r2.message, not_found_message("nothere", "nothere"), "C22 not found")
    expect(r2.message.startswith("✗ NAM model `nothere` not found as a file or cached capture in ./.nam; run `nam search <amp or tone>` to find one, then `nam import URL as nothere`"), "not found text")
    # C13 in the app: the count-mismatch file cached as bad
    write_file_text(cache + "/bad.nam", bad_text())
    var r3 = nam_resolve_load("bad", cache)
    expect_eq(r3.message, "✗ NAM could not load " + cache + "/bad.nam: weight count mismatch: config implies 8 weights, file has 7; use a supported A1/A2 .nam file", "C13 app message")
    # local file path load copies into the cache
    var r4 = nam_resolve_load("Amp One.nam", cache)
    expect(r4.ok and r4.path == cache + "/Amp-One.nam", "resolve local file")

    var te = TokenEnv(tmp + "/auth.json")
    # C17: pin offline targets up.nam.part and fails with the offline message
    var off = Seam.offline()
    var n = sanitize("../up")
    expect_eq(n, "up", "pin name")
    var j = FetchJob(off, "https://x.test/a.nam", n, cache, True, te)
    j.run()
    expect(j.outcome == FETCH_DOWNLOAD_FAILED, "offline fetch fails")
    expect(j.message.endswith("request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again; check the URL, network connection, or download the .nam file manually and run `nam import FILENAME.nam as up`"), "C17 message: " + j.message)
    expect_eq(j.message, "✗ NAM download failed from https://x.test/a.nam: request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again; check the URL, network connection, or download the .nam file manually and run `nam import FILENAME.nam as up`", "nam.md 5 offline download message")
    expect(not exists(cache + "/up.nam.part"), "no part left")
    # C17 cached: installs without any network attempt
    write_file_text(cache + "/up.nam", c1_text())
    var off2 = Seam.offline()
    var lc = load_cached(cache, "up")
    expect(lc.ok and off2.attempts() == 0, "cached pin: no attempt")
    expect_eq(lc.message, "NAM input amp loaded ← " + cache + "/up.nam (48000 Hz model; set your audio device to that rate if it sounds wrong)", "C17 cached message")

    # C19 with a fake transport
    var fk = Seam.fake()
    var c1 = bytes_of(c1_text())
    var route = FakeRoute("GET", "https://x.test/c1.nam", 200)
    var third = len(c1) // 3
    route.chunks.append(List[UInt8](c1[0:third]))
    route.chunks.append(List[UInt8](c1[third:2 * third]))
    route.chunks.append(List[UInt8](c1[2 * third:len(c1)]))
    fk.add_route(route^)
    var jf = FetchJob(fk, "https://x.test/c1.nam", "c1", cache, False, te)
    jf.run()
    expect_eq(jf.message, "NAM capture downloaded: c1", "C19 import message")
    expect(Int(jf.progress[].reports.load()) == 3, "C19 progress 3 times")
    expect(Int(jf.progress[].length.load()) == len(c1), "C19 content length")
    expect(isfile(cache + "/c1.nam") and not exists(cache + "/c1.nam.part"), "C19 cached, no part")
    expect(not jf.has_model, "C19 installs nothing")
    var hb = FakeRoute("GET", "https://x.test/bad.nam", 200)
    hb.chunks.append(bytes_of("<html>not found</html>"))
    fk.add_route(hb^)
    var jb = FetchJob(fk, "https://x.test/bad.nam", "bad2", cache, True, te)
    jb.run()
    expect(jb.message.startswith("✗ NAM could not load https://x.test/bad.nam: failed to parse .nam JSON: "), "C19 html: " + jb.message)
    expect(not exists(cache + "/bad2.nam") and not exists(cache + "/bad2.nam.part"), "C19 html not cached")
    var h4 = FakeRoute("GET", "https://x.test/404.nam", 404)
    h4.chunks.append(bytes_of("{\"error\":{\"message\":\"no such file\"}}"))
    fk.add_route(h4^)
    var j4 = FetchJob(fk, "https://x.test/404.nam", "f404", cache, True, te)
    j4.run()
    expect(j4.message.find("HTTP 404: no such file") >= 0, "C19 404")
    expect(not exists(cache + "/f404.nam.part"), "C19 404 no part")
    var big = FakeRoute("GET", "https://x.test/big.nam", 200)
    big.chunks.append(List[UInt8](length=64 * 1048576 + 1, fill=32))
    fk.add_route(big^)
    var jg = FetchJob(fk, "https://x.test/big.nam", "big", cache, True, te)
    jg.run()
    expect_eq(jg.message, "✗ NAM download from https://x.test/big.nam exceeds 64 MiB; download the .nam file manually and run `nam import FILENAME.nam as big`", "C19 64 MiB")
    expect(not exists(cache + "/big.nam.part"), "C19 64 MiB no part")
    # load_after success installs the downloaded model
    var r5 = FakeRoute("GET", "https://x.test/c1b.nam", 200)
    r5.chunks.append(c1.copy())
    fk.add_route(r5^)
    var jl = FetchJob(fk, "https://x.test/c1b.nam", "c1b", cache, True, te)
    jl.run()
    expect(jl.has_model and jl.model_built and jl.renamed, "load_after installs")
    expect_eq(jl.message, "NAM input amp loaded ← " + cache + "/c1b.nam (48000 Hz model; set your audio device to that rate if it sounds wrong)", "load_after message")

    expect_eq(fetch_start_message("c1", False, 0), "downloading NAM capture → c1", "start message")
    expect_eq(fetch_start_message("mesaboogie", True, 45896), "downloading TONE3000 tone 45896 → mesaboogie", "t3k start message")
    expect_eq(fetch_busy_message(), "✗ NAM download already running; wait for it to finish, then run the command again", "busy")
    chdir("/")
    var rm = cbuf("rm -rf '" + tmp + "'")
    _ = external_call["system", c_int](rm.unsafe_ptr())
    _ = rm^
    print("test_nam_cache: all passed")
