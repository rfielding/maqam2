//! TONE3000 (`nam.md` 4): the credentials file (0600, never shown), the access token with its
//! refresh, the OAuth 2.0 authorization-code login with PKCE over the loopback seam, logout, and
//! the model lookup of a TONE3000 fetch. No token, code, verifier or credentials content ever
//! leaves this module except in the `Authorization` header and the credentials file.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::net::{fetch, HttpRequest, Net, BODY_LIMIT};
use crate::util::{base64url, jstr, percent_decode, query_encode, random_bytes, sha256, unix_now, Env};

/// The built-in public PKCE client id (`nam.md` 4.2 step 1; publishable, not a secret).
pub const PUBLIC_CLIENT_ID: &str = "t3k_pub__1tkc-W6fWSyBUgGJdHj-bqpnPtFesDA";
const TOKEN_URL: &str = "https://www.tone3000.com/api/v1/oauth/token";
const AUTHORIZE_URL: &str = "https://www.tone3000.com/api/v1/oauth/authorize";
const API_TIMEOUT: Duration = Duration::from_secs(30);

/// The stored credentials (`nam.md` 4.1).
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: u64,
    pub client_id: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print a token.
        f.debug_struct("Credentials").field("expires_at", &self.expires_at).field("client_id", &self.client_id).finish()
    }
}

/// The credentials path: `MAQAM_TONE3000_AUTH_FILE`, else `.tone3000-auth.json` in `cwd`.
pub fn auth_path(env: &dyn Env, cwd: &Path) -> PathBuf {
    match env.var("MAQAM_TONE3000_AUTH_FILE") {
        Some(p) => cwd.join(p),
        None => cwd.join(".tone3000-auth.json"),
    }
}

/// Read the credentials; `None` when missing, not JSON, or lacking a string `access_token` or
/// `client_id`. A missing or non-integer `expires_at` reads as 0.
pub fn read_credentials(path: &Path) -> Option<Credentials> {
    let text = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(Credentials {
        access_token: v.get("access_token")?.as_str()?.to_string(),
        refresh_token: v.get("refresh_token").and_then(|r| r.as_str()).map(str::to_string),
        expires_at: v.get("expires_at").and_then(|e| e.as_u64()).unwrap_or(0),
        client_id: v.get("client_id")?.as_str()?.to_string(),
    })
}

/// Write the whole file with mode 0600 (narrowing an existing file).
pub fn save_credentials(path: &Path, c: &Credentials) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let text = format!(
        "{{\"access_token\":{},\"refresh_token\":{},\"expires_at\":{},\"client_id\":{}}}\n",
        jstr(&c.access_token),
        c.refresh_token.as_deref().map(jstr).unwrap_or_else(|| "null".to_string()),
        c.expires_at,
        jstr(&c.client_id)
    );
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| maqam_core::os_error_text(&e))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|e| maqam_core::os_error_text(&e))?;
    f.write_all(text.as_bytes()).map_err(|e| maqam_core::os_error_text(&e))?;
    f.flush().map_err(|e| maqam_core::os_error_text(&e))
}

/// Logout (`nam.md` 4.4): the message after deleting the credentials file.
pub fn logout(path: &Path) -> String {
    match std::fs::remove_file(path) {
        Ok(()) => "TONE3000 logged out".to_string(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "TONE3000 was not logged in".to_string(),
        Err(e) => format!("✗ could not remove TONE3000 credentials: {}", maqam_core::os_error_text(&e)),
    }
}

/// Where a token comes from, without network: used to decide between fetching and logging in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenState {
    /// `TONE3000_ACCESS_TOKEN` or stored and valid for more than 60 s.
    Ready,
    /// Stored, expired, with a refresh token (the refresh happens on a worker).
    Refreshable,
    /// No usable token.
    Missing,
}

