# The terminal (terminal.md 2.2, 2.4) through the C library on Linux and macOS: raw mode as
# cfmakeraw makes it, the alternate screen, stderr pointed at /dev/null while the TUI runs, the
# window size (TIOCGWINSZ), waiting for input with poll, and writing frames.
#
# Leaving restores everything on every way out: a normal quit or an error calls `leave`; SIGTERM,
# SIGHUP, SIGINT and SIGQUIT, and the fatal signals SIGSEGV, SIGBUS, SIGABRT, SIGFPE and SIGILL
# (a Mojo panic aborts) run a handler that restores the terminal from two file descriptors kept
# at fixed numbers (Mojo has no global variables): SAVE_FD reads back the termios saved at entry,
# ERR_FD is the original stderr. The handler then exits with 128 + the signal number, or re-raises
# a fatal signal with its default action.

from std.ffi import external_call, c_int
from std.sys import CompilationTarget
from fileio import os_error_text
from std.sys._libc_errno import get_errno
from num import cbuf
from screen import Screen

comptime SAVE_FD = 250
comptime ERR_FD = 251
comptime TERMIOS_BYTES = 256

comptime SIGHUP = 1
comptime SIGINT = 2
comptime SIGQUIT = 3
comptime SIGILL = 4
comptime SIGABRT = 6
comptime SIGFPE = 8
comptime SIGSEGV = 11
comptime SIGPIPE = 13
comptime SIGTERM = 15


def sigbus() -> Int:
    comptime if CompilationTarget.is_macos():
        return 10
    else:
        return 7


def _write_lit(fd: Int, s: StaticString):
    _ = external_call["write", Int](c_int(fd), s.unsafe_ptr(), s.byte_length())


def _restore_from_fds():
    """Async-signal-safe restoration: escapes, saved termios, original stderr."""
    _write_lit(1, "\x1b[0m\x1b[?25h\x1b[?1049l")
    var buf = SIMD[DType.uint8, TERMIOS_BYTES](0)
    var bp = UnsafePointer(to=buf).bitcast[UInt8]()
    var n = external_call["read", Int](c_int(SAVE_FD), bp, TERMIOS_BYTES)
    if n > 0:
        _ = external_call["tcsetattr", c_int](c_int(0), c_int(0), bp)
    _ = external_call["dup2", c_int](c_int(ERR_FD), c_int(2))


def _on_signal(sig: c_int) abi("C"):
    _restore_from_fds()
    var s = Int(sig)
    if s == SIGTERM or s == SIGHUP or s == SIGINT or s == SIGQUIT:
        external_call["_exit", NoneType](c_int(128 + s))
    _ = external_call["signal", Int](sig, Int(0))   # SIG_DFL
    _ = external_call["raise", c_int](sig)


def _handler_addr() -> Int:
    """The handler's address, so every `signal` call passes an integer (one C signature)."""
    var f = _on_signal
    return UnsafePointer(to=f).bitcast[Int]()[]


def _handled_signals() -> List[Int]:
    return [SIGTERM, SIGHUP, SIGINT, SIGQUIT, SIGSEGV, sigbus(), SIGABRT, SIGFPE, SIGILL]


def winsize_request() -> UInt64:
    comptime if CompilationTarget.is_macos():
        return 0x40087468
    else:
        return 0x5413


def _ioctl_ptr(fd: Int, req: UInt64, p: Int) -> Int:
    """ioctl(fd, req, p). ioctl is variadic: on Apple Silicon a variadic argument is passed on
    the stack, so the call there puts p in the first stack slot (the ninth argument) as well."""
    comptime if CompilationTarget.is_macos():
        return Int(external_call["ioctl", c_int](c_int(fd), req, p, Int(0), Int(0), Int(0), Int(0), Int(0), p))
    else:
        return Int(external_call["ioctl", c_int](c_int(fd), req, p))


def _fcntl(fd: Int, cmd: Int, arg: Int) -> Int:
    """fcntl(fd, cmd, arg), variadic like ioctl."""
    comptime if CompilationTarget.is_macos():
        return Int(external_call["fcntl", c_int](c_int(fd), c_int(cmd), arg, Int(0), Int(0), Int(0), Int(0), Int(0), arg))
    else:
        return Int(external_call["fcntl", c_int](c_int(fd), c_int(cmd), arg))


def terminal_size(mut w: Int, mut h: Int):
    """2.2: the window size of stdout, stdin or stderr; 80 x 24 when none reports one (or 0 x 0)."""
    var fds: List[Int] = [1, 0, 2]
    for fd in fds:
        var ws = SIMD[DType.uint16, 4](0)
        var rc = _ioctl_ptr(fd, winsize_request(), Int(UnsafePointer(to=ws)))
        if rc == 0 and not (ws[0] == 0 and ws[1] == 0):
            h = Int(ws[0])
            w = Int(ws[1])
            return
    w = 80
    h = 24


def read_interrupted() -> Bool:
    """After a failed read of stdin: true for EINTR or EAGAIN (try again), false for the end of
    terminal input (EIO on a hung-up terminal, or any other error)."""
    var e = Int(get_errno().value)
    comptime if CompilationTarget.is_macos():
        return e == 4 or e == 35
    else:
        return e == 4 or e == 11


def write_all(fd: Int, s: String):
    var b = s.as_bytes()
    var off = 0
    var n = len(b)
    while off < n:
        var r = external_call["write", Int](c_int(fd), b.unsafe_ptr() + off, n - off)
        if r <= 0:
            return
        off += r


