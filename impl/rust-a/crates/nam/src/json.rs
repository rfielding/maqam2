//! A strict RFC 8259 JSON parser for `.nam` files (nam.md 6.2: "UTF-8 JSON").
//!
//! Hostile input never panics or overflows the stack: arrays and objects nesting to level
//! [`NESTING_LIMIT`] anywhere fail with `nesting too deep`, so at most [`MAX_DEPTH`] levels load
//! (nam.md 6.2; C14 "1 000 000 nested `[`"). Arrays whose elements are all
//! numbers are stored compactly ([`Value::Numbers`]) so an 8 388 608-weight file stays small.

use std::fmt::Write as _;

/// The nesting limit of nam.md 6.2: an array or object at this level fails (the top-level value
/// is level 1; ignored members such as `metadata` count).
pub const NESTING_LIMIT: usize = 128;
/// Deepest nesting of arrays and objects that loads (127 levels).
pub const MAX_DEPTH: usize = NESTING_LIMIT - 1;

/// A JSON number: its value rounded to the nearest binary64, and whether it was written as an
/// integer literal (no fraction, no exponent).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Number {
    pub value: f64,
    pub integer: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    /// An array with at least one non-number element (or empty: see [`Value::Numbers`]).
    Array(Vec<Value>),
    /// An array whose elements are all numbers (an empty array is `Numbers` too).
    Numbers(Vec<Number>),
    /// Members in file order; duplicate keys are kept and [`Value::get`] takes the last.
    Object(Vec<(String, Value)>),
}

impl Value {
    /// The member `key` of an object (the last one when a key repeats).
    // nam.md 6.2: when an object repeats a key, the last occurrence wins (a BOM is invalid JSON).
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Object(members) => members.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Bool(_) => "a boolean",
            Value::Number(_) => "a number",
            Value::String(_) => "a string",
            Value::Array(_) | Value::Numbers(_) => "an array",
            Value::Object(_) => "an object",
        }
    }

    /// Number of elements when this is an array.
    pub fn array_len(&self) -> Option<usize> {
        match self {
            Value::Array(a) => Some(a.len()),
            Value::Numbers(a) => Some(a.len()),
            _ => None,
        }
    }

    /// Element `i` of an array of values (not of a number array), by reference.
    pub fn array_ref(&self, i: usize) -> Option<&Value> {
        match self {
            Value::Array(a) => a.get(i),
            _ => None,
        }
    }

    /// Element `i` of an array, as an owned value (numbers are cheap to copy).
    pub fn array_elem(&self, i: usize) -> Option<Value> {
        match self {
            Value::Array(a) => a.get(i).cloned(),
            Value::Numbers(a) => a.get(i).map(|n| Value::Number(*n)),
            _ => None,
        }
    }

    /// Compact JSON text (members in file order), for error details.
    pub fn to_json(&self) -> String {
        let mut s = String::new();
        self.write_json(&mut s);
        s
    }

    fn write_json(&self, out: &mut String) {
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => write_number(out, *n),
            Value::String(s) => write_string(out, s),
            Value::Array(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    v.write_json(out);
                }
                out.push(']');
            }
            Value::Numbers(a) => {
                out.push('[');
                for (i, n) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_number(out, *n);
                }
                out.push(']');
            }
            Value::Object(m) => {
                out.push('{');
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_string(out, k);
                    out.push(':');
                    v.write_json(out);
                }
                out.push('}');
            }
        }
    }
}

fn write_number(out: &mut String, n: Number) {
    if n.integer && n.value.abs() < 1e15 {
        let _ = write!(out, "{}", n.value as i64);
    } else {
        let _ = write!(out, "{}", n.value);
    }
}

fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Parse one JSON document (surrounding whitespace allowed, nothing else).
pub fn parse(text: &str) -> Result<Value, String> {
    let mut p = Parser { s: text.as_bytes(), i: 0 };
    p.ws();
    let v = p.value(0)?;
    p.ws();
    if p.i != p.s.len() {
        return Err(p.err("trailing characters after the JSON value"));
    }
    Ok(v)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn err(&self, what: &str) -> String {
        // Line and column of the current position (1-based), as a reader would count them.
        let upto = &self.s[..self.i.min(self.s.len())];
        let line = upto.iter().filter(|&&b| b == b'\n').count() + 1;
        let col = upto.iter().rev().take_while(|&&b| b != b'\n').count() + 1;
        // The position first, so the text ends with what failed (nam.md 6.2: `… nesting too deep`).
        format!("line {line} column {col}: {what}")
    }

    fn ws(&mut self) {
        while let Some(&b) = self.s.get(self.i) {
            if b == b' ' || b == b'\t' || b == b'\n' || b == b'\r' {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn literal(&mut self, word: &[u8], v: Value) -> Result<Value, String> {
        if self.s[self.i..].starts_with(word) {
            self.i += word.len();
            Ok(v)
        } else {
            Err(self.err("invalid literal"))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        match self.peek() {
            None => Err(self.err("EOF while parsing a value")),
            Some(b'{') => self.object(depth + 1),
            Some(b'[') => self.array(depth + 1),
            Some(b'"') => Ok(Value::String(self.string()?)),
            Some(b't') => self.literal(b"true", Value::Bool(true)),
            Some(b'f') => self.literal(b"false", Value::Bool(false)),
            Some(b'n') => self.literal(b"null", Value::Null),
            Some(b'-' | b'0'..=b'9') => Ok(Value::Number(self.number()?)),
            Some(_) => Err(self.err("expected a value")),
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err(self.err("nesting too deep"));
        }
        self.i += 1; // '{'
        let mut members = Vec::new();
        self.ws();
        if self.peek() == Some(b'}') {
            self.i += 1;
            return Ok(Value::Object(members));
        }
        loop {
            self.ws();
            if self.peek() != Some(b'"') {
                return Err(self.err("expected a string key"));
            }
            let key = self.string()?;
            self.ws();
            if self.peek() != Some(b':') {
                return Err(self.err("expected ':'"));
            }
            self.i += 1;
            self.ws();
            let v = self.value(depth)?;
            members.push((key, v));
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Value::Object(members));
                }
                _ => return Err(self.err("expected ',' or '}'")),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err(self.err("nesting too deep"));
        }
        self.i += 1; // '['
        let mut nums: Vec<Number> = Vec::new();
        let mut vals: Option<Vec<Value>> = None;
        self.ws();
        if self.peek() == Some(b']') {
            self.i += 1;
            return Ok(Value::Numbers(nums));
        }
        loop {
            self.ws();
            match (&mut vals, self.peek()) {
                (None, Some(b'-' | b'0'..=b'9')) => nums.push(self.number()?),
                _ => {
                    let v = self.value(depth)?;
                    let vs = vals.get_or_insert_with(|| {
                        std::mem::take(&mut nums).into_iter().map(Value::Number).collect()
                    });
                    vs.push(v);
                }
            }
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(match vals {
                        Some(v) => Value::Array(v),
                        None => Value::Numbers(nums),
                    });
                }
                _ => return Err(self.err("expected ',' or ']'")),
            }
        }
    }

    fn number(&mut self) -> Result<Number, String> {
        let start = self.i;
        let mut integer = true;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        match self.peek() {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.i += 1;
                }
            }
            _ => return Err(self.err("invalid number")),
        }
        if self.peek() == Some(b'.') {
            integer = false;
            self.i += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("invalid number"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            integer = false;
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("invalid number"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        // The slice is ASCII and matches Rust's float grammar; parsing is correctly rounded
        // (nam.md 6.1: "parsed to the nearest binary64").
        let text = std::str::from_utf8(&self.s[start..self.i]).map_err(|_| self.err("invalid number"))?;
        let value: f64 = text.parse().map_err(|_| self.err("invalid number"))?;
        Ok(Number { value, integer })
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let mut v = 0u32;
        for _ in 0..4 {
            let d = match self.peek() {
                Some(c @ b'0'..=b'9') => (c - b'0') as u32,
                Some(c @ b'a'..=b'f') => (c - b'a' + 10) as u32,
                Some(c @ b'A'..=b'F') => (c - b'A' + 10) as u32,
                _ => return Err(self.err("invalid \\u escape")),
            };
            v = v * 16 + d;
            self.i += 1;
        }
        Ok(v)
    }

    fn string(&mut self) -> Result<String, String> {
        self.i += 1; // opening quote
        let mut out = String::new();
        loop {
            let start = self.i;
            while let Some(&b) = self.s.get(self.i) {
                if b == b'"' || b == b'\\' || b < 0x20 {
                    break;
                }
                self.i += 1;
            }
            // The input is a &str, and the run stops only at ASCII bytes: valid UTF-8.
            out.push_str(std::str::from_utf8(&self.s[start..self.i]).map_err(|_| self.err("invalid UTF-8"))?);
            match self.peek() {
                None => return Err(self.err("EOF while parsing a string")),
                Some(b'"') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.i += 1;
                    let c = self.peek().ok_or_else(|| self.err("EOF while parsing a string"))?;
                    self.i += 1;
                    match c {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&hi) {
                                if self.s[self.i..].starts_with(b"\\u") {
                                    self.i += 2;
                                    let lo = self.hex4()?;
                                    if !(0xDC00..0xE000).contains(&lo) {
                                        return Err(self.err("lone leading surrogate in a string"));
                                    }
                                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                                } else {
                                    return Err(self.err("lone leading surrogate in a string"));
                                }
                            } else if (0xDC00..0xE000).contains(&hi) {
                                return Err(self.err("lone trailing surrogate in a string"));
                            } else {
                                hi
                            };
                            out.push(char::from_u32(code).ok_or_else(|| self.err("invalid \\u escape"))?);
                        }
                        _ => return Err(self.err("invalid escape")),
                    }
                }
                Some(_) => return Err(self.err("control character in a string")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_documents() {
        let v = parse(r#" {"a": [1, 2.5, -3e2], "b": "x\u00e9\n", "c": [true, null], "a": {}} "#).unwrap();
        assert_eq!(v.get("a"), Some(&Value::Object(vec![])));
        assert_eq!(v.get("b"), Some(&Value::String("x\u{e9}\n".into())));
        assert_eq!(v.get("c").unwrap().array_len(), Some(2));
        let v = parse("[1, 2.5, -3e2]").unwrap();
        match v {
            Value::Numbers(n) => {
                assert_eq!(n.len(), 3);
                assert!(n[0].integer && !n[1].integer && !n[2].integer);
                assert_eq!(n[2].value, -300.0);
            }
            _ => panic!("expected numbers"),
        }
        assert_eq!(parse("[1, \"a\"]").unwrap().array_len(), Some(2));
        assert_eq!(parse(r#""\ud83d\ude00""#).unwrap(), Value::String("\u{1F600}".into()));
    }

    #[test]
    fn rejects_malformed_documents() {
        for bad in [
            "", "[", "]", "{", "{\"a\"}", "{\"a\":}", "[1,]", "[01]", "[1.]", "[.5]", "[1e]", "+1", "nul",
            "{\"a\":1}x", "\"\u{1}\"", "\"\\x\"", "\"\\ud800\"", "NaN", "[Infinity]", "{'a':1}", "[1 2]",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} should fail");
        }
    }

    #[test]
    fn deep_nesting_fails_without_overflow() {
        let deep = "[".repeat(1_000_000);
        assert!(parse(&deep).unwrap_err().contains("nesting too deep"));
        // 127 levels load; level 128 fails (nam.md 6.2)
        let ok = format!("{}{}", "[".repeat(127), "]".repeat(127));
        assert!(parse(&ok).is_ok());
        let over = format!("{}{}", "[".repeat(128), "]".repeat(128));
        assert!(parse(&over).unwrap_err().contains("nesting too deep"));
        let obj = |n: usize| format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n));
        assert!(parse(&obj(127)).is_ok());
        assert!(parse(&obj(128)).unwrap_err().contains("nesting too deep"));
    }

    #[test]
    fn compact_serialization() {
        let v = parse(r#"{ "type" : "Foo", "negative_slope": "x", "n": [1, 0.5] }"#).unwrap();
        assert_eq!(v.to_json(), r#"{"type":"Foo","negative_slope":"x","n":[1,0.5]}"#);
    }
}
