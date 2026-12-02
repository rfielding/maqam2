//! The command parser (`commands.md` 2-4, 8): one trimmed part becomes a [`Command`] or a
//! parse error (which stops the line). Execution is in [`crate::app`].

use crate::nam_cmd::{parse_nam, NamCommand};
use crate::num::{parse_f32, parse_int, parse_uint, short32};
use crate::phrase::{parse_phrase, parse_spec, ParsedPhrase, Spec, MAX_SPECS};
use crate::settings::{parse_fx, parse_sym, parse_vcf, Bus, FxChange, SymCmd, ValueChange, VcfChange};
use crate::tuning::{parse_ratio, valid_jins_name, Pitch, Ratio, Registry, MAX_JINS_RATIOS};

/// LLM providers (`services.md` 3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    ChatGpt,
    Claude,
}

impl Provider {
    /// `chatgpt` or `claude` (messages).
    pub fn name(self) -> &'static str {
        match self {
            Provider::ChatGpt => "chatgpt",
            Provider::Claude => "claude",
        }
    }

    /// `openai` or `anthropic` (the event log's `Prompt.provider`).
    pub fn log_name(self) -> &'static str {
        match self {
            Provider::ChatGpt => "openai",
            Provider::Claude => "anthropic",
        }
    }
}

/// An id reference as resolved later against the timeline (`commands.md` 6.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdRef {
    Start,
    Int(i64),
}

/// An id reference with its text as typed (for messages).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefTok {
    pub value: IdRef,
    pub text: String,
}

impl RefTok {
    fn parse(t: &str, allow_start: bool) -> Option<RefTok> {
        if allow_start && t.eq_ignore_ascii_case("start") {
            return Some(RefTok { value: IdRef::Start, text: t.to_string() });
        }
        parse_int(t).map(|v| RefTok { value: IdRef::Int(v), text: t.to_string() })
    }
}

/// A parsed jump.
#[derive(Clone, Debug, PartialEq)]
pub struct JumpCmd {
    pub to: RefTok,
    /// The failure address: an INT with its text.
    pub fail: Option<RefTok>,
    /// 0 = always.
    pub times: u64,
}

/// Master or bus volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VolCmd {
    Master(f32),
    Bus(Bus, f32),
}

/// A parsed command.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Quit,
    Help,
    Clear,
    Rotate,
    Stop,
    TogglePause,
    /// `z <ref>` / `start`.
    Queue(RefTok),
    Record(u64),
    Sym(SymCmd),
    Jump(JumpCmd),
    Edit { id: RefTok, inner: Box<Command> },
    Insert { at: RefTok, inner: Box<Command> },
    Move { id: RefTok, down: bool },
    Bpm(ValueChange),
    Sustain(ValueChange),
    Tuneto(Pitch),
    Vcf(VcfChange),
    Fx(FxChange),
    Nam(NamCommand),
    Vol(VolCmd),
    Dry(f32),
    DeleteRows(Vec<RefTok>),
    ListJins,
    /// The specs and the label (spec sources joined by `, `).
    Audition { specs: Vec<Spec>, label: String },
    Create { name: String, ratios: Vec<Ratio> },
    DeleteJins(String),
    Save(Option<String>),
    Load(String),
    Phrase(ParsedPhrase),
    AskLlm { provider: Provider, prompt: String },
}

/// How an LLM edit treats a command (`services.md` 3.12 step 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LlmClass {
    Allowed,
    /// A NAM command other than `nam tone3000` / `nam pin`.
    NamRefused,
    Refused,
}

impl Command {
    /// The allowlist of LLM edits.
    pub fn llm_class(&self) -> LlmClass {
        match self {
            Command::Phrase(_)
            | Command::Create { .. }
            | Command::DeleteJins(_)
            | Command::Jump(_)
            | Command::Insert { .. }
            | Command::Edit { .. }
            | Command::DeleteRows(_)
            | Command::Move { .. }
            | Command::Rotate
            | Command::Stop
            | Command::Bpm(_)
            | Command::Sustain(_)
            | Command::Vcf(_)
            | Command::Fx(_)
            | Command::Sym(_) => LlmClass::Allowed,
            Command::Nam(NamCommand::Tone3000 { .. }) | Command::Nam(NamCommand::Pin { .. }) => LlmClass::Allowed,
            Command::Nam(_) => LlmClass::NamRefused,
            _ => LlmClass::Refused,
        }
    }

