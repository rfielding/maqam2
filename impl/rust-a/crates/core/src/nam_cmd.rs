//! The `nam` command family as far as the command language and the timeline need it: the
//! grammar and its rejections, schedulable kinds, canonical row sources, name sanitization and
//! derived cache names (`nam.md` 1.1, 1.2, 2.2; `commands.md` 8.22). Resolving, building,
//! caching and downloading models are the host's (the app crate, with maqam-nam).

use crate::num::{parse_decimal_f32, parse_uint, short32};

/// Which input feeds the NAM model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NamRoute {
    Left,
    Right,
    Stereo,
}

impl NamRoute {
    pub fn name(self) -> &'static str {
        match self {
            NamRoute::Left => "left",
            NamRoute::Right => "right",
            NamRoute::Stereo => "stereo",
        }
    }
}

/// A parsed `nam` command.
#[derive(Clone, Debug, PartialEq)]
pub enum NamCommand {
    Login,
    Logout,
    Off,
    On,
    List,
    Search(String),
    /// `import <src> [as <name>]` (name as typed, not sanitized).
    Import { src: String, name: Option<String> },
    /// `pin <url> as <name>` (name as typed).
    Pin { url: String, name: String },
    /// `tone3000 <id> as <name>` (name as typed).
    Tone3000 { id: u64, name: String },
    Gain(f32),
    Input(NamRoute),
    Latency(NamRoute),
    /// `nam load <v>` or `nam <v>`: the value as typed.
    Load(String),
}

/// The usage of a bare `nam`.
pub const USAGE_NAM: &str = "usage: nam <cached-name|FILENAME.nam|URL> | nam import <FILENAME.nam|URL> [as name] | nam ls | nam off | nam gain <0..100>";

/// A value is a URL when it starts with `https://` or `http://` (case-sensitive).
pub fn is_url(v: &str) -> bool {
    v.starts_with("https://") || v.starts_with("http://")
}

/// Split at the last literal ` as `.
fn split_last_as(r: &str) -> Option<(&str, &str)> {
    r.rfind(" as ").map(|i| (&r[..i], &r[i + 4..]))
}

