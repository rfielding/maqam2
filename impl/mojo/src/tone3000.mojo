# TONE3000 (nam.md 4): the credentials file (4.1), the access token and its refresh (4.3), logout
# (4.4), the search terms and answer (3.3, 3.4 step 1) and the model lookup (4.5 step 2).
#
# Secrets (nam.md 4.1, 9): the file, the access and refresh tokens never appear in a returned
# message; errors name only what failed.

from std.os import getenv
from std.os.path import isfile
from std.ffi import external_call, c_int
from std.sys import CompilationTarget
from std.sys._libc_errno import set_errno, ErrNo
from num import nbytes, cbuf, trim, lower, substr
from fileio import os_error_text, read_file_bytes
from json_out import json_str, json_parse_bytes, jstr, juint, jptr
from nam_json import J_INT
from http import Seam, get_text, post_body, http_error
from http_text import query_encode, bytes_of, url_host

comptime T3K_API = "https://www.tone3000.com/api/v1"
comptime T3K_PUBLIC_CLIENT_ID = "t3k_pub__1tkc-W6fWSyBUgGJdHj-bqpnPtFesDA"


def unix_now() -> Int:
    return Int(external_call["time", Int](Int(0)))


def auth_file_from_env() -> String:
    var v = getenv("MAQAM_TONE3000_AUTH_FILE", "\x00unset")
    if v != "\x00unset":
        return v
    return String(".tone3000-auth.json")


# ---------------------------------------------------------------- 4.1 credentials

struct Credentials(Copyable, Movable):
    var access_token: String
    var refresh_token: String
    var has_refresh: Bool
    var expires_at: Int
    var client_id: String

    def __init__(out self):
        self.access_token = String()
        self.refresh_token = String()
        self.has_refresh = False
        self.expires_at = 0
        self.client_id = String()

    def to_json(self) -> String:
        var rt = json_str(self.refresh_token) if self.has_refresh else String("null")
        return "{\"access_token\":" + json_str(self.access_token) + ",\"refresh_token\":" + rt + ",\"expires_at\":" + String(self.expires_at) + ",\"client_id\":" + json_str(self.client_id) + "}"


def read_credentials(path: String, mut ok: Bool) -> Credentials:
    """ok False ("no credentials") when missing, not JSON, or without string access_token and
    client_id; a missing or non-integer expires_at reads as 0."""
    var c = Credentials()
    ok = False
    try:
        var doc = json_parse_bytes(read_file_bytes(path))
        if not doc.is_obj(0):
            return c^
        var a = False
        c.access_token = jstr(doc, 0, "/access_token", a)
        var b = False
        c.client_id = jstr(doc, 0, "/client_id", b)
        if not a or not b:
            return c^
        var r = False
        c.refresh_token = jstr(doc, 0, "/refresh_token", r)
        c.has_refresh = r
        var e = False
        var ex = juint(doc, 0, "/expires_at", e)
        c.expires_at = Int(ex) if e else 0
        ok = True
    except:
        pass
    return c^


def _o_flags() -> c_int:
    comptime if CompilationTarget.is_macos():
        return c_int(0x601)
    else:
        return c_int(0x241)


def save_credentials(path: String, c: Credentials) raises:
    """Rewrite the whole file, created with mode 0600 and narrowed to 0600 on every write."""
    var p = cbuf(path)
    set_errno(ErrNo(0))
    var fd = external_call["creat", c_int](p.unsafe_ptr(), c_int(0o600))
    _ = p^
    if fd < 0:
        raise Error(os_error_text())
    _ = external_call["fchmod", c_int](fd, c_int(0o600))
    var data = bytes_of(c.to_json())
    var off = 0
    while off < len(data):
        var w = external_call["write", Int](fd, Pointer[UInt8, MutAnyOrigin](unsafe_from_address=Int(data.unsafe_ptr()) + off), len(data) - off)
        if w <= 0:
            var t = os_error_text()
            _ = external_call["close", c_int](fd)
            raise Error(t)
        off += w
    if external_call["close", c_int](fd) != 0:
        raise Error(os_error_text())


# ---------------------------------------------------------------- 4.3 token

