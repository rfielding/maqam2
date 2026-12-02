//! The network seam (`nam.md` 5, NET-1..3) and the HTTP rules every request follows (`nam.md`
//! 3.1, `services.md` 3.8): one injectable [`Net`] carries every HTTP request, the OAuth loopback
//! listener and every browser launch; [`OfflineNet`] fails each operation before any name
//! resolution, socket or process and counts the attempts; [`RealNet`] is the production
//! implementation (ureq with rustls, a loopback `TcpListener`, `xdg-open`/`open`).
//!
//! [`send`] adds what the transport does not: redirects (301, 302, 303, 307, 308 for GET; 303
//! turns a POST into a GET; at most 5), the `Authorization` header only on the first request, the
//! overall deadline across hops, and the body bounds.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::util::{clean, cut_chars, scheme_host};

/// The `User-Agent` of every request.
pub const USER_AGENT: &str = "maqam-live/1.1";
/// API and HTML bodies are read up to 4 MiB (`nam.md` 3.1, `services.md` 3.8).
pub const BODY_LIMIT: usize = 4 * 1024 * 1024;
/// The offline reason (`nam.md` 5 NET-2).
pub const OFFLINE_REASON: &str = "network disabled (MAQAM_OFFLINE)";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
        }
    }
}

/// One HTTP request as the transport sends it (no redirects). Its `Debug` hides credentials.
#[derive(Clone)]
pub struct HttpRequest {
    pub method: Method,
    pub url: String,
    /// Headers in order (`User-Agent` included).
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Time left for this hop (connect, headers and body).
    pub timeout: Duration,
}

impl std::fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let headers: Vec<(String, String)> = self
            .headers
            .iter()
            .map(|(k, v)| {
                let secret = k.eq_ignore_ascii_case("Authorization") || k.eq_ignore_ascii_case("x-api-key");
                (k.clone(), if secret { "<redacted>".to_string() } else { v.clone() })
            })
            .collect();
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url", &crate::util::strip_url_query(&self.url))
            .field("headers", &headers)
            .field("body_len", &self.body.len())
            .finish()
    }
}

impl HttpRequest {
    pub fn get(url: &str, timeout: Duration) -> HttpRequest {
        HttpRequest {
            method: Method::Get,
            url: url.to_string(),
            headers: vec![("User-Agent".to_string(), USER_AGENT.to_string())],
            body: Vec::new(),
            timeout,
        }
    }