struct Terminal(Movable):
    var saved: List[UInt8]
    var entered: Bool
    var fds_ok: Bool
    var err_fd: Int
    var prev: List[String]
    var prev_w: Int
    var prev_h: Int

    def __init__(out self):
        self.saved = List[UInt8](length=TERMIOS_BYTES, fill=0)
        self.entered = False
        self.fds_ok = False
        self.err_fd = -1
        self.prev = List[String]()
        self.prev_w = -1
        self.prev_h = -1

    def enter(mut self) raises:
        """2.4 entering: raw mode, stderr to /dev/null, the alternate screen."""
        if external_call["tcgetattr", c_int](c_int(0), self.saved.unsafe_ptr()) != 0:
            raise Error(os_error_text())
        var raw = self.saved.copy()
        external_call["cfmakeraw", NoneType](raw.unsafe_ptr())
        if external_call["tcsetattr", c_int](c_int(0), c_int(0), raw.unsafe_ptr()) != 0:
            raise Error(os_error_text())
        self.entered = True
        # the restoration state for the signal handler, at fixed descriptors (not when in use)
        var busy = _fcntl(SAVE_FD, 1, 0) >= 0 or _fcntl(ERR_FD, 1, 0) >= 0
        if not busy:
            var p = SIMD[DType.int32, 2](0)
            var pp = UnsafePointer(to=p).bitcast[Int32]()
            if external_call["pipe", c_int](pp) == 0:
                _ = external_call["write", Int](c_int(Int(pp[1])), self.saved.unsafe_ptr(), TERMIOS_BYTES)
                _ = external_call["close", c_int](c_int(Int(pp[1])))
                _ = external_call["dup2", c_int](c_int(Int(pp[0])), c_int(SAVE_FD))
                _ = external_call["close", c_int](c_int(Int(pp[0])))
                _ = external_call["dup2", c_int](c_int(2), c_int(ERR_FD))
                _ = _fcntl(SAVE_FD, 2, 1)   # F_SETFD FD_CLOEXEC
                _ = _fcntl(ERR_FD, 2, 1)
                self.fds_ok = True
                self.err_fd = ERR_FD
                for s in _handled_signals():
                    _ = external_call["signal", Int](c_int(s), _handler_addr())
        else:
            # without the descriptors the handler cannot restore: keep the default actions
            pass
        _ = external_call["signal", Int](c_int(SIGPIPE), Int(1))   # SIG_IGN
        # stderr to the null device until leaving
        var dn = cbuf("/dev/null")
        var mode = cbuf("w")
        var fh = external_call["fopen", Int](dn.unsafe_ptr(), mode.unsafe_ptr())
        if fh != 0:
            if self.err_fd < 0:
                self.err_fd = Int(external_call["dup", c_int](c_int(2)))
            _ = external_call["dup2", c_int](external_call["fileno", c_int](fh), c_int(2))
            _ = external_call["fclose", c_int](fh)
        write_all(1, "\x1b[?1049h")
        self.prev_w = -1

    def leave(mut self):
        """2.4 leaving (idempotent)."""
        if not self.entered:
            return
        self.entered = False
        if self.fds_ok:
            for s in _handled_signals():
                _ = external_call["signal", Int](c_int(s), Int(0))
        write_all(1, "\x1b[0m\x1b[?25h\x1b[?1049l")
        _ = external_call["tcsetattr", c_int](c_int(0), c_int(0), self.saved.unsafe_ptr())
        if self.err_fd >= 0:
            _ = external_call["dup2", c_int](c_int(self.err_fd), c_int(2))
            _ = external_call["close", c_int](c_int(self.err_fd))
        self.err_fd = -1
        if self.fds_ok:
            _ = external_call["close", c_int](c_int(SAVE_FD))
        self.fds_ok = False

    def wait_input(self, timeout_ms: Int) -> Bool:
        """Waits up to timeout_ms for stdin to be readable (or at end of file)."""
        var pfd = SIMD[DType.int16, 4](0)   # struct pollfd { int fd = 0; short events; short revents; }
        pfd[2] = 1                          # POLLIN
        var rc = external_call["poll", c_int](UnsafePointer(to=pfd), UInt64(1), c_int(timeout_ms))
        return rc > 0

    def read_input(self, mut out: List[UInt8]) -> Int:
        """Appends what one read of stdin gives; returns the count (0 at end of file, < 0 error)."""
        var buf = List[UInt8](length=4096, fill=0)
        var n = external_call["read", Int](c_int(0), buf.unsafe_ptr(), 4096)
        for i in range(n):
            out.append(buf[i])
        return n

    def draw(mut self, s: Screen, cursor_on: Bool, cx: Int, cy: Int):
        """Writes the frame: every row on the first frame or after a resize (the screen cleared
        first), otherwise the rows that changed; then the hardware cursor."""
        var out = String("\x1b[?25l")
        var full = s.w != self.prev_w or s.h != self.prev_h
        if full:
            out += "\x1b[0m\x1b[2J"
            self.prev = List[String](length=s.h, fill=String())
            self.prev_w = s.w
            self.prev_h = s.h
        for y in range(s.h):
            var r = s.row_ansi(y)
            if full or r != self.prev[y]:
                out += r
                self.prev[y] = r
        out += "\x1b[0m"
        if cursor_on:
            out += "\x1b[" + String(cy + 1) + ";" + String(cx + 1) + "H\x1b[?25h"
        write_all(1, out)
