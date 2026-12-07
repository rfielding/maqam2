# TONE3000, OAuth and search: nam.md 11 C16 (fetch target and offline message, no token in it),
# C18 (login and search offline), C24 (terms, parsing, model lookup), C25 (HTML extraction),
# C26 (PKCE, URL order, callback handling); 4.1 credentials file mode; 4.3 refresh; 4.4 logout;
# 4.5 step 3 (token only to TONE3000 hosts); services.md 8 test 22. Offline and fake seams only.

from std.ffi import external_call, c_int
from std.os.path import isfile, exists
from num import cbuf
from fileio import write_file_text, read_file_bytes
from http import Seam, FakeRoute
from http_text import bytes_of
from tone3000 import (
    t3k_terms, t3k_parse_search, t3k_search_answer, t3k_model_url_from, t3k_host_gets_token,
    TokenEnv, Credentials, save_credentials, read_credentials, t3k_token, t3k_logout, t3k_search_url,
    has_usable_token_locally, unix_now,
)
from oauth import pkce_challenge, new_verifier, new_state, authorize_url, parse_callback, LoginJob, login_finish, CB_NOT_CALLBACK, CB_FAILED, CB_OK
from http_nam_search import extract_results, extract_page_links, find_nam_captures
from nam_fetch import FetchJob, FETCH_DOWNLOAD_FAILED, FETCH_NEEDS_LOGIN
from nam_cache import sanitize, cache_path
from worker_spawn import spawn_wait


def expect(cond: Bool, what: String) raises:
    if not cond:
        raise Error("FAIL: " + what)


def expect_eq(got: String, want: String, what: String) raises:
    if got != want:
        raise Error("FAIL: " + what + "\n  got:  " + repr(got) + "\n  want: " + repr(want))


def make_temp() -> String:
    var t = cbuf("/tmp/maqam-a3-t3k-XXXXXX")
    _ = external_call["mkdtemp", Int](t.unsafe_ptr())
    var s = List[UInt8]()
    for i in range(len(t) - 1):
        s.append(t[i])
    return String(unsafe_from_utf8=Span(s))


def file_mode(path: String) -> Int:
    var argv: List[String] = ["sh", "-c", "test \"$(stat -c %a '" + path + "' 2>/dev/null || stat -f %Lp '" + path + "')\" = 600"]
    var r = spawn_wait(argv, String())
    return 600 if r.exited_ok else 0


def url_safe(s: String) -> Bool:
    for b in s.as_bytes():
        var c = Int(b)
        if not ((c >= 65 and c <= 90) or (c >= 97 and c <= 122) or (c >= 48 and c <= 57) or c == 45 or c == 95):
            return False
    return True


