//! Session files: writing MAQAM_SESSION_V3 and reading V3, V2 and V1 (`timeline.md` 7).
//! Pure text in, text out; disk IO is the caller's ([`crate::app`]).

use std::collections::HashSet;

use crate::command::{is_fx_head, is_vcf_head, parse_part, Command, IdRef, VolCmd};
use crate::num::{parse_f64, parse_uint, short64};
use crate::phrase::{repeat_too_many, DEFAULT_RHYTHM, MAX_REPEAT};
use crate::settings::{Bus, FxSettings, SymCmd, ValueChange, VcfBank, VcfChange, Wave};
use crate::timeline::{jump_source, phrase_row, sym_source, Control, Id, Row, RowKind, MAX_ID, MAX_ROWS};
use crate::tuning::{ratios_text, Registry, Tuning};

/// The three headers.
pub const HEADER_V3: &str = "MAQAM_SESSION_V3";
pub const HEADER_V2: &str = "MAQAM_SESSION_V2";
pub const HEADER_V1: &str = "MAQAM_SESSION_V1";

/// Escape a source for a record (`timeline.md` 7.2).
pub fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('|', "\\|").replace('\n', "\\n")
}

/// Split a record at unescaped `|`, unescaping `\n`, `\|` and `\\` (`timeline.md` 7.4).
pub fn split_record(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.peek() {
                Some('n') => {
                    it.next();
                    fields.last_mut().unwrap().push('\n');
                }
                Some('|') => {
                    it.next();
                    fields.last_mut().unwrap().push('|');
                }
                Some('\\') => {
                    it.next();
                    fields.last_mut().unwrap().push('\\');
                }
                _ => fields.last_mut().unwrap().push('\\'),
            },
            '|' => fields.push(String::new()),
            c => fields.last_mut().unwrap().push(c),
        }
    }
    fields
}

/// Write the V3 text of a timeline (`timeline.md` 7.2).
pub fn write_v3(rows: &[Row], registry: &Registry) -> String {
    let mut out = String::from(HEADER_V3);
    out.push('\n');
    for (name, ratios) in registry.custom_entries() {
        out.push_str(&format!("create {} {}\n", name, ratios_text(ratios, " ")));
    }
    for r in rows {
        let line = match &r.kind {
            RowKind::Jump { target, fail: None, times } => format!("J|{}|{}|{}", r.id, target, times),
            RowKind::Jump { target, fail: Some(f), times } => format!("J|{}|{}|{}|{}", r.id, target, f, times),
            RowKind::Phrase(p) => format!("P|{}|{}|{}", r.id, p.repeat, escape(&r.source)),
            RowKind::Control(Control::Stop) => format!("T|{}|stop", r.id),
            RowKind::Control(Control::Bpm(v)) => format!("B|{}|{}", r.id, short64(*v)),
            RowKind::Control(Control::Sustain(v)) => format!("S|{}|{}", r.id, short64(*v)),
            _ => format!("{}|{}|{}", r.letter(), r.id, escape(&r.source)),
        };
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// The load error of a session file that is not valid UTF-8 (`timeline.md` 7.3; the hooks'
/// `maqam-live: could not load <path>: stream did not contain valid UTF-8`, `terminal.md` 1.5).
pub const NOT_UTF8: &str = "stream did not contain valid UTF-8";

/// Why a session file gave no text (`timeline.md` 7.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// The file could not be opened or read: the OS error text (`commands.md` 1.1).
    Os(String),
    /// Read, but not valid UTF-8: a load error with the text [`NOT_UTF8`].
    NotUtf8,
}

/// Read a session file's text (`timeline.md` 7.3): the bytes, then UTF-8.
pub fn read_session_file(path: &str) -> Result<String, ReadError> {
    let bytes = std::fs::read(path).map_err(|e| ReadError::Os(crate::os_error_text(&e)))?;
    String::from_utf8(bytes).map_err(|_| ReadError::NotUtf8)
}

/// What a successful load produces; the App takes all of it (`timeline.md` 7.5).
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedSession {
    pub rows: Vec<Row>,
    pub next_id: Id,
    pub registry: Registry,
    pub last_rhythm: Vec<u8>,
    pub bpm: f64,
    pub sustain: f64,
    pub vcf: VcfBank,
    pub fx: FxSettings,
}

/// The App values a load starts from (V1 starts from the App's bpm, sustain, vcf, fx).
#[derive(Clone, Copy, Debug)]
pub struct LoadContext<'a> {
    pub tuning: &'a Tuning,
    pub bpm: f64,
    pub sustain: f64,
    pub vcf: VcfBank,
    pub fx: FxSettings,
}

