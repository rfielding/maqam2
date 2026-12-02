//! The live audio device (`signal-chain.md` 5, 6; terminal.md `--bufsize`): ALSA on Linux.
//!
//! [`open`] opens the default output (48000 Hz and 2 channels asked, what the device grants
//! used), prints `Requested buffer size: Fixed(<n>)` to stderr with `n = clamp(bufsize, min,
//! max)` of the device's period range, and opens the default capture device as 32-bit float at
//! the output's rate (warnings of 5.2 on stderr; no input at all when it cannot). The app builds
//! its [`Engine`] at [`OpenDevice::sample_rate`] and calls [`OpenDevice::start`]: the audio
//! thread asks for real-time scheduling and locks memory once, prefills the output with silence,
//! then loops: read the capture frames that are ready into the input queue (the synchronous
//! capture variant of 5.3, at most [`MAX_CAPTURE_READS`] reads per period, so a capture device
//! that always returns full buffers cannot hold the loop), render one period with the engine,
//! write it (blocking on the device, which is the clock). An `-EPIPE` write is counted as an
//! underrun, the stream prepared again and the write retried (6.3). The loop never runs without
//! blocking or sleeping (6.4): a device that does not block (ALSA's null device) is paced by the
//! wall clock ([`Pacer`]), and a thread that has not blocked for [`MAX_RUN_NS`] sleeps briefly
//! ([`RunGuard`]), so a real-time thread never reaches `RLIMIT_RTTIME` (RealtimeKit's condition)
//! and is never killed by the kernel. [`LiveAudio::stop`] ends the thread.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::engine::{Engine, InputSource};
use crate::input::{input_queue, InputProducer};
use crate::rt::{lock_memory, now_ns, request_realtime, Realtime};
use crate::shared::EngineShared;

/// What the device granted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub rate: u32,
    pub channels: usize,
    /// The period (block) size in frames and the buffer size.
    pub period: usize,
    pub buffer: usize,
    /// The requested buffer size printed as `Requested buffer size: Fixed(<n>)`.
    pub requested: u32,
    /// The input's rate and channels, when there is an input.
    pub input: Option<(u32, usize)>,
}

/// A failed write of a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteError {
    /// An underrun (`-EPIPE`): counted, recovered, retried.
    Underrun,
    /// Try again (`-EAGAIN`, `-EINTR`).
    Again,
    /// A stream error: `audio error: <text>`.
    Fatal(String),
}

/// The output side of a device as the audio loop drives it (ALSA, or a double in tests).
pub trait PcmSink {
    /// Write interleaved frames; returns the frames written.
    fn write(&mut self, buf: &[f32]) -> Result<usize, WriteError>;
    /// Recover after an underrun.
    fn recover(&mut self) -> Result<(), String>;
}

/// Write one block, counting each underrun once before recovering and retrying (6.3).
pub fn write_block(sink: &mut dyn PcmSink, buf: &[f32], channels: usize, shared: &EngineShared) -> Result<(), String> {
    let ch = channels.max(1);
    let frames = buf.len() / ch;
    let mut off = 0;
    let mut spins = 0u32;
    while off < frames {
        match sink.write(&buf[off * ch..frames * ch]) {
            Ok(n) => {
                off += n;
                if n == 0 {
                    spins += 1;
                    if spins > 1000 {
                        return Err("device accepts no frames".to_string());
                    }
                    short_sleep();
                }
            }
            Err(WriteError::Underrun) => {
                shared.count_underrun();
                sink.recover()?;
            }
            Err(WriteError::Again) => {
                spins += 1;
                if spins > 10_000 {
                    return Err("device busy".to_string());
                }
                short_sleep();
            }
            Err(WriteError::Fatal(e)) => return Err(e),
        }
    }
    Ok(())
}

/// A sleep that blocks the thread for a moment (a device that is not ready, [`RunGuard`]).
fn short_sleep() {
    std::thread::sleep(std::time::Duration::from_micros(SHORT_SLEEP_US));
}

/// How long [`short_sleep`] sleeps, in microseconds.
pub const SHORT_SLEEP_US: u64 = 100;

