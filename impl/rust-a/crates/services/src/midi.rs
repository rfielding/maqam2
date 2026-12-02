//! MIDI clock in and out over raw MIDI device files (`services.md` 4): the clockin tempo
//! follower (the first 0xF8 is a reference, a ring of the last 8 intervals, sends on a change of
//! more than 0.5 bpm, clamped to 20..400) and the clockout generator (0xFA, then 0xF8 24 times
//! per quarter note without catch-up bursts, 0xFC when replaced). The state machines are pure so
//! the tests drive them with synthetic time.

use std::fs::File;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CLOCK: u8 = 0xF8;
pub const START: u8 = 0xFA;
pub const STOP: u8 = 0xFC;

/// The clockin follower (`services.md` 4.2).
#[derive(Clone, Debug, Default)]
pub struct ClockIn {
    prev: Option<u64>,
    ring: [u64; 8],
    count: usize,
    next: usize,
    last_sent: f64,
}

impl ClockIn {
    pub fn new() -> ClockIn {
        ClockIn::default()
    }

    /// One received byte at `now_us` (microseconds of a monotonic clock). Returns the tempo to
    /// send (already clamped to 20..400), if any.
    pub fn on_byte(&mut self, b: u8, now_us: u64) -> Option<f64> {
        if b != CLOCK {
            return None;
        }
        let prev = self.prev.replace(now_us)?;
        let interval = now_us.saturating_sub(prev);
        self.ring[self.next] = interval;
        self.next = (self.next + 1) % 8;
        self.count = (self.count + 1).min(8);
        if self.count < 2 {
            return None;
        }
        let sum: u64 = self.ring[..self.count].iter().sum();
        let avg = sum as f64 / self.count as f64;
        let bpm = 60_000_000.0 / (avg * 24.0);
        if (bpm - self.last_sent).abs() > 0.5 {
            self.last_sent = bpm;
            Some(bpm.clamp(20.0, 400.0))
        } else {
            None
        }
    }
}

/// A clock source for clockout (real or simulated).
pub trait Ticker {
    /// Seconds since an arbitrary origin.
    fn now(&mut self) -> f64;
    fn sleep(&mut self, secs: f64);
}

/// The real clock.
pub struct RealTicker(Instant);

impl RealTicker {
    pub fn new() -> RealTicker {
        RealTicker(Instant::now())
    }
}

impl Default for RealTicker {
    fn default() -> Self {
        RealTicker::new()
    }
}

impl Ticker for RealTicker {
    fn now(&mut self) -> f64 {
        self.0.elapsed().as_secs_f64()
    }

    fn sleep(&mut self, secs: f64) {
        std::thread::sleep(Duration::from_secs_f64(secs.max(0.0)));
    }
}

fn put(out: &mut dyn Write, b: u8) -> bool {
    out.write_all(&[b]).is_ok() && out.flush().is_ok()
}

/// Run clockout (`services.md` 4.3) until `stop` (then 0xFC) or a write error (silently).
pub fn run_clockout(out: &mut dyn Write, bpm0: f64, updates: &Receiver<f64>, stop: &AtomicBool, ticker: &mut dyn Ticker) {
    if !put(out, START) {
        return;
    }
    let mut bpm = bpm0.max(1.0);
    let mut interval = 60.0 / (bpm * 24.0);
    let mut next = ticker.now() + interval;
    loop {
        if stop.load(Ordering::SeqCst) {
            put(out, STOP);
            return;
        }
        while let Ok(new) = updates.try_recv() {
            if (new - bpm).abs() > 0.1 && new > 1.0 {
                bpm = new;
                interval = 60.0 / (bpm * 24.0);
            }
        }
        let now = ticker.now();
        if now >= next {
            if !put(out, CLOCK) {
                return;
            }
            next += interval;
            if now > next + interval {
                next = now + interval;
            }
        } else {
            ticker.sleep((next - now).min(0.002));
        }
    }
}

