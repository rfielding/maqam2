//! Number formatting and number grammars (`commands.md` 1.2, 1.3; `timeline.md` 7.2.1;
//! `nam.md` 1.1 for the plain decimal).
//!
//! Rust's `Display` for floats already prints the shortest round-trip decimal positionally
//! (no exponent, `-0`, `inf`, `NaN`), and `{:.N}` rounds the exact binary value with ties to
//! even, so SHORT64/SHORT32/FIXED are thin wrappers; the tests pin the behavior.

/// SHORT64(x): shortest decimal that reads back as the same binary64, positional.
pub fn short64(x: f64) -> String {
    format!("{}", x)
}

/// SHORT32(x): shortest decimal that reads back as the same binary32, positional.
pub fn short32(x: f32) -> String {
    format!("{}", x)
}

/// FIXED(x, n): exactly `n` decimals, exact binary value rounded to nearest, ties to even.
pub fn fixed(x: f64, n: usize) -> String {
    format!("{:.*}", n, x)
}

/// COMPACT(x): FIXED(x, 5) without trailing zeros and without a trailing point.
pub fn compact(x: f64) -> String {
    let mut s = fixed(x, 5);
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    s
}

fn is_digits(s: &[u8]) -> bool {
    !s.is_empty() && s.iter().all(|b| b.is_ascii_digit())
}

/// The decimal part of the FLOAT grammar (no inf/nan):
/// `sign? ( digits ( "." digits? )? | "." digits ) ( ("e"|"E") sign? digits )?`.
fn is_plain_decimal(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let int_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let int_digits = i - int_start;
    let mut frac_digits = 0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let fs = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        frac_digits = i - fs;
    }
    if int_digits == 0 && frac_digits == 0 {
        return false;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        if !is_digits(&b[i..]) {
            return false;
        }
        i = b.len();
    }
    i == b.len()
}

fn is_float_word(s: &str) -> bool {
    let body = s.strip_prefix(['+', '-']).unwrap_or(s);
    body.eq_ignore_ascii_case("inf")
        || body.eq_ignore_ascii_case("infinity")
        || body.eq_ignore_ascii_case("nan")
}

/// FLOAT64 (`commands.md` 1.3): the FLOAT grammar, correctly rounded to binary64.
pub fn parse_f64(s: &str) -> Option<f64> {
    if is_plain_decimal(s) || is_float_word(s) {
        s.parse::<f64>().ok()
    } else {
        None
    }
}

/// FLOAT32 (`commands.md` 1.3): the FLOAT grammar, rounded directly from the decimal text.
pub fn parse_f32(s: &str) -> Option<f32> {
    if is_plain_decimal(s) || is_float_word(s) {
        s.parse::<f32>().ok()
    } else {
        None
    }
}

/// The plain decimal number of `nam.md` 1.1 and of session B/S/legacy-V fields
/// (`timeline.md` 7.4): no `inf`/`nan`, binary64.
pub fn parse_decimal_f64(s: &str) -> Option<f64> {
    if is_plain_decimal(s) {
        s.parse::<f64>().ok()
    } else {
        None
    }
}

/// The plain decimal number rounded to binary32 (NAM gain).
pub fn parse_decimal_f32(s: &str) -> Option<f32> {
    if is_plain_decimal(s) {
        s.parse::<f32>().ok()
    } else {
        None
    }
}

/// UINT: `"+"? digits`, 0..2^64-1; overflow fails.
pub fn parse_uint(s: &str) -> Option<u64> {
    let d = s.strip_prefix('+').unwrap_or(s);
    if !is_digits(d.as_bytes()) {
        return None;
    }
    let mut v: u64 = 0;
    for b in d.bytes() {
        v = v.checked_mul(10)?.checked_add((b - b'0') as u64)?;
    }
    Some(v)
}

/// INT: `("+"|"-")? digits`, -2^63..2^63-1; overflow fails.
pub fn parse_int(s: &str) -> Option<i64> {
    let (neg, d) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else {
        (false, s.strip_prefix('+').unwrap_or(s))
    };
    if !is_digits(d.as_bytes()) {
        return None;
    }
    let mut v: i128 = 0;
    for b in d.bytes() {
        v = v * 10 + (b - b'0') as i128;
        if v > (i64::MAX as i128) + 1 {
            return None;
        }
    }
    let v = if neg { -v } else { v };
    if v < i64::MIN as i128 || v > i64::MAX as i128 {
        return None;
    }
    Some(v as i64)
}