    /// Whether the command takes a timeline id when it succeeds (`services.md` 3.13).
    pub fn consumes_id(&self) -> bool {
        match self {
            Command::Phrase(_)
            | Command::Jump(_)
            | Command::Insert { .. }
            | Command::Stop
            | Command::Sym(_)
            | Command::Bpm(_)
            | Command::Sustain(_)
            | Command::Vcf(_)
            | Command::Fx(_) => true,
            Command::Nam(n) => n.schedulable(),
            _ => false,
        }
    }

    /// Whether this command is accepted after `i`/`edit` (`commands.md` 8.10).
    fn insertable(&self) -> bool {
        matches!(
            self,
            Command::Phrase(_)
                | Command::Jump(_)
                | Command::Bpm(_)
                | Command::Sustain(_)
                | Command::Vcf(_)
                | Command::Fx(_)
                | Command::Vol(_)
                | Command::Dry(_)
                | Command::Sym(_)
                | Command::Nam(_)
        )
    }
}

/// Split a first token into its leading ASCII-letter run and the rest.
pub fn split_alpha(t0: &str) -> (&str, &str) {
    let n = t0.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
    t0.split_at(n)
}

/// The text after the first token, trimmed.
pub fn after_first_token(part: &str) -> &str {
    let p = part.trim_start();
    match p.find(char::is_whitespace) {
        Some(i) => p[i..].trim(),
        None => "",
    }
}

/// Split at single whitespace characters into at most 3 pieces (`commands.md` 8.10).
fn split3(part: &str) -> (String, Option<String>, Option<String>) {
    let mut it = part.splitn(3, char::is_whitespace);
    let a = it.next().unwrap_or("").to_string();
    let b = it.next().map(|s| s.to_string());
    let c = it.next().map(|s| s.to_string());
    (a, b, c)
}

/// Words that are parsed as `sym` heads.
pub fn is_sym_head(al: &str) -> bool {
    matches!(al, "sym" | "sympathetics" | "tanbura" | "tambura")
}

/// VCF heads (alpha only).
pub fn is_vcf_head(al: &str) -> bool {
    matches!(al, "vcf" | "filter" | "filt" | "cut" | "cutoff" | "res" | "q" | "drive" | "drv")
}

/// Effect heads (alpha only).
pub fn is_fx_head(al: &str) -> bool {
    matches!(al, "fx" | "flanger" | "flange" | "chorus" | "choir" | "reverb" | "rev" | "delay" | "pingpong" | "cab" | "cabinet")
}

const USAGE_INSERT_GLUED: &str = "usage: i<pos> <phrase|j target times|bpm n|s n>";
const USAGE_INSERT: &str = "usage: i <pos> <phrase|j target times|bpm n|s n>";
const USAGE_EDIT: &str = "usage: edit <id> <phrase|j target [times]|bpm n|s n>";
/// Nesting bound of `edit`/`i` (`commands.md` 3.1).
pub const MAX_NESTING: usize = 64;

/// Parse a trimmed, non-empty part (`commands.md` 3).
pub fn parse_part(part: &str, reg: &Registry) -> Result<Command, String> {
    parse_at(part.trim(), reg, 0)
}

fn starts_nested(text: &str) -> bool {
    let t0 = text.split_whitespace().next().unwrap_or("");
    let (alpha, _) = split_alpha(t0);
    let al = alpha.to_ascii_lowercase();
    al == "edit" || al == "i"
}

