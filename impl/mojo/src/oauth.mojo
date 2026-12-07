# TONE3000 login: OAuth 2.0 authorization code with PKCE (nam.md 4.2), as a job a worker runs.
# The listener and the browser opener are the seam's (NET-1); offline both fail at once.
#
# Secrets: the verifier, the state, the code and the tokens stay inside the job; the error
# texts below name only what failed.

from std.ffi import external_call, c_int
from std.os import getenv
from std.time import perf_counter_ns
from worker import Job
from num import nbytes, cbuf
from http import Seam, Listener, post_body, http_error
from http_text import query_encode, percent_decode, bytes_of, find_from
from base64 import base64url
from sha256 import sha256
from json_out import json_parse_bytes, jstr, juint
from tone3000 import Credentials, read_credentials, save_credentials, T3K_API, T3K_PUBLIC_CLIENT_ID, unix_now

comptime LOGIN_WAIT_S = 300


def secure_random(n: Int) -> List[UInt8]:
    """n bytes from the system's secure random source (getentropy, at most 256 per call)."""
    var out = List[UInt8](length=n, fill=0)
    var off = 0
    while off < n:
        var k = min(256, n - off)
        _ = external_call["getentropy", c_int](Pointer[UInt8, MutAnyOrigin](unsafe_from_address=Int(out.unsafe_ptr()) + off), k)
        off += k
    return out^


def pkce_challenge(verifier: String) -> String:
    return base64url(sha256(bytes_of(verifier)))


def new_verifier() -> String:
    return base64url(secure_random(64))


def new_state() -> String:
    return base64url(secure_random(32))


def authorize_url(client_id: String, redirect_uri: String, challenge: String, state: String) -> String:
    return (T3K_API + "/oauth/authorize?client_id=" + query_encode(client_id) + "&redirect_uri=" + query_encode(redirect_uri)
        + "&response_type=code&code_challenge=" + query_encode(challenge) + "&code_challenge_method=S256&state=" + query_encode(state))


def resolve_client_id(env_client_id: String, auth_file: String) -> String:
    """4.2 step 1 (env values read once by the App and passed in)."""
    if nbytes(env_client_id) > 0:
        return env_client_id
    var ok = False
    var c = read_credentials(auth_file, ok)
    if ok and nbytes(c.client_id) > 0:
        return c.client_id
    return String(T3K_PUBLIC_CLIENT_ID)


def client_id_from_env() -> String:
    var a = getenv("TONE3000_CLIENT_ID", "\x00")
    if a != "\x00":
        return a
    var b = getenv("TONE3000_PUBLISHABLE_KEY", "\x00")
    if b != "\x00":
        return b
    return String()


comptime CB_NOT_CALLBACK = 0
comptime CB_FAILED = 1
comptime CB_OK = 2

comptime FAIL_BODY = "TONE3000 login failed. You can return to maqam-live."
comptime OK_BODY = "TONE3000 login complete. You can return to maqam-live."


struct Callback(Movable):
    var kind: Int
    var code: String
    var err: String
    var response: String

    def __init__(out self):
        self.kind = CB_NOT_CALLBACK
        self.code = String()
        self.err = String()
        self.response = String()


