//! Key decoding (`terminal.md` 4.1): terminal input bytes to keys, one key at a time.

/// A decoded key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Esc,
    CtrlC,
    CtrlQ,
    /// `ESC [ Z`: decoded, unbound.
    ShiftTab,
    /// Anything else (function keys, unknown sequences, other control bytes): ignored.
    Unbound,
}

/// Decode the first key of `buf`. Returns the key and the bytes it took, or `None` when `buf`
/// holds only the start of a sequence and more bytes may follow (`final_input` false). With
/// `final_input` true no more bytes are available: an incomplete sequence is decoded as far as
/// it goes (a lone `ESC` is Esc).
pub fn decode(buf: &[u8], final_input: bool) -> Option<(Key, usize)> {
    let b0 = *buf.first()?;
    match b0 {
        0x1b => decode_escape(buf, final_input),
        0x0d => Some((Key::Enter, 1)),
        0x09 => Some((Key::Tab, 1)),
        0x7f | 0x08 => Some((Key::Backspace, 1)),
        0x03 => Some((Key::CtrlC, 1)),
        0x11 => Some((Key::CtrlQ, 1)),
        0x00..=0x1f => Some((Key::Unbound, 1)),
        _ => decode_utf8(buf, final_input),
    }
}

fn decode_utf8(buf: &[u8], final_input: bool) -> Option<(Key, usize)> {
    let b0 = buf[0];
    let len = match b0 {
        0x00..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return Some((Key::Unbound, 1)),
    };
    if buf.len() < len {
        // A continuation byte that is not one ends the sequence early: invalid.
        if buf[1..].iter().any(|b| b & 0xc0 != 0x80) {
            return Some((Key::Unbound, 1));
        }
        return if final_input { Some((Key::Unbound, buf.len())) } else { None };
    }
    match std::str::from_utf8(&buf[..len]) {
        Ok(s) => {
            let c = s.chars().next().unwrap_or(' ');
            if (c as u32) < 0x20 || c == '\u{7f}' {
                Some((Key::Unbound, len))
            } else {
                Some((Key::Char(c), len))
            }
        }
        Err(_) => Some((Key::Unbound, 1)),
    }
}

fn decode_escape(buf: &[u8], final_input: bool) -> Option<(Key, usize)> {
    if buf.len() == 1 {
        return if final_input { Some((Key::Esc, 1)) } else { None };
    }
    match buf[1] {
        0x1b => Some((Key::Esc, 2)),
        b'[' => decode_csi(buf, final_input),
        b'O' => {
            if buf.len() < 3 {
                return if final_input { Some((Key::Char('O'), 2)) } else { None };
            }
            let k = match buf[2] {
                b'A' => Key::Up,
                b'B' => Key::Down,
                b'C' => Key::Right,
                b'D' => Key::Left,
                b'H' => Key::Home,
                b'F' => Key::End,
                _ => Key::Unbound,
            };
            Some((k, 3))
        }
        _ => {
            // ESC followed by a character: that character (Alt is ignored).
            let (k, n) = decode(&buf[1..], final_input)?;
            Some((k, n + 1))
        }
    }
}

/// `ESC [ params intermediates final`.
fn decode_csi(buf: &[u8], final_input: bool) -> Option<(Key, usize)> {
    let mut i = 2;
    while i < buf.len() && (0x30..=0x3f).contains(&buf[i]) {
        i += 1;
    }
    let params_end = i;
    while i < buf.len() && (0x20..=0x2f).contains(&buf[i]) {
        i += 1;
    }
    if i >= buf.len() {
        return if final_input { Some((Key::Unbound, buf.len())) } else { None };
    }
    let fin = buf[i];
    if !(0x40..=0x7e).contains(&fin) {
        // Not a well-formed sequence: consume what was read of it.
        return Some((Key::Unbound, i));
    }
    let params = &buf[2..params_end];
    let first: Option<u32> = {
        let p = params.split(|&b| b == b';').next().unwrap_or(&[]);
        std::str::from_utf8(p).ok().and_then(|s| s.parse().ok())
    };
    let k = match fin {
        b'A' => Key::Up,
        b'B' => Key::Down,
        b'C' => Key::Right,
        b'D' => Key::Left,
        b'H' => Key::Home,
        b'F' => Key::End,
        b'Z' => Key::ShiftTab,
        b'~' => match first {
            Some(1) | Some(7) => Key::Home,
            Some(4) | Some(8) => Key::End,
            Some(3) => Key::Delete,
            Some(5) => Key::PageUp,
            Some(6) => Key::PageDown,
            _ => Key::Unbound,
        },
        _ => Key::Unbound,
    };
    Some((k, i + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(b: &[u8]) -> (Key, usize) {
        decode(b, true).unwrap()
    }

    #[test]
    fn terminal_4_1_decoding() {
        assert_eq!(k(b"\x1b"), (Key::Esc, 1));
        assert_eq!(decode(b"\x1b", false), None);
        assert_eq!(k(b"\x1b\x1b"), (Key::Esc, 2));
        assert_eq!(k(b"\x1b[A"), (Key::Up, 3));
        assert_eq!(k(b"\x1bOA"), (Key::Up, 3));
        assert_eq!(k(b"\x1b[1;5A"), (Key::Up, 6));
        assert_eq!(k(b"\x1b[B"), (Key::Down, 3));
        assert_eq!(k(b"\x1bOC"), (Key::Right, 3));
        assert_eq!(k(b"\x1b[D"), (Key::Left, 3));
        for s in [&b"\x1b[H"[..], b"\x1bOH", b"\x1b[1~", b"\x1b[7~"] {
            assert_eq!(k(s).0, Key::Home);
        }
        for s in [&b"\x1b[F"[..], b"\x1bOF", b"\x1b[4~", b"\x1b[8~"] {
            assert_eq!(k(s).0, Key::End);
        }
        assert_eq!(k(b"\x1b[3~"), (Key::Delete, 4));
        assert_eq!(k(b"\x1b[3;5~"), (Key::Delete, 6));
        assert_eq!(k(b"\x1b[5~"), (Key::PageUp, 4));
        assert_eq!(k(b"\x1b[6~"), (Key::PageDown, 4));
        assert_eq!(k(b"\x1b[Z"), (Key::ShiftTab, 3));
        assert_eq!(k(b"\x1b[15~x"), (Key::Unbound, 5));
        assert_eq!(k(b"\x1bOPx"), (Key::Unbound, 3));
        assert_eq!(k(b"\x1bx"), (Key::Char('x'), 2));
        assert_eq!(k(b"\r"), (Key::Enter, 1));
        assert_eq!(k(b"\t"), (Key::Tab, 1));
        assert_eq!(k(b"\x7f"), (Key::Backspace, 1));
        assert_eq!(k(b"\x08"), (Key::Backspace, 1));
        assert_eq!(k(b"\x03"), (Key::CtrlC, 1));
        assert_eq!(k(b"\x11"), (Key::CtrlQ, 1));
        assert_eq!(k(b"\x01"), (Key::Unbound, 1));
        assert_eq!(k(b"\n"), (Key::Unbound, 1));
        assert_eq!(k("é".as_bytes()), (Key::Char('é'), 2));
        assert_eq!(k("日x".as_bytes()), (Key::Char('日'), 3));
        assert_eq!(decode(&"日".as_bytes()[..2], false), None);
        assert_eq!(k(&[0xff]), (Key::Unbound, 1));
        assert_eq!(decode(b"\x1b[", false), None);
    }
}
