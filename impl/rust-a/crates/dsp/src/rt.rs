//! Real-time scheduling and memory locking (`signal-chain.md` 6.4; proof "The audio thread
//! never waits on the kernel"): asked once by the audio thread before its loop, never from
//! inside the callback. Linux: `SCHED_FIFO` priority 10, else RealtimeKit
//! (`MakeThreadRealtimeWithPID`, priority 10, after `RLIMIT_RTTIME` = 200000 us), else none;
//! `mlockall(MCL_CURRENT | MCL_FUTURE)` where the system allows it.

/// What the timed thread got (the bench's `realtime`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Realtime {
    Fifo,
    Rtkit,
    Mach,
    None,
}

impl Realtime {
    pub fn name(self) -> &'static str {
        match self {
            Realtime::Fifo => "fifo",
            Realtime::Rtkit => "rtkit",
            Realtime::Mach => "mach",
            Realtime::None => "none",
        }
    }
}

/// The priority asked for.
pub const RT_PRIORITY: i32 = 10;
/// `RLIMIT_RTTIME` set before asking RealtimeKit, in microseconds.
pub const RTTIME_US: u64 = 200_000;

/// Ask for real-time scheduling for the calling thread.
pub fn request_realtime() -> Realtime {
    #[cfg(target_os = "linux")]
    {
        if fifo() {
            return Realtime::Fifo;
        }
        if rtkit() {
            return Realtime::Rtkit;
        }
    }
    Realtime::None
}

#[cfg(target_os = "linux")]
fn fifo() -> bool {
    let param = libc::sched_param { sched_priority: RT_PRIORITY };
    // SAFETY: plain libc call on the current thread with a valid parameter.
    unsafe { libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &param) == 0 }
}

#[cfg(target_os = "linux")]
fn is_realtime() -> bool {
    // SAFETY: plain libc call on the current thread.
    let p = unsafe { libc::sched_getscheduler(0) };
    p >= 0 && ((p & !libc::SCHED_RESET_ON_FORK) == libc::SCHED_FIFO || (p & !libc::SCHED_RESET_ON_FORK) == libc::SCHED_RR)
}

#[cfg(target_os = "linux")]
fn rtkit() -> bool {
    use std::process::{Command, Stdio};
    let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit/setrlimit with a valid struct we own.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_RTTIME, &mut lim) != 0 {
            return false;
        }
        let want = RTTIME_US as libc::rlim_t;
        let max = if lim.rlim_max == libc::RLIM_INFINITY || lim.rlim_max >= want { want } else { lim.rlim_max };
        let new = libc::rlimit { rlim_cur: max, rlim_max: max };
        if libc::setrlimit(libc::RLIMIT_RTTIME, &new) != 0 {
            return false;
        }
    }
    // SAFETY: gettid has no arguments.
    let tid = unsafe { libc::syscall(libc::SYS_gettid) } as u64;
    let pid = std::process::id() as u64;
    let status = Command::new("busctl")
        .args([
            "call",
            "--system",
            "org.freedesktop.RealtimeKit1",
            "/org/freedesktop/RealtimeKit1",
            "org.freedesktop.RealtimeKit1",
            "MakeThreadRealtimeWithPID",
            "ttu",
            &pid.to_string(),
            &tid.to_string(),
            &RT_PRIORITY.to_string(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    matches!(status, Ok(s) if s.success()) && is_realtime()
}

/// Lock every current and future mapping in RAM; `true` when it worked.
pub fn lock_memory() -> bool {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: plain libc call.
        unsafe { libc::mlockall(libc::MCL_CURRENT | libc::MCL_FUTURE) == 0 }
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Undo [`lock_memory`] (the bench, when it runs inside a longer-lived process such as a test).
pub fn unlock_memory() {
    #[cfg(target_os = "linux")]
    // SAFETY: plain libc call.
    unsafe {
        libc::munlockall();
    }
}

/// Nanoseconds of the monotonic clock.
#[inline]
pub fn now_ns() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: clock_gettime writes into the timespec we own.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    (ts.tv_sec as u64).wrapping_mul(1_000_000_000).wrapping_add(ts.tv_nsec as u64)
}

/// Sleep until the monotonic clock reads at least `t_ns` (absolute; returns at once if past).
pub fn sleep_until(t_ns: u64) {
    let ts = libc::timespec { tv_sec: (t_ns / 1_000_000_000) as libc::time_t, tv_nsec: (t_ns % 1_000_000_000) as libc::c_long };
    loop {
        // SAFETY: clock_nanosleep with an absolute time we own; EINTR retried.
        let r = unsafe { libc::clock_nanosleep(libc::CLOCK_MONOTONIC, libc::TIMER_ABSTIME, &ts, std::ptr::null_mut()) };
        if r != libc::EINTR {
            break;
        }
    }
}
