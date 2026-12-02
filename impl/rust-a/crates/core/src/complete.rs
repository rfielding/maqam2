//! Tab completion of the command input (`commands.md` 12, `tuning.md` 9).

use std::path::Path;

use crate::app::{AppCore, Msg};
use crate::command::{split_alpha, IdRef, RefTok};
use crate::num::{compact, parse_int};
use crate::phrase::token_spans;
use crate::tuning::Pitch;

/// The result of pressing Tab: the new input (None = unchanged) and the message change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub input: Option<String>,
    pub message: Msg,
}

impl Completion {
    fn none() -> Completion {
        Completion { input: None, message: Msg::Unchanged }
    }
    fn set(input: String) -> Completion {
        Completion { input: Some(input), message: Msg::Cleared }
    }
    fn msg(m: String) -> Completion {
        Completion { input: None, message: Msg::Set(m) }
    }
}

/// Complete `input` (`commands.md` 12.1 order). `cwd` is the directory session paths are
/// completed in.
pub fn complete(core: &AppCore, input: &str, cwd: &Path) -> Completion {
    if let Some(c) = edit_row(core, input) {
        return c;
    }
    if let Some(c) = metadata(input) {
        return c;
    }
    if let Some(c) = phrase(core, input) {
        return c;
    }
    if let Some(c) = session_path(input, cwd) {
        return c;
    }
    Completion::none()
}

fn edit_row(core: &AppCore, input: &str) -> Option<Completion> {
    let toks: Vec<&str> = input.split_whitespace().collect();
    if toks.len() != 2 || toks[0] != "edit" {
        return None;
    }
    let n = parse_int(toks[1])?;
    let r = RefTok { value: IdRef::Int(n), text: toks[1].to_string() };
    let id = match core.timeline.resolve(&r) {
        Ok(id) => id,
        Err(_) => return Some(Completion::msg(format!("✗ no phrase id {}", toks[1]))),
    };
    match core.timeline.index_of(id) {
        None => Some(Completion::msg(format!("✗ no phrase id {}", id))),
        Some(i) => Some(Completion::set(format!("edit {} {}", toks[1], core.timeline.rows[i].display_source()))),
    }
}

struct Param {
    name: &'static str,
    aliases: &'static [&'static str],
    values: &'static [&'static str],
    bounds: Option<(f64, f64)>,
    unit: &'static str,
}

impl Param {
    fn expects_value(&self) -> bool {
        !self.values.is_empty() || self.bounds.is_some() || !self.unit.is_empty()
    }
    fn names(&self) -> impl Iterator<Item = &'static str> + '_ {
        std::iter::once(self.name).chain(self.aliases.iter().copied())
    }
}

struct Target {
    name: &'static str,
    aliases: &'static [&'static str],
}

struct Noun {
    name: &'static str,
    targets: &'static [Target],
    params: &'static [Param],
    first: &'static str,
}

const fn p(
    name: &'static str,
    aliases: &'static [&'static str],
    values: &'static [&'static str],
    bounds: Option<(f64, f64)>,
    unit: &'static str,
) -> Param {
    Param { name, aliases, values, bounds, unit }
}

const VCF: Noun = Noun {
    name: "vcf",
    targets: &[
        Target { name: "all", aliases: &["mix", "master"] },
        Target { name: "mic", aliases: &["input", "live"] },
        Target { name: "bass", aliases: &["sub", "subbass"] },
        Target { name: "kanun", aliases: &["qanun", "melody"] },
        Target { name: "drums", aliases: &["drum", "kick", "kicks"] },
        Target { name: "sym", aliases: &["tanbura", "tambura", "sympathetics"] },
    ],
    params: &[
        p("cut", &["cutoff", "freq", "frequency"], &[], Some((10.0, 22000.0)), "Hz"),
        p("res", &["q", "reso", "resonance"], &[], Some((0.0, 0.98)), ""),
        p("drive", &["drv"], &[], Some((0.1, 12.0)), ""),
        p("wave", &["wav", "shape"], &["sin", "tri", "squ", "saw", "mic"], None, ""),
        p("off", &[], &[], None, ""),
    ],
    first: "cut",
};

