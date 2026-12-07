# The network seam and HTTP helpers: services.md 8 tests 23, 30 (shape); nam.md 3.1, 3.2, 5 and
# 11 C19 (redirects, Authorization), C25 (percent_decode). Offline and fake seams only.

from http_text import query_encode, percent_decode, clean, entity_decode, strip_tags, bytes_of, url_host, resolve_location
from http import Seam, FakeRoute, http_request, http_error, get_text, post_body, OFFLINE_REASON
from http_types import HttpRequest, BodySink
from base64 import base64url
from sha256 import sha256


def expect(cond: Bool, what: String) raises:
    if not cond:
        raise Error("FAIL: " + what)


def expect_eq(got: String, want: String, what: String) raises:
    if got != want:
        raise Error("FAIL: " + what + "\n  got:  " + repr(got) + "\n  want: " + repr(want))


def hexs(b: List[UInt8]) -> String:
    var hx = "0123456789abcdef"
    var out = String()
    for x in b:
        out += hx[byte=Int(x >> 4)] + hx[byte=Int(x & 15)]
    return out


def main() raises:
    # services.md 23
    expect_eq(query_encode("a b/c~d.é"), "a+b%2Fc~d.%C3%A9", "enc")
    expect_eq(clean("  hello   world \n\n\t x  y\n  "), "hello world\nx y", "clean")
    expect_eq(clean("a\r\nb"), "a\nb", "clean CR")
    # nam.md C25 percent_decode
    expect_eq(percent_decode("%E2%82%AC+%zz%é"), "€ %zz%é", "percent_decode")
    expect_eq(percent_decode("%ff"), "�", "percent_decode invalid utf8")
    expect_eq(percent_decode("%4"), "%4", "percent_decode short")
    expect_eq(entity_decode("&amp;lt;"), "<", "entity passes in order")
    expect_eq(strip_tags("Tone<b>Hunt</b> &amp; NAM"), "ToneHunt & NAM", "strip_tags")
    expect_eq(strip_tags("a<b"), "a", "strip_tags open")
    expect_eq(url_host("https://User@CDN.tone3000.com:443/x?y"), "cdn.tone3000.com", "host")
    expect_eq(resolve_location("https://a.test/x/y", "/z"), "https://a.test/z", "resolve /")
    expect_eq(resolve_location("https://a.test/x/y", "//b.test/q"), "https://b.test/q", "resolve //")

    # hashes and encodings (nam.md C26 uses both)
    expect_eq(hexs(sha256(bytes_of("abc"))), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "sha256 abc")
    expect_eq(hexs(sha256(bytes_of(""))), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", "sha256 empty")
    expect_eq(base64url(bytes_of("f")), "Zg", "b64 1")
    expect_eq(base64url(bytes_of("fo")), "Zm8", "b64 2")
    expect_eq(base64url(bytes_of("foo")), "Zm9v", "b64 3")

    # NET-2 offline
    var off = Seam.offline()
    var r = get_text(off, "https://example.test/", List[String](), 20)
    expect_eq(r.transport_err, OFFLINE_REASON, "offline reason")
    expect(off.attempts() == 1, "offline counts")
    expect_eq(http_error(r), "request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again", "offline http error")
    expect_eq(off.open_browser("https://x"), OFFLINE_REASON, "offline browser")
    expect(off.attempts() == 2, "offline counts browser")

    # C19: a redirect from tone3000 to a CDN carries no Authorization on the second request
    var fk = Seam.fake()
    var a = FakeRoute("GET", "https://www.tone3000.com/dl/1", 302)
    a.location = "https://cdn.test/f.nam"
    fk.add_route(a^)
    var b = FakeRoute("GET", "https://cdn.test/f.nam", 200)
    b.chunks.append(bytes_of("abc"))
    fk.add_route(b^)
    var req = HttpRequest("GET", "https://www.tone3000.com/dl/1", 20)
    req.header("Authorization: Bearer SECRET")
    req.header("User-Agent: maqam-live/1.1")
    var sink = BodySink(1000)
    var resp = http_request(fk, req^, sink)
    expect(resp.ok(), "redirect ok")
    expect_eq(resp.text(), "abc", "redirect body")
    expect(len(fk.shared[].log) == 2, "two requests")
    expect(fk.shared[].log[0].find("Authorization: Bearer SECRET") >= 0, "auth on first")
    expect(fk.shared[].log[1].find("Authorization") < 0, "no auth after redirect")
    expect(fk.shared[].log[1].find("User-Agent: maqam-live/1.1") >= 0, "UA kept")

    # too many redirects
    var lp = Seam.fake()
    for i in range(7):
        var rr = FakeRoute("GET", "https://l.test/" + String(i), 301)
        rr.location = "https://l.test/" + String(i + 1)
        lp.add_route(rr^)
    var r2 = get_text(lp, "https://l.test/0", List[String](), 20)
    expect_eq(r2.transport_err, "too many redirects", "redirect cap")
    expect(len(lp.shared[].log) == 6, "5 redirects followed")

    # POST: 302 is final (an HTTP error); 303 becomes a GET
    var ps = Seam.fake()
    var p1 = FakeRoute("POST", "https://p.test/a", 302)
    p1.location = "https://p.test/b"
    ps.add_route(p1^)
    var r3 = post_body(ps, "https://p.test/a", List[String](), "x=1", 30)
    expect(r3.status == 302 and not r3.ok(), "POST 302 final")
    var p2 = FakeRoute("POST", "https://p.test/c", 303)
    p2.location = "https://p.test/d"
    ps.add_route(p2^)
    var p3 = FakeRoute("GET", "https://p.test/d", 200)
    p3.chunks.append(bytes_of("{}"))
    ps.add_route(p3^)
    var r4 = post_body(ps, "https://p.test/c", List[String](), "x=1", 30)
    expect(r4.ok(), "POST 303 → GET")

    # nam.md 3.1 {http error} for a status
    var es = Seam.fake()
    var e1 = FakeRoute("GET", "https://e.test/x", 404)
    e1.chunks.append(bytes_of("{\"error\":{\"message\":\"no  such\\nfile\"}}"))
    es.add_route(e1^)
    var r5 = get_text(es, "https://e.test/x", List[String](), 20)
    expect_eq(http_error(r5), "HTTP 404: no such\nfile", "http error detail")
    var e2 = FakeRoute("GET", "https://e.test/y", 500)
    e2.chunks.append(bytes_of("{\"error\":{\"error\":{\"message\":\"deep\"}}}"))
    es.add_route(e2^)
    expect_eq(http_error(get_text(es, "https://e.test/y", List[String](), 20)), "HTTP 500: deep", "nested error")
    # 4 MiB bound
    var big = Seam.fake()
    var bg = FakeRoute("GET", "https://b.test/", 200)
    bg.chunks.append(List[UInt8](length=4 * 1048576 + 1, fill=65))
    big.add_route(bg^)
    expect_eq(http_error(get_text(big, "https://b.test/", List[String](), 20)), "response larger than 4 MiB", "4 MiB")
    print("test_http: all passed")
