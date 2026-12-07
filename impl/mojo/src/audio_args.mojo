# The device arguments of the command line (terminal.md 1 step 1): every `--bufsize=<frames>` is
# taken out first, wherever it appears; the last value that parses wins (default 64); one that
# does not is reported as `Failed to parse: <reason>` and otherwise ignored.

from num import trim, nbytes, byte_at, substr

comptime DEFAULT_BUFSIZE = 64


def bufsize_reason(v: String) -> String:
    """Empty if the value parses as u32 (surrounding whitespace trimmed, a leading `+`
    accepted), else the reason."""
    var t = trim(v)
    var n = nbytes(t)
    var a = 0
    if n > 0 and byte_at(t, 0) == 43:
        a = 1
    if n - a == 0:
        return "cannot parse integer from empty string"
    for i in range(a, n):
        var c = byte_at(t, i)
        if c < 48 or c > 57:
            return "invalid digit found in string"
    var val: UInt64 = 0
    for i in range(a, n):
        val = val * 10 + UInt64(byte_at(t, i) - 48)
        if val > 4294967295:
            return "number too large to fit in target type"
    return ""


def bufsize_value(v: String) -> Int:
    """The value of a `--bufsize=` argument that bufsize_reason accepted."""
    var t = trim(v)
    var a = 1 if nbytes(t) > 0 and byte_at(t, 0) == 43 else 0
    var val = 0
    for i in range(a, nbytes(t)):
        val = val * 10 + Int(byte_at(t, i) - 48)
    return val


@fieldwise_init
struct DeviceArgs(Copyable, Movable):
    var args: List[String]       # the arguments with every --bufsize= taken out (args[0] kept)
    var bufsize: Int
    var errors: List[String]     # the stderr lines, in order


def take_device_args(raw: List[String]) -> DeviceArgs:
    var d = DeviceArgs(List[String](), DEFAULT_BUFSIZE, List[String]())
    for i in range(len(raw)):
        var a = raw[i]
        if i > 0 and a.startswith("--bufsize="):
            var v = substr(a, 10, nbytes(a))
            var why = bufsize_reason(v)
            if nbytes(why) > 0:
                d.errors.append("Failed to parse: " + why)
            else:
                d.bufsize = bufsize_value(v)
            continue
        d.args.append(a)
    return d^