/// The most capture reads per output period (`signal-chain.md` 5.3). Each read takes up to the
/// capture buffer (4 periods); a device that always returns full buffers (ALSA's null capture)
/// is read this many times and the loop goes on.
pub const MAX_CAPTURE_READS: usize = 4;

/// One read of the capture device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureRead {
    /// Frames read (0: nothing ready).
    Frames(usize),
    /// An overrun (`-EPIPE`): the stream is restarted and the reads of this period end.
    Overrun,
    /// Another error: the reads of this period end.
    Failed,
}

/// The capture side of a device as the audio loop drives it (ALSA, or a double in tests).
pub trait CaptureSource {
    /// Read interleaved frames into `buf` without blocking.
    fn read(&mut self, buf: &mut [f32]) -> CaptureRead;
    /// Restart after an overrun.
    fn recover(&mut self);
}

/// Read the frames that are ready, at most [`MAX_CAPTURE_READS`] reads, handing each chunk to
/// `push(chunk, frames)`; stops at the first read that does not fill `buf`. Returns the reads.
pub fn drain_capture(src: &mut dyn CaptureSource, buf: &mut [f32], channels: usize, push: &mut dyn FnMut(&[f32], usize)) -> usize {
    let ch = channels.max(1);
    let cap = buf.len() / ch;
    let mut reads = 0;
    while reads < MAX_CAPTURE_READS {
        reads += 1;
        match src.read(buf) {
            CaptureRead::Frames(n) if n > 0 => {
                let n = n.min(cap);
                push(&buf[..n * ch], n);
                if n < cap {
                    break;
                }
            }
            CaptureRead::Overrun => {
                src.recover();
                break;
            }
            _ => break,
        }
    }
    reads
}

/// Paces the audio loop by the wall clock when the device does not (6.4: the loop never spins).
/// A real device blocks the write of a block until it has room, so the loop runs at the device's
/// rate and the device reports audio queued; a device that takes every block at once (ALSA's
/// null device) reports none. The pacer keeps `drained`, the time at which the device would run
/// dry if it played in real time what it was given: re-anchored at `now + queued` (at most one
/// buffer) plus the new block whenever the device holds at least a period, otherwise advanced by
/// one period per block. When the device has held less than a period for more blocks in a row
/// than refilling it after an underrun takes, and `drained` is more than one buffer and one
/// period ahead of the clock, the loop sleeps until it is one buffer ahead. A device that holds
/// audio, or recovers from an underrun, never trips it.
#[derive(Clone, Debug)]
pub struct Pacer {
    period_ns: u64,
    buffer_ns: u64,
    period: u64,
    rate: u64,
    drained: u64,
    /// Blocks in a row written while the device held less than a period.
    unheld: u64,
    /// More such blocks than a refill after an underrun takes: the device does not block.
    unheld_limit: u64,
}

impl Pacer {
    /// After the prefill: the buffer is full at `now`.
    pub fn new(period: usize, buffer: usize, rate: u32, now: u64) -> Pacer {
        let rate = rate.max(1) as u64;
        let ns = |frames: u64| frames.saturating_mul(1_000_000_000) / rate;
        let period = period.max(1) as u64;
        let buffer_ns = ns((buffer as u64).max(period));
        let unheld_limit = (buffer as u64).max(period) / period + 2;
        Pacer { period_ns: ns(period), buffer_ns, period, rate, drained: now.saturating_add(buffer_ns), unheld: 0, unheld_limit }
    }

    /// One block was written. `queued` = the frames the device held when the block's processing
    /// began (read at `queued_at`), `None` when it could not say. Returns the time to sleep until,
    /// when the loop is ahead of the clock.
    pub fn after_block(&mut self, queued: Option<u64>, queued_at: u64, now: u64) -> Option<u64> {
        match queued {
            Some(q) if q >= self.period => {
                // a delay beyond the buffer is the hardware's own latency, not queued blocks
                let q_ns = (q.saturating_mul(1_000_000_000) / self.rate).min(self.buffer_ns);
                self.drained = queued_at.saturating_add(q_ns).saturating_add(self.period_ns);
                self.unheld = 0;
            }
            _ => {
                self.drained = self.drained.max(now).saturating_add(self.period_ns);
                self.unheld = self.unheld.saturating_add(1);
            }
        }
        if self.unheld > self.unheld_limit && self.drained > now.saturating_add(self.buffer_ns).saturating_add(self.period_ns) {
            Some(self.drained - self.buffer_ns)
        } else {
            None
        }
    }
}

