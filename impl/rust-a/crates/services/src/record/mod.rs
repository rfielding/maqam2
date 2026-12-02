//! Recording to MP4 (`services.md` 1): the offline render through `maqam_dsp::recorder`, the
//! private temp directory (0700), the WAV, subtitles, carpet stills and filter graphs, ffmpeg
//! under `nice` with the exact arguments and the retry without subtitles, the staged
//! `./.maqam-{ts}.partial.mp4` renamed to `./maqam-{ts}.mp4`, `maqam-ffmpeg.log`, the cleanup
//! rules, and an outcome detailed enough for the event log's Record branch.

pub mod ass;
pub mod carpet;
pub mod geometry;
pub mod graph;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use maqam_core::timeline::Row;
use maqam_dsp::recorder::Recording;

use crate::util::{random_bytes, unix_now};
use maqam_core::os_error_text;

/// A plain graph longer than this goes through `maqam-filter-plain.txt` (`services.md` 1.9).
pub const PLAIN_INLINE_LIMIT: usize = 100_000;

/// The audio of a recording (the dsp recorder in the app; fakes in tests).
pub trait Renderer: Send + Sync {
    /// Render `cycles` cycles; `progress(done, total)` after each entry. `None` when a cycle
    /// has no musical occurrence.
    fn render(&self, rows: &[Row], cycles: u64, progress: &mut dyn FnMut(u64, u64)) -> Option<Recording>;
}

/// `maqam_dsp::recorder::render_with`, yielding the CPU so the live audio is not starved.
pub struct DspRenderer;

impl Renderer for DspRenderer {
    fn render(&self, rows: &[Row], cycles: u64, progress: &mut dyn FnMut(u64, u64)) -> Option<Recording> {
        maqam_dsp::recorder::render_with(rows, cycles, progress, true)
    }
}

/// Why ffmpeg could not start.
#[derive(Debug, PartialEq, Eq)]
pub enum SpawnError {
    NotFound,
    Other(String),
}

/// The ffmpeg (and `nice`) runner. `path` overrides `PATH` for the child (tests).
#[derive(Clone, Debug, Default)]
pub struct Ffmpeg {
    pub path: Option<OsString>,
}

impl Ffmpeg {
    fn command(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        if let Some(p) = &self.path {
            c.env("PATH", p);
        }
        c
    }

    /// The ffmpeg check (`services.md` 1.2 check 5): the rejection text without `✗ `.
    pub fn check(&self) -> Result<(), String> {
        let r = self.command("ffmpeg").arg("-version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        match r {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(
                "video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again".to_string(),
            ),
            Err(e) => Err(format!("could not check ffmpeg: {}; make sure ffmpeg runs from your shell, then run m again", os_error_text(&e))),
            Ok(s) if !s.success() => Err(
                "ffmpeg is installed but did not run successfully; run ffmpeg -version in your shell, fix that error, then run m again"
                    .to_string(),
            ),
            Ok(_) => Ok(()),
        }
    }

    /// Run `nice -n 10 ffmpeg {args}` in `cwd` with stderr to `log` (`services.md` 1.10).
    pub fn encode(&self, args: &[String], log: &Path, cwd: &Path) -> Result<bool, SpawnError> {
        let stderr = match std::fs::File::create(log) {
            Ok(f) => Stdio::from(f),
            Err(_) => Stdio::null(),
        };
        let mut c = if cfg!(unix) {
            let mut c = self.command("nice");
            c.args(["-n", "10", "ffmpeg"]);
            c
        } else {
            self.command("ffmpeg")
        };
        let r = c.args(args).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::null()).stderr(stderr).status();
        match r {
            Ok(s) => Ok(s.success()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(SpawnError::NotFound),
            Err(e) => Err(SpawnError::Other(os_error_text(&e))),
        }
    }
}

/// `<tmp>` (`services.md` 1.6): `TMPDIR` with every trailing `/` removed, if that is non-empty,
/// absolute and made only of `A-Z a-z 0-9 / . _ -`, else `/tmp` (`/var/tmp/` gives `/var/tmp`,
/// `/` gives `/tmp`).
pub fn tmp_base(tmpdir: Option<&str>) -> PathBuf {
    if let Some(t) = tmpdir {
        let t = t.trim_end_matches('/');
        let safe = t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'));
        if t.starts_with('/') && safe {
            return PathBuf::from(t);
        }
    }
    PathBuf::from("/tmp")
}