/// A raw MIDI input with a read timeout.
pub trait MidiIn: Send {
    /// One byte, `Ok(None)` when nothing arrived within `timeout`, `Err` on end of file or error.
    fn read_byte(&mut self, timeout: Duration) -> std::io::Result<Option<u8>>;
}

/// A device file read with `poll`.
pub struct FileMidiIn(pub File);

impl MidiIn for FileMidiIn {
    fn read_byte(&mut self, timeout: Duration) -> std::io::Result<Option<u8>> {
        use std::os::unix::io::AsRawFd;
        let mut pfd = libc::pollfd { fd: self.0.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd for the duration of the call.
        let r = unsafe { libc::poll(&mut pfd, 1, timeout.as_millis().min(i32::MAX as u128) as i32) };
        if r < 0 {
            return Err(std::io::Error::last_os_error());
        }
        if r == 0 {
            return Ok(None);
        }
        let mut b = [0u8; 1];
        match self.0.read(&mut b)? {
            0 => Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "end of file")),
            _ => Ok(Some(b[0])),
        }
    }
}

/// Run clockin until `stop` or an error after opening (silently). `send` gets each tempo.
pub fn run_clockin(input: &mut dyn MidiIn, stop: &AtomicBool, send: &mut dyn FnMut(f64)) {
    let origin = Instant::now();
    let mut st = ClockIn::new();
    while !stop.load(Ordering::SeqCst) {
        match input.read_byte(Duration::from_millis(50)) {
            Ok(Some(b)) => {
                let now = origin.elapsed().as_micros() as u64;
                if let Some(bpm) = st.on_byte(b, now) {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    send(bpm);
                }
            }
            Ok(None) => {}
            Err(_) => return,
        }
    }
}

/// A running clock worker: its stop flag, its tempo updates (clockout) and a signal it sends
/// when it has finished.
pub struct ClockHandle {
    pub stop: Arc<AtomicBool>,
    pub updates: Option<std::sync::mpsc::Sender<f64>>,
    pub done: Receiver<()>,
}

impl ClockHandle {
    /// Stop the worker; `wait` waits up to 200 ms for it to finish (clockout writes its 0xFC
    /// first), never longer, so a worker stuck opening its device cannot block the App.
    pub fn stop(self, wait: bool) {
        self.stop.store(true, Ordering::SeqCst);
        if wait {
            let _ = self.done.recv_timeout(Duration::from_millis(200));
        }
    }