fn parse_at(part: &str, reg: &Registry, depth: usize) -> Result<Command, String> {
    // 1. LLM prompt
    if let Some(ci) = part.find(':') {
        let head = part[..ci].trim().to_ascii_lowercase();
        let provider = match head.as_str() {
            "chatgpt" | "gpt" | "openai" => Some(Provider::ChatGpt),
            "claude" | "anthropic" => Some(Provider::Claude),
            _ => None,
        };
        if let Some(provider) = provider {
            let prompt = part[ci + 1..].trim();
            if prompt.is_empty() {
                return Err("type a question after the colon, like chatgpt: how do i set a vcf filter?".to_string());
            }
            return Ok(Command::AskLlm { provider, prompt: prompt.to_string() });
        }
    }
    // 2. exact keywords
    match part {
        "q" | "quit" => return Ok(Command::Quit),
        "?" | "help" => return Ok(Command::Help),
        "clear" => return Ok(Command::Clear),
        "rot" => return Ok(Command::Rotate),
        "stop" => return Ok(Command::Stop),
        "sym" | "sympathetics" | "tanbura" | "tambura" | "sym on" | "sympathetics on" | "tanbura on" | "tambura on" => {
            return Ok(Command::Sym(SymCmd::On(true)))
        }
        "sym off" | "sympathetics off" | "tanbura off" | "tambura off" => return Ok(Command::Sym(SymCmd::On(false))),
        "start" => return Ok(Command::Queue(RefTok { value: IdRef::Start, text: "start".to_string() })),
        "pause" => return Ok(Command::TogglePause),
        "m" => return Ok(Command::Record(1)),
        _ => {}
    }
    let toks: Vec<&str> = part.split_whitespace().collect();
    let t0 = toks.first().copied().unwrap_or("");
    let (alpha, rest0) = split_alpha(t0);
    let al = alpha.to_ascii_lowercase();
    let args = if toks.is_empty() { &toks[..] } else { &toks[1..] };
    // 3. record
    let t0l = t0.to_ascii_lowercase();
    if t0l.starts_with('m') && !t0l.starts_with("ma") {
        let tail = &t0l[1..];
        let n = if !tail.is_empty() { parse_uint(tail) } else { args.first().and_then(|t| parse_uint(t)) };
        let n = n.unwrap_or(1).max(1);
        return Ok(Command::Record(n));
    }
    // 4. sym
    if is_sym_head(&al) {
        return parse_sym(args).map(Command::Sym);
    }
    match al.as_str() {
        "z" => {
            let r = if !rest0.is_empty() { Some(rest0) } else { args.first().copied() };
            return match r {
                None => Ok(Command::TogglePause),
                Some(t) => RefTok::parse(t, true).map(Command::Queue).ok_or_else(|| "usage: z [phrase-id]".to_string()),
            };
        }
        "j" => return parse_jump(rest0, &toks).map(Command::Jump),
        "edit" => {
            let (_, idp, restp) = split3(part);
            let id = idp.as_deref().and_then(|t| RefTok::parse(t, false)).ok_or_else(|| USAGE_EDIT.to_string())?;
            let rest = restp.as_deref().map(str::trim).unwrap_or("");
            if rest.is_empty() {
                return Err(USAGE_EDIT.to_string());
            }
            let inner = parse_inner(rest, reg, depth, "unsupported command after edit")?;
            return Ok(Command::Edit { id, inner: Box::new(inner) });
        }
        "up" | "down" => {
            let down = al == "down";
            let usage = if down { "usage: down <id>" } else { "usage: up <id>" };
            let id = args.first().and_then(|t| RefTok::parse(t, false)).ok_or_else(|| usage.to_string())?;
            return Ok(Command::Move { id, down });
        }
        "i" => {
            let (at, rest) = if !rest0.is_empty() {
                let at = RefTok::parse(rest0, false).ok_or_else(|| USAGE_INSERT_GLUED.to_string())?;
                (at, after_first_token(part).to_string())
            } else {
                let (_, refp, restp) = split3(part);
                let at = refp.as_deref().and_then(|t| RefTok::parse(t, false)).ok_or_else(|| USAGE_INSERT.to_string())?;
                (at, restp.as_deref().map(str::trim).unwrap_or("").to_string())
            };
            if rest.is_empty() {
                return Err(USAGE_INSERT.to_string());
            }
            let inner = parse_inner(&rest, reg, depth, "unsupported command after insert")?;
            return Ok(Command::Insert { at, inner: Box::new(inner) });
        }
        "bpm" => {
            let v = args.first().and_then(|t| ValueChange::parse(t));
            return v.map(Command::Bpm).ok_or_else(|| "usage: bpm <tempo|*k|/k|+n|-n>".to_string());
        }
        "tuneto" => {
            let t = args.first().ok_or_else(|| "type a pitch after tuneto, like tuneto c or tuneto b-".to_string())?;
            let p = Pitch::parse(t)
                .ok_or_else(|| format!("unknown pitch '{}'; type a pitch like c, d, a, or b- after tuneto", t))?;
            return Ok(Command::Tuneto(p));
        }
        _ => {}
    }
    if (al == "s" || al == "sus") && rest0.is_empty() {
        let v = args.first().and_then(|t| ValueChange::parse(t));
        return v.map(Command::Sustain).ok_or_else(|| "usage: s <secs|*k|/k|+n|-n>".to_string());
    }
    if is_vcf_head(&al) && rest0.is_empty() {
        return parse_vcf(&al, args).map(Command::Vcf);
    }
    if is_fx_head(&al) && rest0.is_empty() {
        return parse_fx(&al, args).map(Command::Fx);
    }
    match al.as_str() {
        "nam" => return parse_nam(after_first_token(part)).map(Command::Nam),
        "vol" => return parse_vol(rest0, args).map(Command::Vol),
        "dry" => {
            let t = args.first().ok_or_else(|| "usage: dry <0..100>".to_string())?;
            let body = t.trim_end_matches('%');
            let p = parse_f32(body).ok_or_else(|| format!("bad dry percentage '{}'", t))?;
            if !(0.0..=100.0).contains(&p) {
                return Err(format!("dry {} out of range 0–100", short32(p)));
            }
            return Ok(Command::Dry(p));
        }
        "x" => {
            let mut refs = Vec::new();
            if !rest0.is_empty() {
                refs.push(RefTok::parse(rest0, true).ok_or_else(|| "usage: x<N> [N …]".to_string())?);
            }
            for t in args {
                refs.push(RefTok::parse(t, false).ok_or_else(|| format!("bad id '{}'", t))?);
            }
            if refs.is_empty() {
                return Err("usage: x<N>".to_string());
            }
            return Ok(Command::DeleteRows(refs));
        }
        _ => {}
    }
    if part == "ls" {
        return Ok(Command::ListJins);
    }
    match al.as_str() {
        "audition" => return parse_audition(after_first_token(part), reg),
        "create" => {
            let name = args.first().ok_or_else(|| "usage: create <Name> <ratios…>".to_string())?;
            if !valid_jins_name(name) {
                return Err(format!(
                    "jins name '{}' must be 2 to 32 letters, digits, - or _, starting with a letter",
                    name
                ));
            }
            let mut ratios = Vec::new();
            for t in &args[1..] {
                ratios.push(parse_ratio(t).ok_or_else(|| format!("bad ratio '{}'", t))?);
            }
            if ratios.is_empty() {
                return Err("need at least one ratio".to_string());
            }
            if ratios.len() > MAX_JINS_RATIOS {
                return Err("a jins has at most 64 ratios".to_string());
            }
            return Ok(Command::Create { name: name.to_string(), ratios });
        }
        "delete" => {
            let name = args.first().ok_or_else(|| "usage: delete <Name>".to_string())?;
            return Ok(Command::DeleteJins(name.to_string()));
        }
        "save" => {
            let p = after_first_token(part);
            return Ok(Command::Save(if p.is_empty() { None } else { Some(p.to_string()) }));
        }
        "load" => {
            let p = after_first_token(part);
            if p.is_empty() {
                return Err("usage: load <path>".to_string());
            }
            return Ok(Command::Load(p.to_string()));
        }
        _ => {}
    }
    parse_phrase(part, reg).map(Command::Phrase)
}

