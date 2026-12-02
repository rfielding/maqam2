//! The OS error text (`commands.md` 1.1 "OS error text"): wherever a message ends with an error
//! the operating system reports (a failed file, directory, device or process call), the text is
//! the platform's description of the error number as C's `strerror` gives it, with nothing added
//! (ENOENT gives `No such file or directory`; no error number, no ` (os error 2)`). Every crate of
//! rust-a builds such texts with these two functions and nothing else.

use std::ffi::CStr;
use std::io;

/// `strerror(errno)`: the C library's description of an error number.
pub fn errno_text(errno: i32) -> String {
    let mut buf = [0 as libc::c_char; 256];
    // SAFETY: the XSI strerror_r writes a NUL-terminated string of at most `buf.len()` bytes
    // into the buffer we own and returns 0 on success.
    let r = unsafe { libc::strerror_r(errno, buf.as_mut_ptr(), buf.len()) };
    if r == 0 {
        // SAFETY: on success the buffer holds a NUL-terminated string.
        let s = unsafe { CStr::from_ptr(buf.as_ptr()) };
        let s = s.to_string_lossy();
        if !s.is_empty() {
            return s.into_owned();
        }
    }
    strip_runtime_suffix(&io::Error::from_raw_os_error(errno).to_string())
}

/// The text of an I/O error: `strerror` of its error number when the OS reported one; otherwise
/// the error's own text (an error made by the program, such as an invalid-UTF-8 stream, has no
/// number and keeps its message).
pub fn os_error_text(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(n) => errno_text(n),
        None => e.to_string(),
    }
}

/// Remove a trailing ` (os error N)` that a runtime appends to the C text.
fn strip_runtime_suffix(s: &str) -> String {
    if let Some(i) = s.rfind(" (os error ") {
        let tail = &s[i + " (os error ".len()..];
        if let Some(num) = tail.strip_suffix(')') {
            if !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
                return s[..i].to_string();
            }
        }
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strerror_text_with_nothing_added() {
        assert_eq!(errno_text(libc::ENOENT), "No such file or directory");
        assert_eq!(errno_text(libc::EACCES), "Permission denied");
        let e = std::fs::read("/nonexistent-dir/x.mq").unwrap_err();
        assert_eq!(os_error_text(&e), "No such file or directory");
        let e = io::Error::new(io::ErrorKind::InvalidData, "stream did not contain valid UTF-8");
        assert_eq!(os_error_text(&e), "stream did not contain valid UTF-8");
        assert_eq!(strip_runtime_suffix("Permission denied (os error 13)"), "Permission denied");
        assert_eq!(strip_runtime_suffix("plain (os error x)"), "plain (os error x)");
    }
}
