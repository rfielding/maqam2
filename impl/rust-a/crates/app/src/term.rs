//! Terminal modes and output (`terminal.md` 2.4): raw mode as `cfmakeraw` does, the alternate
//! screen, frames written as truecolor SGR sequences (only the rows that changed), the hardware
//! cursor, input with a timeout, and restoration on every way out (quit, error, panic, fatal or
//! terminating signals). While the TUI is active stderr points at `/dev/null`, so nothing (the
//! audio system included) can write over the screen.

use std::io::{self, Write};
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Once;
use std::time::Duration;

use crate::screen::{Frame, Style};

const ENTER_SEQ: &[u8] = b"\x1b[?1049h";
const LEAVE_SEQ: &[u8] = b"\x1b[0m\x1b[?25h\x1b[?1049l";

static ACTIVE: AtomicBool = AtomicBool::new(false);
static SAVED_STDERR: AtomicI32 = AtomicI32::new(-1);
static SIGNALED: AtomicI32 = AtomicI32::new(0);
static mut SAVED_TERMIOS: MaybeUninit<libc::termios> = MaybeUninit::uninit();
static HOOKS: Once = Once::new();

/// Restore the terminal from anywhere (async-signal-safe: `write`, `tcsetattr`, `dup2`).
fn emergency_restore() {
    if ACTIVE.swap(false, Ordering::SeqCst) {
        // SAFETY: plain system calls on fds 0, 1 and 2 with buffers we own; SAVED_TERMIOS was
        // written before ACTIVE became true.
        unsafe {
            libc::write(1, LEAVE_SEQ.as_ptr() as *const libc::c_void, LEAVE_SEQ.len());
            let t = std::ptr::addr_of!(SAVED_TERMIOS) as *const libc::termios;
            libc::tcsetattr(0, libc::TCSANOW, t);
            let fd = SAVED_STDERR.swap(-1, Ordering::SeqCst);
            if fd >= 0 {
                libc::dup2(fd, 2);
                libc::close(fd);
            }
        }
    }
}

extern "C" fn on_terminate(sig: libc::c_int) {
    SIGNALED.store(sig, Ordering::SeqCst);
}

extern "C" fn on_fatal(sig: libc::c_int) {
    emergency_restore();
    // SAFETY: back to the default action, then re-raise so the process dies of the signal.
    unsafe {
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
    }
}

fn install_hooks() {
    HOOKS.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            emergency_restore();
            prev(info);
        }));
        // SAFETY: installing handlers that only touch atomics or call async-signal-safe functions.
        unsafe {
            for (sigs, handler) in [
                (&[libc::SIGTERM, libc::SIGHUP, libc::SIGINT, libc::SIGQUIT][..], on_terminate as extern "C" fn(libc::c_int)),
                (&[libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGFPE, libc::SIGABRT][..], on_fatal),
            ] {
                for &s in sigs {
                    let mut sa: libc::sigaction = std::mem::zeroed();
                    sa.sa_sigaction = handler as usize;
                    sa.sa_flags = libc::SA_ONSTACK;
                    libc::sigemptyset(&mut sa.sa_mask);
                    libc::sigaction(s, &sa, std::ptr::null_mut());
                }
            }
        }
    });
}

/// A terminating signal received while the TUI runs (its number), if any.
pub fn signaled() -> Option<i32> {
    match SIGNALED.load(Ordering::SeqCst) {
        0 => None,
        s => Some(s),
    }
}

/// The terminal size in cells (`W`, `H`).
pub fn size() -> (usize, usize) {
    for fd in [1, 0, 2] {
        // SAFETY: TIOCGWINSZ fills the winsize we own.
        unsafe {
            let mut ws: libc::winsize = std::mem::zeroed();
            if libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) == 0 && (ws.ws_col > 0 || ws.ws_row > 0) {
                return (ws.ws_col as usize, ws.ws_row as usize);
            }
        }
    }
    // terminal.md 2.2: a terminal that reports no size is drawn at 80x24.
    (80, 24)
}

fn sgr(st: &Style) -> String {
    format!(
        "\x1b[0{}{};38;2;{};{};{};48;2;{};{};{}m",
        if st.bold { ";1" } else { "" },
        if st.underline { ";4" } else { "" },
        st.fg.0,
        st.fg.1,
        st.fg.2,
        st.bg.0,
        st.bg.1,
        st.bg.2
    )
}

