//! The NAM capture cache and downloads (`nam.md` 1.3, 2): the cache dir, sanitized names joined
//! only at the cache, every write through `{n}.nam.part` then rename, the 64 MiB and 1 GiB
//! bounds, `nam ls`, local imports, load-value resolution, and the fetch worker (TONE3000 model
//! lookup, streaming download with progress, build before rename, then install or cache).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use maqam_core::nam_cmd::{sanitize, strip_query};
use maqam_nam::{could_not_load_message, loaded_message, Model, MAX_FILE_BYTES};

use crate::net::{open, HttpRequest, Net};
use crate::util::Env;
use maqam_core::os_error_text;

/// One capture is at most 64 MiB (`nam.md` 2.3).
pub const CAPTURE_LIMIT: u64 = 67_108_864;
/// The cache holds at most 1 GiB of `.nam` files.
pub const CACHE_LIMIT: u64 = 1_073_741_824;
/// Download reads are at most 64 KiB.
pub const READ_CHUNK: usize = 65536;

/// Where the cache and the credentials are, resolved once from the environment.
#[derive(Clone, Debug)]
pub struct NamPaths {
    /// The working directory relative paths are resolved against (`.` in the app).
    pub cwd: PathBuf,
    /// The cache dir as shown in messages (`MAQAM_NAM_CACHE_DIR` as given, else `.nam`).
    pub cache_display: String,
    /// The cache dir for file operations.
    pub cache: PathBuf,
    /// The TONE3000 credentials file.
    pub auth: PathBuf,
}

impl NamPaths {
    pub fn from_env(env: &dyn Env, cwd: &Path) -> NamPaths {
        let cache_display = env.var("MAQAM_NAM_CACHE_DIR").unwrap_or_else(|| ".nam".to_string());
        NamPaths {
            cwd: cwd.to_path_buf(),
            cache: cwd.join(&cache_display),
            cache_display,
            auth: crate::tone3000::auth_path(env, cwd),
        }
    }

    /// `{cache dir}/{n}.nam` as shown.
    pub fn show(&self, n: &str) -> String {
        format!("{}/{}.nam", self.cache_display, n)
    }

    /// `{cache dir}/{n}.nam.part` as shown.
    pub fn show_part(&self, n: &str) -> String {
        format!("{}/{}.nam.part", self.cache_display, n)
    }

    /// The cache file of a sanitized name (the only join into the cache).
    pub fn file(&self, n: &str) -> PathBuf {
        debug_assert_eq!(sanitize(n), n);
        self.cache.join(format!("{}.nam", sanitize(n)))
    }

    pub fn part(&self, n: &str) -> PathBuf {
        self.cache.join(format!("{}.nam.part", sanitize(n)))
    }

    /// Whether `{cache dir}/{n}.nam` is a regular file.
    pub fn cached(&self, n: &str) -> bool {
        !n.is_empty() && std::fs::metadata(self.file(n)).map(|m| m.is_file()).unwrap_or(false)
    }

    pub fn create_dir(&self) -> Result<(), String> {
        std::fs::create_dir_all(&self.cache).map_err(|e| {
            format!(
                "cannot create NAM cache {}: {}; create ./.nam or set MAQAM_NAM_CACHE_DIR to a writable directory",
                self.cache_display,
                os_error_text(&e)
            )
        })
    }

    /// The cache bound check before writing `n` of `size` bytes (`nam.md` 2.3).
    pub fn check_bound(&self, n: &str, size: u64) -> Result<(), String> {
        let own = format!("{}.nam", n);
        let mut sum: u64 = 0;
        if let Ok(rd) = std::fs::read_dir(&self.cache) {
            for e in rd.flatten() {
                let name = e.file_name();
                let Some(name) = name.to_str() else { continue };
                if name == own || Path::new(name).extension().and_then(|x| x.to_str()) != Some("nam") {
                    continue;
                }
                if let Ok(m) = std::fs::metadata(e.path()) {
                    if m.is_file() {
                        sum = sum.saturating_add(m.len());
                    }
                }
            }
        }
        if sum.saturating_add(size) > CACHE_LIMIT {
            Err(format!("NAM cache {} is full (1 GiB); delete captures you no longer need", self.cache_display))
        } else {
            Ok(())
        }
    }

