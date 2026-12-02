//! Test support, public so the app crate's tests can use it too: temporary directories, a
//! scripted network seam ([`FakeNet`]) that records every request and never touches the network,
//! and a gate to hold a download open.

use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::net::{Conn, HttpRequest, HttpResponse, Loopback, Net};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A fresh directory under the system temp dir, removed on drop.
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(tag: &str) -> TempDir {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("maqam-services-test-{}-{}-{}", std::process::id(), n, tag));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        TempDir { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// A gate a fake body waits on before its first byte.
#[derive(Default)]
pub struct Gate {
    open: Mutex<bool>,
    cv: Condvar,
}

impl Gate {
    pub fn new() -> Arc<Gate> {
        Arc::new(Gate::default())
    }

    pub fn release(&self) {
        *self.open.lock().unwrap() = true;
        self.cv.notify_all();
    }

    fn wait(&self) {
        let mut g = self.open.lock().unwrap();
        while !*g {
            let (ng, _) = self.cv.wait_timeout(g, Duration::from_millis(50)).unwrap();
            g = ng;
        }
    }
}

/// A scripted response.
#[derive(Clone, Default)]
pub struct FakeResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// One chunk per `read` call.
    pub chunks: Vec<Vec<u8>>,
    pub hold: Option<Arc<Gate>>,
}

impl FakeResponse {
    pub fn ok(body: &[u8]) -> FakeResponse {
        FakeResponse { status: 200, chunks: vec![body.to_vec()], ..Default::default() }
    }

    pub fn status(code: u16, body: &str) -> FakeResponse {
        FakeResponse { status: code, chunks: vec![body.as_bytes().to_vec()], ..Default::default() }
    }

    pub fn redirect(code: u16, location: &str) -> FakeResponse {
        FakeResponse { status: code, headers: vec![("Location".into(), location.into())], ..Default::default() }
    }
}

/// A scripted reply.
#[derive(Clone)]
pub enum FakeReply {
    Response(FakeResponse),
    Fail(String),
    /// A body of `n` bytes of `b`, produced lazily in 64 KiB reads.
    Big { len: u64, byte: u8 },
    /// The transport panics (a worker that stops unexpectedly).
    Panic,
}

struct ChunkBody {
    chunks: VecDeque<Vec<u8>>,
    hold: Option<Arc<Gate>>,
}

impl Read for ChunkBody {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(g) = self.hold.take() {
            g.wait();
        }
        let Some(mut c) = self.chunks.pop_front() else { return Ok(0) };
        let n = c.len().min(buf.len());
        buf[..n].copy_from_slice(&c[..n]);
        if n < c.len() {
            c.drain(..n);
            self.chunks.push_front(c);
        }
        Ok(n)
    }
}

struct BigBody {
    left: u64,
    byte: u8,
}

impl Read for BigBody {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = (self.left.min(buf.len() as u64)) as usize;
        buf[..n].fill(self.byte);
        self.left -= n as u64;
        Ok(n)
    }
}

type CallbackMaker = Box<dyn Fn(&str) -> Vec<Vec<u8>> + Send + Sync>;

/// A scripted network seam: replies by URL (exact match first, then the longest prefix), records
/// requests, browser launches and loopback responses. Unknown URLs fail as a transport error.
#[derive(Default)]
pub struct FakeNet {
    routes: Mutex<Vec<(String, FakeReply)>>,
    pub requests: Mutex<Vec<HttpRequest>>,
    pub browsed: Mutex<Vec<String>>,
    pub browser_fails: bool,
    connections: Arc<Mutex<VecDeque<Vec<u8>>>>,
    pub responses: Arc<Mutex<Vec<Vec<u8>>>>,
    callback_maker: Option<CallbackMaker>,
    count: AtomicU64,
}

impl FakeNet {
    pub fn new() -> FakeNet {
        FakeNet::default()
    }

    pub fn route(self, url: &str, reply: FakeReply) -> FakeNet {
        self.routes.lock().unwrap().push((url.to_string(), reply));
        self
    }

    pub fn ok(self, url: &str, body: &[u8]) -> FakeNet {
        self.route(url, FakeReply::Response(FakeResponse::ok(body)))
    }

    /// Callback requests the loopback will deliver, in order.
    pub fn callbacks(self, reqs: &[&str]) -> FakeNet {
        self.connections.lock().unwrap().extend(reqs.iter().map(|r| r.as_bytes().to_vec()));
        self
    }

    /// Build the callback requests from the authorization URL the browser was given.
    pub fn callbacks_from_url(mut self, f: impl Fn(&str) -> Vec<Vec<u8>> + Send + Sync + 'static) -> FakeNet {
        self.callback_maker = Some(Box::new(f));
        self
    }

    pub fn request_log(&self) -> Vec<HttpRequest> {
        self.requests.lock().unwrap().clone()
    }

    /// Every operation attempted (requests, binds, browser launches).
    pub fn operations(&self) -> u64 {
        self.count.load(Ordering::SeqCst)
    }
}