struct TokenEnv(Copyable, Movable):
    """What the App read at startup: TONE3000_ACCESS_TOKEN (used as is, never saved) and the
    credentials path."""
    var env_token: String
    var has_env_token: Bool
    var auth_file: String

    def __init__(out self, auth_file: String):
        self.env_token = String()
        self.has_env_token = False
        self.auth_file = auth_file

    @staticmethod
    def from_env() -> TokenEnv:
        var t = TokenEnv(auth_file_from_env())
        var v = getenv("TONE3000_ACCESS_TOKEN", "\x00unset")
        if v != "\x00unset":
            t.env_token = v
            t.has_env_token = True
        return t^


def has_usable_token_locally(te: TokenEnv, now: Int) -> Bool:
    """4.5 step 1: decided without the network."""
    if te.has_env_token:
        return True
    var ok = False
    var c = read_credentials(te.auth_file, ok)
    if not ok:
        return False
    return c.expires_at > now + 60 or c.has_refresh


struct TokenResult(Movable):
    var ok: Bool
    var token: String
    var err: String

    def __init__(out self):
        self.ok = False
        self.token = String()
        self.err = String()


def t3k_token(seam: Seam, te: TokenEnv, now: Int) -> TokenResult:
    var r = TokenResult()
    if te.has_env_token:
        r.ok = True
        r.token = te.env_token
        return r^
    var ok = False
    var c = read_credentials(te.auth_file, ok)
    if not ok:
        r.err = String("TONE3000 login expired; run `nam login`")
        return r^
    if c.expires_at > now + 60:
        r.ok = True
        r.token = c.access_token
        return r^
    if not c.has_refresh:
        r.err = String("TONE3000 login expired; run `nam login`")
        return r^
    var body = "grant_type=refresh_token&refresh_token=" + query_encode(c.refresh_token) + "&client_id=" + query_encode(c.client_id)
    var h = List[String]()
    h.append("Content-Type: application/x-www-form-urlencoded")
    var resp = post_body(seam, T3K_API + "/oauth/token", h, body, 30)
    if not resp.ok():
        r.err = http_error(resp)
        return r^
    try:
        var doc = json_parse_bytes(resp.body)
        var a = False
        var at = jstr(doc, 0, "/access_token", a)
        if not a:
            r.err = String("TONE3000 refresh returned no access token")
            return r^
        var b = False
        var rt = jstr(doc, 0, "/refresh_token", b)
        var e = False
        var ein = juint(doc, 0, "/expires_in", e)
        c.access_token = at
        if b:
            c.refresh_token = rt
            c.has_refresh = True
        c.expires_at = now + (Int(ein) if e else 3600)
    except e:
        r.err = "TONE3000 response could not be read: " + String(e)
        return r^
    try:
        save_credentials(te.auth_file, c)
    except:
        pass   # 4.3: a failed save is ignored
    r.ok = True
    r.token = c.access_token
    return r^


# ---------------------------------------------------------------- 4.4 logout

def t3k_logout(auth_file: String) -> String:
    if not isfile(auth_file):
        return String("TONE3000 was not logged in")
    var p = cbuf(auth_file)
    set_errno(ErrNo(0))
    var rc = external_call["unlink", c_int](p.unsafe_ptr())
    _ = p^
    if rc != 0:
        return "✗ could not remove TONE3000 credentials: " + os_error_text()
    return String("TONE3000 logged out")


# ---------------------------------------------------------------- 3.3, 3.4 step 1 search

def t3k_terms(q: String) -> String:
    var l = lower(q)
    var flavors: List[String] = ["distorted", "distortion", "overdrive", "fuzz", "crunch", "high gain", "clean"]
    var flavor = String()
    for f in flavors:
        if l.find(f) >= 0:
            flavor = f
            break
    var inst = String()
    if l.find("bass") >= 0:
        inst = String("bass")
    elif l.find("guitar") >= 0:
        inst = String("guitar")
    if flavor.byte_length() > 0 and inst.byte_length() > 0:
        return flavor + " " + inst
    if flavor.byte_length() > 0:
        return flavor
    if inst.byte_length() > 0:
        return inst
    return trim(q)