/// The token's state now, without network.
pub fn token_state(env: &dyn Env, path: &Path) -> TokenState {
    if env.var("TONE3000_ACCESS_TOKEN").is_some() {
        return TokenState::Ready;
    }
    match read_credentials(path) {
        Some(c) if c.expires_at > unix_now() + 60 => TokenState::Ready,
        Some(c) if c.refresh_token.is_some() => TokenState::Refreshable,
        _ => TokenState::Missing,
    }
}

fn parse_token_answer(body: &[u8], missing: &str) -> Result<(String, Option<String>, u64), String> {
    let v: serde_json::Value = serde_json::from_slice(body).map_err(|_| missing.to_string())?;
    let access = v.get("access_token").and_then(|a| a.as_str()).ok_or_else(|| missing.to_string())?.to_string();
    let refresh = v.get("refresh_token").and_then(|r| r.as_str()).map(str::to_string);
    let expires_in = v.get("expires_in").and_then(|e| e.as_u64()).unwrap_or(3600);
    Ok((access, refresh, expires_in))
}

/// `token()` (`nam.md` 4.3): may refresh (network) and save. `Err` = no usable token.
pub fn token(net: &dyn Net, env: &dyn Env, path: &Path) -> Result<String, String> {
    if let Some(t) = env.var("TONE3000_ACCESS_TOKEN") {
        return Ok(t);
    }
    let c = read_credentials(path).ok_or_else(|| "TONE3000 is not logged in; run `nam login`".to_string())?;
    if c.expires_at > unix_now() + 60 {
        return Ok(c.access_token);
    }
    let Some(refresh) = c.refresh_token.clone() else {
        return Err("TONE3000 login expired; run `nam login`".to_string());
    };
    let body = format!(
        "grant_type=refresh_token&refresh_token={}&client_id={}",
        query_encode(&refresh),
        query_encode(&c.client_id)
    );
    let req = HttpRequest::post(TOKEN_URL, "application/x-www-form-urlencoded", body.into_bytes(), API_TIMEOUT);
    let answer = fetch(net, req, BODY_LIMIT).map_err(|e| e.http_error())?;
    let (access, new_refresh, expires_in) = parse_token_answer(&answer, "TONE3000 refresh returned no access token")?;
    let saved = Credentials {
        access_token: access.clone(),
        refresh_token: new_refresh.or(Some(refresh)),
        expires_at: unix_now() + expires_in,
        client_id: c.client_id,
    };
    // nam.md 4.3: a failed save is ignored; the refreshed token is returned and used all the same.
    let _ = save_credentials(path, &saved);
    Ok(access)
}

/// The PKCE challenge of a verifier: base64url(SHA-256(verifier)).
pub fn challenge(verifier: &str) -> String {
    base64url(&sha256(verifier.as_bytes()))
}

/// The authorization URL with its parameters in the order of `nam.md` 4.2 step 4.
pub fn authorize_url(client_id: &str, redirect_uri: &str, challenge: &str, state: &str) -> String {
    format!(
        "{}?client_id={}&redirect_uri={}&response_type=code&code_challenge={}&code_challenge_method=S256&state={}",
        AUTHORIZE_URL,
        query_encode(client_id),
        query_encode(redirect_uri),
        query_encode(challenge),
        query_encode(state)
    )
}

/// The client id of a login (`nam.md` 4.2 step 1).
pub fn client_id(env: &dyn Env, path: &Path) -> String {
    env.var("TONE3000_CLIENT_ID")
        .or_else(|| env.var("TONE3000_PUBLISHABLE_KEY"))
        .or_else(|| read_credentials(path).map(|c| c.client_id))
        .unwrap_or_else(|| PUBLIC_CLIENT_ID.to_string())
}

/// What one callback request means.
#[derive(Debug, PartialEq, Eq)]
pub enum Callback {
    /// Not `/callback`: 404, keep waiting.
    Other,
    Code(String),
    Failed(String),
}