def parse_callback(request: String, state: String) -> Callback:
    """4.2 step 5 for one request: the target is the second word of the first line."""
    var cb = Callback()
    var first = request
    var nl = find_from(request, "\n", 0)
    if nl >= 0:
        first = String(request[byte=0:nl])
    var words = first.split(" ")
    var target = String(words[1]) if len(words) > 1 else String()
    var path = target
    var query = String()
    var qm = find_from(target, "?", 0)
    if qm >= 0:
        path = String(target[byte=0:qm])
        query = String(target[byte=qm + 1:nbytes(target)])
    if path != "/callback":
        cb.response = String("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        return cb^
    var have_state = False
    var got_state = String()
    var have_code = False
    var code = String()
    var have_err = False
    var errp = String()
    for kv in query.split("&"):
        var s = String(kv)
        if nbytes(s) == 0:
            continue
        var eq = find_from(s, "=", 0)
        var k = s
        var v = String()
        if eq >= 0:
            k = String(s[byte=0:eq])
            v = String(s[byte=eq + 1:nbytes(s)])
        k = percent_decode(k)
        v = percent_decode(v)
        if k == "state" and not have_state:
            have_state = True
            got_state = v
        elif k == "code" and not have_code:
            have_code = True
            code = v
        elif k == "error" and not have_err:
            have_err = True
            errp = v
    var fail = String()
    if not have_state:
        fail = String("OAuth callback omitted state")
    elif got_state != state:
        fail = String("OAuth state did not match")
    elif not have_code:
        fail = errp if have_err else String("OAuth callback omitted code")
    if nbytes(fail) > 0:
        cb.kind = CB_FAILED
        cb.err = fail
        var body = String(FAIL_BODY)
        cb.response = "HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: " + String(nbytes(body)) + "\r\nConnection: close\r\n\r\n" + body
        return cb^
    cb.kind = CB_OK
    cb.code = code
    var body = String(OK_BODY)
    cb.response = "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: " + String(nbytes(body)) + "\r\nConnection: close\r\n\r\n" + body
    return cb^


def _mono_ms() -> Int:
    return Int(perf_counter_ns() // 1000000)


struct LoginJob(Job):
    # inputs
    var seam: Seam
    var env_client_id: String
    var auth_file: String
    var wait_s: Int
    # outputs
    var ok: Bool
    var err: String
    var creds: Credentials
    var opened_url: String     # for tests: the authorization URL handed to the opener

    def __init__(out self, seam: Seam, env_client_id: String, auth_file: String):
        self.seam = seam.copy()
        self.env_client_id = env_client_id
        self.auth_file = auth_file
        self.wait_s = LOGIN_WAIT_S
        self.ok = False
        self.err = String()
        self.creds = Credentials()
        self.opened_url = String()

    def run(mut self):
        var client_id = resolve_client_id(self.env_client_id, self.auth_file)
        var lis = self.seam.listen()
        if nbytes(lis.err) > 0:
            self.err = lis.err
            return
        var redirect_uri = "http://localhost:" + String(lis.port) + "/callback"
        var verifier = new_verifier()
        var state = new_state()
        var url = authorize_url(client_id, redirect_uri, pkce_challenge(verifier), state)
        self.opened_url = url
        var oe = self.seam.open_browser(url)
        if nbytes(oe) > 0:
            lis.close()
            self.err = oe
            return
        var deadline = _mono_ms() + self.wait_s * 1000
        var code = String()
        while True:
            var left = deadline - _mono_ms()
            if left <= 0:
                lis.close()
                self.err = String("OAuth callback timed out after 300 s")
                return
            var conn: c_int = -1
            var req = String()
            if not lis.accept(min(left, 1000), conn, req):
                if lis.mode == 1 and len(lis.shared[].callbacks) == 0:
                    lis.close()
                    self.err = String("OAuth callback timed out after 300 s")
                    return
                continue
            var cb = parse_callback(req, state)
            lis.respond(conn, cb.response)
            if cb.kind == CB_NOT_CALLBACK:
                continue
            if cb.kind == CB_FAILED:
                lis.close()
                self.err = cb.err
                return
            code = cb.code
            break
        lis.close()
        var body = ("grant_type=authorization_code&code=" + query_encode(code) + "&redirect_uri=" + query_encode(redirect_uri)
            + "&client_id=" + query_encode(client_id) + "&code_verifier=" + query_encode(verifier))
        var h = List[String]()
        h.append("Content-Type: application/x-www-form-urlencoded")
        var resp = post_body(self.seam, T3K_API + "/oauth/token", h, body, 30)
        if not resp.ok():
            self.err = http_error(resp)
            return
        try:
            var doc = json_parse_bytes(resp.body)
            var a = False
            var at = jstr(doc, 0, "/access_token", a)
            if not a:
                self.err = String("TONE3000 returned no access token")
                return
            var b = False
            var rt = jstr(doc, 0, "/refresh_token", b)
            var e = False
            var ein = juint(doc, 0, "/expires_in", e)
            self.creds.access_token = at
            self.creds.refresh_token = rt
            self.creds.has_refresh = b
            self.creds.expires_at = unix_now() + (Int(ein) if e else 3600)
            self.creds.client_id = client_id
            self.ok = True
        except e:
            self.err = "TONE3000 response could not be read: " + String(e)


def login_started_message() -> String:
    return String("TONE3000 login opened in your browser; maqam-live is still running")


def login_waiting_message() -> String:
    return String("TONE3000 login is already waiting in the browser")


def login_finish(job: LoginJob) -> String:
    """Back on the App (4.2): save the credentials and return the message."""
    if not job.ok:
        return "✗ TONE3000 login failed: " + job.err
    try:
        save_credentials(job.auth_file, job.creds)
    except e:
        return "✗ TONE3000 login succeeded but credentials could not be saved: " + String(e)
    return String("TONE3000 login complete")


def login_crash_message() -> String:
    return String("✗ TONE3000 login failed: the login stopped unexpectedly")
