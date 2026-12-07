# Files through the C library, so failures carry the OS error text (commands.md 1.1: C's
# strerror text, nothing added).

from std.ffi import external_call, c_int
from std.sys._libc_errno import get_errno, set_errno, ErrNo
from num import cbuf


def os_error_text() -> String:
    """strerror of the current errno."""
    return String(get_errno())


def read_file_bytes(path: String) raises -> List[UInt8]:
    """The whole file; raises with the OS error text."""
    var p = cbuf(path)
    var m = cbuf("rb")
    set_errno(ErrNo(0))
    var fh = external_call["fopen", Int](p.unsafe_ptr(), m.unsafe_ptr())
    if fh == 0:
        raise Error(os_error_text())
    var out = List[UInt8]()
    var buf = List[UInt8](length=65536, fill=0)
    while True:
        set_errno(ErrNo(0))
        var n = external_call["fread", Int](buf.unsafe_ptr(), Int(1), Int(65536), fh)
        for i in range(n):
            out.append(buf[i])
        if n < 65536:
            var err = external_call["ferror", c_int](fh)
            if err != 0:
                var t = os_error_text()
                _ = external_call["fclose", c_int](fh)
                raise Error(t)
            break
    _ = external_call["fclose", c_int](fh)
    return out^


def write_file_bytes(path: String, data: List[UInt8]) raises:
    """Create or truncate path and write data; raises with the OS error text."""
    var p = cbuf(path)
    var m = cbuf("wb")
    set_errno(ErrNo(0))
    var fh = external_call["fopen", Int](p.unsafe_ptr(), m.unsafe_ptr())
    if fh == 0:
        raise Error(os_error_text())
    if len(data) > 0:
        var n = external_call["fwrite", Int](data.unsafe_ptr(), Int(1), len(data), fh)
        if n != len(data):
            var t = os_error_text()
            _ = external_call["fclose", c_int](fh)
            raise Error(t)
    if external_call["fclose", c_int](fh) != 0:
        raise Error(os_error_text())


def write_file_text(path: String, text: String) raises:
    var d = List[UInt8]()
    for b in text.as_bytes():
        d.append(b)
    write_file_bytes(path, d)


def append_u16(mut d: List[UInt8], v: Int):
    d.append(UInt8(v & 0xFF))
    d.append(UInt8((v >> 8) & 0xFF))


def append_u32(mut d: List[UInt8], v: UInt32):
    d.append(UInt8(v & 0xFF))
    d.append(UInt8((v >> 8) & 0xFF))
    d.append(UInt8((v >> 16) & 0xFF))
    d.append(UInt8((v >> 24) & 0xFF))


def append_str(mut d: List[UInt8], s: String):
    for b in s.as_bytes():
        d.append(b)


def wav_float_mono(samples: List[Float32], rate: Int) -> List[UInt8]:
    """services.md 2.3 (4): the 58-byte IEEE-float mono header, then little-endian f32."""
    var frames = len(samples)
    var dsize = 4 * frames
    var d = List[UInt8](capacity=58 + dsize)
    append_str(d, "RIFF")
    append_u32(d, UInt32(50 + dsize))
    append_str(d, "WAVE")
    append_str(d, "fmt ")
    append_u32(d, 18)
    append_u16(d, 3)
    append_u16(d, 1)
    append_u32(d, UInt32(rate))
    append_u32(d, UInt32(4 * rate))
    append_u16(d, 4)
    append_u16(d, 32)
    append_u16(d, 0)
    append_str(d, "fact")
    append_u32(d, 4)
    append_u32(d, UInt32(frames))
    append_str(d, "data")
    append_u32(d, UInt32(dsize))
    for i in range(frames):
        append_u32(d, UInt32(samples[i].to_bits()))
    return d^


def eprint(s: String):
    """One line on stderr."""
    var t = cbuf(s + "\n")
    _ = external_call["write", Int](c_int(2), t.unsafe_ptr(), len(t) - 1)


def oprint(s: String):
    """One line on stdout."""
    var t = cbuf(s + "\n")
    _ = external_call["write", Int](c_int(1), t.unsafe_ptr(), len(t) - 1)


def append_file_text(path: String, text: String) raises:
    """Append text with one write (eventlog.md 3: lines are written whole)."""
    var p = cbuf(path)
    var m = cbuf("ab")
    set_errno(ErrNo(0))
    var fh = external_call["fopen", Int](p.unsafe_ptr(), m.unsafe_ptr())
    if fh == 0:
        raise Error(os_error_text())
    var d = cbuf(text)
    var n = external_call["fwrite", Int](d.unsafe_ptr(), Int(1), len(d) - 1, fh)
    if n != len(d) - 1:
        var t = os_error_text()
        _ = external_call["fclose", c_int](fh)
        raise Error(t)
    if external_call["fclose", c_int](fh) != 0:
        raise Error(os_error_text())