fn parse_inner(rest: &str, reg: &Registry, depth: usize, unsupported: &str) -> Result<Command, String> {
    if depth >= MAX_NESTING && starts_nested(rest) {
        return Err(unsupported.to_string());
    }
    let inner = parse_at(rest, reg, depth + 1)?;
    if !inner.insertable() {
        return Err(unsupported.to_string());
    }
    Ok(inner)
}

fn parse_jump(rest0: &str, toks: &[&str]) -> Result<JumpCmd, String> {
    let usage = || "usage: j <pos> [times]".to_string();
    let (to_text, b) = if !rest0.is_empty() { (Some(rest0), 1) } else { (toks.get(1).copied(), 2) };
    let to = to_text.and_then(|t| RefTok::parse(t, true)).ok_or_else(usage)?;
    let mut fail = None;
    let times_idx;
    if toks.get(b).map(|t| t.eq_ignore_ascii_case("else")).unwrap_or(false) {
        let f = toks.get(b + 1).ok_or_else(|| "usage: j <success> else <fail> [times]".to_string())?;
        let fr = RefTok::parse(f, false).ok_or_else(|| "bad jump failure address".to_string())?;
        fail = Some(fr);
        times_idx = b + 2;
    } else {
        times_idx = b;
    }
    let times = match toks.get(times_idx) {
        None => 1,
        Some(t) => {
            let l = t.to_lowercase();
            if l == "always" || l == "forever" || l == "∞" {
                0
            } else {
                let n = parse_uint(t).ok_or_else(|| "jump times must be a number or `always`".to_string())?;
                if n > 10000 {
                    return Err(format!("jump times {} is too many; use at most 10000, or always", n));
                }
                n
            }
        }
    };
    Ok(JumpCmd { to, fail, times })
}