    /// Write `bytes` as capture `n` through `.part` + rename (`nam.md` 2.3). The error is the
    /// failing step's OS reason.
    pub fn write_capture(&self, n: &str, bytes: &[u8]) -> Result<(), String> {
        let part = self.part(n);
        let r = (|| -> std::io::Result<()> {
            let mut f = std::fs::File::create(&part)?;
            f.write_all(bytes)?;
            f.flush()?;
            f.sync_all().ok();
            drop(f);
            std::fs::rename(&part, self.file(n))
        })();
        if let Err(e) = r {
            let _ = std::fs::remove_file(&part);
            return Err(os_error_text(&e));
        }
        Ok(())
    }
}

/// The cache name derived from a file path (`nam.md` 2.2): its stem sanitized, else `model`.
pub fn name_from_path(p: &str) -> String {
    let stem = Path::new(p).file_stem().and_then(|s| s.to_str()).map(sanitize).unwrap_or_default();
    if stem.is_empty() {
        "model".to_string()
    } else {
        stem
    }
}

/// Build a model from bytes; the error is `NAM could not load {subject}: {err}; …`.
pub fn build(bytes: &[u8], subject: &str) -> Result<Model, String> {
    Model::from_bytes(bytes).map_err(|e| could_not_load_message(subject, &e))
}

/// Read and build a cache file.
pub fn build_cached(paths: &NamPaths, n: &str) -> Result<(Model, String), String> {
    let show = paths.show(n);
    let bytes = read_capped(&paths.file(n)).map_err(|e| format!("NAM could not load {}: {}; use a supported A1/A2 .nam file", show, e))?;
    let m = build(&bytes, &show)?;
    Ok((m, show))
}

fn read_capped(p: &Path) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(p).map_err(|e| os_error_text(&e))?;
    if meta.len() > MAX_FILE_BYTES as u64 {
        // Model::from_bytes gives the exact category text for an over-long file.
        return Ok(vec![b' '; MAX_FILE_BYTES + 1]);
    }
    std::fs::read(p).map_err(|e| os_error_text(&e))
}

/// `nam ls` (`nam.md` 1.3): the message, `✗ ` included on failure.
pub fn list(paths: &NamPaths) -> String {
    if let Err(e) = paths.create_dir() {
        return format!("✗ {}", e);
    }
    let scan = |dir: &Path, stems: bool| -> std::io::Result<Vec<String>> {
        let mut v = Vec::new();
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let p = e.path();
            let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
            if Path::new(&name).extension().and_then(|x| x.to_str()) != Some("nam") {
                continue;
            }
            if !std::fs::metadata(&p).map(|m| m.is_file()).unwrap_or(false) {
                continue;
            }
            if stems {
                if let Some(s) = Path::new(&name).file_stem().and_then(|s| s.to_str()) {
                    v.push(s.to_string());
                }
            } else {
                v.push(name);
            }
        }
        v.sort();
        Ok(v)
    };
    let cached = match scan(&paths.cache, true) {
        Ok(v) => v,
        Err(e) => {
            return format!(
                "✗ cannot list NAM cache {}: {}; create ./.nam or set MAQAM_NAM_CACHE_DIR",
                paths.cache_display,
                os_error_text(&e)
            )
        }
    };
    let files = match scan(&paths.cwd, false) {
        Ok(v) => v,
        Err(e) => return format!("✗ cannot list NAM files in current directory: {}; check directory permissions", os_error_text(&e)),
    };
    if cached.is_empty() && files.is_empty() {
        return format!(
            "no NAM captures found; {} is ready. Run `nam import URL as name` to download into it, or `nam import FILENAME.nam as name` to cache a local file",
            paths.cache_display
        );
    }
    // nam.md 1.3: the `…` of `cached: {a}  {b}…` stands for the remaining names and is not printed.
    let mut parts = Vec::new();
    if !cached.is_empty() {
        parts.push(format!("cached: {}", cached.join("  ")));
    }
    if !files.is_empty() {
        parts.push(format!("files: {}", files.join("  ")));
    }
    parts.join(" | ")
}