def main() raises:
    var tmp = make_temp()
    # services.md 22 / nam.md C24 terms
    expect_eq(t3k_terms("Metallica Mesa"), "Metallica Mesa", "terms 1")
    expect_eq(t3k_terms("distorted bass tone"), "distorted bass", "terms 2")
    expect_eq(t3k_terms("clean guitar"), "clean guitar", "terms 3")
    expect_eq(t3k_terms("Crunch"), "crunch", "terms 4")
    expect_eq(t3k_terms("heavy distorted guitar tone"), "distorted guitar", "C24 terms 1")
    expect_eq(t3k_terms("Mesa clean"), "clean", "C24 terms 2")
    expect_eq(t3k_terms("JCM800"), "JCM800", "C24 terms 3")
    # services.md 22 names
    var r22 = t3k_parse_search(bytes_of("{\"data\":[{\"id\":42,\"title\":\"  Mesa Boogie -- Mark IIC+ (Lead)! \"},{\"id\":7,\"title\":\"!!!\"},{\"id\":\"x\"}]}"))
    expect(len(r22) == 2, "22 count")
    expect(r22[0].id == 42 and r22[0].title == "Mesa Boogie -- Mark IIC+ (Lead)!" and r22[0].name == "mesa_boogie_mark_iic_lead", "22 first")
    expect(r22[1].id == 7 and r22[1].title == "!!!" and r22[1].name == "tone_7", "22 second")
    # C24
    var r24 = t3k_parse_search(bytes_of("{\"data\":[{\"id\":41179,\"title\":\"  Marshall JCM800 2203x (Lead!) \"},{\"id\":\"7\"},{\"id\":9,\"title\":\"!!!\"},{\"id\":10}]}"))
    expect(len(r24) == 3, "C24 count")
    expect(r24[0].id == 41179 and r24[0].title == "Marshall JCM800 2203x (Lead!)" and r24[0].name == "marshall_jcm800_2203x_lead", "C24 1")
    expect(r24[1].id == 9 and r24[1].name == "tone_9", "C24 2")
    expect(r24[2].id == 10 and r24[2].title == "TONE3000 tone" and r24[2].name == "tone3000_tone", "C24 3")
    expect_eq(t3k_search_answer("q", r24), "TONE3000 NAM A2 results for `q` (portable commands ready to apply):\n- Marshall JCM800 2203x (Lead!) — `nam tone3000 41179 as marshall_jcm800_2203x_lead`\n- !!! — `nam tone3000 9 as tone_9`\n- TONE3000 tone — `nam tone3000 10 as tone3000_tone`", "answer")
    var err = String()
    _ = t3k_model_url_from(bytes_of("{\"data\":[]}"), 5, err)
    expect_eq(err, "TONE3000 tone 5 has no downloadable A2 NAM model", "C24 no model")
    expect_eq(t3k_search_url("distorted bass tone"), "https://www.tone3000.com/api/v1/tones/search?query=distorted+bass&page=1&page_size=5&sort=best-match&format=nam&architecture=2", "search url")

    # 4.5 step 3
    expect(t3k_host_gets_token("https://www.tone3000.com/x"), "t3k host")
    expect(t3k_host_gets_token("https://tone3000.com/x"), "t3k apex")
    expect(not t3k_host_gets_token("http://www.tone3000.com/x"), "not http")
    expect(not t3k_host_gets_token("https://cdn.test/x"), "not cdn")
    expect(not t3k_host_gets_token("https://evil-tone3000.com/x"), "not lookalike")

    # 4.1 credentials file: mode 0600 even when it existed wider
    var auth = tmp + "/auth.json"
    write_file_text(auth, "{}")
    _ = external_call["chmod", c_int](cbuf(auth).unsafe_ptr(), c_int(0o644))
    var c = Credentials()
    c.access_token = "TOKSECRET"
    c.client_id = "cid"
    c.expires_at = unix_now() + 100000
    save_credentials(auth, c)
    expect(file_mode(auth) == 600, "mode 0600")
    var ok = False
    var back = read_credentials(auth, ok)
    expect(ok and back.access_token == "TOKSECRET" and not back.has_refresh, "read back")
    var te = TokenEnv(auth)
    expect(has_usable_token_locally(te, unix_now()), "usable locally")

    # C16: tone3000 row with ../../evil; the fetch fails at the API call offline; no token shown
    var cache = tmp + "/cache"
    var n = sanitize("../../evil")
    expect_eq(cache_path(cache, n), cache + "/evil.nam", "C16 target")
    var off = Seam.offline()
    var jt = FetchJob.tone3000(off, 41179, n, cache, te, False)
    jt.run()
    expect_eq(jt.message, "✗ request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again", "C16 message")
    expect(jt.message.find("TOKSECRET") < 0, "C16 no token")
    expect(not exists(cache), "C16 nothing created")

    # 4.3 refresh through the fake seam; expired without refresh → login needed
    var c2 = Credentials()
    c2.access_token = "OLD"
    c2.refresh_token = "R1"
    c2.has_refresh = True
    c2.client_id = "cid"
    c2.expires_at = 10
    var auth2 = tmp + "/auth2.json"
    save_credentials(auth2, c2)
    var fk = Seam.fake()
    var tr = FakeRoute("POST", "https://www.tone3000.com/api/v1/oauth/token", 200)
    tr.chunks.append(bytes_of("{\"access_token\":\"NEW\",\"expires_in\":100}"))
    fk.add_route(tr^)
    var tk = t3k_token(fk, TokenEnv(auth2), unix_now())
    expect(tk.ok and tk.token == "NEW", "refresh")
    expect_eq(fk.shared[].bodies[0], "grant_type=refresh_token&refresh_token=R1&client_id=cid", "refresh form")
    var back2 = read_credentials(auth2, ok)
    expect(back2.access_token == "NEW" and back2.refresh_token == "R1", "refresh kept old refresh token")
    var c3 = Credentials()
    c3.access_token = "X"
    c3.client_id = "cid"
    c3.expires_at = 10
    var auth3 = tmp + "/auth3.json"
    save_credentials(auth3, c3)
    var tk3 = t3k_token(Seam.offline(), TokenEnv(auth3), unix_now())
    expect_eq(tk3.err, "TONE3000 login expired; run `nam login`", "expired")
    var j3 = FetchJob.tone3000(Seam.offline(), 5, "t", cache, TokenEnv(auth3), False)
    j3.run()
    expect(j3.outcome == FETCH_NEEDS_LOGIN, "fetch needs login")
    var j4 = FetchJob.tone3000(Seam.offline(), 5, "t", cache, TokenEnv(auth3), True)
    j4.run()
    expect_eq(j4.message, "✗ TONE3000 login expired; run `nam login`", "fetch while login waiting")

    # TONE3000 fetch through the fake: lookup, then a model URL on a CDN without Authorization
    var c1 = "{\"version\":\"0.5.4\",\"architecture\":\"WaveNet\",\"config\":{\"layers\":[{\"input_size\":1,\"condition_size\":1,\"gated\":false,\"head_bias\":false,\"channels\":1,\"head_size\":1,\"kernel_size\":1,\"dilations\":[1],\"activation\":\"ReLU\"}],\"head\":null,\"head_scale\":1.0},\"weights\":[1, 2, 0, 0, 1, 0, 1, 1]}"
    var fk2 = Seam.fake()
    var m1 = FakeRoute("GET", "https://www.tone3000.com/api/v1/models?tone_id=77&page=1&page_size=1&architecture=2", 200)
    m1.chunks.append(bytes_of("{\"data\":[{\"model_url\":\"https://cdn.test/m.nam?sig=SIGNED\"}]}"))
    fk2.add_route(m1^)
    var m2 = FakeRoute("GET", "https://cdn.test/m.nam?sig=SIGNED", 200)
    m2.chunks.append(bytes_of(c1))
    fk2.add_route(m2^)
    var jf = FetchJob.tone3000(fk2, 77, "mesa", cache, te, False)
    jf.run()
    expect(jf.has_model, "t3k fetch installs")
    expect(fk2.shared[].log[0].find("Authorization: Bearer TOKSECRET") >= 0, "lookup carries token")
    expect(fk2.shared[].log[1].find("Authorization") < 0, "CDN gets no token")
    expect(isfile(cache + "/mesa.nam"), "t3k cached")

    # 4.4 logout
    var auth4 = tmp + "/auth4.json"
    save_credentials(auth4, c)
    expect_eq(t3k_logout(auth4), "TONE3000 logged out", "logout")
    expect_eq(t3k_logout(auth4), "TONE3000 was not logged in", "logout again")

    # C26 PKCE
    expect_eq(pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM", "C26 challenge")
    var v = new_verifier()
    var s = new_state()
    expect(v.byte_length() == 86 and url_safe(v), "verifier 86")
    expect(s.byte_length() == 43 and url_safe(s), "state 43")
    var au = authorize_url("cid", "http://localhost:5/callback", "CH", "ST")
    expect_eq(au, "https://www.tone3000.com/api/v1/oauth/authorize?client_id=cid&redirect_uri=http%3A%2F%2Flocalhost%3A5%2Fcallback&response_type=code&code_challenge=CH&code_challenge_method=S256&state=ST", "C26 url order")
    var fav = parse_callback("GET /favicon.ico HTTP/1.1\r\nHost: x\r\n\r\n", "ST")
    expect(fav.kind == CB_NOT_CALLBACK and fav.response.startswith("HTTP/1.1 404 Not Found"), "C26 favicon 404")
    var bad = parse_callback("GET /callback?state=XX&code=c HTTP/1.1\r\n\r\n", "ST")
    expect(bad.kind == CB_FAILED and bad.err == "OAuth state did not match" and bad.response.startswith("HTTP/1.1 400 Bad Request"), "C26 wrong state")
    var good = parse_callback("GET /callback?code=a%2Bb&state=ST HTTP/1.1\r\n\r\n", "ST")
    expect(good.kind == CB_OK and good.code == "a+b" and good.response.find("Content-Length: 54") >= 0, "callback ok")
    expect_eq(parse_callback("GET /callback?code=c HTTP/1.1", "ST").err, "OAuth callback omitted state", "omitted state")
    expect_eq(parse_callback("GET /callback?state=ST&error=access_denied HTTP/1.1", "ST").err, "access_denied", "error param")
    expect_eq(parse_callback("GET /callback?state=ST HTTP/1.1", "ST").err, "OAuth callback omitted code", "omitted code")

    # C26 through the fake seam: favicon answered 404, the login keeps waiting; wrong state ends it
    var fl = Seam.fake()
    fl.shared[].callbacks.append("GET /favicon.ico HTTP/1.1\r\n\r\n")
    fl.shared[].callbacks.append("GET /callback?state=WRONG&code=c HTTP/1.1\r\n\r\n")
    var lj = LoginJob(fl, "", tmp + "/auth5.json")
    lj.run()
    expect(len(fl.shared[].responses) == 2 and fl.shared[].responses[0].startswith("HTTP/1.1 404"), "favicon then callback")
    expect_eq(login_finish(lj), "✗ TONE3000 login failed: OAuth state did not match", "C26 login message")
    expect(fl.shared[].browser_opens == 1, "browser opened through the seam")
    expect(lj.opened_url.find("client_id=t3k_pub__1tkc-W6fWSyBUgGJdHj-bqpnPtFesDA&redirect_uri=http%3A%2F%2Flocalhost%3A49152%2Fcallback&response_type=code&code_challenge=") >= 0, "built-in client id")

    # C18: login and search offline
    var o2 = Seam.offline()
    var lo = LoginJob(o2, "", tmp + "/none.json")
    lo.run()
    expect_eq(login_finish(lo), "✗ TONE3000 login failed: network disabled (MAQAM_OFFLINE)", "C18 login")
    var sok = False
    var sm = find_nam_captures(o2, TokenEnv(tmp + "/none.json"), "Fender clean", sok)
    expect(not sok, "C18 search fails")
    expect(("✗ " + sm).startswith("✗ NAM search failed for `Fender clean`: network disabled (MAQAM_OFFLINE)"), "C18 search message")
    expect(o2.attempts() == 2, "C18 attempts counted")

    # C25 HTML extraction
    var html = "<a href=\"//duckduckgo.com/l/?kh=-1&amp;uddg=https%3A%2F%2Ftonehunt.org%2Fm%2F1\">Tone<b>Hunt</b> &amp; NAM</a><a href=\"https://example.com/x\">Cooking</a><a href=\"https://a.test/amp.nam\">Amp</a>"
    var res = extract_results(html)
    expect(len(res) == 2, "C25 two results")
    expect(res[0].title == "ToneHunt & NAM" and res[0].url == "https://tonehunt.org/m/1", "C25 first")
    expect(res[1].title == "Amp" and res[1].url == "https://a.test/amp.nam", "C25 second")
    var pl = extract_page_links("https://p.test/dir/page", "<a href=\"/files/My%20Amp.nam\">x</a> <a href=\"//cdn.test/b.NAM\">y</a> <a href=\"rel.nam\">z</a>")
    expect(len(pl) == 2, "C25 page links")
    expect(pl[0].url == "https://p.test/files/My%20Amp.nam" and pl[0].title == "My Amp.nam", "C25 page 1")
    expect(pl[1].url == "https://cdn.test/b.NAM" and pl[1].title == "b.NAM", "C25 page 2")
    # malformed HTML never fails
    _ = extract_results("<a href=\"")
    _ = extract_results("href=\"https://x.nam\" no closing tag")
    _ = extract_page_links("not a url", "href=\"/x.nam\"")

    # a full search through the fake: no token → web search, a page fetched for direct links
    var fs = Seam.fake()
    var d = FakeRoute("GET", "https://duckduckgo.com/html/?q=mesa+Neural+Amp+Modeler+NAM+capture+download", 200)
    d.chunks.append(bytes_of("<a href=\"https://tonehunt.org/m/1\">ToneHunt</a>"))
    fs.add_route(d^)
    var pg = FakeRoute("GET", "https://tonehunt.org/m/1", 200)
    pg.chunks.append(bytes_of("<a href=\"/d/mesa.nam\">dl</a>"))
    fs.add_route(pg^)
    var fok = False
    var ftxt = find_nam_captures(fs, TokenEnv(tmp + "/none.json"), "mesa", fok)
    expect(fok, "search ok")
    expect_eq(ftxt, "Real search results for `mesa`:\nUse a direct .nam URL with `nam import URL as name`; if a result is a page, open it and copy the .nam download URL.\n1. mesa.nam — https://tonehunt.org/d/mesa.nam\n2. ToneHunt — https://tonehunt.org/m/1", "search answer")
    _ = spawn_wait(["rm", "-rf", tmp], String())
    print("test_tone3000: all passed")