struct Loader<'a> {
    tuning: &'a Tuning,
    reg: Registry,
    rows: Vec<Row>,
    remembered: Vec<u8>,
    bpm: f64,
    sustain: f64,
    vcf: VcfBank,
    fx: FxSettings,
    used: HashSet<Id>,
    reserved: HashSet<Id>,
    last_legacy: Id,
}

fn parse_id(s: &str) -> Option<Id> {
    let v = parse_uint(s.trim())?;
    if v > MAX_ID {
        None
    } else {
        Some(v)
    }
}

/// The plain control lines of `commands.md` 13 / `timeline.md` 7.4.
pub fn is_plain_control(line: &str) -> bool {
    if line.starts_with("bpm ") || line.starts_with("s ") || line.starts_with("sus ") {
        return true;
    }
    let w = line.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    is_vcf_head(&w) || is_fx_head(&w) || w == "sym"
}

impl<'a> Loader<'a> {
    fn new(ctx: &LoadContext<'a>, from_app: bool) -> Loader<'a> {
        let (bpm, sustain, vcf, fx) =
            if from_app { (ctx.bpm, ctx.sustain, ctx.vcf, ctx.fx) } else { (120.0, 1.25, VcfBank::default(), FxSettings::default()) };
        Loader {
            tuning: ctx.tuning,
            reg: Registry::builtins(),
            rows: Vec::new(),
            remembered: DEFAULT_RHYTHM.to_vec(),
            bpm,
            sustain,
            vcf,
            fx,
            used: HashSet::new(),
            reserved: HashSet::new(),
            last_legacy: 0,
        }
    }

    fn finish(self) -> LoadedSession {
        let next_id = self.rows.iter().map(|r| r.id + 1).max().unwrap_or(0);
        LoadedSession {
            rows: self.rows,
            next_id,
            registry: self.reg,
            last_rhythm: self.remembered,
            bpm: self.bpm,
            sustain: self.sustain,
            vcf: self.vcf,
            fx: self.fx,
        }
    }

    fn push(&mut self, row: Row) -> Result<(), String> {
        if self.rows.len() >= MAX_ROWS {
            return Err("the timeline holds at most 4096 entries".to_string());
        }
        self.used.insert(row.id);
        self.rows.push(row);
        Ok(())
    }

    fn check_room(&self) -> Result<(), String> {
        if self.rows.len() >= MAX_ROWS {
            Err("the timeline holds at most 4096 entries".to_string())
        } else {
            Ok(())
        }
    }

    fn legacy_id(&mut self) -> Id {
        let mut id = self.last_legacy;
        while self.reserved.contains(&id) || self.used.contains(&id) {
            id += 1;
        }
        self.last_legacy = id;
        id
    }

    fn create(&mut self, line: &str, expected: &str) -> Result<(), String> {
        match parse_part(line, &self.reg)? {
            Command::Create { name, ratios } => self.reg.create(&name, &ratios).map(|_| ()),
            _ => Err(expected.to_string()),
        }
    }

    /// A bpm/s/vcf/fx/sym command applied to the running values, as a row.
    fn control_row(&mut self, id: Id, cmd: &Command, line: &str) -> Result<Option<Row>, String> {
        Ok(Some(match cmd {
            Command::Bpm(vc) => {
                let v = vc.apply(self.bpm)?;
                if !(20.0..=400.0).contains(&v) {
                    return Err(format!("bpm {} out of range", short64(v)));
                }
                self.bpm = v;
                Row { id, source: format!("bpm {}", short64(v)), kind: RowKind::Control(Control::Bpm(v)) }
            }
            Command::Sustain(vc) => {
                let v = vc.apply(self.sustain)?;
                if !(0.05..=10.0).contains(&v) {
                    return Err(format!("sustain {}s out of range", short64(v)));
                }
                self.sustain = v;
                Row { id, source: format!("s {}", short64(v)), kind: RowKind::Control(Control::Sustain(v)) }
            }
            Command::Vcf(c) => {
                self.vcf.apply(c)?;
                Row { id, source: c.src(), kind: RowKind::Control(Control::Vcf(*c)) }
            }
            Command::Fx(c) => {
                self.fx.apply(c)?;
                Row { id, source: c.src(), kind: RowKind::Control(Control::Fx(*c)) }
            }
            Command::Sym(s) => Row { id, source: loaded_sym_source(s, line), kind: RowKind::Control(Control::Sym(*s)) },
            _ => return Ok(None),
        }))
    }

    fn phrase(&mut self, id: Id, source: &str, repeat_field: Option<u32>) -> Result<Row, String> {
        match parse_part(source, &self.reg)? {
            Command::Phrase(p) => {
                let repeat = repeat_field.unwrap_or(p.repeat);
                let (row, last) = phrase_row(id, source.to_string(), &p, repeat, &self.remembered, self.tuning, 4);
                self.remembered = last;
                Ok(row)
            }
            _ => Err("expected phrase command".to_string()),
        }
    }
}

/// The source kept for a loaded Y line.
fn loaded_sym_source(s: &SymCmd, line: &str) -> String {
    // timeline.md 7.4: a loaded lone-drive sym line keeps its key word (drive or gain), lowercased.
    let word = if line.split_whitespace().any(|t| t.eq_ignore_ascii_case("drive")) { "drive" } else { "gain" };
    sym_source(s, word)
}

/// Parse a session file's text (`timeline.md` 7.3-7.7). The error is the reason shown after
/// `load failed: `.
pub fn parse_session(text: &str, ctx: &LoadContext) -> Result<LoadedSession, String> {
    if text.is_empty() {
        return Err("empty file".to_string());
    }
    let lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    match lines[0].trim() {
        HEADER_V3 => parse_v3(&lines, ctx),
        HEADER_V2 => parse_v2(&lines, ctx),
        HEADER_V1 => parse_v1(&lines, ctx),
        _ => Err("bad header (expected MAQAM_SESSION_V3, MAQAM_SESSION_V2, or MAQAM_SESSION_V1)".to_string()),
    }
}

fn at(n: usize, e: String) -> String {
    format!("line {}: {}", n, e)
}

fn parse_v3(lines: &[&str], ctx: &LoadContext) -> Result<LoadedSession, String> {
    let mut ld = Loader::new(ctx, false);
    for raw in &lines[1..] {
        let f = split_record(raw.trim());
        if let Some(id) = f.get(1).and_then(|s| parse_id(s)) {
            ld.reserved.insert(id);
        }
    }
    for (i, raw) in lines.iter().enumerate().skip(1) {
        let n = i + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        v3_line(&mut ld, line).map_err(|e| at(n, e))?;
    }
    Ok(ld.finish())
}

fn v3_line(ld: &mut Loader, line: &str) -> Result<(), String> {
    if line.starts_with("create ") {
        return ld.create(line, "expected create line");
    }
    if line.starts_with("vol ") {
        return Ok(());
    }
    let first = line.split_whitespace().next().unwrap_or("");
    if first.eq_ignore_ascii_case("nam") {
        let cmd = parse_part(line, &ld.reg)?;
        return match cmd {
            Command::Nam(nc) if nc.schedulable() => {
                ld.check_room()?;
                let id = ld.legacy_id();
                let source = nc.row_source().unwrap_or_default();
                ld.push(Row { id, source, kind: RowKind::Nam(nc) })
            }
            Command::Nam(_) => Err(
                "NAM lines in .mq files can load, bypass, or set gain only; run import/search/list interactively".to_string(),
            ),
            _ => Err("expected nam line".to_string()),
        };
    }
    if is_plain_control(line) {
        let cmd = parse_part(line, &ld.reg)?;
        ld.check_room()?;
        let id = ld.legacy_id();
        return match ld.control_row(id, &cmd, line)? {
            Some(row) => ld.push(row),
            None => Err("expected control line".to_string()),
        };
    }
    let f = split_record(line);
    let id_field = f.get(1).ok_or_else(|| "missing id".to_string())?;
    let id = parse_id(id_field).ok_or_else(|| "bad id".to_string())?;
    if ld.used.contains(&id) {
        return Err(format!("duplicate id {}", id));
    }
    let malformed = || "malformed V3 record".to_string();
    let row = match (f[0].as_str(), f.len()) {
        ("T", 3) => {
            if f[2].trim() != "stop" {
                return Err(malformed());
            }
            Row { id, source: "stop".to_string(), kind: RowKind::Control(Control::Stop) }
        }
        // timeline.md 7.4: B/S/V numbers use the FLOAT grammar (nan/inf are numbers, then out of range).
        ("B", 3) => {
            let v = parse_f64(f[2].trim()).ok_or_else(|| "bad bpm".to_string())?;
            if !(20.0..=400.0).contains(&v) {
                return Err("bpm out of range".to_string());
            }
            ld.bpm = v;
            Row { id, source: format!("bpm {}", short64(v)), kind: RowKind::Control(Control::Bpm(v)) }
        }
        ("S", 3) => {
            let v = parse_f64(f[2].trim()).ok_or_else(|| "bad sustain".to_string())?;
            if !(0.05..=10.0).contains(&v) {
                return Err("sustain out of range".to_string());
            }
            ld.sustain = v;
            Row { id, source: format!("s {}", short64(v)), kind: RowKind::Control(Control::Sustain(v)) }
        }
        ("V", 3) => match parse_part(&f[2], &ld.reg)? {
            c @ Command::Vcf(_) => ld.control_row(id, &c, &f[2])?.unwrap(),
            _ => return Err("expected vcf line".to_string()),
        },
        ("F", 3) => match parse_part(&f[2], &ld.reg)? {
            c @ Command::Fx(_) => ld.control_row(id, &c, &f[2])?.unwrap(),
            _ => return Err("expected fx line".to_string()),
        },
        ("Y", 3) => match parse_part(&f[2], &ld.reg)? {
            c @ Command::Sym(_) => ld.control_row(id, &c, &f[2])?.unwrap(),
            _ => return Err("expected sym line".to_string()),
        },
        ("L", 3) => match parse_part(&f[2], &ld.reg)? {
            Command::Vol(VolCmd::Master(v)) => Row { id, source: f[2].clone(), kind: RowKind::Control(Control::Vol(v)) },
            Command::Vol(VolCmd::Bus(b, v)) => Row { id, source: f[2].clone(), kind: RowKind::Control(Control::BusVol(b, v)) },
            _ => return Err("expected vol line".to_string()),
        },
        ("D", 3) => match parse_part(&f[2], &ld.reg) {
            Err(e) => return Err(format!("invalid dry control: {}", e)),
            Ok(Command::Dry(p)) => Row { id, source: f[2].clone(), kind: RowKind::Control(Control::Dry(p)) },
            Ok(_) => return Err("expected dry line".to_string()),
        },
        ("N", 3) => match parse_part(&f[2], &ld.reg)? {
            Command::Nam(nc) if nc.schedulable() => {
                let source = nc.row_source().unwrap_or_default();
                Row { id, source, kind: RowKind::Nam(nc) }
            }
            Command::Nam(_) => return Err("NAM command cannot be scheduled".to_string()),
            _ => return Err("expected nam line".to_string()),
        },
        ("V", 5..=8) => legacy_vcf(ld, id, &f)?,
        ("J", 4) | ("J", 5) => {
            let target = parse_id(&f[2]).ok_or_else(|| "bad jump target".to_string())?;
            let fail = if f.len() == 5 {
                Some(parse_id(&f[3]).ok_or_else(|| "bad jump failure target".to_string())?)
            } else {
                None
            };
            let times = parse_uint(f[f.len() - 1].trim()).ok_or_else(|| "bad jump times".to_string())?;
            if times > 10000 {
                return Err(format!("jump times {} is too many; use at most 10000, or always", times));
            }
            Row { id, source: jump_source(target, fail, times), kind: RowKind::Jump { target, fail, times } }
        }
        ("P", 4) => {
            let rep = parse_uint(f[2].trim()).ok_or_else(|| "bad repeat".to_string())?;
            if rep > MAX_REPEAT {
                return Err(repeat_too_many(rep));
            }
            ld.phrase(id, &f[3], Some(rep.max(1) as u32))?
        }
        _ => return Err(malformed()),
    };
    ld.push(row)
}

fn legacy_vcf(ld: &mut Loader, id: Id, f: &[String]) -> Result<Row, String> {
    let (target, base) = if f.len() >= 6 {
        (Bus::parse(f[2].trim()).ok_or_else(|| "bad vcf target".to_string())?, 3)
    } else {
        (ld.vcf.focus, 2)
    };
    let num = |s: &str, e: &str| parse_f64(s.trim()).ok_or_else(|| e.to_string());
    let cut = num(&f[base], "bad vcf cutoff")?;
    let res = num(&f[base + 1], "bad vcf resonance")?;
    let drive = num(&f[base + 2], "bad vcf drive")?;
    let enabled = if f.len() >= 7 {
        match f[6].trim().to_ascii_lowercase().as_str() {
            "on" | "true" | "1" => true,
            "off" | "false" | "0" => false,
            _ => return Err("bad vcf enabled flag".to_string()),
        }
    } else {
        true
    };
    // timeline.md 7.4: a legacy V record without field 8 gives no wave (the source names none).
    let wave: Option<Wave> =
        if f.len() == 8 { Some(Wave::parse(f[7].trim()).ok_or_else(|| "bad vcf wave".to_string())?) } else { None };
    let c = VcfChange {
        enabled: Some(enabled),
        target: Some(target),
        cutoff: Some(ValueChange::Set(cut)),
        resonance: Some(ValueChange::Set(res)),
        drive: Some(ValueChange::Set(drive)),
        wave,
    };
    ld.vcf.apply(&c)?;
    Ok(Row { id, source: c.src(), kind: RowKind::Control(Control::Vcf(c)) })
}

fn parse_v2(lines: &[&str], ctx: &LoadContext) -> Result<LoadedSession, String> {
    let mut ld = Loader::new(ctx, false);
    let mut next: Id = 0;
    for (i, raw) in lines.iter().enumerate().skip(1) {
        let n = i + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let r: Result<(), String> = (|| {
            let cmd = parse_part(line, &ld.reg)?;
            match &cmd {
                Command::Bpm(_) | Command::Sustain(_) | Command::Vcf(_) | Command::Fx(_) => {
                    ld.check_room()?;
                    let row = ld.control_row(next, &cmd, line)?.unwrap();
                    ld.push(row)?;
                    next += 1;
                }
                Command::Vol(_) => {}
                Command::Phrase(_) => {
                    ld.check_room()?;
                    let row = ld.phrase(next, line, None)?;
                    ld.push(row)?;
                    next += 1;
                }
                Command::Jump(j) => {
                    let target = match j.to.value {
                        IdRef::Int(v) if v >= 0 => v as Id,
                        _ => return Err("negative ids are only supported in interactive commands".to_string()),
                    };
                    let fail = match &j.fail {
                        None => None,
                        Some(f) => match f.value {
                            IdRef::Int(v) if v >= 0 => Some(v as Id),
                            _ => return Err("negative failure ids are only supported in interactive commands".to_string()),
                        },
                    };
                    let times = if j.times == 0 { 1 } else { j.times };
                    ld.check_room()?;
                    ld.push(Row {
                        id: next,
                        source: jump_source(target, fail, times),
                        kind: RowKind::Jump { target, fail, times },
                    })?;
                    next += 1;
                }
                Command::Clear => {
                    ld.rows.clear();
                    ld.used.clear();
                    next = 0;
                    ld.remembered = DEFAULT_RHYTHM.to_vec();
                }
                Command::Create { name, ratios } => {
                    ld.reg.create(name, ratios)?;
                }
                Command::DeleteJins(name) => {
                    let _ = ld.reg.delete(name);
                }
                _ => return Err("unsupported command in session".to_string()),
            }
            Ok(())
        })();
        r.map_err(|e| at(n, e))?;
    }
    let mut s = ld.finish();
    s.next_id = next;
    Ok(s)
}

fn parse_v1(lines: &[&str], ctx: &LoadContext) -> Result<LoadedSession, String> {
    let mut ld = Loader::new(ctx, true);
    for raw in &lines[1..] {
        let l = raw.trim();
        if let Some(rest) = l.strip_prefix("P|").or_else(|| l.strip_prefix("J|")) {
            if let Some(id) = rest.splitn(3, '|').next().and_then(parse_id) {
                ld.reserved.insert(id);
            }
        }
    }
    for (i, raw) in lines.iter().enumerate().skip(1) {
        let n = i + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        v1_line(&mut ld, line).map_err(|e| at(n, e))?;
    }
    Ok(ld.finish())
}

fn v1_line(ld: &mut Loader, line: &str) -> Result<(), String> {
    if line.starts_with("create ") {
        return ld.create(line, "expected create line");
    }
    let first = line.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    let expected = if line.starts_with("bpm ") {
        Some("expected bpm line")
    } else if line.starts_with("s ") || line.starts_with("sus ") {
        Some("expected sustain line")
    } else if is_vcf_head(&first) {
        Some("expected vcf line")
    } else if is_fx_head(&first) {
        Some("expected fx line")
    } else {
        None
    };
    if let Some(expected) = expected {
        let cmd = parse_part(line, &ld.reg)?;
        let ok = match (&cmd, expected) {
            (Command::Bpm(_), "expected bpm line") => true,
            (Command::Sustain(_), "expected sustain line") => true,
            (Command::Vcf(_), "expected vcf line") => true,
            (Command::Fx(_), "expected fx line") => true,
            _ => false,
        };
        if !ok {
            return Err(expected.to_string());
        }
        ld.check_room()?;
        let id = ld.legacy_id();
        let row = ld.control_row(id, &cmd, line)?.unwrap();
        return ld.push(row);
    }
    if line.starts_with("vol ") {
        return Ok(());
    }
    if let Some(rest) = line.strip_prefix("J|") {
        let mut p = rest.splitn(3, '|');
        let id = p.next().filter(|s| !s.trim().is_empty()).ok_or_else(|| "missing jump id".to_string())?;
        let id = parse_id(id).ok_or_else(|| "bad jump id".to_string())?;
        let t = p.next().filter(|s| !s.trim().is_empty()).ok_or_else(|| "missing jump target".to_string())?;
        let target = parse_id(t).ok_or_else(|| "bad jump target".to_string())?;
        let tm = p.next().filter(|s| !s.trim().is_empty()).ok_or_else(|| "missing jump times".to_string())?;
        let mut times = parse_uint(tm.trim()).ok_or_else(|| "bad jump times".to_string())?;
        if times > 10000 {
            return Err(format!("jump times {} is too many; use at most 10000, or always", times));
        }
        if times == 0 {
            times = 1;
        }
        if ld.used.contains(&id) {
            return Err(format!("duplicate id {}", id));
        }
        ld.check_room()?;
        return ld.push(Row { id, source: jump_source(target, None, times), kind: RowKind::Jump { target, fail: None, times } });
    }
    if let Some(rest) = line.strip_prefix("P|") {
        let mut p = rest.splitn(3, '|');
        let id = p.next().filter(|s| !s.trim().is_empty()).ok_or_else(|| "missing phrase id".to_string())?;
        let id = parse_id(id).ok_or_else(|| "bad phrase id".to_string())?;
        let rp = p.next().filter(|s| !s.trim().is_empty()).ok_or_else(|| "missing repeat".to_string())?;
        let rep = parse_uint(rp.trim()).ok_or_else(|| "bad repeat".to_string())?;
        let src = p.next().filter(|s| !s.trim().is_empty()).ok_or_else(|| "missing phrase source".to_string())?;
        if rep > MAX_REPEAT {
            return Err(repeat_too_many(rep));
        }
        if ld.used.contains(&id) {
            return Err(format!("duplicate id {}", id));
        }
        ld.check_room()?;
        let field = if rep > 1 { Some(rep as u32) } else { None };
        let row = ld.phrase(id, src, field)?;
        return ld.push(row);
    }
    Err("unrecognized line".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(t: &Tuning) -> LoadContext<'_> {
        LoadContext { tuning: t, bpm: 120.0, sustain: 1.25, vcf: VcfBank::default(), fx: FxSettings::default() }
    }
    fn load(text: &str) -> Result<LoadedSession, String> {
        let t = Tuning::default();
        parse_session(text, &ctx(&t))
    }
    fn v3(body: &[&str]) -> String {
        let mut s = String::from("MAQAM_SESSION_V3\n");
        for l in body {
            s.push_str(l);
            s.push('\n');
        }
        s
    }
    fn records(s: &LoadedSession) -> Vec<String> {
        write_v3(&s.rows, &s.registry).lines().skip(1).map(|l| l.to_string()).collect()
    }

    /// `timeline.md` 7.4 (spec examples): a lone-drive Y record keeps its key, lowercased, with
    /// the number in SHORT32; a 5-field legacy V record names the bank's focus and no wave.
    #[test]
    fn timeline_7_4_y_key_and_legacy_v_source() {
        let l = load(&v3(&["Y|5|sym drive 64", "Y|6|sym gain 64.0", "Y|7|sym DRIVE 3"])).unwrap();
        let src: Vec<&str> = l.rows.iter().map(|r| r.source.as_str()).collect();
        assert_eq!(src, vec!["sym drive 64", "sym gain 64", "sym drive 3"]);
        let l = load(&v3(&["V|2|bass|100|0.1|1|on", "V|3|900|0.5|2"])).unwrap();
        assert_eq!(l.rows[1].source, "vcf bass cut 900 res 0.5 drive 2");
        // FLOAT grammar: nan and inf are numbers, then out of range
        let e = |b: &[&str]| load(&v3(b)).err().unwrap();
        assert_eq!(e(&["S|1|inf"]), "line 2: sustain out of range");
        let v = e(&["V|1|bass|nan|0.5|2"]);
        assert!(v.starts_with("line 2: vcf cutoff ") && v.ends_with(" out of range 10..22000"), "{v}");
    }

    #[test]
    fn timeline_t16_load_errors() {
        let e = |body: &[&str]| load(&v3(body)).unwrap_err();
        assert_eq!(e(&["P|0|1|d bayati 4444", "P|0|1|d rast 332"]), "line 3: duplicate id 0");
        assert_eq!(e(&["", "# c", "B|1|500"]), "line 4: bpm out of range");
        assert_eq!(e(&["B|x|120"]), "line 2: bad id");
        assert_eq!(e(&["Q|1|zz"]), "line 2: malformed V3 record");
        assert_eq!(
            e(&["P|1|1|d nope 44"]),
            "line 2: unknown maqam 'nope'  (nah bay hij rast kurd saba ajam major minor modes)"
        );
        assert_eq!(e(&["P|1|x|d bayati"]), "line 2: bad repeat");
        assert_eq!(e(&["T|2|halt"]), "line 2: malformed V3 record");
        assert_eq!(e(&["B|1|nan"]), "line 2: bpm out of range");
        assert_eq!(e(&["P|1|1|bpm 120"]), "line 2: expected phrase command");
        assert_eq!(e(&["B|1"]), "line 2: malformed V3 record");
        assert_eq!(e(&["  MAQAM"]), "line 2: missing id");
        assert_eq!(e(&["L|1|vol 3"]), "line 2: vol 3 out of range 0–2");
        assert_eq!(e(&["D|1|vol 1"]), "line 2: expected dry line");
        assert_eq!(e(&["create Xx 9/8"]), "line 2: scale must include 1/1");
        assert_eq!(e(&["P|1|1|d bayati 4444|extra"]), "line 2: malformed V3 record");
        assert_eq!(
            load("HELLO\n").unwrap_err(),
            "bad header (expected MAQAM_SESSION_V3, MAQAM_SESSION_V2, or MAQAM_SESSION_V1)"
        );
        assert_eq!(load("").unwrap_err(), "empty file");
        assert_eq!(
            e(&["P|1|25|d bayati"]),
            "line 2: repeat 25 is too many; a phrase repeats at most r20 (use a jump for longer loops)"
        );
        assert_eq!(
            e(&["nam ls"]),
            "line 2: NAM lines in .mq files can load, bypass, or set gain only; run import/search/list interactively"
        );
        assert_eq!(e(&["D|1|dry x"]), "line 2: invalid dry control: bad dry percentage 'x'");
    }

    #[test]
    fn timeline_t14_escaping() {
        let s = load(&v3(&["P|0|1|d bayati 4444 \\|x", "P|1|1|d rast 332 back\\\\slash"])).unwrap();
        assert_eq!(s.rows[0].source, "d bayati 4444 |x");
        assert_eq!(s.rows[1].source, "d rast 332 back\\slash");
        assert_eq!(records(&s), vec!["P|0|1|d bayati 4444 \\|x", "P|1|1|d rast 332 back\\\\slash"]);
    }

    #[test]
    fn timeline_t18_oddities() {
        let s = load(&v3(&["J|1|99|1", "J|2|99|0", "P|3|0|d bayati 4444"])).unwrap();
        assert_eq!(s.rows[0].source, "j 99 1");
        assert_eq!(s.rows[1].source, "j 99 always");
        assert_eq!(s.rows[2].phrase().unwrap().repeat, 1);
        assert_eq!(s.next_id, 4);
    }

    #[test]
    fn timeline_t19_numbers() {
        let s = load(&v3(&["S|1|0.05", "B|2|+20", "B|3| 400 ", "P|4|1|d bayati 4444 r3", "P|5|2|d rast 332 r7"])).unwrap();
        let src: Vec<_> = s.rows.iter().map(|r| r.source.clone()).collect();
        assert_eq!(src[..3], ["s 0.05", "bpm 20", "bpm 400"]);
        assert_eq!(s.rows[3].phrase().unwrap().repeat, 1);
        assert_eq!(s.rows[4].phrase().unwrap().repeat, 2);
        assert_eq!(s.bpm, 400.0);
        assert_eq!(s.sustain, 0.05);
        assert_eq!(records(&s), vec!["S|1|0.05", "B|2|20", "B|3|400", "P|4|1|d bayati 4444 r3", "P|5|2|d rast 332 r7"]);
    }

    #[test]
    fn timeline_t20_legacy_ids() {
        let s = load(&v3(&["P|3|1|d bayati 4444", "bpm 100", "s 2", "P|1|1|d rast 33"])).unwrap();
        let ids: Vec<_> = s.rows.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![3, 0, 2, 1]);
        assert_eq!(s.next_id, 4);
        assert_eq!(s.bpm, 100.0);
        assert_eq!(s.sustain, 2.0);
        let crlf = v3(&["P|3|1|d bayati 4444", "bpm 100", "s 2", "P|1|1|d rast 33"]).replace('\n', "\r\n");
        assert_eq!(load(&crlf).unwrap(), s);
        let s = load(&v3(&["bpm 180", "s 1.2", "P|2|1|g hijaz 4444"])).unwrap();
        assert_eq!(s.rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![0, 1, 2]);
    }