    pub fn post(url: &str, content_type: &str, body: Vec<u8>, timeout: Duration) -> HttpRequest {
        HttpRequest {
            method: Method::Post,
            url: url.to_string(),
            headers: vec![
                ("Content-Type".to_string(), content_type.to_string()),
                ("User-Agent".to_string(), USER_AGENT.to_string()),
            ],
            body,
            timeout,
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> HttpRequest {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// A header's value (case-insensitive name).
    pub fn get_header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// A response with a streaming body.
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Box<dyn Read + Send>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// One accepted loopback connection (the OAuth callback, `nam.md` 4.2 step 5).
pub trait Conn: Send {
    /// Read the request: up to `max` bytes, waiting at most `timeout`.
    fn read_request(&mut self, max: usize, timeout: Duration) -> Result<Vec<u8>, String>;
    /// Write the whole response, then close.
    fn respond(&mut self, bytes: &[u8]) -> Result<(), String>;
}

/// The OAuth loopback listener.
pub trait Loopback: Send {
    fn port(&self) -> u16;
    /// The next connection, or `Ok(None)` once `deadline` has passed.
    fn accept(&mut self, deadline: Instant) -> Result<Option<Box<dyn Conn>>, String>;
}

/// The one network seam (NET-1).
pub trait Net: Send + Sync {
    /// Send one request (no redirects). `Err` is a transport failure's reason.
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse, String>;
    /// Bind a TCP listener on `localhost`, port 0.
    fn bind_loopback(&self) -> Result<Box<dyn Loopback>, String>;
    /// Open `url` with the system browser opener; `Err` when it cannot run or fails.
    fn open_browser(&self, url: &str) -> Result<(), String>;
    /// Attempts counted by an offline seam (always 0 for other seams).
    fn attempts(&self) -> u64 {
        0
    }
}

/// Whether the environment asks for the offline seam (`MAQAM_OFFLINE` non-empty and not `0`).
pub fn offline_requested(value: Option<&str>) -> bool {
    matches!(value, Some(v) if !v.is_empty() && v != "0")
}

/// The offline seam (NET-2): every operation fails immediately and is counted.
#[derive(Default)]
pub struct OfflineNet {
    count: AtomicU64,
}

impl OfflineNet {
    pub fn new() -> OfflineNet {
        OfflineNet { count: AtomicU64::new(0) }
    }
}

impl Net for OfflineNet {
    fn send(&self, _req: &HttpRequest) -> Result<HttpResponse, String> {
        self.count.fetch_add(1, Ordering::SeqCst);
        Err(OFFLINE_REASON.to_string())
    }

    fn bind_loopback(&self) -> Result<Box<dyn Loopback>, String> {
        self.count.fetch_add(1, Ordering::SeqCst);
        Err(OFFLINE_REASON.to_string())
    }

    fn open_browser(&self, _url: &str) -> Result<(), String> {
        self.count.fetch_add(1, Ordering::SeqCst);
        Err(OFFLINE_REASON.to_string())
    }

    fn attempts(&self) -> u64 {
        self.count.load(Ordering::SeqCst)
    }
}

/// The production seam.
pub struct RealNet;

impl Net for RealNet {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse, String> {
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .user_agent(USER_AGENT)
            .timeout(req.timeout.max(Duration::from_millis(1)))
            .build();
        let mut r = agent.request(req.method.name(), &req.url);
        for (k, v) in &req.headers {
            if !k.eq_ignore_ascii_case("User-Agent") {
                r = r.set(k, v);
            }
        }
        let res = match req.method {
            Method::Get => r.call(),
            Method::Post => r.send_bytes(&req.body),
        };
        let resp = match res {
            Ok(resp) => resp,
            Err(ureq::Error::Status(_, resp)) => resp,
            // The reason without the URL (a signed query must never reach a message).
            Err(ureq::Error::Transport(t)) => {
                let mut r = t.kind().to_string();
                if let Some(m) = t.message() {
                    r.push_str(": ");
                    r.push_str(m);
                }
                if let Some(src) = std::error::Error::source(&t) {
                    r.push_str(": ");
                    r.push_str(&src.to_string());
                }
                return Err(r);
            }
        };
        let status = resp.status();
        let headers = resp
            .headers_names()
            .into_iter()
            .filter_map(|n| resp.header(&n).map(|v| (n.clone(), v.to_string())))
            .collect();
        Ok(HttpResponse { status, headers, body: Box::new(resp.into_reader()) })
    }

    fn bind_loopback(&self) -> Result<Box<dyn Loopback>, String> {
        let l = TcpListener::bind(("localhost", 0)).map_err(|e| maqam_core::os_error_text(&e))?;
        l.set_nonblocking(true).map_err(|e| maqam_core::os_error_text(&e))?;
        let port = l.local_addr().map_err(|e| maqam_core::os_error_text(&e))?.port();
        Ok(Box::new(TcpLoopback { listener: l, port }))
    }

    fn open_browser(&self, url: &str) -> Result<(), String> {
        let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        let status = std::process::Command::new(program)
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(|e| maqam_core::os_error_text(&e))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{} exited unsuccessfully", program))
        }
    }
}

struct TcpLoopback {
    listener: TcpListener,
    port: u16,
}

impl Loopback for TcpLoopback {
    fn port(&self) -> u16 {
        self.port
    }

    fn accept(&mut self, deadline: Instant) -> Result<Option<Box<dyn Conn>>, String> {
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    return Ok(Some(Box::new(TcpConn { stream })));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Ok(None);
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => return Err(maqam_core::os_error_text(&e)),
            }
        }
    }
}

struct TcpConn {
    stream: TcpStream,
}

impl Conn for TcpConn {
    fn read_request(&mut self, max: usize, timeout: Duration) -> Result<Vec<u8>, String> {
        self.stream.set_read_timeout(Some(timeout)).map_err(|e| maqam_core::os_error_text(&e))?;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 2048];
        while buf.len() < max {
            let want = chunk.len().min(max - buf.len());
            match self.stream.read(&mut chunk[..want]) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.windows(2).any(|w| w == b"\n\n") {
                        break;
                    }
                }
                Err(e) => {
                    if buf.is_empty() {
                        return Err(maqam_core::os_error_text(&e));
                    }
                    break;
                }
            }
        }
        Ok(buf)
    }

    fn respond(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.stream.write_all(bytes).map_err(|e| maqam_core::os_error_text(&e))?;
        let _ = self.stream.flush();
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
        Ok(())
    }
}