/// ASCII digits only (no sign), fitting u64 (the repeat candidate of `tuning.md` 4.2).
pub fn parse_digits_u64(s: &str) -> Option<u64> {
    if s.starts_with('+') {
        return None;
    }
    parse_uint(s)
}

/// round(x): half away from zero (Rust's `f64::round`).
pub fn round_half_away(x: f64) -> f64 {
    x.round()
}

/// Exact power of two for small exponents.
pub fn pow2(n: i32) -> f64 {
    debug_assert!((-1022..=1023).contains(&n));
    f64::from_bits(((1023 + n) as u64) << 52)
}

/// JSON string escaping for the event log and other JSON lines.
pub fn json_escape(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_examples() {
        assert_eq!(short64(130.0), "130");
        assert_eq!(short64(127.5), "127.5");
        assert_eq!(short64(120.0 / 7.0), "17.142857142857142");
        assert_eq!(short32(0.999), "0.999");
        assert_eq!(short32(1e-7), "0.0000001");
        assert_eq!(short64(1e20), "100000000000000000000");
        assert_eq!(short64(-0.0), "-0");
        assert_eq!(short64(f64::INFINITY), "inf");
        assert_eq!(short64(f64::NEG_INFINITY), "-inf");
        assert_eq!(short64(f64::NAN), "NaN");
        assert_eq!(short64(120.0 * 1.1), "132");
        assert_eq!(short64(100.0 * 1.1), "110.00000000000001");
        assert_eq!(short64(0.9375), "0.9375");
    }

    #[test]
    fn fixed_and_compact() {
        assert_eq!(fixed(0.125, 2), "0.12");
        assert_eq!(fixed(2.5, 0), "2");
        assert_eq!(fixed(-0.0, 2), "-0.00");
        assert_eq!(fixed(f64::NAN, 2), "NaN");
        assert_eq!(compact(22000.0), "22000");
        assert_eq!(compact(0.98f32 as f64), "0.98");
        assert_eq!(compact(0.99999f32 as f64), "0.99999");
    }

    #[test]
    fn float_grammar() {
        assert_eq!(parse_f64("120"), Some(120.0));
        assert_eq!(parse_f64(".5"), Some(0.5));
        assert_eq!(parse_f64("1."), Some(1.0));
        assert_eq!(parse_f64("12e3"), Some(12000.0));
        assert_eq!(parse_f64("-inf"), Some(f64::NEG_INFINITY));
        assert!(parse_f64("NaN").unwrap().is_nan());
        assert_eq!(parse_f64("Infinity"), Some(f64::INFINITY));
        assert_eq!(parse_f64(""), None);
        assert_eq!(parse_f64("e2"), None);
        assert_eq!(parse_f64("."), None);
        assert_eq!(parse_f64("1_0"), None);
        assert_eq!(parse_f64(" 1"), None);
        assert_eq!(parse_f64("0x10"), None);
        assert_eq!(parse_f64("1e"), None);
        assert_eq!(parse_decimal_f64("inf"), None);
        assert_eq!(parse_decimal_f32("1e1"), Some(10.0));
        assert_eq!(parse_f32("0.1"), Some(0.1f32));
    }

    #[test]
    fn integer_grammar() {
        assert_eq!(parse_uint("+5"), Some(5));
        assert_eq!(parse_uint("18446744073709551615"), Some(u64::MAX));
        assert_eq!(parse_uint("18446744073709551616"), None);
        assert_eq!(parse_uint("-1"), None);
        assert_eq!(parse_int("-9223372036854775808"), Some(i64::MIN));
        assert_eq!(parse_int("9223372036854775808"), None);
        assert_eq!(parse_int("+3"), Some(3));
        assert_eq!(parse_digits_u64("+3"), None);
        assert_eq!(pow2(-4), 0.0625);
        assert_eq!(pow2(5), 32.0);
    }
}