fn parse_vol(rest0: &str, args: &[&str]) -> Result<VolCmd, String> {
    if args.len() == 2 {
        let bus = Bus::parse(args[0]).ok_or_else(|| {
            format!("unknown volume target '{}'; use all, mic, bass, kanun, drums, or sym", args[0])
        })?;
        let v = parse_f32(args[1]).ok_or_else(|| format!("bad volume '{}'", args[1]))?;
        if !(0.0..=2.0).contains(&v) {
            return Err(format!("vol {} {} out of range 0–2", bus.name(), short32(v)));
        }
        return Ok(VolCmd::Bus(bus, v));
    }
    let v = if !rest0.is_empty() {
        parse_f32(rest0).unwrap_or(1.0)
    } else if args.is_empty() {
        1.0
    } else if args.len() == 1 {
        parse_f32(args[0]).ok_or_else(|| format!("bad volume '{}'", args[0]))?
    } else {
        return Err("usage: vol <0..2> | vol <all|mic|bass|kanun|drums|sym> <0..2>".to_string());
    };
    if !(0.0..=2.0).contains(&v) {
        return Err(format!("vol {} out of range 0–2", short32(v)));
    }
    Ok(VolCmd::Master(v))
}

fn parse_audition(text: &str, reg: &Registry) -> Result<Command, String> {
    if text.is_empty() {
        return Err("usage: audition <Name> | audition <root> <Name> [, <root> <Name> ...]".to_string());
    }
    let first = text.split_whitespace().next().unwrap_or("");
    let specs = if Pitch::parse(first).is_some() {
        let pieces: Vec<&str> = text.split(',').collect();
        // commands.md 8.24: the 8-spec bound applies to audition, before any piece is parsed.
        if pieces.len() > MAX_SPECS {
            return Err("a phrase stacks at most 8 ajnas".to_string());
        }
        let mut specs = Vec::new();
        for p in pieces {
            specs.push(parse_spec(p, reg)?);
        }
        specs
    } else {
        let (name, ratios) = reg.lookup(text).ok_or_else(|| format!("unknown maqam '{}'", text))?;
        vec![Spec {
            root: Pitch { letter: b'd', accidental: 0, octave: 4 },
            jins: name.to_string(),
            ratios: ratios.to_vec(),
            rhythm: None,
            source: format!("d {}", name),
        }]
    };
    let label = specs.iter().map(|s| s.source.as_str()).collect::<Vec<_>>().join(", ");
    Ok(Command::Audition { specs, label })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Result<Command, String> {
        parse_part(s, &Registry::builtins())
    }

    #[test]
    fn keywords_and_heads() {
        assert_eq!(p("q").unwrap(), Command::Quit);
        assert_eq!(p("Q").unwrap_err(), crate::settings::USAGE_VCF);
        assert_eq!(p("QUIT").unwrap_err(), "unknown pitch 'QUIT'");
        assert_eq!(p("Stop").unwrap_err(), "unknown pitch 'Stop'");
        assert_eq!(p("help me").unwrap_err(), "unknown pitch 'help'");
        assert_eq!(p("SYM").unwrap(), Command::Sym(SymCmd::On(true)));
        assert_eq!(p("sym  on").unwrap(), Command::Sym(SymCmd::On(true)));
        assert_eq!(p("m3").unwrap(), Command::Record(3));
        assert_eq!(p("M 2").unwrap(), Command::Record(2));
        assert_eq!(p("mute").unwrap(), Command::Record(1));
        assert_eq!(p("mic").unwrap(), Command::Record(1));
        assert_eq!(p("m0").unwrap(), Command::Record(1));
        assert!(matches!(p("major x"), Err(_)));
        assert_eq!(p("bpm120").unwrap_err(), "usage: bpm <tempo|*k|/k|+n|-n>");
        assert_eq!(p("cut100").unwrap_err(), "unknown pitch 'cut100'");
        assert_eq!(p("s1").unwrap_err(), "unknown pitch 's1'");
        assert!(matches!(p("x3").unwrap(), Command::DeleteRows(_)));
        assert!(matches!(p("BPM 120").unwrap(), Command::Bpm(_)));
        assert!(matches!(p("Vcf cut 800").unwrap(), Command::Vcf(_)));
        assert_eq!(p("zstart").unwrap_err(), "unknown pitch 'zstart'");
        assert!(matches!(p("Claude :hi").unwrap(), Command::AskLlm { provider: Provider::Claude, .. }));
        assert_eq!(p("claude:").unwrap_err(), "type a question after the colon, like chatgpt: how do i set a vcf filter?");
        assert_eq!(p("d bayati: x").unwrap_err(), crate::phrase::unknown_maqam("bayati:"));
        assert!(matches!(p("nam3 x").unwrap(), Command::Nam(NamCommand::Load(ref v)) if v == "x"));
    }

    #[test]
    fn jumps() {
        let j = |s: &str| match p(s) {
            Ok(Command::Jump(j)) => Ok(j),
            Ok(o) => panic!("{:?}", o),
            Err(e) => Err(e),
        };
        assert_eq!(j("j 2 x").unwrap_err(), "jump times must be a number or `always`");
        assert_eq!(j("j x 2").unwrap_err(), "usage: j <pos> [times]");
        assert_eq!(j("j").unwrap_err(), "usage: j <pos> [times]");
        assert_eq!(j("j 2 20000").unwrap_err(), "jump times 20000 is too many; use at most 10000, or always");
        assert_eq!(j("j 2 else").unwrap_err(), "usage: j <success> else <fail> [times]");
        assert_eq!(j("j 2 else start").unwrap_err(), "bad jump failure address");
        assert_eq!(j("j start 2").unwrap().to.value, IdRef::Start);
        assert_eq!(j("j2 3").unwrap().times, 3);
        assert_eq!(j("j 3 ∞").unwrap().times, 0);
        assert_eq!(j("j 3 ALWAYS").unwrap().times, 0);
        assert_eq!(j("j 3 else 5 always").unwrap().fail.unwrap().text, "5");
    }

    #[test]
    fn insert_edit_nesting() {
        assert_eq!(p("i  0 bpm 100").unwrap_err(), "usage: i <pos> <phrase|j target times|bpm n|s n>");
        assert_eq!(p("i 0 stop").unwrap_err(), "unsupported command after insert");
        assert_eq!(p("i start bpm 90").unwrap_err(), "usage: i <pos> <phrase|j target times|bpm n|s n>");
        assert_eq!(p("i-x bpm 90").unwrap_err(), "usage: i<pos> <phrase|j target times|bpm n|s n>");
        assert!(matches!(p("i0 vol mic 0.25").unwrap(), Command::Insert { .. }));
        assert_eq!(p("edit 0 tuneto a").unwrap_err(), "unsupported command after edit");
        assert_eq!(p("edit 0").unwrap_err(), "usage: edit <id> <phrase|j target [times]|bpm n|s n>");
        assert_eq!(p("edit 2 xyz").unwrap_err(), "unknown pitch 'xyz'");
        assert_eq!(p("i 0 edit 0 d bayati").unwrap_err(), "unsupported command after insert");
        let deep = "i 0 ".repeat(1000) + "d bayati";
        assert_eq!(p(&deep).unwrap_err(), "unsupported command after insert");
        assert!(matches!(p("i 0 nam ls").unwrap(), Command::Insert { .. }));
    }

    #[test]
    fn vol_dry_x() {
        assert_eq!(p("vol 3").unwrap_err(), "vol 3 out of range 0–2");
        assert_eq!(p("vol foo 1").unwrap_err(), "unknown volume target 'foo'; use all, mic, bass, kanun, drums, or sym");
        assert_eq!(p("vol 1 2 3").unwrap_err(), "usage: vol <0..2> | vol <all|mic|bass|kanun|drums|sym> <0..2>");
        assert_eq!(p("vol nan").unwrap_err(), "vol NaN out of range 0–2");
        assert_eq!(p("vol").unwrap(), Command::Vol(VolCmd::Master(1.0)));
        assert_eq!(p("vol0.5.5").unwrap(), Command::Vol(VolCmd::Master(1.0)));
        assert_eq!(p("vol0.5").unwrap(), Command::Vol(VolCmd::Master(0.5)));
        assert_eq!(p("vol kick 2").unwrap(), Command::Vol(VolCmd::Bus(Bus::Drums, 2.0)));
        assert_eq!(p("dry 101").unwrap_err(), "dry 101 out of range 0–100");
        assert_eq!(p("dry abc%").unwrap_err(), "bad dry percentage 'abc%'");
        assert_eq!(p("dry 25%%").unwrap(), Command::Dry(25.0));
        assert_eq!(p("x bayati").unwrap_err(), "bad id 'bayati'");
        assert_eq!(p("x").unwrap_err(), "usage: x<N>");
        assert_eq!(p("x3x").unwrap_err(), "usage: x<N> [N …]");
    }

    #[test]
    fn jins_commands() {
        let reg = Registry::builtins();
        let e = |s: &str| parse_part(s, &reg).unwrap_err();
        assert_eq!(e("create"), "usage: create <Name> <ratios…>");
        assert_eq!(e("create x 1/1"), "jins name 'x' must be 2 to 32 letters, digits, - or _, starting with a letter");
        assert_eq!(e("create x 0/1"), "jins name 'x' must be 2 to 32 letters, digits, - or _, starting with a letter");
        assert_eq!(e("create Qq 1/0"), "bad ratio '1/0'");
        assert_eq!(e("create Qq 9/8 x"), "bad ratio 'x'");
        assert_eq!(e("create Qq"), "need at least one ratio");
        let many = format!("create Qq {}", vec!["1/1"; 65].join(" "));
        assert_eq!(e(&many), "a jins has at most 64 ratios");
        assert_eq!(e("create 9z 1/1"), "jins name '9z' must be 2 to 32 letters, digits, - or _, starting with a letter");
        assert_eq!(e("delete"), "usage: delete <Name>");
        assert_eq!(e("load"), "usage: load <path>");
        assert_eq!(parse_part("save", &reg).unwrap(), Command::Save(None));
        assert_eq!(e("audition"), "usage: audition <Name> | audition <root> <Name> [, <root> <Name> ...]");
        assert_eq!(e("audition xx"), "unknown maqam 'xx'");
        match parse_part("audition bayati", &reg).unwrap() {
            Command::Audition { label, .. } => assert_eq!(label, "d Bayati"),
            o => panic!("{:?}", o),
        }
        match parse_part("audition d saba, b- saba", &reg).unwrap() {
            Command::Audition { label, .. } => assert_eq!(label, "d saba, b- saba"),
            o => panic!("{:?}", o),
        }
    }
}
