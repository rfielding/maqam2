//! Cell widths, padding and word wrapping for the terminal (`terminal.md` 0, 3.6).
//!
//! Text from the performer, a file or a remote service is laid out by Unicode East-Asian width
//! (a wide character takes two cells, a combining mark none); a control character is drawn as one
//! space. The glyphs the UI places itself are one cell wide (`terminal.md` 0, Cell width).

use unicode_width::UnicodeWidthChar;

/// The glyphs `terminal.md` 0 declares one cell wide, whatever their Unicode width says.
const ONE_CELL: &[char] = &[
    '▶', '▸', '▷', '◇', '·', '•', '●', '┌', '└', '│', '─', '┐', '┘', '⏸', '✗', '∞', '→', '↓', '◉', '—',
];

/// Whether `c` is drawn as a space: the control characters of `terminal.md` 0 (U+0000..U+001F,
/// U+007F, and the C1 controls U+0080..U+009F).
pub fn is_control(c: char) -> bool {
    let u = c as u32;
    u < 0x20 || (0x7f..=0x9f).contains(&u)
}

/// The cells `c` takes (0, 1 or 2).
pub fn char_width(c: char) -> usize {
    if is_control(c) || ONE_CELL.contains(&c) {
        return 1;
    }
    c.width().unwrap_or(1)
}

/// The character drawn for `c` (a control character becomes a space).
pub fn display_char(c: char) -> char {
    if is_control(c) {
        ' '
    } else {
        c
    }
}

/// The cells of a string.
pub fn str_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

/// `{s:<n}` in cells: pad with spaces to `n` cells; longer text is never cut.
pub fn pad_right(s: &str, n: usize) -> String {
    let w = str_width(s);
    let mut out = s.to_string();
    for _ in w..n {
        out.push(' ');
    }
    out
}

/// The longest prefix of `s` that fits in `n` cells.
pub fn take_cells(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = char_width(c);
        if w + cw > n {
            break;
        }
        w += cw;
        out.push(c);
    }
    out
}

/// Word-wrap a message to `width` cells (`terminal.md` 3.6): each `\n` starts a new line; a
/// line wider than the width is broken greedily at whitespace; a word longer than the width is
/// broken at the width; whitespace at a break is dropped from the start of the continuation
/// line, while leading whitespace at the start of a source line is kept.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for src in text.split('\n') {
        if width == 0 {
            lines.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut cw = 0usize;
        for (ws, tok) in runs(src) {
            let tw = str_width(&tok);
            if ws {
                if cw + tw <= width {
                    cur.push_str(&tok);
                    cw += tw;
                } else if cw == 0 {
                    // Leading whitespace wider than the line: keep what fits, drop the rest.
                    cur = take_cells(&tok, width);
                    lines.push(std::mem::take(&mut cur));
                } else {
                    // A break at whitespace: the whitespace is dropped.
                    lines.push(std::mem::take(&mut cur));
                    cw = 0;
                }
            } else if cw + tw <= width {
                cur.push_str(&tok);
                cw += tw;
            } else if cw > 0 && tw <= width {
                lines.push(std::mem::take(&mut cur));
                cur.push_str(&tok);
                cw = tw;
            } else {
                // terminal.md 3.6: a word longer than the interior starts a line of its own (after
                // a break at the preceding whitespace) and is cut into pieces of the interior width.
                if cw > 0 {
                    lines.push(std::mem::take(&mut cur));
                    cw = 0;
                }
                for c in tok.chars() {
                    let chw = char_width(c);
                    if cw > 0 && cw + chw > width {
                        lines.push(std::mem::take(&mut cur));
                        cw = 0;
                    }
                    cur.push(c);
                    cw += chw;
                }
            }
        }
        lines.push(cur);
    }
    lines
}

/// Split into maximal runs of whitespace and of non-whitespace: `(is_whitespace, text)`.
fn runs(s: &str) -> Vec<(bool, String)> {
    let mut out: Vec<(bool, String)> = Vec::new();
    for c in s.chars() {
        let ws = c.is_whitespace();
        match out.last_mut() {
            Some((w, t)) if *w == ws => t.push(c),
            _ => out.push((ws, c.to_string())),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths() {
        assert_eq!(str_width("abc"), 3);
        assert_eq!(str_width("日本"), 4);
        assert_eq!(str_width("e\u{301}"), 1);
        assert_eq!(str_width("\t"), 1);
        assert_eq!(str_width("▶ ✗ ⏸ ◉"), 7);
        assert_eq!(pad_right("ab", 4), "ab  ");
        assert_eq!(pad_right("abcdef", 4), "abcdef");
        assert_eq!(take_cells("a日b", 2), "a");
    }

    #[test]
    fn wrapping() {
        assert_eq!(wrap("aaaa bbbb cccc", 9), vec!["aaaa bbbb", "cccc"]);
        assert_eq!(wrap("aaaa bbbbbb cc", 9), vec!["aaaa ", "bbbbbb cc"]);
        assert_eq!(wrap("  lead\nnext", 10), vec!["  lead", "next"]);
        assert_eq!(wrap("abcdefghijkl", 5), vec!["abcde", "fghij", "kl"]);
        assert_eq!(wrap("ab abcdefghijkl", 5), vec!["ab ", "abcde", "fghij", "kl"]);
        assert_eq!(wrap("", 5), vec![""]);
        assert_eq!(wrap("a\n\nb", 5), vec!["a", "", "b"]);
        // terminal.md 3.6 example (the line before the long word keeps its invisible trailing space)
        assert_eq!(wrap("ab cdefghij k", 4), vec!["ab ", "cdef", "ghij", "k"]);
        // a wide character that does not fit goes to the next piece
        assert_eq!(wrap("abc日本", 4), vec!["abc", "日本"]);
        // C1 controls are drawn as one space (terminal.md 0)
        assert_eq!(display_char('\u{9b}'), ' ');
        assert_eq!(char_width('\u{85}'), 1);
    }
}
