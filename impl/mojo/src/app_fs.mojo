# The few file-system calls the App needs beyond fileio.mojo: listing a directory (tab completion
# of session paths, commands.md 12.5; `nam ls`, nam.md 1.3), creating the NAM cache directory,
# telling files from directories, and the write-then-rename of the NAM cache (nam.md 2.3). All go
# through the C library so that failures carry the OS error text (commands.md 1.1).

from std.ffi import external_call, c_int
from std.sys import CompilationTarget
from std.sys._libc_errno import get_errno, set_errno, ErrNo
from std.os import mkdir as os_mkdir, listdir
from std.os.path import isdir
from num import cbuf, nbytes, byte_at, substr
from fileio import os_error_text, write_file_bytes

comptime DT_DIR: UInt8 = 4


struct DirEntry(Copyable, Movable):
    var name: String
    var is_dir: Bool

    def __init__(out self, name: String, is_dir: Bool):
        self.name = name
        self.is_dir = is_dir


def _dirent_offsets() -> Int:
    """The offset of d_type in struct dirent (d_name follows it)."""
    comptime if CompilationTarget.is_macos():
        return 20
    else:
        return 18


def list_dir(path: String) raises -> List[DirEntry]:
    """The entries of a directory except `.` and `..`. The directory is opened once through the C
    library's errno so a failure carries the OS error text (commands.md 1.1); listing goes through
    std.os.listdir, since declaring opendir/readdir/closedir here clashes with the standard
    library's own declarations."""
    var names: List[String]
    set_errno(ErrNo(0))
    try:
        names = listdir(path)
    except e:
        var t = os_error_text()
        raise Error(t if t.byte_length() > 0 else String(e))
    var out = List[DirEntry]()
    for name in names:
        var s = String(name)
        if s == "." or s == "..":
            continue
        out.append(DirEntry(s, isdir(path + "/" + s)))
    return out^


def is_directory(path: String) -> Bool:
    return isdir(path)


def is_regular_file(path: String) -> Bool:
    """A readable file that is not a directory. SPEC GAP: without a portable stat layout, other
    readable non-directories (devices, fifos) count as files too."""
    if nbytes(path) == 0 or is_directory(path):
        return False
    var p = cbuf(path)
    var m = cbuf("rb")
    var fh = external_call["fopen", Int](p.unsafe_ptr(), m.unsafe_ptr())
    if fh == 0:
        return False
    _ = external_call["fclose", c_int](fh)
    return True


def make_dirs(path: String) raises:
    """mkdir -p (an existing directory is fine)."""
    if nbytes(path) == 0 or is_directory(path):
        return
    var b = path.as_bytes()
    var i = 1
    while i <= len(b):
        if i == len(b) or b[i] == 47:
            var part = substr(path, 0, i)
            if not is_directory(part):
                try:
                    os_mkdir(part, 0o755)
                except e:
                    if not is_directory(part):
                        raise e^
        i += 1


def rename_file(src: String, dst: String) raises:
    var a = cbuf(src)
    var b = cbuf(dst)
    set_errno(ErrNo(0))
    if external_call["rename", c_int](a.unsafe_ptr(), b.unsafe_ptr()) != 0:
        raise Error(os_error_text())


def remove_file(path: String):
    var p = cbuf(path)
    _ = external_call["remove", c_int](p.unsafe_ptr())


def base_name(path: String) -> String:
    """The final path component."""
    var b = path.as_bytes()
    var n = len(b)
    while n > 1 and b[n - 1] == 47:
        n -= 1
    var i = n - 1
    while i >= 0 and b[i] != 47:
        i -= 1
    return substr(path, i + 1, n)