/// The longest the audio thread runs without blocking before [`RunGuard`] makes it sleep, in
/// nanoseconds: well below the `RLIMIT_RTTIME` of 200 ms asked before RealtimeKit (`rt`), at
/// which the kernel would kill a real-time thread that never blocks.
pub const MAX_RUN_NS: u64 = 20_000_000;

/// Watches that the audio thread blocks (its voluntary context switches, `getrusage`); after
/// [`MAX_RUN_NS`] without one, the loop sleeps [`SHORT_SLEEP_US`] (an overloaded engine that
/// never waits on the device, or a device that never blocks).
#[derive(Clone, Debug)]
pub struct RunGuard {
    switches: Option<u64>,
    since: u64,
}

impl RunGuard {
    pub fn new(now: u64) -> RunGuard {
        RunGuard { switches: None, since: now }
    }

    /// `switches` = the thread's voluntary context switches so far (`None` when unknown).
    /// Returns whether the loop must sleep now.
    pub fn must_sleep(&mut self, switches: Option<u64>, now: u64) -> bool {
        if switches.is_some() && switches != self.switches {
            self.switches = switches;
            self.since = now;
            return false;
        }
        if now.saturating_sub(self.since) >= MAX_RUN_NS {
            self.since = now;
            return true;
        }
        false
    }
}

/// The calling thread's voluntary context switches (each time it blocked or slept).
pub fn voluntary_switches() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: getrusage writes into the struct we own.
        let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
        if unsafe { libc::getrusage(libc::RUSAGE_THREAD, &mut ru) } == 0 {
            return Some(ru.ru_nvcsw as u64);
        }
    }
    None
}

/// The running live audio.
pub struct LiveAudio {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Option<String>>>,
    shared: Arc<EngineShared>,
    info: DeviceInfo,
    realtime: Arc<AtomicU8>,
    locked: Arc<AtomicBool>,
    blocks: Arc<AtomicU64>,
}

impl LiveAudio {
    /// Blocks rendered and written since the start (after the prefill).
    pub fn blocks_written(&self) -> u64 {
        self.blocks.load(Ordering::Relaxed)
    }

    pub fn info(&self) -> &DeviceInfo {
        &self.info
    }

    /// Underruns counted so far.
    pub fn underruns(&self) -> u64 {
        self.shared.underruns()
    }

    pub fn shared(&self) -> &Arc<EngineShared> {
        &self.shared
    }

    /// The scheduling the audio thread got (`none` until it has asked).
    pub fn realtime(&self) -> Realtime {
        match self.realtime.load(Ordering::Relaxed) {
            1 => Realtime::Fifo,
            2 => Realtime::Rtkit,
            3 => Realtime::Mach,
            _ => Realtime::None,
        }
    }

    pub fn memory_locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }

    /// Whether the audio thread still runs (it ends on a stream error).
    pub fn is_running(&self) -> bool {
        self.thread.as_ref().map(|t| !t.is_finished()).unwrap_or(false)
    }

    /// Stop the audio thread and wait for it; returns the stream error that ended it, if any.
    pub fn stop(mut self) -> Option<String> {
        self.halt()
    }

    fn halt(&mut self) -> Option<String> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().and_then(|t| t.join().ok().flatten())
    }
}

impl Drop for LiveAudio {
    fn drop(&mut self) {
        self.halt();
    }
}

fn realtime_code(r: Realtime) -> u8 {
    match r {
        Realtime::Fifo => 1,
        Realtime::Rtkit => 2,
        Realtime::Mach => 3,
        Realtime::None => 0,
    }
}

#[cfg(target_os = "linux")]
pub use alsa_impl::{open, OpenDevice};

#[cfg(target_os = "linux")]
mod alsa_impl {
    use super::*;
    use alsa::pcm::{Access, Format, HwParams, PCM};
    use alsa::{Direction, ValueOr};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum SampleFormat {
        F32,
        S32,
        S16,
    }