def t3k_name(title: String, id: UInt64) -> String:
    var out = List[UInt8]()
    var last_us = False
    for b in title.as_bytes():
        var c = Int(b)
        var alnum = (c >= 65 and c <= 90) or (c >= 97 and c <= 122) or (c >= 48 and c <= 57)
        if alnum:
            out.append(UInt8(c + 32) if (c >= 65 and c <= 90) else b)
            last_us = False
        else:
            if not last_us:
                out.append(95)
            last_us = True
    var s = String(unsafe_from_utf8=Span(out))
    var bs = s.as_bytes()
    var a = 0
    var e = len(bs)
    while a < e and bs[a] == 95:
        a += 1
    while e > a and bs[e - 1] == 95:
        e -= 1
    var r = String(s[byte=a:e])
    if r.byte_length() > 40:
        r = substr(r, 0, 40)
    if r.byte_length() == 0:
        return "tone_" + String(id)
    return r


struct T3kResult(Copyable, Movable):
    var id: UInt64
    var title: String
    var name: String

    def __init__(out self, id: UInt64, title: String, name: String):
        self.id = id
        self.title = title
        self.name = name


def t3k_parse_search(body: List[UInt8]) raises -> List[T3kResult]:
    var doc = json_parse_bytes(body)
    var out = List[T3kResult]()
    var data = jptr(doc, 0, "/data")
    if data < 0 or not doc.is_arr(data):
        return out^
    for el in doc.items(data):
        if not doc.is_obj(el):
            continue
        var idn = doc.get(el, "id")
        if idn < 0 or doc.k(idn) != J_INT or doc.num(idn) < 0.0:
            continue
        var id = UInt64(doc.num(idn))
        var title = String("TONE3000 tone")
        var tn = doc.get(el, "title")
        if tn >= 0 and doc.is_str(tn):
            title = doc.str(tn)
        title = trim(title)
        out.append(T3kResult(id, title, t3k_name(title, id)))
    return out^


def t3k_search_answer(q: String, results: List[T3kResult]) -> String:
    var s = "TONE3000 NAM A2 results for `" + q + "` (portable commands ready to apply):"
    for r in results:
        s += "\n- " + r.title + " — `nam tone3000 " + String(r.id) + " as " + r.name + "`"
    return s


def t3k_search_url(q: String) -> String:
    return T3K_API + "/tones/search?query=" + query_encode(t3k_terms(q)) + "&page=1&page_size=5&sort=best-match&format=nam&architecture=2"


def t3k_search(seam: Seam, te: TokenEnv, q: String, now: Int, mut ok: Bool) -> String:
    """3.4 step 1; ok False on any failure or no result (fall through silently)."""
    ok = False
    var tok = t3k_token(seam, te, now)
    if not tok.ok:
        return String()
    var h = List[String]()
    h.append("Authorization: Bearer " + tok.token)
    h.append("Content-Type: application/json")
    var resp = get_text(seam, t3k_search_url(q), h, 20)
    if not resp.ok():
        return String()
    try:
        var res = t3k_parse_search(resp.body)
        if len(res) == 0:
            return String()
        ok = True
        return t3k_search_answer(q, res)
    except:
        return String()


# ---------------------------------------------------------------- 4.5 step 2 model lookup

def t3k_models_url(id: UInt64) -> String:
    return T3K_API + "/models?tone_id=" + String(id) + "&page=1&page_size=1&architecture=2"


def t3k_model_url(seam: Seam, token: String, id: UInt64, mut err: String) -> String:
    """The model URL of a tone, or err set."""
    var h = List[String]()
    h.append("Authorization: Bearer " + token)
    h.append("Content-Type: application/json")
    var resp = get_text(seam, t3k_models_url(id), h, 30)
    if not resp.ok():
        err = http_error(resp)
        return String()
    return t3k_model_url_from(resp.body, id, err)


def t3k_model_url_from(body: List[UInt8], id: UInt64, mut err: String) -> String:
    try:
        var doc = json_parse_bytes(body)
        var ok = False
        var u = jstr(doc, 0, "/data/0/model_url", ok)
        if not ok:
            err = "TONE3000 tone " + String(id) + " has no downloadable A2 NAM model"
            return String()
        return u
    except e:
        err = "TONE3000 response could not be read: " + String(e)
        return String()


def t3k_host_gets_token(url: String) -> Bool:
    """4.5 step 3: the bearer token goes only to https TONE3000 hosts."""
    if not url.startswith("https://"):
        return False
    var h = url_host(url)
    return h == "tone3000.com" or h.endswith(".tone3000.com")