/// Parse a callback request (`nam.md` 4.2 step 5).
pub fn parse_callback(request: &[u8], state: &str) -> Callback {
    let text = String::from_utf8_lossy(request);
    let first = text.lines().next().unwrap_or("");
    let target = first.split(' ').nth(1).unwrap_or("");
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    if path != "/callback" {
        return Callback::Other;
    }
    let mut params: Vec<(String, String)> = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        params.push((percent_decode(k), percent_decode(v)));
    }
    let get = |k: &str| params.iter().find(|(pk, _)| pk == k).map(|(_, v)| v.clone());
    match get("state") {
        None => return Callback::Failed("OAuth callback omitted state".to_string()),
        Some(s) if s != state => return Callback::Failed("OAuth state did not match".to_string()),
        _ => {}
    }
    match get("code") {
        Some(c) => Callback::Code(c),
        None => Callback::Failed(get("error").unwrap_or_else(|| "OAuth callback omitted code".to_string())),
    }
}

fn text_response(status: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status,
        body.len(),
        body
    )
    .into_bytes()
}

/// The login timing (300 s overall, 10 s per read), shortened by tests.
#[derive(Clone, Copy, Debug)]
pub struct LoginTimes {
    pub overall: Duration,
    pub read: Duration,
}

impl Default for LoginTimes {
    fn default() -> Self {
        LoginTimes { overall: Duration::from_secs(300), read: Duration::from_secs(10) }
    }
}

/// Run the login worker (`nam.md` 4.2 steps 1..6). `Ok` holds the credentials to save; `Err`
/// the `{err}` of `✗ TONE3000 login failed: {err}`.
pub fn login(net: &dyn Net, env: &dyn Env, path: &Path, times: LoginTimes) -> Result<Credentials, String> {
    let client = client_id(env, path);
    let mut listener = net.bind_loopback()?;
    let redirect_uri = format!("http://localhost:{}/callback", listener.port());
    let verifier = base64url(&random_bytes(64).map_err(|e| maqam_core::os_error_text(&e))?);
    let state = base64url(&random_bytes(32).map_err(|e| maqam_core::os_error_text(&e))?);
    let url = authorize_url(&client, &redirect_uri, &challenge(&verifier), &state);
    if net.open_browser(&url).is_err() {
        return Err(format!("could not open browser; visit {}", url));
    }
    let deadline = Instant::now() + times.overall;
    let code = loop {
        let Some(mut conn) = listener.accept(deadline)? else {
            return Err("OAuth callback timed out after 300 s".to_string());
        };
        let Ok(req) = conn.read_request(8192, times.read) else { continue };
        match parse_callback(&req, &state) {
            Callback::Other => {
                let _ = conn.respond(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
            Callback::Failed(e) => {
                let _ = conn.respond(&text_response("400 Bad Request", "TONE3000 login failed. You can return to maqam-live."));
                return Err(e);
            }
            Callback::Code(c) => {
                let _ = conn.respond(&text_response("200 OK", "TONE3000 login complete. You can return to maqam-live."));
                break c;
            }
        }
    };
    let body = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
        query_encode(&code),
        query_encode(&redirect_uri),
        query_encode(&client),
        query_encode(&verifier)
    );
    let req = HttpRequest::post(TOKEN_URL, "application/x-www-form-urlencoded", body.into_bytes(), API_TIMEOUT);
    let answer = fetch(net, req, BODY_LIMIT).map_err(|e| e.http_error())?;
    let (access, refresh, expires_in) = parse_token_answer(&answer, "TONE3000 returned no access token")?;
    Ok(Credentials { access_token: access, refresh_token: refresh, expires_at: unix_now() + expires_in, client_id: client })
}

/// The model URL of a TONE3000 tone (`nam.md` 4.5 step 2).
pub fn model_url(net: &dyn Net, token: &str, id: u64) -> Result<String, String> {
    let url = format!("https://www.tone3000.com/api/v1/models?tone_id={}&page=1&page_size=1&architecture=2", id);
    let req = HttpRequest::get(&url, API_TIMEOUT)
        .header("Authorization", &format!("Bearer {}", token))
        .header("Content-Type", "application/json");
    let body = fetch(net, req, BODY_LIMIT).map_err(|e| e.http_error())?;
    model_url_from(&body, id)
}

/// The model URL from a models answer.
pub fn model_url_from(body: &[u8], id: u64) -> Result<String, String> {
    let v: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| format!("TONE3000 response could not be read: {}", e))?;
    v.pointer("/data/0/model_url")
        .and_then(|u| u.as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("TONE3000 tone {} has no downloadable A2 NAM model", id))
}