    /// An opened device, not yet running.
    pub struct OpenDevice {
        playback: PCM,
        format: SampleFormat,
        capture: Option<PCM>,
        info: DeviceInfo,
    }

    /// The OS error text of an ALSA error (`commands.md` 1.1: `strerror` of its error number).
    fn alsa_text(e: alsa::Error) -> String {
        if e.errno() > 0 {
            maqam_core::errno_text(e.errno())
        } else {
            e.to_string()
        }
    }

    fn open_error(e: alsa::Error) -> String {
        let n = e.errno();
        if n == libc::ENOENT || n == libc::ENODEV || n == libc::ENXIO {
            "no audio output device".to_string()
        } else {
            alsa_text(e)
        }
    }

    /// Open the default output and input (6.1, 6.2, 5.1, 5.2).
    pub fn open(bufsize: u32) -> Result<OpenDevice, String> {
        let pcm = PCM::new("default", Direction::Playback, false).map_err(open_error)?;
        let (format, rate, channels, period, buffer, requested) = {
            let hwp = HwParams::any(&pcm).map_err(alsa_text)?;
            hwp.set_access(Access::RWInterleaved).map_err(alsa_text)?;
            let format = if hwp.set_format(Format::float()).is_ok() {
                SampleFormat::F32
            } else if hwp.set_format(Format::s32()).is_ok() {
                SampleFormat::S32
            } else {
                hwp.set_format(Format::s16()).map_err(alsa_text)?;
                SampleFormat::S16
            };
            let channels = hwp.set_channels_near(2).map_err(alsa_text)? as usize;
            let rate = hwp.set_rate_near(48000, ValueOr::Nearest).map_err(alsa_text)?;
            let requested = match (hwp.get_period_size_min(), hwp.get_period_size_max()) {
                (Ok(lo), Ok(hi)) if lo <= hi => (bufsize as i64).clamp(lo as i64, hi as i64) as u32,
                _ => bufsize,
            };
            eprintln!("Requested buffer size: Fixed({})", requested);
            let period = hwp.set_period_size_near(requested.max(1) as alsa::pcm::Frames, ValueOr::Nearest).map_err(alsa_text)?;
            let _ = hwp.set_buffer_size_near(period * 2);
            pcm.hw_params(&hwp).map_err(alsa_text)?;
            let cur = pcm.hw_params_current().map_err(alsa_text)?;
            let period = cur.get_period_size().map_err(alsa_text)? as usize;
            let buffer = cur.get_buffer_size().map_err(alsa_text)? as usize;
            (format, rate, channels, period.max(1), buffer.max(1), requested)
        };
        {
            let swp = pcm.sw_params_current().map_err(alsa_text)?;
            let _ = swp.set_start_threshold(buffer as alsa::pcm::Frames);
            let _ = swp.set_avail_min(period as alsa::pcm::Frames);
            pcm.sw_params(&swp).map_err(alsa_text)?;
        }
        let capture = open_capture(rate, period);
        let input = capture.as_ref().map(|(_, r, c)| (*r, *c));
        let info = DeviceInfo { rate, channels, period, buffer, requested, input };
        Ok(OpenDevice { playback: pcm, format, capture: capture.map(|(p, _, _)| p), info })
    }

    fn capture_params(pcm: &PCM, rate: u32, period: Option<usize>) -> Result<(u32, usize), String> {
        let hwp = HwParams::any(pcm).map_err(alsa_text)?;
        hwp.set_access(Access::RWInterleaved).map_err(alsa_text)?;
        hwp.set_format(Format::float()).map_err(alsa_text)?;
        let ch = hwp.set_channels_near(2).map_err(alsa_text)? as usize;
        let r = if hwp.set_rate(rate, ValueOr::Nearest).is_ok() { rate } else { hwp.set_rate_near(48000, ValueOr::Nearest).map_err(alsa_text)? };
        if let Some(p) = period {
            let n = match (hwp.get_period_size_min(), hwp.get_period_size_max()) {
                (Ok(lo), Ok(hi)) if lo <= hi => (p as i64).clamp(lo as i64, hi as i64),
                _ => p as i64,
            };
            hwp.set_period_size_near(n as alsa::pcm::Frames, ValueOr::Nearest).map_err(alsa_text)?;
            let _ = hwp.set_buffer_size_near(n as alsa::pcm::Frames * 4);
        }
        pcm.hw_params(&hwp).map_err(alsa_text)?;
        Ok((r, ch))
    }