/// Create `<tmp>/maqam-live-<16 hex>/`, mode 0700.
pub fn private_dir(base: &Path) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    for _ in 0..16 {
        let hex = random_bytes(8)?.iter().fold(String::new(), |mut s, b| {
            use std::fmt::Write;
            let _ = write!(s, "{:02x}", b);
            s
        });
        let d = base.join(format!("maqam-live-{}", hex));
        match std::fs::DirBuilder::new().mode(0o700).create(&d) {
            Ok(()) => return Ok(d),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "could not create a unique temp directory"))
}

/// How the filter graph is given to ffmpeg.
pub enum GraphArg<'a> {
    Script(&'a str),
    Inline(&'a str),
}

/// The arguments after `ffmpeg` (`services.md` 1.10).
pub fn ffmpeg_args(d: &str, ts: u64, graph: GraphArg) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut push = |s: &str| v.push(s.to_string());
    push("-y");
    push("-i");
    push(&format!("{}/maqam-live.wav", d));
    for f in ["maqam-carpet.ppm", "maqam-gosper.ppm", "maqam-jumps.ppm"] {
        push("-loop");
        push("1");
        push("-framerate");
        push("30");
        push("-i");
        push(&format!("{}/{}", d, f));
    }
    match graph {
        GraphArg::Script(p) => {
            push("-filter_complex_script");
            push(p);
        }
        GraphArg::Inline(g) => {
            push("-filter_complex");
            push(g);
        }
    }
    for s in [
        "-map", "[v]", "-map", "0:a", "-c:v", "libx264", "-preset", "veryfast", "-threads", "1", "-crf", "18", "-pix_fmt", "yuv420p",
        "-movflags", "+faststart", "-c:a", "aac", "-b:a", "320k", "-r", "30", "-shortest",
    ] {
        push(s);
    }
    push(&format!("./.maqam-{}.partial.mp4", ts));
    v
}

/// The stage at which a recording failed (`services.md` 1.12, `eventlog.md` 4 Record branch).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordFail {
    /// Before the first ffmpeg attempt: `RenderFailed`, `RecordFailed`.
    BeforeEncode(String),
    /// Any ffmpeg outcome other than success: `Encode`, `EncodeFailed`, `RenderFailed`,
    /// `RecordFailed`.
    Encode(String),
    /// The rename after ffmpeg succeeded: `Encode`, `Encoded`, `WriteMp4`, `WriteFailed`,
    /// `RenderFailed`, `RecordFailed`.
    Rename(String),
}

impl RecordFail {
    /// The error text `{e}` (shown as `✗ {e}`).
    pub fn text(&self) -> &str {
        match self {
            RecordFail::BeforeEncode(s) | RecordFail::Encode(s) | RecordFail::Rename(s) => s,
        }
    }
}

/// Where and how a recording runs.
#[derive(Clone)]
pub struct RecordEnv {
    /// The directory the movie is written to (`.` in the app).
    pub out_dir: PathBuf,
    /// `<tmp>`.
    pub tmp: PathBuf,
    pub ffmpeg: Ffmpeg,
    pub renderer: Arc<dyn Renderer>,
    /// The Unix time in seconds.
    pub clock: fn() -> u64,
}

impl RecordEnv {
    pub fn new(tmpdir: Option<&str>) -> RecordEnv {
        RecordEnv {
            out_dir: PathBuf::from("."),
            tmp: tmp_base(tmpdir),
            ffmpeg: Ffmpeg::default(),
            renderer: Arc::new(DspRenderer),
            clock: unix_now,
        }
    }
}

fn io_fail(e: &std::io::Error) -> String {
    format!("could not record: {}; check free disk space and the temp directory, then run m again", os_error_text(e))
}