impl Net for FakeNet {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse, String> {
        self.count.fetch_add(1, Ordering::SeqCst);
        self.requests.lock().unwrap().push(req.clone());
        let routes = self.routes.lock().unwrap();
        let reply = routes
            .iter()
            .find(|(u, _)| *u == req.url)
            .or_else(|| routes.iter().filter(|(u, _)| req.url.starts_with(u.as_str())).max_by_key(|(u, _)| u.len()))
            .map(|(_, r)| r.clone());
        drop(routes);
        match reply {
            None => Err(format!("no route for {}", req.url)),
            Some(FakeReply::Fail(e)) => Err(e),
            Some(FakeReply::Panic) => panic!("FakeNet: scripted crash for {}", req.url),
            Some(FakeReply::Big { len, byte }) => Ok(HttpResponse {
                status: 200,
                headers: vec![("Content-Length".into(), len.to_string())],
                body: Box::new(BigBody { left: len, byte }),
            }),
            Some(FakeReply::Response(r)) => Ok(HttpResponse {
                status: r.status,
                headers: r.headers.clone(),
                body: Box::new(ChunkBody { chunks: r.chunks.into_iter().collect(), hold: r.hold }),
            }),
        }
    }

    fn bind_loopback(&self) -> Result<Box<dyn Loopback>, String> {
        self.count.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(FakeLoopback { queue: self.connections.clone(), responses: self.responses.clone() }))
    }

    fn open_browser(&self, url: &str) -> Result<(), String> {
        self.count.fetch_add(1, Ordering::SeqCst);
        self.browsed.lock().unwrap().push(url.to_string());
        if self.browser_fails {
            return Err("opener failed".to_string());
        }
        if let Some(f) = &self.callback_maker {
            self.connections.lock().unwrap().extend(f(url));
        }
        Ok(())
    }

    fn attempts(&self) -> u64 {
        self.operations()
    }
}

struct FakeLoopback {
    queue: Arc<Mutex<VecDeque<Vec<u8>>>>,
    responses: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Loopback for FakeLoopback {
    fn port(&self) -> u16 {
        49152
    }

    fn accept(&mut self, deadline: Instant) -> Result<Option<Box<dyn Conn>>, String> {
        loop {
            if let Some(r) = self.queue.lock().unwrap().pop_front() {
                return Ok(Some(Box::new(FakeConn { req: r, responses: self.responses.clone() })));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

struct FakeConn {
    req: Vec<u8>,
    responses: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Conn for FakeConn {
    fn read_request(&mut self, max: usize, _timeout: Duration) -> Result<Vec<u8>, String> {
        let n = self.req.len().min(max);
        Ok(self.req[..n].to_vec())
    }

    fn respond(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.responses.lock().unwrap().push(bytes.to_vec());
        Ok(())
    }
}

/// The C1 model of `nam.md` 11 (`y = relu(2x)`), as file bytes.
pub const C1_NAM: &str = r#"{"version":"0.5.4","architecture":"WaveNet","config":{"layers":[{"input_size":1,"condition_size":1,"head_size":1,"channels":1,"kernel_size":1,"dilations":[1],"activation":"ReLU","gated":false,"head_bias":false}],"head":null,"head_scale":1.0},"weights":[1,2,0,0,1,0,1,1]}"#;

/// C13's count-mismatch file (C1 with 7 weights).
pub const BAD_NAM: &str = r#"{"version":"0.5.4","architecture":"WaveNet","config":{"layers":[{"input_size":1,"condition_size":1,"head_size":1,"channels":1,"kernel_size":1,"dilations":[1],"activation":"ReLU","gated":false,"head_bias":false}],"head":null,"head_scale":1.0},"weights":[1,2,0,0,1,0,1]}"#;

/// Put a fake `ffmpeg` script in `dir/bin` and return a `PATH` with it first (then `/usr/bin`
/// and `/bin`, for `nice`). It answers `-version` with success; an encode appends its arguments
/// to `dir/calls.txt` and, when `ok`, writes its last argument (the output file) and exits 0,
/// else prints `fake ffmpeg error` on stderr and exits 1.
pub fn fake_ffmpeg(dir: &Path, ok: bool) -> std::ffi::OsString {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("bin dir");
    let log = dir.join("calls.txt");
    let body = if ok {
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"-version\" ]; then exit 0; fi\nprintf '%s\\n' \"$*\" >> '{}'\nfor last; do :; done\necho fake > \"$last\"\nexit 0\n",
            log.display()
        )
    } else {
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"-version\" ]; then exit 0; fi\nprintf '%s\\n' \"$*\" >> '{}'\necho 'fake ffmpeg error' >&2\nexit 1\n",
            log.display()
        )
    };
    write_script(&bin.join("ffmpeg"), &body);
    format!("{}:/usr/bin:/bin", bin.display()).into()
}

/// Write an executable script without ever holding it open for writing in this process: the
/// text goes to a side file, and a `cp` child writes the script itself. A file this process had
/// open for writing can be inherited by a concurrent test's fork (until that child execs), and
/// executing it then fails with ETXTBSY ("Text file busy").
pub fn write_script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let side = path.with_extension("txt");
    std::fs::write(&side, body).expect("write script text");
    let ok = std::process::Command::new("cp").arg(&side).arg(path).status().map(|s| s.success()).unwrap_or(false);
    assert!(ok, "cp {} {}", side.display(), path.display());
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}
