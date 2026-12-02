//! Small shared helpers: text cleaning, URL/HTML encodings (`nam.md` 3.2, `services.md` 3.9,
//! 3.10), an ordered JSON writer for byte-exact request bodies, base64url, SHA-256, secure random
//! bytes, OS error texts and the environment seam.

use std::collections::HashMap;
use std::io;

/// The environment as the services see it (`services.md` 3.3, `nam.md` 2.1, 4.1, 4.3, 5): a
/// seam so tests never read the user's real variables.
pub trait Env: Send + Sync {
    fn var(&self, name: &str) -> Option<String>;
}

/// The process environment.
pub struct ProcessEnv;

impl Env for ProcessEnv {
    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}

/// A fixed environment (tests, tools).
#[derive(Default, Clone)]
pub struct MapEnv(pub HashMap<String, String>);

impl MapEnv {
    pub fn new() -> MapEnv {
        MapEnv(HashMap::new())
    }

    pub fn with(mut self, k: &str, v: &str) -> MapEnv {
        self.0.insert(k.to_string(), v.to_string());
        self
    }
}

impl Env for MapEnv {
    fn var(&self, name: &str) -> Option<String> {
        self.0.get(name).cloned()
    }
}

/// `clean(text)` (`services.md` 3.9): split into lines (LF, a CR before it removed), collapse
/// each line's runs of whitespace to single spaces and trim it, drop empty lines, join with LF.
pub fn clean(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() {
            out.push(collapsed);
        }
    }
    out.join("\n")
}

/// The first `n` characters of `s`.
pub fn cut_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `query_encode(s)` / `enc(s)` (`nam.md` 3.2, `services.md` 3.10).
pub fn query_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// `percent_decode(s)` (`nam.md` 3.2): over bytes, never fails.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if let (Some(h), Some(l)) = (b.get(i + 1).and_then(|&x| hex_val(x)), b.get(i + 2).and_then(|&x| hex_val(x))) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
            out.push(b'%');
            i += 1;
        } else if b[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `entity_decode(s)` (`nam.md` 3.2): the five passes in order.
pub fn entity_decode(s: &str) -> String {
    s.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">")
}

/// `strip_tags(s)` (`nam.md` 3.2): drop `<` through the next `>`, decode entities, collapse
/// whitespace per line, drop empty lines.
// nam.md 3.2: a `<` with no later `>` drops the rest of the text.
pub fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        if in_tag {
            if c == '>' {
                in_tag = false;
            }
        } else if c == '<' {
            in_tag = true;
        } else {
            out.push(c);
        }
    }
    clean(&entity_decode(&out))
}

/// A JSON string literal (serde_json escaping).
pub fn jstr(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}

/// A JSON value built in a fixed member order, for byte-exact request bodies.
#[derive(Clone, Debug)]
pub enum J {
    /// Already serialized JSON (numbers, literals, schemas, received values).
    Raw(String),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    pub fn s(v: &str) -> J {
        J::Str(v.to_string())
    }

    pub fn raw(v: &str) -> J {
        J::Raw(v.to_string())
    }

    pub fn obj(members: Vec<(&str, J)>) -> J {
        J::Obj(members.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    /// A received value, serialized as it is.
    pub fn value(v: &serde_json::Value) -> J {
        J::Raw(serde_json::to_string(v).unwrap_or_else(|_| "null".to_string()))
    }

    pub fn write(&self, out: &mut String) {
        match self {
            J::Raw(r) => out.push_str(r),
            J::Str(s) => out.push_str(&jstr(s)),
            J::Arr(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    v.write(out);
                }
                out.push(']');
            }
            J::Obj(m) => {
                out.push('{');
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&jstr(k));
                    out.push(':');
                    v.write(out);
                }
                out.push('}');
            }
        }
    }

    pub fn to_json(&self) -> String {
        let mut s = String::new();
        self.write(&mut s);
        s
    }
}

/// base64url without padding (RFC 4648 section 5).
pub fn base64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(A[(n >> 18) as usize & 63] as char);
        out.push(A[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(A[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(A[n as usize & 63] as char);
        }
    }
    out
}

/// SHA-256 of `bytes`.
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(bytes);
    h.finalize().into()
}

/// `n` bytes from the system's secure random source.
pub fn random_bytes(n: usize) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let mut f = std::fs::File::open("/dev/urandom")?;
    let mut v = vec![0u8; n];
    f.read_exact(&mut v)?;
    Ok(v)
}

/// The Unix time in whole seconds.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A URL without its query and fragment.
pub fn strip_url_query(url: &str) -> &str {
    let u = url.split('#').next().unwrap_or("");
    u.split('?').next().unwrap_or("")
}

/// A URL's scheme and host (`scheme://host[:port]`), if it has one.
pub fn scheme_host(url: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some((scheme, &rest[..end]))
}

/// A URL's host name without port and user info.
pub fn host_of(url: &str) -> Option<String> {
    let (_, hp) = scheme_host(url)?;
    let hp = hp.rsplit('@').next().unwrap_or(hp);
    let host = if hp.starts_with('[') {
        hp.split(']').next().map(|h| format!("{}]", h)).unwrap_or_default()
    } else {
        hp.split(':').next().unwrap_or("").to_string()
    };
    Some(host.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_t23_enc_and_clean() {
        assert_eq!(query_encode("a b/c~d.é"), "a+b%2Fc~d.%C3%A9");
        assert_eq!(clean("  hello   world \n\n\t x  y\n  "), "hello world\nx y");
        assert_eq!(clean("a\r\nb\r\n"), "a\nb");
    }

    #[test]
    fn decoders() {
        assert_eq!(percent_decode("%E2%82%AC+%zz%é"), "€ %zz%é");
        assert_eq!(percent_decode("%"), "%");
        assert_eq!(percent_decode("%4"), "%4");
        assert_eq!(percent_decode("%41"), "A");
        assert_eq!(percent_decode("%ff"), "\u{FFFD}");
        assert_eq!(entity_decode("&amp;lt;"), "<");
        assert_eq!(strip_tags("Tone<b>Hunt</b> &amp; NAM"), "ToneHunt & NAM");
        assert_eq!(strip_tags("a <b"), "a");
    }

    #[test]
    fn base64_and_sha() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        assert_eq!(base64url(&sha256(b"abc"))[..8], *"ungWv48B");
    }

    #[test]
    fn json_writer_order() {
        let j = J::obj(vec![("model", J::s("m")), ("t", J::raw("0.2")), ("a", J::Arr(vec![J::s("x\ny")]))]);
        assert_eq!(j.to_json(), "{\"model\":\"m\",\"t\":0.2,\"a\":[\"x\\ny\"]}");
    }

    #[test]
    fn os_error_text_is_the_strerror_text() {
        let e = std::fs::File::open("/nonexistent/x").unwrap_err();
        assert_eq!(maqam_core::os_error_text(&e), "No such file or directory");
    }

    #[test]
    fn hosts() {
        assert_eq!(host_of("https://www.tone3000.com/api?x").unwrap(), "www.tone3000.com");
        assert_eq!(host_of("https://u@cdn.test:8443/a").unwrap(), "cdn.test");
        assert_eq!(scheme_host("https://p.test/dir/page"), Some(("https", "p.test")));
    }
}
