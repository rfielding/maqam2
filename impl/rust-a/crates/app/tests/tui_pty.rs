//! The TUI under a pseudo-terminal (`terminal.md` 2, test 21): it starts on a null ALSA output
//! (no sound card needed, none used), draws, takes keys, and every way out (`q`, `quit`,
//! Ctrl-C, Ctrl-Q) exits 0 with the alternate screen left, the cursor shown and the original
//! terminal settings restored. Without any output device it exits 1 before touching the terminal.

mod common;
use common::*;

use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Pty {
    master: std::fs::File,
    slave: OwnedFd,
}

fn openpty() -> Pty {
    let mut m: libc::c_int = -1;
    let mut s: libc::c_int = -1;
    let ws = libc::winsize { ws_row: 24, ws_col: 80, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: openpty writes two fds we then own.
    let r = unsafe { libc::openpty(&mut m, &mut s, std::ptr::null_mut(), std::ptr::null(), &ws) };
    assert_eq!(r, 0, "openpty");
    // SAFETY: fresh fds from openpty.
    unsafe { Pty { master: std::fs::File::from_raw_fd(m), slave: OwnedFd::from_raw_fd(s) } }
}

fn termios(fd: &OwnedFd) -> libc::termios {
    // SAFETY: tcgetattr on an fd we own into a struct we own.
    unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        assert_eq!(libc::tcgetattr(fd.as_raw_fd(), &mut t), 0);
        t
    }
}

fn same_termios(a: &libc::termios, b: &libc::termios) -> bool {
    a.c_iflag == b.c_iflag && a.c_oflag == b.c_oflag && a.c_cflag == b.c_cflag && a.c_lflag == b.c_lflag && a.c_cc == b.c_cc
}