const SYM: Noun = Noun {
    name: "sym",
    targets: &[
        Target { name: "all", aliases: &["mix", "master"] },
        Target { name: "mic", aliases: &["input", "live"] },
        Target { name: "kanun", aliases: &["qanun", "melody"] },
        Target { name: "bass", aliases: &["sub", "subbass"] },
        Target { name: "drums", aliases: &["drum", "kick", "kicks"] },
    ],
    params: &[
        p("decay", &[], &[], Some((0.9, 0.99999)), ""),
        p("drive", &["gain"], &[], Some((0.0, 512.0)), ""),
        p("amount", &["amt", "level", "send"], &[], Some((0.0, 512.0)), ""),
        p(
            "up",
            &["interval", "transpose"],
            &["unison", "second", "third", "fourth", "fifth", "sixth", "seventh", "octave"],
            Some((0.25, 4.0)),
            "ratio",
        ),
        p("mic", &["input", "live"], &[], Some((0.0, 512.0)), ""),
        p("kanun", &["qanun", "melody"], &[], Some((0.0, 512.0)), ""),
        p("bass", &["sub", "subbass"], &[], Some((0.0, 512.0)), ""),
        p("drums", &["drum", "kick", "kicks"], &[], Some((0.0, 512.0)), ""),
        p("on", &[], &[], None, ""),
        p("off", &[], &[], None, ""),
    ],
    first: "decay",
};

const NAM: Noun = Noun {
    name: "nam",
    targets: &[],
    params: &[
        p("load", &[], &[], None, "name/path/url"),
        p("import", &["pull"], &[], None, "path/url/name"),
        p("ls", &["list"], &[], None, ""),
        p("gain", &["drive"], &[], Some((0.0, 100.0)), ""),
        p("off", &[], &[], None, ""),
    ],
    first: "load",
};

fn key(tok: &str) -> &str {
    tok.split('=').next().unwrap_or(tok)
}

impl Noun {
    fn target(&self, tok: &str) -> Option<&Target> {
        let k = key(tok);
        self.targets.iter().find(|t| t.name.eq_ignore_ascii_case(k) || t.aliases.iter().any(|a| a.eq_ignore_ascii_case(k)))
    }
    fn param(&self, tok: &str) -> Option<&Param> {
        let k = key(tok);
        self.params.iter().find(|p| p.names().any(|n| n.eq_ignore_ascii_case(k)))
    }
    fn param_named(&self, name: &str) -> &Param {
        self.params.iter().find(|p| p.name == name).unwrap()
    }
}

fn prefix_match(name: &str, partial: &str) -> bool {
    !partial.is_empty() && name.starts_with(partial)
}