/// Why an HTTP exchange failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpFailure {
    /// A final status outside 200..299, with the body (read up to 4 MiB, lossy UTF-8).
    Status { code: u16, body: String },
    /// DNS, connect, TLS, timeout, too many redirects, the offline seam.
    Transport(String),
    /// A body over the limit.
    TooLarge,
}

impl HttpFailure {
    /// `{http error}` (`nam.md` 3.1).
    // nam.md 3.1: an API or HTML body over 4 MiB is `response larger than 4 MiB`.
    pub fn http_error(&self) -> String {
        match self {
            HttpFailure::Status { code, body } => format!("HTTP {}: {}", code, http_detail(body, true)),
            HttpFailure::Transport(r) => format!("request failed: {}; check your network connection and try again", r),
            HttpFailure::TooLarge => "response larger than 4 MiB".to_string(),
        }
    }
}

/// The detail of an error body: the JSON string at `/error/message`, else at
/// `/error/error/message`, else the body trimmed; cleaned; cut to 200 characters for
/// `{http error}` (`nam.md` 3.1), uncut for the LLM's `msg` (`services.md` 3.9).
pub fn http_detail(body: &str, cut: bool) -> String {
    let from_json = serde_json::from_str::<serde_json::Value>(body).ok().and_then(|v| {
        v.pointer("/error/message")
            .and_then(|m| m.as_str().map(str::to_string))
            .or_else(|| v.pointer("/error/error/message").and_then(|m| m.as_str().map(str::to_string)))
    });
    let text = clean(&from_json.unwrap_or_else(|| body.trim().to_string()));
    if cut {
        cut_chars(&text, 200)
    } else {
        text
    }
}

const REDIRECTS: [u16; 5] = [301, 302, 303, 307, 308];

/// Resolve a `Location` against the URL it came from.
pub fn resolve_location(base: &str, loc: &str) -> Option<String> {
    let loc = loc.trim();
    if loc.starts_with("https://") || loc.starts_with("http://") {
        return Some(loc.to_string());
    }
    let (scheme, host) = scheme_host(base)?;
    if let Some(rest) = loc.strip_prefix("//") {
        return Some(format!("{}://{}", scheme, rest));
    }
    if loc.starts_with('/') {
        return Some(format!("{}://{}{}", scheme, host, loc));
    }
    let after = &base[scheme.len() + 3 + host.len()..];
    let path = after.split(['?', '#']).next().unwrap_or("");
    let dir = match path.rfind('/') {
        Some(i) => &path[..=i],
        None => "/",
    };
    Some(format!("{}://{}{}{}", scheme, host, dir, loc))
}

fn read_limited(mut r: impl Read, limit: usize) -> Result<Vec<u8>, std::io::Error> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 16384];
    loop {
        let n = r.read(&mut chunk)?;
        if n == 0 {
            return Ok(out);
        }
        out.extend_from_slice(&chunk[..n]);
        if out.len() > limit {
            return Err(std::io::Error::new(std::io::ErrorKind::Other, "limit"));
        }
    }
}