fn regular_file(paths: &NamPaths, v: &str) -> Option<PathBuf> {
    let p = paths.cwd.join(v);
    if std::fs::metadata(&p).map(|m| m.is_file()).unwrap_or(false) {
        Some(p)
    } else {
        None
    }
}

/// `nam import <file> [as name]` of a local file (`nam.md` 1.3). `Ok` is the success message.
pub fn import_local(paths: &NamPaths, src: &str, name: Option<&str>) -> Result<String, String> {
    let Some(p) = regular_file(paths, src) else {
        return Err(format!(
            "NAM model file not found: {}; run `nam import URL as name` to download into ./.nam, or `nam import FILENAME.nam as name` for a real local file",
            src
        ));
    };
    let n = match name.map(sanitize) {
        Some(n) if !n.is_empty() => n,
        _ => name_from_path(src),
    };
    let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    if size > CAPTURE_LIMIT {
        return Err(format!("NAM model file is larger than 64 MiB: {}", src));
    }
    let bytes = std::fs::read(&p).map_err(|e| format!("NAM could not load {}: {}; use a supported A1/A2 .nam file", src, os_error_text(&e)))?;
    build(&bytes, src)?;
    paths.create_dir()?;
    paths.check_bound(&n, bytes.len() as u64)?;
    paths.write_capture(&n, &bytes).map_err(|e| {
        format!("cannot import NAM model to {}: {}; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR", paths.show(&n), e)
    })?;
    Ok(format!("NAM capture imported: {}", n))
}

/// How a load value resolved (`nam.md` 2.5).
pub enum Resolved {
    /// Built from the cache: the model and the shown cache path.
    Model(Model, String),
    /// Not found: the not-found message (without `✗ `).
    NotFound(String),
    /// Found but failed (copy or build): the message (without `✗ `).
    Failed(String),
}

/// Resolve and build `nam v` for a non-URL `v` (`nam.md` 2.5).
pub fn resolve(paths: &NamPaths, v: &str) -> Resolved {
    if let Some(p) = regular_file(paths, v) {
        let n = name_from_path(v);
        let show = paths.show(&n);
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        // nam.md 2.5 step 1: a local file over 64 MiB, as for import.
        if size > CAPTURE_LIMIT {
            return Resolved::Failed(format!("NAM model file is larger than 64 MiB: {}", v));
        }
        let bytes = match std::fs::read(&p) {
            Ok(b) => b,
            Err(e) => return Resolved::Failed(format!("NAM could not load {}: {}; use a supported A1/A2 .nam file", show, os_error_text(&e))),
        };
        let model = match build(&bytes, &show) {
            Ok(m) => m,
            Err(e) => return Resolved::Failed(e),
        };
        let already = p.components().eq(paths.file(&n).components());
        if !already {
            if let Err(e) = paths.create_dir().and_then(|_| paths.check_bound(&n, bytes.len() as u64)) {
                return Resolved::Failed(e);
            }
            if let Err(e) = paths.write_capture(&n, &bytes) {
                return Resolved::Failed(format!(
                    "cannot import NAM model to {}: {}; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR",
                    show, e
                ));
            }
        }
        return Resolved::Model(model, show);
    }
    let stem = v.strip_suffix(".nam").unwrap_or(v);
    let n = sanitize(stem);
    if paths.cached(&n) {
        return match build_cached(paths, &n) {
            Ok((m, show)) => Resolved::Model(m, show),
            Err(e) => Resolved::Failed(e),
        };
    }
    Resolved::NotFound(format!(
        "NAM model `{}` not found as a file or cached capture in ./.nam; run `nam search <amp or tone>` to find one, then `nam import URL as {}` to download into ./.nam, or `nam import FILENAME.nam as {}` for a downloaded file",
        v, n, n
    ))
}