    /// The default input as 32-bit float (5.1); `None` without an input or when it cannot
    /// deliver float.
    fn open_capture(rate: u32, period: usize) -> Option<(PCM, u32, usize)> {
        let pcm = PCM::new("default", Direction::Capture, true).ok()?;
        let (r, ch) = match capture_params(&pcm, rate, Some(period)) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("warning: input rejected {} frames at {} Hz ({}); using device default", period, rate, e);
                drop(pcm);
                let pcm2 = PCM::new("default", Direction::Capture, true).ok()?;
                let v = capture_params(&pcm2, rate, None).ok()?;
                return finish_capture(pcm2, v.0, v.1, rate);
            }
        };
        finish_capture(pcm, r, ch, rate)
    }

    fn finish_capture(pcm: PCM, r: u32, ch: usize, out_rate: u32) -> Option<(PCM, u32, usize)> {
        if r != out_rate {
            eprintln!(
                "warning: input runs at {} Hz but output at {} Hz; use the same interface for input and output, at the same rate in Audio MIDI Setup",
                r, out_rate
            );
        }
        pcm.prepare().ok()?;
        Some((pcm, r, ch))
    }

    struct AlsaSink<'a> {
        pcm: &'a PCM,
        format: SampleFormat,
        f32io: Option<alsa::pcm::IO<'a, f32>>,
        s32io: Option<alsa::pcm::IO<'a, i32>>,
        s16io: Option<alsa::pcm::IO<'a, i16>>,
        s32: Vec<i32>,
        s16: Vec<i16>,
    }

    fn map_err(e: alsa::Error) -> WriteError {
        let n = e.errno();
        if n == libc::EPIPE {
            WriteError::Underrun
        } else if n == libc::EAGAIN || n == libc::EINTR {
            WriteError::Again
        } else {
            WriteError::Fatal(alsa_text(e))
        }
    }

    impl PcmSink for AlsaSink<'_> {
        fn write(&mut self, buf: &[f32]) -> Result<usize, WriteError> {
            match self.format {
                SampleFormat::F32 => self.f32io.as_ref().unwrap().writei(buf).map_err(map_err),
                SampleFormat::S32 => {
                    let n = buf.len().min(self.s32.len());
                    for (d, s) in self.s32[..n].iter_mut().zip(buf) {
                        *d = (*s as f64 * 2147483647.0).round().clamp(-2147483648.0, 2147483647.0) as i32;
                    }
                    self.s32io.as_ref().unwrap().writei(&self.s32[..n]).map_err(map_err)
                }
                SampleFormat::S16 => {
                    let n = buf.len().min(self.s16.len());
                    for (d, s) in self.s16[..n].iter_mut().zip(buf) {
                        *d = (*s * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
                    }
                    self.s16io.as_ref().unwrap().writei(&self.s16[..n]).map_err(map_err)
                }
            }
        }

        fn recover(&mut self) -> Result<(), String> {
            self.pcm.prepare().map_err(alsa_text)
        }
    }

    struct AlsaCapture<'a> {
        pcm: &'a PCM,
        io: alsa::pcm::IO<'a, f32>,
    }

    impl CaptureSource for AlsaCapture<'_> {
        fn read(&mut self, buf: &mut [f32]) -> CaptureRead {
            match self.io.readi(buf) {
                Ok(n) => CaptureRead::Frames(n),
                Err(e) if e.errno() == libc::EAGAIN => CaptureRead::Frames(0),
                Err(e) if e.errno() == libc::EPIPE => CaptureRead::Overrun,
                Err(_) => CaptureRead::Failed,
            }
        }

        fn recover(&mut self) {
            let _ = self.pcm.prepare();
            let _ = self.pcm.start();
        }
    }

    impl OpenDevice {
        pub fn sample_rate(&self) -> u32 {
            self.info.rate
        }

        pub fn info(&self) -> &DeviceInfo {
            &self.info
        }

        /// Whether an input device was opened (the engine's quiet rule).
        pub fn has_input(&self) -> bool {
            self.capture.is_some()
        }

        /// Start the audio thread with `engine` (built at [`OpenDevice::sample_rate`]).
        pub fn start(self, mut engine: Engine) -> LiveAudio {
            let shared = engine.shared().clone();
            let producer = if self.capture.is_some() {
                let (p, c) = input_queue();
                engine.set_input(InputSource::Queue(c));
                Some(p)
            } else {
                engine.set_input(InputSource::None);
                None
            };
            let stop = Arc::new(AtomicBool::new(false));
            let realtime = Arc::new(AtomicU8::new(0));
            let locked = Arc::new(AtomicBool::new(false));
            let blocks = Arc::new(AtomicU64::new(0));
            let info = self.info.clone();
            let (stop2, rt2, lk2, sh2, bl2) = (stop.clone(), realtime.clone(), locked.clone(), shared.clone(), blocks.clone());
            let thread = std::thread::Builder::new()
                .name("maqam-audio".into())
                .spawn(move || {
                    let r = request_realtime();
                    rt2.store(realtime_code(r), Ordering::Relaxed);
                    lk2.store(lock_memory(), Ordering::Relaxed);
                    let res = audio_loop(self, engine, producer, &stop2, &sh2, &bl2);
                    if let Some(e) = &res {
                        eprintln!("audio error: {}", e);
                    }
                    res
                })
                .ok();
            LiveAudio { stop, thread, shared, info, realtime, locked, blocks }
        }
    }

    fn audio_loop(
        dev: OpenDevice,
        mut engine: Engine,
        mut producer: Option<InputProducer>,
        stop: &AtomicBool,
        shared: &EngineShared,
        blocks: &AtomicU64,
    ) -> Option<String> {
        let ch = dev.info.channels.max(1);
        let period = dev.info.period;
        let rate = dev.info.rate.max(1) as u64;
        let mut sink = AlsaSink {
            pcm: &dev.playback,
            format: dev.format,
            f32io: None,
            s32io: None,
            s16io: None,
            s32: vec![0; period * ch],
            s16: vec![0; period * ch],
        };
        match dev.format {
            SampleFormat::F32 => sink.f32io = dev.playback.io_f32().ok(),
            SampleFormat::S32 => sink.s32io = dev.playback.io_i32().ok(),
            SampleFormat::S16 => sink.s16io = dev.playback.io_i16().ok(),
        }
        if sink.f32io.is_none() && sink.s32io.is_none() && sink.s16io.is_none() {
            return Some("cannot write the output format".to_string());
        }
        let mut out = vec![0.0f32; period * ch];
        // prefill the device buffer with silence so the stream starts with a full buffer
        let silence = vec![0.0f32; period * ch];
        let mut filled = 0;
        while filled < dev.info.buffer {
            if let Err(e) = write_block(&mut sink, &silence, ch, shared) {
                return Some(e);
            }
            filled += period;
        }
        let (in_rate, in_ch) = dev.info.input.unwrap_or((dev.info.rate, 2));
        let in_ch = in_ch.max(1);
        let mut cbuf = vec![0.0f32; period.max(64) * 4 * in_ch];
        let mut capture = dev.capture.as_ref().and_then(|c| {
            let _ = c.start();
            c.io_f32().ok().map(|io| AlsaCapture { pcm: c, io })
        });
        let mut pacer = Pacer::new(period, dev.info.buffer, dev.info.rate, now_ns());
        let mut guard = RunGuard::new(now_ns());
        while !stop.load(Ordering::Relaxed) {
            if let (Some(src), Some(p)) = (capture.as_mut(), producer.as_mut()) {
                drain_capture(src, &mut cbuf, in_ch, &mut |chunk, n| {
                    let t = now_ns().saturating_sub(n as u64 * 1_000_000_000 / in_rate.max(1) as u64);
                    p.push_chunk(chunk, in_ch, t);
                });
            }
            let queued_at = now_ns();
            let queued = dev.playback.delay().ok().map(|d| d.max(0) as u64);
            let playback_ns = queued_at + queued.unwrap_or(0) * 1_000_000_000 / rate;
            engine.process(&mut out, ch, Some(playback_ns));
            if let Err(e) = write_block(&mut sink, &out, ch, shared) {
                return Some(e);
            }
            blocks.fetch_add(1, Ordering::Relaxed);
            let now = now_ns();
            if let Some(until) = pacer.after_block(queued, queued_at, now) {
                crate::rt::sleep_until(until);
            } else if guard.must_sleep(voluntary_switches(), now) {
                short_sleep();
            }
        }
        let _ = dev.playback.drop();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device double: the first write reports an underrun.
    struct Double {
        underrun_once: bool,
        writes: usize,
        recovered: usize,
    }

    impl PcmSink for Double {
        fn write(&mut self, buf: &[f32]) -> Result<usize, WriteError> {
            if self.underrun_once {
                self.underrun_once = false;
                return Err(WriteError::Underrun);
            }
            self.writes += 1;
            Ok(buf.len() / 2)
        }
        fn recover(&mut self) -> Result<(), String> {
            self.recovered += 1;
            Ok(())
        }
    }

    /// `signal-chain.md` C30.
    #[test]
    fn signal_chain_c30_underrun_count() {
        let shared = EngineShared::new();
        let mut d = Double { underrun_once: true, writes: 0, recovered: 0 };
        let buf = vec![0.0f32; 128];
        write_block(&mut d, &buf, 2, &shared).unwrap();
        assert_eq!(shared.underruns(), 1);
        assert_eq!(d.recovered, 1);
        assert_eq!(d.writes, 1, "the block is still written after recovering");
        write_block(&mut d, &buf, 2, &shared).unwrap();
        assert_eq!(shared.underruns(), 1);
        assert_eq!(d.writes, 2, "the next block is rendered and written");
    }

    /// A capture double that always returns a full buffer (ALSA's null capture).
    struct AlwaysFull {
        reads: usize,
    }

    impl CaptureSource for AlwaysFull {
        fn read(&mut self, buf: &mut [f32]) -> CaptureRead {
            self.reads += 1;
            CaptureRead::Frames(buf.len() / 2)
        }
        fn recover(&mut self) {}
    }

    /// A capture that always has data ends after [`MAX_CAPTURE_READS`] reads per period, so the
    /// loop goes on and `LiveAudio::stop` is noticed.
    #[test]
    fn capture_reads_are_bounded_per_period() {
        let mut src = AlwaysFull { reads: 0 };
        let mut buf = vec![0.0f32; 512];
        let mut frames = 0;
        let reads = drain_capture(&mut src, &mut buf, 2, &mut |chunk, n| {
            assert_eq!(chunk.len(), n * 2);
            frames += n;
        });
        assert_eq!(reads, MAX_CAPTURE_READS);
        assert_eq!(src.reads, MAX_CAPTURE_READS);
        assert_eq!(frames, MAX_CAPTURE_READS * 256);
    }

    struct Script(Vec<CaptureRead>, usize);

    impl CaptureSource for Script {
        fn read(&mut self, _buf: &mut [f32]) -> CaptureRead {
            let r = self.0[self.1.min(self.0.len() - 1)];
            self.1 += 1;
            r
        }
        fn recover(&mut self) {}
    }

    #[test]
    fn capture_stops_at_a_short_read_or_an_error() {
        let mut buf = vec![0.0f32; 512];
        let mut s = Script(vec![CaptureRead::Frames(256), CaptureRead::Frames(10), CaptureRead::Frames(256)], 0);
        assert_eq!(drain_capture(&mut s, &mut buf, 2, &mut |_, _| {}), 2);
        let mut s = Script(vec![CaptureRead::Overrun], 0);
        assert_eq!(drain_capture(&mut s, &mut buf, 2, &mut |_, _| {}), 1);
        let mut s = Script(vec![CaptureRead::Frames(0)], 0);
        assert_eq!(drain_capture(&mut s, &mut buf, 2, &mut |_, _| {}), 1);
    }

    /// A device that never blocks and reports nothing queued (ALSA's null device): the loop is
    /// paced to real time (on average one period of wall time per block), never ahead by more
    /// than a buffer and a period.
    #[test]
    fn a_device_that_never_blocks_is_paced_by_the_clock() {
        let (period, buffer, rate) = (64usize, 128usize, 48000u32);
        let p_ns = 64 * 1_000_000_000 / 48000;
        let mut now = 1_000_000_000u64;
        let mut pacer = Pacer::new(period, buffer, rate, now);
        let mut slept = 0;
        for _ in 0..10_000 {
            now += 5_000; // 5 us of work per block, the write returns at once
            if let Some(until) = pacer.after_block(Some(0), now - 1_000, now) {
                assert!(until > now);
                now = until;
                slept += 1;
            }
        }
        let elapsed = now - 1_000_000_000;
        let want = 10_000 * p_ns;
        assert!(elapsed + 3 * p_ns >= want && elapsed <= want + 3 * p_ns, "elapsed {elapsed} vs {want}");
        assert!(slept > 1000);
    }

    /// A device that holds audio (its writes block) is never slept on, whatever its delay says.
    #[test]
    fn a_blocking_device_is_never_slept_on() {
        let p_ns = 64 * 1_000_000_000 / 48000;
        let mut now = 5_000_000u64;
        let mut pacer = Pacer::new(64, 128, 48000, now);
        for k in 0..10_000u64 {
            let at = now;
            now += 2_000 + (k % 7) * 1_000; // processing
            // the delay can exceed the buffer (hardware latency) and the write blocks a period
            let queued = [64u64, 100, 128, 200, 1000][(k % 5) as usize];
            assert_eq!(pacer.after_block(Some(queued), at, now), None, "block {k}");
            now += p_ns;
        }
        // a stall longer than the buffer (an underrun), then the refill (nothing queued, blocks
        // written at once) does not sleep
        now += 10_000_000;
        for i in 0..4 {
            now += 3_000;
            assert_eq!(pacer.after_block(if i % 2 == 0 { Some(0) } else { None }, now - 1_000, now), None);
        }
        assert_eq!(pacer.after_block(Some(128), now, now + 2_000), None);
        now += 2_000 + p_ns;
        // nor an engine slower than real time that never waits on the device
        for _ in 0..1000 {
            now += p_ns + 1_000;
            assert_eq!(pacer.after_block(Some(0), now - 1_000, now), None);
        }
    }

    /// The thread sleeps once it has run [`MAX_RUN_NS`] without a voluntary context switch.
    #[test]
    fn the_run_guard_sleeps_a_thread_that_never_blocks() {
        let mut g = RunGuard::new(0);
        assert!(!g.must_sleep(Some(5), 1_000));
        assert!(!g.must_sleep(Some(5), MAX_RUN_NS / 2));
        assert!(g.must_sleep(Some(5), 1_000 + MAX_RUN_NS));
        // the sleep was a switch
        assert!(!g.must_sleep(Some(6), 2_000 + MAX_RUN_NS));
        assert!(!g.must_sleep(Some(7), 3 * MAX_RUN_NS));
        assert!(g.must_sleep(Some(7), 4 * MAX_RUN_NS + 1));
        // unknown switch counts: a sleep every MAX_RUN_NS
        let mut g = RunGuard::new(0);
        assert!(!g.must_sleep(None, MAX_RUN_NS - 1));
        assert!(g.must_sleep(None, MAX_RUN_NS));
        assert!(voluntary_switches().is_some());
    }
}

#[cfg(all(test, target_os = "linux"))]
mod live_tests {
    use super::*;
    use maqam_core::sequencer::PlaybackShared;

    /// Opens the real default device and runs silence for half a second (no rows: every frame
    /// is quiet or silent). Ignored: tests do not use the machine's audio devices by default.
    #[test]
    #[ignore]
    fn live_device_runs_silence() {
        let dev = match open(64) {
            Ok(d) => d,
            Err(e) => {
                println!("no device: {e}");
                return;
            }
        };
        println!("{:?} input {}", dev.info(), dev.has_input());
        let engine = Engine::new(dev.sample_rate(), None, PlaybackShared::new(), EngineShared::new());
        let live = dev.start(engine);
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(live.is_running());
        println!("realtime {:?} locked {} underruns {}", live.realtime(), live.memory_locked(), live.underruns());
        assert_eq!(live.stop(), None);
    }
}