fn metadata(input: &str) -> Option<Completion> {
    let lead = input.len() - input.trim_start().len();
    let trimmed = &input[lead..];
    let spans = token_spans(trimmed);
    let first = spans.first().map(|&(a, b)| &trimmed[a..b])?;
    let (alpha, rest0) = split_alpha(first);
    let f = alpha.to_ascii_lowercase();
    let body_start = if f == "edit" {
        let w1 = spans.get(1).map(|&(a, b)| &trimmed[a..b])?;
        parse_int(w1)?;
        spans.get(2).map(|s| s.0).unwrap_or(trimmed.len())
    } else if f == "i" {
        if !rest0.is_empty() {
            spans.get(1).map(|s| s.0).unwrap_or(trimmed.len())
        } else {
            let w1 = spans.get(1).map(|&(a, b)| &trimmed[a..b])?;
            parse_int(w1)?;
            spans.get(2).map(|s| s.0).unwrap_or(trimmed.len())
        }
    } else {
        0
    };
    let body = &trimmed[body_start..];
    let mut toks: Vec<&str> = body.split_whitespace().collect();
    let head = toks.first()?.to_ascii_lowercase();
    let noun = match head.as_str() {
        "vcf" | "filter" | "filt" | "cut" | "cutoff" | "res" | "q" | "drive" | "drv" => &VCF,
        "sym" | "sympathetics" | "tanbura" | "tambura" => &SYM,
        "nam" => &NAM,
        _ => return None,
    };
    if toks.len() == 1 || body.ends_with(char::is_whitespace) {
        toks.push("");
    }
    let current = *toks.last().unwrap();
    let before = &toks[..toks.len() - 1];
    let prefix = &input[..lead + body_start];
    let replace = |words: Vec<String>, trailing: bool| -> Completion {
        let mut s = format!("{}{}", prefix, words.join(" "));
        if trailing {
            s.push(' ');
        }
        Completion::set(s)
    };
    // (a) value completion
    let skip_a = before.len() == 2 && noun.target(before[1]).is_some();
    if !skip_a {
        if let Some(param) = before.last().and_then(|t| noun.param(t)).filter(|p| p.expects_value()) {
            if param.values.is_empty() {
                let unit = if param.unit.is_empty() { String::new() } else { format!(" {}", param.unit) };
                let hint = match param.bounds {
                    Some((lo, hi)) => format!("<{}..{}{}|+n|-n|+nt>", compact(lo), compact(hi), unit),
                    None => format!("<value{}|+n|-n|+nt>", unit),
                };
                return Some(Completion::msg(format!("{} {} {}", noun.name, param.name, hint)));
            }
            if let Some(v) = param.values.iter().find(|v| v.starts_with(current)) {
                let mut words: Vec<String> = before.iter().map(|s| s.to_string()).collect();
                words[0] = noun.name.to_string();
                words.push(v.to_string());
                return Some(replace(words, true));
            }
        }
    }
    // (b) replacement
    let mut words = vec![noun.name.to_string()];
    let mut k = 1;
    if let Some(t) = before.get(1).and_then(|t| noun.target(t)) {
        words.push(t.name.to_string());
        k = 2;
    }
    if k == 1 && before.len() == 1 {
        let ck = key(current);
        if let Some(t) = noun.target(current).filter(|_| !ck.is_empty()) {
            words.push(t.name.to_string());
            words.push(noun.first.to_string());
        } else if current.is_empty() {
            words.push(noun.first.to_string());
        } else if let Some(t) =
            noun.targets.iter().find(|t| prefix_match(t.name, ck) || t.aliases.iter().any(|a| prefix_match(a, ck)))
        {
            words.push(t.name.to_string());
            words.push(noun.first.to_string());
        } else if let Some(p) = noun.params.iter().find(|p| p.expects_value() && p.names().any(|n| prefix_match(n, ck))) {
            words.push(p.name.to_string());
        } else {
            return None;
        }
        return Some(replace(words, true));
    }
    let mut used: Vec<&str> = Vec::new();
    let mut i = k;
    while i < before.len() {
        let t = before[i];
        if let Some(p) = noun.param(t) {
            used.push(p.name);
            if let Some((_, v)) = t.split_once('=') {
                words.push(format!("{}={}", p.name, v));
            } else {
                words.push(p.name.to_string());
                if let Some(nx) = before.get(i + 1) {
                    if noun.param(nx).is_none() && noun.target(nx).is_none() {
                        words.push(nx.to_string());
                        i += 1;
                    }
                }
            }
        } else {
            words.push(t.to_string());
        }
        i += 1;
    }
    let ck = key(current);
    if let Some(p) = noun.param(current).filter(|_| !ck.is_empty()) {
        words.push(p.name.to_string());
    } else if let Some(p) =
        noun.params.iter().find(|p| p.expects_value() && !used.contains(&p.name) && p.names().any(|n| prefix_match(n, ck)))
    {
        words.push(p.name.to_string());
    } else if current.is_empty() {
        match noun.params.iter().find(|p| p.expects_value() && !used.contains(&p.name)) {
            Some(p) => words.push(p.name.to_string()),
            None => return if head != noun.name { Some(replace(words, false)) } else { None },
        }
    } else if head != noun.name {
        return Some(replace(words, false));
    } else {
        return None;
    }
    let _ = noun.param_named(noun.first);
    Some(replace(words, true))
}