/// Send `req`, following redirects (`nam.md` 3.1), and return the final 2xx response with its
/// streaming body. A non-2xx final status reads its body (up to 4 MiB) for the detail.
pub fn open(net: &dyn Net, req: HttpRequest) -> Result<HttpResponse, HttpFailure> {
    let deadline = Instant::now() + req.timeout;
    let mut cur = req;
    let mut redirects = 0;
    loop {
        cur.timeout = deadline.saturating_duration_since(Instant::now());
        if cur.timeout.is_zero() {
            return Err(HttpFailure::Transport("timed out".to_string()));
        }
        let resp = net.send(&cur).map_err(HttpFailure::Transport)?;
        let follow = REDIRECTS.contains(&resp.status)
            && match cur.method {
                Method::Get => true,
                // nam.md 3.1: a POST follows only 303 (as a GET); 301, 302, 307 and 308 are final for it.
                Method::Post => resp.status == 303,
            };
        if follow {
            if let Some(next) = resp.header("Location").and_then(|l| resolve_location(&cur.url, l)) {
                redirects += 1;
                if redirects > 5 {
                    return Err(HttpFailure::Transport("too many redirects".to_string()));
                }
                let method = Method::Get;
                let body = Vec::new();
                let headers: Vec<(String, String)> = cur
                    .headers
                    .iter()
                    .filter(|(k, _)| {
                        let auth = k.eq_ignore_ascii_case("Authorization");
                        let post_type = cur.method == Method::Post && k.eq_ignore_ascii_case("Content-Type");
                        !(auth || post_type)
                    })
                    .cloned()
                    .collect();
                cur = HttpRequest { method, url: next, headers, body, timeout: cur.timeout };
                continue;
            }
        }
        if (200..300).contains(&resp.status) {
            return Ok(resp);
        }
        let body = match read_limited(resp.body, BODY_LIMIT) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(_) => String::new(),
        };
        return Err(HttpFailure::Status { code: resp.status, body });
    }
}

/// Send `req` and read the whole 2xx body, at most `limit` bytes.
pub fn fetch(net: &dyn Net, req: HttpRequest, limit: usize) -> Result<Vec<u8>, HttpFailure> {
    let resp = open(net, req)?;
    let mut body = resp.body;
    let mut out = Vec::new();
    let mut chunk = [0u8; 16384];
    loop {
        match body.read(&mut chunk) {
            Ok(0) => return Ok(out),
            Ok(n) => {
                out.extend_from_slice(&chunk[..n]);
                if out.len() > limit {
                    return Err(HttpFailure::TooLarge);
                }
            }
            Err(e) => return Err(HttpFailure::Transport(maqam_core::os_error_text(&e))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_counts_and_fails() {
        let n = OfflineNet::new();
        let r = fetch(&n, HttpRequest::get("https://x.test/", Duration::from_secs(1)), 10);
        assert_eq!(r.unwrap_err(), HttpFailure::Transport(OFFLINE_REASON.to_string()));
        assert!(n.bind_loopback().is_err());
        assert_eq!(n.open_browser("u").unwrap_err(), OFFLINE_REASON);
        assert_eq!(n.attempts(), 3);
        assert!(offline_requested(Some("1")));
        assert!(!offline_requested(Some("0")));
        assert!(!offline_requested(Some("")));
        assert!(!offline_requested(None));
    }

    #[test]
    fn locations() {
        assert_eq!(resolve_location("https://a.test/x/y?q", "/z").unwrap(), "https://a.test/z");
        assert_eq!(resolve_location("https://a.test/x/y", "//b.test/z").unwrap(), "https://b.test/z");
        assert_eq!(resolve_location("https://a.test/x/y", "z").unwrap(), "https://a.test/x/z");
        assert_eq!(resolve_location("https://a.test", "z").unwrap(), "https://a.test/z");
        assert_eq!(resolve_location("https://a.test/x", "http://c.test/").unwrap(), "http://c.test/");
    }

    #[test]
    fn details() {
        assert_eq!(http_detail("{\"error\":{\"message\":\"no  such\\nfile\"}}", true), "no such\nfile");
        assert_eq!(http_detail("{\"error\":{\"error\":{\"message\":\"deep\"}}}", true), "deep");
        assert_eq!(http_detail("  plain body  ", true), "plain body");
        assert_eq!(http_detail(&"x".repeat(300), true).len(), 200);
        assert_eq!(
            HttpFailure::Transport(OFFLINE_REASON.into()).http_error(),
            "request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again"
        );
    }
}