/// Whether a model URL may carry the bearer token (https, host `tone3000.com` or a subdomain).
pub fn token_host(url: &str) -> bool {
    url.starts_with("https://")
        && crate::util::host_of(url).is_some_and(|h| h == "tone3000.com" || h.ends_with(".tone3000.com"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nam_c26_pkce_vector_and_url_order() {
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let v = base64url(&random_bytes(64).unwrap());
        let s = base64url(&random_bytes(32).unwrap());
        assert_eq!(v.len(), 86);
        assert_eq!(s.len(), 43);
        assert!(v.chars().chain(s.chars()).all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        let u = authorize_url("cid", "http://localhost:5/callback", "ch", "st");
        let q = u.split_once('?').unwrap().1;
        let keys: Vec<&str> = q.split('&').map(|p| p.split('=').next().unwrap()).collect();
        assert_eq!(keys, ["client_id", "redirect_uri", "response_type", "code_challenge", "code_challenge_method", "state"]);
        assert!(u.contains("redirect_uri=http%3A%2F%2Flocalhost%3A5%2Fcallback"));
    }

    #[test]
    fn callbacks() {
        assert_eq!(parse_callback(b"GET /favicon.ico HTTP/1.1\r\n\r\n", "s"), Callback::Other);
        assert_eq!(parse_callback(b"GET /callback?code=c HTTP/1.1\r\n\r\n", "s"), Callback::Failed("OAuth callback omitted state".into()));
        assert_eq!(parse_callback(b"GET /callback?state=x&code=c HTTP/1.1\r\n", "s"), Callback::Failed("OAuth state did not match".into()));
        assert_eq!(parse_callback(b"GET /callback?state=s&error=denied HTTP/1.1\r\n", "s"), Callback::Failed("denied".into()));
        assert_eq!(parse_callback(b"GET /callback?state=s HTTP/1.1\r\n", "s"), Callback::Failed("OAuth callback omitted code".into()));
        assert_eq!(parse_callback(b"GET /callback?state=s&code=a%2Bb HTTP/1.1\r\n", "s"), Callback::Code("a+b".into()));
    }

    #[test]
    fn credentials_roundtrip_and_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::testkit::TempDir::new("cred");
        let p = dir.path().join("auth.json");
        std::fs::write(&p, "{}").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_credentials(&p).is_none());
        let c = Credentials { access_token: "a".into(), refresh_token: None, expires_at: 5, client_id: "c".into() };
        save_credentials(&p, &c).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(read_credentials(&p).unwrap(), c);
        std::fs::write(&p, r#"{"access_token":"a","client_id":"c","expires_at":"x"}"#).unwrap();
        assert_eq!(read_credentials(&p).unwrap().expires_at, 0);
        assert!(!format!("{:?}", c).contains("\"a\""));
        assert_eq!(logout(&p), "TONE3000 logged out");
        assert_eq!(logout(&p), "TONE3000 was not logged in");
    }

    #[test]
    fn model_urls() {
        assert_eq!(model_url_from(br#"{"data":[]}"#, 5).unwrap_err(), "TONE3000 tone 5 has no downloadable A2 NAM model");
        assert!(model_url_from(b"<html>", 5).unwrap_err().starts_with("TONE3000 response could not be read: "));
        assert_eq!(model_url_from(br#"{"data":[{"model_url":"https://x/a.nam"}]}"#, 5).unwrap(), "https://x/a.nam");
        assert!(token_host("https://www.tone3000.com/a"));
        assert!(token_host("https://tone3000.com/a"));
        assert!(!token_host("http://www.tone3000.com/a"));
        assert!(!token_host("https://cdn.test/a"));
        assert!(!token_host("https://eviltone3000.com/a"));
    }
}