/// The escape sequences that draw `f` over `prev` (all of it when the size changed or there is
/// no previous frame, which also clears the screen).
pub fn frame_bytes(f: &Frame, prev: Option<&Frame>) -> String {
    let full = prev.map(|p| p.w != f.w || p.h != f.h).unwrap_or(true);
    let mut s = String::with_capacity(f.w * f.h * 4 + 64);
    s.push_str("\x1b[?25l");
    if full {
        s.push_str("\x1b[0m\x1b[2J");
    }
    for y in 0..f.h {
        let row = &f.cells[y * f.w..(y + 1) * f.w];
        if !full {
            if let Some(p) = prev {
                if &p.cells[y * p.w..(y + 1) * p.w] == row {
                    continue;
                }
            }
        }
        s.push_str(&format!("\x1b[{};1H", y + 1));
        let mut cur: Option<Style> = None;
        for c in row {
            if c.text.is_empty() {
                continue;
            }
            if cur != Some(c.style) {
                s.push_str(&sgr(&c.style));
                cur = Some(c.style);
            }
            s.push_str(&c.text);
        }
    }
    s.push_str("\x1b[0m");
    if let Some((x, y)) = f.cursor {
        s.push_str(&format!("\x1b[{};{}H\x1b[?25h", y + 1, x + 1));
    }
    s
}

/// The terminal while the TUI runs.
pub struct Terminal {
    prev: Option<Frame>,
}

impl Terminal {
    /// Raw mode, then the alternate screen (`terminal.md` 2.4). On failure nothing stays
    /// changed.
    pub fn enter() -> io::Result<Terminal> {
        install_hooks();
        // SAFETY: termios calls on stdin with structures we own.
        unsafe {
            let mut t = MaybeUninit::<libc::termios>::uninit();
            if libc::tcgetattr(0, t.as_mut_ptr()) != 0 {
                return Err(io::Error::last_os_error());
            }
            let saved = t.assume_init();
            std::ptr::addr_of_mut!(SAVED_TERMIOS).write(MaybeUninit::new(saved));
            let mut raw = saved;
            libc::cfmakeraw(&mut raw);
            if libc::tcsetattr(0, libc::TCSANOW, &raw) != 0 {
                return Err(io::Error::last_os_error());
            }
            ACTIVE.store(true, Ordering::SeqCst);
            let saved_err = libc::dup(2);
            let null = libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY);
            if saved_err >= 0 && null >= 0 {
                libc::dup2(null, 2);
                SAVED_STDERR.store(saved_err, Ordering::SeqCst);
            } else if saved_err >= 0 {
                libc::close(saved_err);
            }
            if null >= 0 {
                libc::close(null);
            }
        }
        let mut term = Terminal { prev: None };
        if let Err(e) = term.write(ENTER_SEQ) {
            term.leave();
            return Err(e);
        }
        Ok(term)
    }

    fn write(&mut self, b: &[u8]) -> io::Result<()> {
        let mut out = io::stdout().lock();
        out.write_all(b)?;
        out.flush()
    }

    /// Draw a frame (only the rows that changed since the last one).
    pub fn present(&mut self, f: &Frame) -> io::Result<()> {
        let s = frame_bytes(f, self.prev.as_ref());
        self.write(s.as_bytes())?;
        self.prev = Some(f.clone());
        Ok(())
    }

    /// Reset attributes, show the cursor, leave the alternate screen, restore the saved
    /// terminal settings and stderr.
    pub fn leave(&mut self) {
        let _ = io::stdout().lock().flush();
        emergency_restore();
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.leave();
    }
}

/// Wait up to `timeout` for input on stdin; `Ok(false)` on timeout.
pub fn wait_input(timeout: Duration) -> io::Result<bool> {
    let mut p = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
    // SAFETY: one pollfd we own.
    let r = unsafe { libc::poll(&mut p, 1, timeout.as_millis().min(i32::MAX as u128) as i32) };
    if r < 0 {
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(e);
    }
    Ok(r > 0)
}

/// Read what stdin has (after [`wait_input`] said it has something). `Ok(0)` is end of input.
pub fn read_input(buf: &mut Vec<u8>) -> io::Result<usize> {
    let mut tmp = [0u8; 4096];
    // SAFETY: reading into a buffer we own.
    let n = unsafe { libc::read(0, tmp.as_mut_ptr() as *mut libc::c_void, tmp.len()) };
    if n < 0 {
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::Interrupted || e.kind() == io::ErrorKind::WouldBlock {
            return Ok(usize::MAX);
        }
        return Err(e);
    }
    buf.extend_from_slice(&tmp[..n as usize]);
    Ok(n as usize)
}