fn phrase(core: &AppCore, input: &str) -> Option<Completion> {
    let lead = input.len() - input.trim_start().len();
    let toks: Vec<&str> = input.split_whitespace().collect();
    if toks.len() != 1 {
        return None;
    }
    let typed = toks[0];
    let pitch = Pitch::parse(typed)?;
    let row = core.timeline.last_phrase()?;
    let ph = row.phrase()?;
    let first = ph.specs.first()?;
    let delta = (pitch.pitch_class() - first.root.pitch_class()).rem_euclid(12);
    let jins = match (first.jins.as_str(), delta) {
        ("Bayati", 10) => "rast",
        ("Minor", 3) | ("Aeolian", 3) => "major",
        _ => return None,
    };
    let rhythm = row.source.split_whitespace().filter(|t| t.bytes().all(|b| b.is_ascii_digit())).last()?;
    let mut s = format!("{}{} {} {}", &input[..lead], typed, jins, rhythm);
    if ph.repeat > 1 {
        s.push_str(&format!(" r{}", ph.repeat));
    }
    Some(Completion::set(s))
}

fn has_mq_ext(name: &str) -> bool {
    match name.rfind('.') {
        Some(i) => i > 0 && &name[i + 1..] == "mq",
        None => false,
    }
}

fn list_dir(dir: &Path, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if !is_dir && has_mq_ext(&name) && name.starts_with(prefix) {
                out.push(name);
            }
        }
    }
    out
}

fn walk(dir: &Path, rel: &str, prefix: &str, out: &mut Vec<(String, String)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut subdirs = Vec::new();
    for e in rd.flatten() {
        let Ok(name) = e.file_name().into_string() else { continue };
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let path = if rel.is_empty() { name.clone() } else { format!("{}/{}", rel, name) };
        if is_dir {
            if !name.starts_with('.') && name != "target" {
                subdirs.push((e.path(), path));
            }
        } else if has_mq_ext(&name) && name.starts_with(prefix) {
            out.push((path, name));
        }
    }
    for (p, r) in subdirs {
        walk(&p, &r, prefix, out);
    }
}

fn common_prefix(items: &[String]) -> String {
    let mut p = items.first().cloned().unwrap_or_default();
    for s in &items[1..] {
        while !s.starts_with(&p) {
            p.pop();
        }
    }
    p
}

fn session_path(input: &str, cwd: &Path) -> Option<Completion> {
    let lead = input.len() - input.trim_start().len();
    let t = &input[lead..];
    let wend = t.find(char::is_whitespace).unwrap_or(t.len());
    let word = &t[..wend];
    if word != "save" && word != "load" {
        return None;
    }
    let after = &t[wend..];
    let partial = after.trim_start();
    let before_partial = &input[..input.len() - partial.len()];
    let (candidates, names): (Vec<String>, Vec<String>) = if word == "load" && !partial.contains('/') {
        let mut found = Vec::new();
        walk(cwd, "", partial, &mut found);
        found.into_iter().unzip()
    } else {
        let (dir_text, file_prefix) = match partial.rfind('/') {
            Some(i) => (&partial[..i], &partial[i + 1..]),
            None => (".", partial),
        };
        let dir = if dir_text.is_empty() { Path::new("/").to_path_buf() } else { cwd.join(dir_text) };
        let bare = dir_text == "." || partial.starts_with("./") && !partial[2..].contains('/');
        let names = if file_prefix.is_empty() { Vec::new() } else { list_dir(&dir, file_prefix) };
        let c: Vec<String> =
            names.iter().map(|n| if bare { n.clone() } else { format!("{}/{}", dir_text, n) }).collect();
        (c, names)
    };
    let mut pairs: Vec<(String, String)> = candidates.into_iter().zip(names).collect();
    pairs.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    pairs.dedup_by(|a, b| a.0 == b.0);
    let base = if after.is_empty() { format!("{} ", before_partial) } else { before_partial.to_string() };
    match pairs.len() {
        0 => Some(Completion::msg("✗ no .mq matches".to_string())),
        1 => Some(Completion::set(format!("{}{}", base, pairs[0].0))),
        _ => {
            let keys: Vec<String> = if word == "load" && !partial.contains('/') {
                pairs.iter().map(|p| p.1.clone()).collect()
            } else {
                pairs.iter().map(|p| p.0.clone()).collect()
            };
            let cp = common_prefix(&keys);
            let list = pairs.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join("  ");
            let input = if cp.len() > partial.len() { Some(format!("{}{}", base, cp)) } else { None };
            Some(Completion { input, message: Msg::Set(format!("{}: {}", word, list)) })
        }
    }
}