/// Parse a nam command from `rest`, the text after the first token, trimmed (`nam.md` 1.1).
pub fn parse_nam(rest: &str) -> Result<NamCommand, String> {
    let rest = rest.trim();
    if rest.is_empty() {
        return Err(USAGE_NAM.to_string());
    }
    let mut toks = rest.split_whitespace();
    let kw_tok = toks.next().unwrap_or("");
    let kw = kw_tok.to_ascii_lowercase();
    let after_kw = rest[kw_tok.len()..].trim();
    let second = rest.split_whitespace().nth(1);
    Ok(match kw.as_str() {
        "login" => NamCommand::Login,
        "logout" => NamCommand::Logout,
        "off" => NamCommand::Off,
        "on" => NamCommand::On,
        "ls" | "list" => NamCommand::List,
        "search" | "find" => {
            if after_kw.is_empty() {
                return Err("usage: nam search <amp, artist, or tone>; describe the capture to find".to_string());
            }
            NamCommand::Search(after_kw.to_string())
        }
        "import" | "pull" => {
            let usage1 = "usage: nam import <FILENAME.nam|URL> [as name]; type a real .nam file name or URL after nam import";
            if after_kw.is_empty() {
                return Err(usage1.to_string());
            }
            match split_last_as(after_kw) {
                Some((src, name)) => {
                    let src = src.trim();
                    let name = name.trim();
                    if name.is_empty() {
                        return Err("usage: nam import <FILENAME.nam|URL> as name; type a cache name after as".to_string());
                    }
                    if src.is_empty() {
                        return Err(usage1.to_string());
                    }
                    NamCommand::Import { src: src.to_string(), name: Some(name.to_string()) }
                }
                None => NamCommand::Import { src: after_kw.to_string(), name: None },
            }
        }
        "pin" | "require" => {
            let usage = "usage: nam pin <direct-.nam-URL> as <name>";
            let (url, name) = split_last_as(after_kw).ok_or_else(|| usage.to_string())?;
            let url = url.trim();
            if !is_url(url) {
                return Err("nam pin requires a direct http(s) model URL".to_string());
            }
            let name = name.trim();
            if name.is_empty() {
                return Err("nam pin needs a stable name after `as`".to_string());
            }
            NamCommand::Pin { url: url.to_string(), name: name.to_string() }
        }
        "tone3000" | "t3k" => {
            let t: Vec<&str> = rest.split_whitespace().collect();
            if t.len() != 4 || !t[2].eq_ignore_ascii_case("as") {
                return Err("usage: nam tone3000 <tone-id> as <name>".to_string());
            }
            let id = parse_uint(t[1]).ok_or_else(|| "TONE3000 tone ID must be a number".to_string())?;
            NamCommand::Tone3000 { id, name: t[3].to_string() }
        }
        "gain" | "drive" => {
            let v = second.ok_or_else(|| "usage: nam gain <0..100>; type a number after nam gain".to_string())?;
            let g = parse_decimal_f32(v).ok_or_else(|| format!("bad NAM gain '{}'; type a number from 0 to 100", v))?;
            if !(0.0..=100.0).contains(&g) {
                return Err(format!("NAM gain {} out of range 0..100; use nam gain <0..100>", short32(g)));
            }
            NamCommand::Gain(g)
        }
        "input" | "in" => {
            let usage = || "usage: nam input <left|right|stereo>".to_string();
            let v = second.ok_or_else(usage)?.to_ascii_lowercase();
            NamCommand::Input(match v.as_str() {
                "left" | "l" | "1" => NamRoute::Left,
                "right" | "r" | "2" => NamRoute::Right,
                "stereo" | "both" | "lr" => NamRoute::Stereo,
                _ => return Err(usage()),
            })
        }
        "latency" => match second.map(|s| s.to_ascii_lowercase()) {
            None => NamCommand::Latency(NamRoute::Left),
            Some(v) => NamCommand::Latency(match v.as_str() {
                "left" | "l" | "1" => NamRoute::Left,
                "right" | "r" | "2" => NamRoute::Right,
                _ => return Err("usage: nam latency <left|right>".to_string()),
            }),
        },
        "load" => {
            if after_kw.is_empty() {
                return Err(
                    "usage: nam load <model.nam|cached-name|URL>; type a .nam path, cached name, or URL after nam load"
                        .to_string(),
                );
            }
            NamCommand::Load(after_kw.to_string())
        }
        _ => NamCommand::Load(rest.to_string()),
    })
}

impl NamCommand {
    /// State and load kinds are schedulable (they become timeline rows); utilities are not.
    pub fn schedulable(&self) -> bool {
        !matches!(
            self,
            NamCommand::Login
                | NamCommand::Logout
                | NamCommand::List
                | NamCommand::Search(_)
                | NamCommand::Import { .. }
                | NamCommand::Latency(_)
        )
    }

    /// A load-type command (`nam v`, pin, tone3000).
    pub fn is_load(&self) -> bool {
        matches!(self, NamCommand::Load(_) | NamCommand::Pin { .. } | NamCommand::Tone3000 { .. })
    }

    /// The canonical row source (`nam.md` 1.2); `None` for utilities.
    pub fn row_source(&self) -> Option<String> {
        Some(match self {
            NamCommand::Load(v) => format!("nam {}", v),
            NamCommand::Pin { url, name } => format!("nam pin {} as {}", url, sanitize(name)),
            NamCommand::Tone3000 { id, name } => format!("nam tone3000 {} as {}", id, sanitize(name)),
            NamCommand::On => "nam on".to_string(),
            NamCommand::Off => "nam off".to_string(),
            NamCommand::Gain(g) => format!("nam gain {}", short32(*g)),
            NamCommand::Input(r) => format!("nam input {}", r.name()),
            _ => return None,
        })
    }

    /// What a NAM row does when playback reaches it (`nam.md` 1.2, `timeline.md` 4.4).
    pub fn row_effect(&self) -> NamRowEffect {
        match self {
            NamCommand::Off => NamRowEffect::Enable(false),
            NamCommand::Gain(g) => NamRowEffect::Gain(*g),
            NamCommand::Input(r) => NamRowEffect::Input(*r),
            _ => NamRowEffect::Enable(true),
        }
    }
}

/// The playback effect of a NAM row (plain data for the audio side).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NamRowEffect {
    Enable(bool),
    Gain(f32),
    Input(NamRoute),
}