/// A running TUI: the child on the pty's slave, its output collected from the master.
struct Tui {
    child: Child,
    pty: Pty,
    out: Arc<Mutex<Vec<u8>>>,
    stop: Arc<AtomicBool>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Tui {
    fn start(s: &Sandbox, alsa: &str, log: bool) -> Tui {
        let pty = openpty();
        let mut cmd = s.cmd();
        cmd.env("ALSA_CONFIG_PATH", s.file(alsa)).env("TERM", "xterm-256color");
        if log {
            cmd.env("MAQAM_EVENT_LOG", s.file("events.log"));
        }
        let fd = || Stdio::from(pty.slave.try_clone().unwrap());
        cmd.stdin(fd()).stdout(fd()).stderr(fd());
        // The pty is the child's terminal on fds 0-2 but not its controlling terminal (no
        // setsid): its exit then does not hang the pty up, so the test can still read the
        // terminal settings the child left behind.
        // SAFETY: setpgid in the child before exec (async-signal-safe) keeps it out of the
        // test runner's process group.
        unsafe {
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                Ok(())
            });
        }
        let child = cmd.spawn().expect("spawn maqam-live");
        let out = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let mut master = pty.master.try_clone().unwrap();
        let (o2, s2) = (out.clone(), stop.clone());
        let reader = std::thread::spawn(move || {
            use std::io::Read;
            let mut buf = [0u8; 8192];
            while !s2.load(Ordering::SeqCst) {
                let mut p = libc::pollfd { fd: master.as_raw_fd(), events: libc::POLLIN, revents: 0 };
                // SAFETY: one pollfd we own.
                let r = unsafe { libc::poll(&mut p, 1, 50) };
                if r > 0 {
                    match master.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => o2.lock().unwrap().extend_from_slice(&buf[..n]),
                    }
                }
            }
        });
        Tui { child, pty, out, stop, reader: Some(reader) }
    }

    fn output(&self) -> String {
        String::from_utf8_lossy(&self.out.lock().unwrap()).into_owned()
    }

    fn wait_for(&self, needle: &str, secs: u64) -> bool {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(secs) {
            if self.output().contains(needle) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    fn send(&mut self, bytes: &[u8]) {
        self.pty.master.write_all(bytes).unwrap();
        self.pty.master.flush().unwrap();
        std::thread::sleep(Duration::from_millis(150));
    }

    /// Wait for the exit status (killing the child after the timeout); also the terminal
    /// settings the child left (read while the pty is still open).
    fn finish(mut self, secs: u64) -> (Option<i32>, String, libc::termios) {
        let t0 = Instant::now();
        let status = loop {
            if let Some(st) = self.child.try_wait().unwrap() {
                break st.code();
            }
            if t0.elapsed() > Duration::from_secs(secs) {
                let _ = self.child.kill();
                let _ = self.child.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        std::thread::sleep(Duration::from_millis(100));
        self.stop.store(true, Ordering::SeqCst);
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
        let t = termios(&self.pty.slave);
        (status, self.output(), t)
    }
}

#[test]
fn tui_smoke_and_terminal_t21_quit_keys() {
    for (name, keys) in [
        ("q", &b"q\r"[..]),
        ("quit", b"quit\r"),
        ("ctrl-c", b"\x03"),
        ("ctrl-q", b"\x11"),
    ] {
        let s = Sandbox::new(&format!("tui-{}", name));
        let before = {
            let p = openpty();
            termios(&p.slave)
        };
        let mut tui = Tui::start(&s, "alsa-null.conf", true);
        let before_child = termios(&tui.pty.slave);
        assert!(same_termios(&before, &before_child));
        assert!(tui.wait_for(" cmd ", 10), "the TUI did not draw: {:?}", tui.output());
        assert!(tui.output().contains("\x1b[?1049h"), "alternate screen entered");
        tui.send(b"d rast 4\r");
        assert!(tui.wait_for("d rast 4", 5), "the phrase row is drawn");
        tui.send(b"\x1b[A");
        tui.send(b"\x1b");
        tui.send(keys);
        let (status, out, after) = tui.finish(10);
        assert_eq!(status, Some(0), "{}: exit status; output {:?}", name, out);
        let leave = out.rfind("\x1b[?1049l").expect("alternate screen left");
        let shown = out.rfind("\x1b[?25h").expect("cursor shown");
        assert!(shown < leave, "cursor shown before leaving the alternate screen");
        assert!(out[..leave].rfind("\x1b[0m").is_some());
        assert!(same_termios(&before_child, &after), "{}: terminal settings restored", name);
        // The interactions were logged: the phrase, then the Quit.
        let l = s.log();
        check_format(&l);
        assert_eq!(l[0].field("line"), Some("d rast 4"));
        let quits: Vec<&Line> = l.iter().filter(|x| x.label() == "Quit").collect();
        assert_eq!(quits.len(), 1, "{}", name);
        assert_eq!(l.last().unwrap().label(), "Stop");
        // Nothing but the buffer-size line reaches the terminal outside the screen's own output.
        let pre = &out[..out.find("\x1b[?1049h").unwrap()];
        let pre: Vec<&str> = pre.lines().map(|l| l.trim_end()).filter(|l| !l.starts_with("ALSA lib ") && !l.is_empty()).collect();
        assert_eq!(pre, vec!["Requested buffer size: Fixed(64)"], "{}", name);
    }
}

#[test]
fn tui_overlay_ctrl_c_closes_without_quitting() {
    let s = Sandbox::new("tui-overlay");
    let mut tui = Tui::start(&s, "alsa-null.conf", false);
    assert!(tui.wait_for(" cmd ", 10));
    tui.send(b"?\r");
    assert!(tui.wait_for("maqam-live — README", 5));
    tui.send(b"\x03");
    tui.send(b"bpm 90\r");
    assert!(tui.wait_for("BPM line → 90.00", 5), "still running after Ctrl-C closed the overlay");
    tui.send(b"\x11");
    let (status, _, _) = tui.finish(10);
    assert_eq!(status, Some(0));
}

#[test]
fn tui_without_output_device_exits_1_before_the_terminal() {
    let s = Sandbox::new("tui-nodev");
    let tui = Tui::start(&s, "alsa-none.conf", false);
    let before = termios(&tui.pty.slave);
    let (status, out, after) = tui.finish(10);
    assert_eq!(status, Some(1));
    assert!(out.lines().any(|l| l.trim_end() == "Error: no audio output device"), "{:?}", out);
    assert!(!out.contains("\x1b[?1049h"), "the terminal was not touched");
    assert!(same_termios(&before, &after));
}

#[test]
fn tui_without_a_terminal_exits_1_with_the_os_text() {
    let s = Sandbox::new("tui-notty");
    let out = s
        .cmd()
        .env("ALSA_CONFIG_PATH", s.file("alsa-null.conf"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.lines().any(|l| l == "Error: Inappropriate ioctl for device"), "{}", err);
    assert!(out.stdout.is_empty(), "nothing was drawn");
}

/// `terminal.md` 1.5 / 2.4: a TUI ended from outside by SIGTERM, SIGHUP, SIGINT or SIGQUIT
/// restores the terminal and exits with 128 + the signal number; no Quit interaction is logged
/// (`eventlog.md` 4).
#[test]
fn tui_ended_by_a_signal_exits_128_plus_its_number() {
    for (name, sig) in [("term", libc::SIGTERM), ("hup", libc::SIGHUP), ("int", libc::SIGINT), ("quit", libc::SIGQUIT)] {
        let s = Sandbox::new(&format!("tui-sig-{}", name));
        let mut tui = Tui::start(&s, "alsa-null.conf", true);
        let before = termios(&tui.pty.slave);
        assert!(tui.wait_for(" cmd ", 10), "the TUI did not draw: {:?}", tui.output());
        tui.send(b"d rast 4\r");
        assert!(tui.wait_for("d rast 4", 5));
        // SAFETY: a signal to the child we spawned.
        unsafe { libc::kill(tui.child.id() as libc::pid_t, sig) };
        let (status, out, after) = tui.finish(10);
        assert_eq!(status, Some(128 + sig), "{}: {:?}", name, out);
        let leave = out.rfind("\x1b[?1049l").expect("alternate screen left");
        assert!(out.rfind("\x1b[?25h").unwrap() < leave);
        assert!(same_termios(&before, &after), "{}: terminal settings restored", name);
        let l = s.log();
        check_format(&l);
        assert!(!l.iter().any(|x| x.label() == "Quit" || x.label() == "Stop"), "{}: no Quit is logged", name);
    }
}
