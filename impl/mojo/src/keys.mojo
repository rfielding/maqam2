# Decoding terminal input bytes into keys (terminal.md 4.1). The UI decodes the first key of the
# queued bytes, handles it, and leaves the rest queued for the next loop iteration (2.2).

comptime KEY_NONE = 0        # unbound: ignored (control bytes, unknown escape sequences, Shift-Tab)
comptime KEY_CHAR = 1
comptime KEY_ENTER = 2
comptime KEY_TAB = 3
comptime KEY_BACKSPACE = 4
comptime KEY_DELETE = 5
comptime KEY_LEFT = 6
comptime KEY_RIGHT = 7
comptime KEY_UP = 8
comptime KEY_DOWN = 9
comptime KEY_HOME = 10
comptime KEY_END = 11
comptime KEY_PAGEUP = 12
comptime KEY_PAGEDOWN = 13
comptime KEY_ESC = 14
comptime KEY_CTRL_C = 15
comptime KEY_CTRL_Q = 16
comptime KEY_SHIFT_TAB = 17


@fieldwise_init
struct Key(Copyable, Movable):
    var kind: Int
    var ch: String     # the character of KEY_CHAR
    var used: Int      # bytes consumed


def _utf8_len(b0: UInt8) -> Int:
    if b0 < 0x80:
        return 1
    if b0 >= 0xC2 and b0 <= 0xDF:
        return 2
    if b0 >= 0xE0 and b0 <= 0xEF:
        return 3
    if b0 >= 0xF0 and b0 <= 0xF4:
        return 4
    return 0


def _char_at(buf: List[UInt8], i: Int, mut n: Int) -> String:
    """The UTF-8 character starting at i (n its length), or "" (n = 1) when the bytes there are
    not a complete valid sequence."""
    var b0 = buf[i]
    var k = _utf8_len(b0)
    n = 1
    if k == 0 or i + k > len(buf):
        return String()
    var cp: UInt32 = 0
    if k == 1:
        cp = UInt32(b0)
    elif k == 2:
        cp = UInt32(b0 & 0x1F)
    elif k == 3:
        cp = UInt32(b0 & 0x0F)
    else:
        cp = UInt32(b0 & 0x07)
    for j in range(1, k):
        var c = buf[i + j]
        if (c & 0xC0) != 0x80:
            return String()
        cp = (cp << 6) | UInt32(c & 0x3F)
    if (k == 3 and (cp < 0x800 or (cp >= 0xD800 and cp <= 0xDFFF))) or (k == 4 and (cp < 0x10000 or cp > 0x10FFFF)):
        return String()
    n = k
    var bytes = List[UInt8]()
    for j in range(k):
        bytes.append(buf[i + j])
    return String(unsafe_from_utf8=bytes)


def _csi_key(final: UInt8, first_param: Int) -> Int:
    if final == 65:
        return KEY_UP
    if final == 66:
        return KEY_DOWN
    if final == 67:
        return KEY_RIGHT
    if final == 68:
        return KEY_LEFT
    if final == 72:
        return KEY_HOME
    if final == 70:
        return KEY_END
    if final == 90:
        return KEY_SHIFT_TAB
    if final == 126:   # ~
        if first_param == 1 or first_param == 7:
            return KEY_HOME
        if first_param == 4 or first_param == 8:
            return KEY_END
        if first_param == 3:
            return KEY_DELETE
        if first_param == 5:
            return KEY_PAGEUP
        if first_param == 6:
            return KEY_PAGEDOWN
    return KEY_NONE


def _plain(buf: List[UInt8], i: Int) -> Key:
    """A key that does not start with ESC."""
    var b = buf[i]
    if b == 0x0D:
        return Key(KEY_ENTER, String(), 1)
    if b == 0x09:
        return Key(KEY_TAB, String(), 1)
    if b == 0x7F or b == 0x08:
        return Key(KEY_BACKSPACE, String(), 1)
    if b == 0x03:
        return Key(KEY_CTRL_C, String(), 1)
    if b == 0x11:
        return Key(KEY_CTRL_Q, String(), 1)
    if b < 0x20:
        return Key(KEY_NONE, String(), 1)
    var n = 1
    var c = _char_at(buf, i, n)
    if c.byte_length() == 0:
        return Key(KEY_NONE, String(), 1)
    return Key(KEY_CHAR, c, n)


def decode_key(buf: List[UInt8], start: Int) -> Key:
    """The first key of buf[start:] (start < len(buf))."""
    var n = len(buf)
    var i = start
    if buf[i] != 0x1B:
        return _plain(buf, i)
    if i + 1 >= n:
        return Key(KEY_ESC, String(), 1)
    var b1 = buf[i + 1]
    if b1 == 0x1B:
        return Key(KEY_ESC, String(), 2)
    if b1 == 91:   # [ : CSI parameters, intermediates, final
        var j = i + 2
        var first = 0
        var in_first = True
        var any_digit = False
        while j < n and buf[j] >= 0x30 and buf[j] <= 0x3F:
            if in_first and buf[j] >= 48 and buf[j] <= 57:
                first = first * 10 + Int(buf[j] - 48)
                any_digit = True
            elif buf[j] == 59:
                in_first = False
            j += 1
        while j < n and buf[j] >= 0x20 and buf[j] <= 0x2F:
            j += 1
        if j >= n:
            return Key(KEY_NONE, String(), n - i)   # an incomplete sequence: consumed whole
        var final = buf[j]
        if final < 0x40 or final > 0x7E:
            return Key(KEY_NONE, String(), j - i)
        _ = any_digit
        return Key(_csi_key(final, first), String(), j - i + 1)
    if b1 == 79 and i + 2 < n:   # O : SS3
        var f = buf[i + 2]
        var k = KEY_NONE
        if f == 65 or f == 66 or f == 67 or f == 68 or f == 72 or f == 70:
            k = _csi_key(f, 0)
        return Key(k, String(), 3)
    # ESC followed by a character: that character (Alt is ignored)
    var rest = _plain(buf, i + 1)
    rest.used += 1
    return rest^