/// Remove every file in `d` except `keep`.
fn clear_dir_except(d: &Path, keep: &str) {
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten() {
            if e.file_name().to_str() != Some(keep) {
                let p = e.path();
                if p.is_dir() {
                    let _ = std::fs::remove_dir_all(&p);
                } else {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
    }
}

/// The files a recording writes into its directory, before ffmpeg.
pub struct Staged {
    pub ass: String,
    pub filter: String,
    pub plain: String,
}

/// Build the subtitle file and graphs of a recording.
pub fn stage(rows: &[Row], rec: &Recording, cycles: u64, d: &str) -> Staged {
    let score = geometry::Score::new(rows);
    let ass = ass::build(rows, &rec.entries, cycles, rec.bar_frames, rec.frames, &score);
    let rho = graph::rotation(&rec.entries, cycles, &score);
    let hl = graph::highlight_chain(rows, &rec.entries, rec.bar_frames, &score);
    let g = graph::gosper_chain(&rho, &hl);
    let filter = graph::with_subtitles(&g, &format!("{}/maqam-live.ass", d));
    let plain = graph::plain(&g);
    Staged { ass, filter, plain }
}

/// Record (`services.md` 1.5-1.11) on the calling (worker) thread. `Ok` is the path
/// `./maqam-{ts}.mp4`.
pub fn record(rows: &[Row], cycles: u64, env: &RecordEnv, progress: &mut dyn FnMut(u64, u64)) -> Result<String, RecordFail> {
    let cycles = cycles.max(1);
    let Some(rec) = env.renderer.render(rows, cycles, progress) else {
        return Err(RecordFail::BeforeEncode(
            "no musical phrases to render; add a non-control phrase first, then run m again".to_string(),
        ));
    };
    let ts = (env.clock)();
    let dir = private_dir(&env.tmp).map_err(|e| RecordFail::BeforeEncode(io_fail(&e)))?;
    let d = dir.display().to_string();
    let staged = stage(rows, &rec, cycles, &d);
    let score = geometry::Score::new(rows);
    let write = || -> std::io::Result<()> {
        std::fs::write(dir.join("maqam-live.wav"), rec.wav_bytes())?;
        std::fs::write(dir.join("maqam-live.ass"), &staged.ass)?;
        std::fs::write(dir.join("maqam-carpet.ppm"), carpet::background(rows, &score).ppm())?;
        std::fs::write(dir.join("maqam-gosper.ppm"), carpet::gosper(rows, &score).ppm())?;
        std::fs::write(dir.join("maqam-jumps.ppm"), carpet::jumps(&score).ppm())?;
        std::fs::write(dir.join("maqam-filter.txt"), &staged.filter)?;
        Ok(())
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(RecordFail::BeforeEncode(io_fail(&e)));
    }
    let partial = env.out_dir.join(format!(".maqam-{}.partial.mp4", ts));
    let fail_all = |msg: String| {
        let _ = std::fs::remove_file(&partial);
        let _ = std::fs::remove_dir_all(&dir);
        RecordFail::Encode(msg)
    };
    let spawn_msg = |e: SpawnError| match e {
        SpawnError::NotFound => {
            "video rendering requires ffmpeg on your PATH; install ffmpeg, or add it to PATH, then run m again".to_string()
        }
        SpawnError::Other(r) => format!("could not start ffmpeg: {}; make sure ffmpeg runs from your shell, then run m again", r),
    };
    let log = dir.join("maqam-ffmpeg.log");
    let script = format!("{}/maqam-filter.txt", d);
    let first = env.ffmpeg.encode(&ffmpeg_args(&d, ts, GraphArg::Script(&script)), &log, &env.out_dir);
    let ok = match first {
        Err(e) => return Err(fail_all(spawn_msg(e))),
        Ok(true) => true,
        Ok(false) => {
            let plain_script = format!("{}/maqam-filter-plain.txt", d);
            let args = if staged.plain.len() <= PLAIN_INLINE_LIMIT {
                ffmpeg_args(&d, ts, GraphArg::Inline(&staged.plain))
            } else {
                if let Err(e) = std::fs::write(&plain_script, &staged.plain) {
                    return Err(fail_all(io_fail(&e)));
                }
                ffmpeg_args(&d, ts, GraphArg::Script(&plain_script))
            };
            match env.ffmpeg.encode(&args, &log, &env.out_dir) {
                Err(e) => return Err(fail_all(spawn_msg(e))),
                Ok(s) => s,
            }
        }
    };
    if !ok {
        let _ = std::fs::remove_file(&partial);
        clear_dir_except(&dir, "maqam-ffmpeg.log");
        return Err(RecordFail::Encode(format!(
            "ffmpeg failed to create MP4; read {}/maqam-ffmpeg.log, fix the ffmpeg error shown there, then run m again",
            d
        )));
    }
    let dest = env.out_dir.join(format!("maqam-{}.mp4", ts));
    if let Err(e) = std::fs::rename(&partial, &dest) {
        let _ = std::fs::remove_file(&partial);
        let _ = std::fs::remove_dir_all(&dir);
        return Err(RecordFail::Rename(io_fail(&e)));
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(format!("./maqam-{}.mp4", ts))
}

#[cfg(test)]
mod tests;