/// One download job (`nam.md` 2.4, 4.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchJob {
    /// The URL as typed (`tone3000:{id}` for a TONE3000 fetch).
    pub url: String,
    /// The sanitized cache name.
    pub name: String,
    pub load_after: bool,
    pub tone3000: Option<u64>,
}

/// How a fetch ended, with what the event log needs (`nam.md` 8).
pub enum FetchEnd {
    /// Built, renamed into the cache; with `load_after` the model to install.
    Done { model: Option<Model>, message: String },
    /// Failed before the rename (`DownloadFailed`): `{err}`.
    DownloadFailed(String),
    /// The rename failed (`CacheFailed`): `{err}`.
    CacheFailed(String),
    /// The TONE3000 token turned out unusable on the worker: log in, then fetch again.
    NeedsLogin,
}

/// Run a fetch (`nam.md` 2.4 steps 2..5, 4.5 steps 2..3). `token` gives a TONE3000 token (4.3;
/// may refresh); `progress` gets `(downloaded, Content-Length)` after each read; `cancel` stops
/// an abandoned fetch (its result is never used).
pub fn run_fetch(
    net: &dyn Net,
    paths: &NamPaths,
    job: &FetchJob,
    token: &mut dyn FnMut() -> Result<String, String>,
    progress: &mut dyn FnMut(u64, Option<u64>),
    cancel: &AtomicBool,
    download_timeout: Duration,
) -> FetchEnd {
    let n = job.name.as_str();
    let (url, shown, auth) = match job.tone3000 {
        Some(id) => {
            let tok = match token() {
                Ok(t) => t,
                Err(_) => return FetchEnd::NeedsLogin,
            };
            let url = match crate::tone3000::model_url(net, &tok, id) {
                Ok(u) => u,
                Err(e) => return FetchEnd::DownloadFailed(e),
            };
            let auth = if crate::tone3000::token_host(&url) { Some(tok) } else { None };
            let shown = strip_query(&url).to_string();
            (url, shown, auth)
        }
        None => (job.url.clone(), job.url.clone(), None),
    };
    if let Err(e) = paths.create_dir() {
        return FetchEnd::DownloadFailed(e);
    }
    // nam.md 2.3: the bound is checked before the GET, so every download counts 64 MiB.
    if let Err(e) = paths.check_bound(n, CAPTURE_LIMIT) {
        return FetchEnd::DownloadFailed(e);
    }
    let mut req = HttpRequest::get(&url, download_timeout);
    if let Some(t) = &auth {
        req = req.header("Authorization", &format!("Bearer {}", t));
    }
    let resp = match open(net, req) {
        Ok(r) => r,
        Err(e) => {
            return FetchEnd::DownloadFailed(format!(
                "NAM download failed from {}: {}; check the URL, network connection, or download the .nam file manually and run `nam import FILENAME.nam as {}`",
                shown,
                e.http_error(),
                n
            ))
        }
    };
    let total = resp.header("Content-Length").and_then(|v| v.trim().parse::<u64>().ok());
    let part = paths.part(n);
    let part_shown = paths.show_part(n);
    let write_err = |e: &std::io::Error| {
        format!("cannot write NAM download {}: {}; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR", part_shown, os_error_text(e))
    };
    let mut file = match std::fs::File::create(&part) {
        Ok(f) => f,
        Err(e) => return FetchEnd::DownloadFailed(write_err(&e)),
    };
    let fail = |msg: String| {
        let _ = std::fs::remove_file(&part);
        FetchEnd::DownloadFailed(msg)
    };
    let mut body = resp.body;
    let mut buf = vec![0u8; READ_CHUNK];
    let mut bytes: Vec<u8> = Vec::new();
    loop {
        if cancel.load(Ordering::SeqCst) {
            drop(file);
            return fail("NAM download abandoned".to_string());
        }
        let k = match body.read(&mut buf) {
            Ok(0) => break,
            Ok(k) => k,
            Err(e) => {
                drop(file);
                return fail(format!("NAM download read failed from {}: {}; check your network connection and try again", shown, os_error_text(&e)));
            }
        };
        if bytes.len() as u64 + k as u64 > CAPTURE_LIMIT {
            drop(file);
            return fail(format!(
                "NAM download from {} exceeds 64 MiB; download the .nam file manually and run `nam import FILENAME.nam as {}`",
                shown, n
            ));
        }
        if let Err(e) = file.write_all(&buf[..k]) {
            drop(file);
            return fail(write_err(&e));
        }
        bytes.extend_from_slice(&buf[..k]);
        progress(bytes.len() as u64, total);
    }
    if let Err(e) = file.flush() {
        drop(file);
        return fail(format!(
            "cannot finish NAM download {}: {}; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR",
            part_shown,
            os_error_text(&e)
        ));
    }
    drop(file);
    let model = match build(&bytes, &shown) {
        Ok(m) => m,
        Err(e) => return fail(e),
    };
    if cancel.load(Ordering::SeqCst) {
        return fail("NAM download abandoned".to_string());
    }
    let dest = paths.file(n);
    if let Err(e) = std::fs::rename(&part, &dest) {
        let _ = std::fs::remove_file(&part);
        return FetchEnd::CacheFailed(format!(
            "cannot move NAM download into {}: {}; check file permissions on ./.nam or set MAQAM_NAM_CACHE_DIR",
            paths.show(n),
            os_error_text(&e)
        ));
    }
    if job.load_after {
        let rate = model.sample_rate();
        FetchEnd::Done { model: Some(model), message: loaded_message(&paths.show(n), rate) }
    } else {
        FetchEnd::Done { model: None, message: format!("NAM capture downloaded: {}", n) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{TempDir, C1_NAM};
    use crate::util::MapEnv;

    fn paths(dir: &TempDir) -> NamPaths {
        let env = MapEnv::new().with("MAQAM_NAM_CACHE_DIR", &dir.path().join("cache").display().to_string());
        NamPaths::from_env(&env, dir.path())
    }

    #[test]
    fn nam_c15_sanitization_and_derived_names() {
        let cases = [
            ("Mesa Boogie", "Mesa-Boogie"),
            ("../../etc/passwd", "etcpasswd"),
            ("..", ""),
            ("  amp  ", "amp"),
            (".hidden", "hidden"),
            ("-.x", "x"),
            ("a..b", "a..b"),
            ("My Amp (clean) v2", "My-Amp-clean-v2"),
            ("Ünïcødé amp", "ncd-amp"),
            ("a/b\\c", "abc"),
            ("tone 3000\ttest", "tone-3000-test"),
            ("...---...", ""),
        ];
        for (i, o) in cases {
            assert_eq!(sanitize(i), o, "{}", i);
        }
        assert_eq!(sanitize(&"x".repeat(70)), "x".repeat(64));
        use maqam_core::nam_cmd::name_from_url;
        assert_eq!(name_from_url("https://example.com/caps/Mesa%20IIC.nam?dl=1#x"), "Mesa20IIC");
        assert_eq!(name_from_url("https://h/x/amp.nam/"), "amp");
        assert_eq!(name_from_url("https://h/"), "h");
        assert_eq!(name_from_url("https://h/a/b.NAM"), "b.NAM");
        assert_eq!(name_from_url("https://h/dl?id=3"), "dl");
        assert_eq!(name_from_url("http://h/a/.nam"), "");
        assert_eq!(name_from_path("./x/Amp One.nam"), "Amp-One");
        assert_eq!(name_from_path("./x/....nam"), "model");
    }

    #[test]
    fn cache_writes_go_through_part_and_stay_inside() {
        let d = TempDir::new("cache");
        let p = paths(&d);
        p.create_dir().unwrap();
        p.write_capture("a", C1_NAM.as_bytes()).unwrap();
        assert!(p.cached("a"));
        assert!(!p.part("a").exists());
        let entries: Vec<String> = std::fs::read_dir(&p.cache).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert_eq!(entries, vec!["a.nam".to_string()]);
        assert_eq!(p.file(&sanitize("../../evil")), p.cache.join("evil.nam"));
    }

    #[test]
    fn cache_bound() {
        let d = TempDir::new("bound");
        let p = paths(&d);
        p.create_dir().unwrap();
        let f = std::fs::File::create(p.cache.join("big.nam")).unwrap();
        f.set_len(CACHE_LIMIT - 10).unwrap();
        assert!(p.check_bound("x", 10).is_ok());
        assert_eq!(
            p.check_bound("x", 11).unwrap_err(),
            format!("NAM cache {} is full (1 GiB); delete captures you no longer need", p.cache_display)
        );
        assert!(p.check_bound("big", CACHE_LIMIT).is_ok());
    }

    #[test]
    fn listing() {
        let d = TempDir::new("ls");
        let p = paths(&d);
        assert_eq!(
            list(&p),
            format!("no NAM captures found; {} is ready. Run `nam import URL as name` to download into it, or `nam import FILENAME.nam as name` to cache a local file", p.cache_display)
        );
        std::fs::write(p.cache.join("b.nam"), "x").unwrap();
        std::fs::write(p.cache.join("a.nam"), "x").unwrap();
        std::fs::write(p.cache.join("c.nam.part"), "x").unwrap();
        std::fs::write(d.path().join("Z.nam"), "x").unwrap();
        std::fs::write(d.path().join("y.NAM"), "x").unwrap();
        assert_eq!(list(&p), "cached: a  b | files: Z.nam");
    }

    #[test]
    fn import_and_resolve() {
        let d = TempDir::new("imp");
        let p = paths(&d);
        std::fs::write(d.path().join("Amp One.nam"), C1_NAM).unwrap();
        assert_eq!(import_local(&p, "Amp One.nam", None).unwrap(), "NAM capture imported: Amp-One");
        assert!(p.cached("Amp-One"));
        assert_eq!(
            import_local(&p, "missing.nam", Some("m")).unwrap_err(),
            "NAM model file not found: missing.nam; run `nam import URL as name` to download into ./.nam, or `nam import FILENAME.nam as name` for a real local file"
        );
        std::fs::write(d.path().join("junk.nam"), "<html>").unwrap();
        assert!(import_local(&p, "junk.nam", None).unwrap_err().starts_with("NAM could not load junk.nam: failed to parse .nam JSON: "));
        assert!(!p.cached("junk"));
        match resolve(&p, "Amp-One") {
            Resolved::Model(m, show) => {
                assert_eq!(show, p.show("Amp-One"));
                assert_eq!(m.sample_rate(), 48000.0);
            }
            _ => panic!(),
        }
        match resolve(&p, "nothere") {
            Resolved::NotFound(m) => assert_eq!(m, "NAM model `nothere` not found as a file or cached capture in ./.nam; run `nam search <amp or tone>` to find one, then `nam import URL as nothere` to download into ./.nam, or `nam import FILENAME.nam as nothere` for a downloaded file"),
            _ => panic!(),
        }
        std::fs::write(d.path().join("local.nam"), C1_NAM).unwrap();
        assert!(matches!(resolve(&p, "local.nam"), Resolved::Model(..)));
        assert!(p.cached("local"));
    }
}