    #[test]
    fn timeline_t21_v2() {
        let s = load("MAQAM_SESSION_V2\nbpm 140\nd bayati 4444\nj 1 always\nclear\nd rast 332\nj 0 3\ns 2\n").unwrap();
        assert_eq!(records(&s), vec!["P|0|1|d rast 332", "J|1|0|3", "S|2|2"]);
        assert_eq!(s.next_id, 3);
        assert_eq!(s.bpm, 140.0);
        assert_eq!(s.sustain, 2.0);
        assert_eq!(load("MAQAM_SESSION_V2\nedit 0 d rast\n").unwrap_err(), "line 2: unsupported command in session");
        assert_eq!(
            load("MAQAM_SESSION_V2\nj -1 2\n").unwrap_err(),
            "line 2: negative ids are only supported in interactive commands"
        );
    }

    #[test]
    fn timeline_t22_v1() {
        let s = load("MAQAM_SESSION_V1\ncreate Zx 1/1 9/8 5/4\nbpm 100\nP|3|2|d zx 4444\nJ|7|3|0\nP|1|1|d rast 33\ns 2\n")
            .unwrap();
        assert_eq!(records(&s)[1..], ["B|0|100", "P|3|2|d zx 4444", "J|7|3|1", "P|1|1|d rast 33", "S|2|2"]);
        assert_eq!(s.next_id, 8);
    }

    #[test]
    fn timeline_t23_patches_roundtrip() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../patches");
        let mut n = 0;
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().map(|x| x == "mq").unwrap_or(false) {
                let text = std::fs::read_to_string(&p).unwrap();
                let s = load(&text).unwrap_or_else(|e| panic!("{}: {}", p.display(), e));
                let out = write_v3(&s.rows, &s.registry);
                if p.file_name().unwrap() == "bayati.mq" {
                    assert!(out.contains("N|0|nam tone3000 45809 as ampeg_svt_cl_bass_head\n"));
                    let create_pos = out.find("create ").unwrap();
                    assert!(out.find("N|0|").unwrap() > create_pos);
                } else {
                    assert_eq!(out, text, "{}", p.display());
                }
                n += 1;
            }
        }
        assert_eq!(n, 20);
    }
}