    /// Stop the worker and wait up to `timeout` for it to finish; `Some(done)` when it is still
    /// running (its receiver, to wait on elsewhere before reusing its device, `services.md` 4.1).
    pub fn stop_and_wait(self, timeout: Duration) -> Option<Receiver<()>> {
        self.stop.store(true, Ordering::SeqCst);
        match self.done.recv_timeout(timeout) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Some(self.done),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn services_t43_clockin_follows_tempo() {
        let mut c = ClockIn::new();
        let mut t = 1_000u64;
        assert_eq!(c.on_byte(CLOCK, t), None);
        let intervals: Vec<u64> = [20833u64; 3].into_iter().chain([10416u64; 10]).collect();
        let mut sent: Vec<(usize, f64)> = Vec::new();
        for (i, iv) in intervals.iter().enumerate() {
            t += iv;
            assert_eq!(c.on_byte(0xFA, t), None);
            if let Some(b) = c.on_byte(CLOCK, t) {
                sent.push((i + 1, b));
            }
        }
        let expect = [(2, 120.0019), (4, 137.146), (5, 150.0042), (6, 160.0051), (7, 168.0059), (8, 174.5521), (9, 192.0086), (10, 213.3447), (11, 240.0154)];
        assert_eq!(sent.len(), expect.len(), "{:?}", sent);
        for ((i, b), (ei, eb)) in sent.iter().zip(expect) {
            assert_eq!(*i, ei);
            assert!((b - eb).abs() < 5e-4, "{} {}", b, eb);
        }
    }

    #[test]
    fn services_t44_clockin_clamps() {
        let mut c = ClockIn::new();
        let mut out = Vec::new();
        for k in 0..10u64 {
            if let Some(b) = c.on_byte(CLOCK, k * 5000) {
                out.push(b);
            }
        }
        assert_eq!(out, vec![400.0]);
    }

    use std::cell::Cell;
    use std::rc::Rc;

    struct SimTicker {
        t: Rc<Cell<f64>>,
    }

    impl Ticker for SimTicker {
        fn now(&mut self) -> f64 {
            self.t.get()
        }
        fn sleep(&mut self, secs: f64) {
            self.t.set(self.t.get() + secs);
        }
    }

    /// Bytes with their simulated times.
    struct Recorder {
        t: Rc<Cell<f64>>,
        bytes: Vec<(f64, u8)>,
        stop_after: usize,
        stop: Arc<AtomicBool>,
        on_clock: Option<(usize, f64, std::sync::mpsc::Sender<f64>)>,
    }

    impl Write for Recorder {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let t = self.t.get();
            for &b in buf {
                self.bytes.push((t, b));
            }
            let clocks = self.bytes.iter().filter(|(_, b)| *b == CLOCK).count();
            if let Some((at, bpm, tx)) = &self.on_clock {
                if clocks == *at {
                    let _ = tx.send(*bpm);
                }
            }
            if clocks >= self.stop_after {
                self.stop.store(true, Ordering::SeqCst);
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn periods(bytes: &[(f64, u8)], from: usize, to: usize) -> f64 {
        let clocks: Vec<f64> = bytes.iter().filter(|(_, b)| *b == CLOCK).map(|(t, _)| *t).collect();
        (clocks[to] - clocks[from]) / (to - from) as f64
    }

    #[test]
    fn services_t45_clockout_rate_and_updates() {
        let clock = Rc::new(Cell::new(0.0));
        let mut ticker = SimTicker { t: clock.clone() };
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let mut rec = Recorder { t: clock.clone(), bytes: Vec::new(), stop_after: 600, stop: stop.clone(), on_clock: Some((200, 90.0, tx.clone())) };
        tx.send(120.05).unwrap();
        run_clockout(&mut rec, 120.0, &rx, &stop, &mut ticker);
        assert_eq!(rec.bytes[0].1, START);
        assert_eq!(rec.bytes.last().unwrap().1, STOP);
        let p1 = periods(&rec.bytes, 10, 190);
        assert!((p1 - 0.0208333).abs() < 2e-6, "{}", p1);
        let p2 = periods(&rec.bytes, 220, 590);
        assert!((p2 - 0.0277778).abs() < 2e-6, "{}", p2);
        // after bpm 90.05 nothing changes
        let clock = Rc::new(Cell::new(0.0));
        let mut ticker = SimTicker { t: clock.clone() };
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let mut rec = Recorder { t: clock.clone(), bytes: Vec::new(), stop_after: 300, stop: stop.clone(), on_clock: Some((100, 90.05, tx.clone())) };
        run_clockout(&mut rec, 90.0, &rx, &stop, &mut ticker);
        let p = periods(&rec.bytes, 150, 290);
        assert!((p - 0.0277778).abs() < 2e-6, "{}", p);
    }

    struct Bytes(Vec<u8>);
    impl MidiIn for Bytes {
        fn read_byte(&mut self, _t: Duration) -> std::io::Result<Option<u8>> {
            if self.0.is_empty() {
                Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "eof"))
            } else {
                Ok(Some(self.0.remove(0)))
            }
        }
    }

    #[test]
    fn clockin_stops_at_end_of_file() {
        let stop = AtomicBool::new(false);
        let mut n = 0;
        run_clockin(&mut Bytes(vec![0xF8, 0xFA, 0x90]), &stop, &mut |_| n += 1);
        assert_eq!(n, 0);
    }
}
