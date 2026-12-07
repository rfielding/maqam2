# Child processes without a shell (services.md 1.2 step 5, 1.10; nam.md 4.2 step 4): posix_spawnp
# with the parent's environment, PATH lookup, stdin/stdout from the null device and stderr to a
# log file (or the null device), then waitpid. A program that is not found is told apart from
# other start failures by posix_spawnp's error number (ENOENT).

from std.ffi import external_call, c_int, OwnedDLHandle
from std.sys import CompilationTarget
from std.sys._libc_errno import get_errno, set_errno, ErrNo
from num import cbuf

comptime ENOENT = 2


struct SpawnResult(Copyable, Movable):
    var started: Bool
    var not_found: Bool
    var err_text: String      # strerror of the start failure
    var exited_ok: Bool       # exit status 0
    var exit_code: Int

    def __init__(out self):
        self.started = False
        self.not_found = False
        self.err_text = String()
        self.exited_ok = False
        self.exit_code = -1


def _environ() -> Int:
    comptime if CompilationTarget.is_macos():
        var pp = external_call["_NSGetEnviron", Int]()
        return Int(Pointer[Int, MutAnyOrigin](unsafe_from_address=pp)[])
    else:
        var name = cbuf("environ")
        var addr = external_call["dlsym", Int](Int(0), name.unsafe_ptr())
        if addr == 0:
            return 0
        return Int(Pointer[Int, MutAnyOrigin](unsafe_from_address=addr)[])


def _strerror(code: Int) -> String:
    set_errno(ErrNo(code))
    return String(get_errno())


def _o_wronly_creat_trunc() -> c_int:
    comptime if CompilationTarget.is_macos():
        return c_int(0x601)
    else:
        return c_int(0x241)


def open_log(path: String) -> c_int:
    """Create or truncate a log file for a child's stderr; -1 when it cannot be created."""
    var p = cbuf(path)
    return external_call["creat", c_int](p.unsafe_ptr(), c_int(0o644))


def spawn_wait(argv: List[String], stderr_path: String) -> SpawnResult:
    """Run argv[0] (looked up on PATH) with stdin and stdout on the null device and stderr to
    stderr_path (created or truncated; the null device when empty or not creatable); wait."""
    var res = SpawnResult()
    var bufs = List[List[UInt8]]()
    for a in argv:
        bufs.append(cbuf(a))
    var ptrs = List[Int]()
    for i in range(len(bufs)):
        ptrs.append(Int(bufs[i].unsafe_ptr()))
    ptrs.append(0)
    var null_path = cbuf("/dev/null")
    var log_fd = c_int(-1)
    if stderr_path.byte_length() > 0:
        log_fd = open_log(stderr_path)
    var fa = List[UInt8](length=512, fill=0)
    _ = external_call["posix_spawn_file_actions_init", c_int](fa.unsafe_ptr())
    _ = external_call["posix_spawn_file_actions_addopen", c_int](fa.unsafe_ptr(), c_int(0), null_path.unsafe_ptr(), c_int(0), c_int(0))
    _ = external_call["posix_spawn_file_actions_addopen", c_int](fa.unsafe_ptr(), c_int(1), null_path.unsafe_ptr(), c_int(1), c_int(0))
    if log_fd >= 0:
        _ = external_call["posix_spawn_file_actions_adddup2", c_int](fa.unsafe_ptr(), log_fd, c_int(2))
    else:
        _ = external_call["posix_spawn_file_actions_addopen", c_int](fa.unsafe_ptr(), c_int(2), null_path.unsafe_ptr(), c_int(1), c_int(0))
    var pid: Int32 = 0
    var rc = external_call["posix_spawnp", c_int](Pointer(to=pid), bufs[0].unsafe_ptr(), fa.unsafe_ptr(), Int(0), ptrs.unsafe_ptr(), _environ())
    _ = external_call["posix_spawn_file_actions_destroy", c_int](fa.unsafe_ptr())
    if log_fd >= 0:
        _ = external_call["close", c_int](log_fd)
    _ = bufs^
    _ = ptrs^
    _ = null_path^
    if rc != 0:
        res.not_found = Int(rc) == ENOENT
        res.err_text = _strerror(Int(rc))
        return res^
    res.started = True
    var status: c_int = 0
    var tries = 0
    while tries < 1000:
        var w = external_call["waitpid", Int32](pid, Pointer(to=status), c_int(0))
        if w == pid:
            break
        tries += 1   # EINTR: retry
    var st = Int(status)
    if (st & 0x7F) == 0:
        res.exit_code = (st >> 8) & 0xFF
        res.exited_ok = res.exit_code == 0
    return res^


def run_quiet(argv: List[String]) -> Int:
    """0 when the program ran and exited successfully; 1 otherwise."""
    var r = spawn_wait(argv, String())
    return 0 if r.exited_ok else 1