/// `sanitize(s)` (`nam.md` 2.2).
pub fn sanitize(s: &str) -> String {
    fn strip(s: &str) -> &str {
        s.trim_matches(|c| c == '.' || c == '-')
    }
    let mapped: String = s
        .trim()
        .chars()
        .filter_map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                Some(c)
            } else if c.is_whitespace() {
                Some('-')
            } else {
                None
            }
        })
        .collect();
    let s1 = strip(&mapped);
    let first: String = s1.chars().take(64).collect();
    strip(&first).to_string()
}

/// The cache name derived from a URL (`nam.md` 2.2); may be empty.
pub fn name_from_url(url: &str) -> String {
    let u = url.split('#').next().unwrap_or("");
    let u = u.split('?').next().unwrap_or("");
    let u = u.trim_end_matches('/');
    let last = u.rsplit('/').next().unwrap_or("");
    let last = last.strip_suffix(".nam").unwrap_or(last);
    sanitize(last)
}

/// A URL without its query and fragment (`eventlog.md` 2).
pub fn strip_query(url: &str) -> &str {
    let u = url.split('#').next().unwrap_or("");
    u.split('?').next().unwrap_or("")
}

/// UINT parse re-exported for TONE3000 ids from other contexts.
pub fn parse_tone_id(s: &str) -> Option<u64> {
    parse_uint(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_forms() {
        assert_eq!(parse_nam("").unwrap_err(), USAGE_NAM);
        assert_eq!(parse_nam("on").unwrap(), NamCommand::On);
        assert_eq!(parse_nam("OFF").unwrap(), NamCommand::Off);
        assert_eq!(parse_nam("x").unwrap(), NamCommand::Load("x".into()));
        assert_eq!(parse_nam("load My.nam").unwrap(), NamCommand::Load("My.nam".into()));
        assert_eq!(parse_nam("gain x").unwrap_err(), "bad NAM gain 'x'; type a number from 0 to 100");
        assert_eq!(parse_nam("gain inf").unwrap_err(), "bad NAM gain 'inf'; type a number from 0 to 100");
        assert_eq!(parse_nam("gain 150").unwrap_err(), "NAM gain 150 out of range 0..100; use nam gain <0..100>");
        assert_eq!(parse_nam("gain 1e40").unwrap_err(), "NAM gain inf out of range 0..100; use nam gain <0..100>");
        assert_eq!(parse_nam("gain 1e1").unwrap(), NamCommand::Gain(10.0));
        assert_eq!(
            parse_nam("pin https://example.com/amp.nam as My Amp!").unwrap().row_source().unwrap(),
            "nam pin https://example.com/amp.nam as My-Amp"
        );
        assert_eq!(parse_nam("pin ftp://x as y").unwrap_err(), "nam pin requires a direct http(s) model URL");
        assert_eq!(parse_nam("tone3000 45809 as ampeg_svt_cl_bass_head").unwrap().row_source().unwrap(), "nam tone3000 45809 as ampeg_svt_cl_bass_head");
        assert_eq!(parse_nam("tone3000 x as y").unwrap_err(), "TONE3000 tone ID must be a number");
        assert_eq!(parse_nam("t3k 1 2 3").unwrap_err(), "usage: nam tone3000 <tone-id> as <name>");
        assert_eq!(parse_nam("input both").unwrap(), NamCommand::Input(NamRoute::Stereo));
        assert_eq!(parse_nam("latency").unwrap(), NamCommand::Latency(NamRoute::Left));
        assert_eq!(parse_nam("latency stereo").unwrap_err(), "usage: nam latency <left|right>");
        assert!(!parse_nam("ls").unwrap().schedulable());
        assert!(parse_nam("gain 2").unwrap().schedulable());
    }

    #[test]
    fn sanitize_rules() {
        assert_eq!(sanitize("My Amp!"), "My-Amp");
        assert_eq!(sanitize("  ..a/b\\c.. "), "abc");
        assert_eq!(sanitize("-.-"), "");
        assert_eq!(name_from_url("https://h/x/Mesa%20IIC.nam?sig=1#f"), "Mesa20IIC");
        assert_eq!(name_from_url("https://h/x/amp.nam/"), "amp");
        assert_eq!(strip_query("https://h/a.nam?token=s#x"), "https://h/a.nam");
        let long = "a".repeat(70);
        assert_eq!(sanitize(&long).len(), 64);
    }
}
