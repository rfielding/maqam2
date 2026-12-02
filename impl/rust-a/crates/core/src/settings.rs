//! Value changes, the VCF bank, the effect settings and sym changes: their parsing, applying,
//! ticking, canonical sources and descriptions (`commands.md` 5, 6.1, 8.19-8.21, 9, 10).
//!
//! These types are plain data (`Copy`, no heap) so they travel inside `AudioCmd`s and timeline
//! control rows to the audio callback without allocation; the dsp engine holds its own
//! [`VcfBank`] and [`FxSettings`] and applies the same changes with the same functions.

use crate::num::{fixed, parse_f32, parse_f64, short32, short64};

/// A value change (`commands.md` 5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ValueChange {
    Set(f64),
    Add(f64),
    Mul(f64),
    Div(f64),
    Tick(f64),
}

impl ValueChange {
    /// Parse a value-change token (`commands.md` 5.1).
    pub fn parse(t: &str) -> Option<ValueChange> {
        if let Some(rest) = t.strip_suffix('t') {
            return parse_f64(rest).map(ValueChange::Tick);
        }
        let mut chars = t.chars();
        let first = chars.next()?;
        let r = chars.as_str();
        if r.is_empty() {
            return parse_f64(t).map(ValueChange::Set);
        }
        if !first.is_ascii() {
            return None;
        }
        let rv = parse_f64(r)?;
        match first {
            '+' => Some(ValueChange::Add(rv)),
            '-' => Some(ValueChange::Add(-rv)),
            '*' => Some(ValueChange::Mul(rv)),
            '/' => Some(ValueChange::Div(rv)),
            _ => parse_f64(t).map(ValueChange::Set),
        }
    }

    /// Apply to a current value (`commands.md` 5.2), 64-bit.
    pub fn apply(&self, c: f64) -> Result<f64, String> {
        match *self {
            ValueChange::Set(n) => Ok(n),
            ValueChange::Add(n) => Ok(c + n),
            ValueChange::Mul(n) => Ok(c * n),
            ValueChange::Div(n) => {
                if n == 0.0 {
                    Err("division by zero".to_string())
                } else {
                    Ok(c / n)
                }
            }
            ValueChange::Tick(_) => Ok(c),
        }
    }

    /// VALSRC (`commands.md` 5.4).
    pub fn src(&self) -> String {
        fn plus(n: f64) -> String {
            if n == 0.0 {
                "+0".to_string()
            } else {
                format!("+{}", short64(n))
            }
        }
        match *self {
            ValueChange::Set(n) => short64(n),
            ValueChange::Add(n) if n < 0.0 => short64(n),
            ValueChange::Add(n) => plus(n),
            ValueChange::Mul(n) => format!("*{}", short64(n)),
            ValueChange::Div(n) => format!("/{}", short64(n)),
            ValueChange::Tick(n) if n < 0.0 => format!("{}t", short64(n)),
            ValueChange::Tick(n) => format!("{}t", plus(n)),
        }
    }

    /// Apply to a stepped 32-bit value (`commands.md` 5.3): returns the new value and step.
    pub fn apply_stepped(&self, v: f32, step: f64) -> Result<(f32, f64), String> {
        match *self {
            ValueChange::Tick(n) => Ok((v, n)),
            ValueChange::Add(n) if n == 0.0 => Ok((v, 0.0)),
            _ => Ok((self.apply(v as f64)? as f32, step)),
        }
    }
}

/// The six buses / VCF partitions in their canonical order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bus {
    All = 0,
    Mic = 1,
    Bass = 2,
    Kanun = 3,
    Drums = 4,
    Sym = 5,
}

impl Bus {
    pub const ALL: [Bus; 6] = [Bus::All, Bus::Mic, Bus::Bass, Bus::Kanun, Bus::Drums, Bus::Sym];

    /// Parse a bus / VCF target name (case-insensitive, aliases).
    pub fn parse(s: &str) -> Option<Bus> {
        let l = s.to_ascii_lowercase();
        Some(match l.as_str() {
            "all" | "mix" | "master" => Bus::All,
            "mic" | "input" | "live" => Bus::Mic,
            "bass" | "sub" | "subbass" => Bus::Bass,
            "kanun" | "qanun" | "melody" => Bus::Kanun,
            "drums" | "drum" | "kick" | "kicks" => Bus::Drums,
            "sym" | "tanbura" | "tambura" | "sympathetics" => Bus::Sym,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Bus::All => "all",
            Bus::Mic => "mic",
            Bus::Bass => "bass",
            Bus::Kanun => "kanun",
            Bus::Drums => "drums",
            Bus::Sym => "sym",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

/// VCF source waveforms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wave {
    Sin,
    Tri,
    Squ,
    Saw,
    Mic,
}

impl Wave {
    pub fn parse(s: &str) -> Option<Wave> {
        Some(match s.to_ascii_lowercase().as_str() {
            "sin" | "sine" => Wave::Sin,
            "tri" | "triangle" => Wave::Tri,
            "squ" | "square" | "sq" => Wave::Squ,
            "saw" | "sawtooth" => Wave::Saw,
            "mic" | "input" | "live" => Wave::Mic,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Wave::Sin => "sin",
            Wave::Tri => "tri",
            Wave::Squ => "squ",
            Wave::Saw => "saw",
            Wave::Mic => "mic",
        }
    }
}

/// One VCF partition (`commands.md` 6.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VcfPartition {
    pub enabled: bool,
    pub cutoff: f32,
    pub resonance: f32,
    pub drive: f32,
    pub cutoff_step: f64,
    pub resonance_step: f64,
    pub drive_step: f64,
    pub wave: Wave,
}

impl VcfPartition {
    fn default_for(bus: Bus) -> VcfPartition {
        VcfPartition {
            enabled: false,
            cutoff: 1200.0,
            resonance: 0.35,
            drive: 1.5,
            cutoff_step: 0.0,
            resonance_step: 0.0,
            drive_step: 0.0,
            wave: if bus == Bus::Mic { Wave::Mic } else { Wave::Sin },
        }
    }
}

/// VCF ranges (inclusive).
pub const VCF_CUTOFF: (f32, f32) = (10.0, 22000.0);
pub const VCF_RESONANCE: (f32, f32) = (0.0, 0.98);
pub const VCF_DRIVE: (f32, f32) = (0.1, 12.0);

/// The VCF bank: a focus and six partitions (`commands.md` 6.1, 8.19).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VcfBank {
    pub focus: Bus,
    pub parts: [VcfPartition; 6],
}

impl Default for VcfBank {
    fn default() -> Self {
        VcfBank { focus: Bus::All, parts: Bus::ALL.map(VcfPartition::default_for) }
    }
}

/// A parsed VCF change.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct VcfChange {
    pub enabled: Option<bool>,
    pub target: Option<Bus>,
    pub cutoff: Option<ValueChange>,
    pub resonance: Option<ValueChange>,
    pub drive: Option<ValueChange>,
    pub wave: Option<Wave>,
}

fn in_range(v: f32, r: (f32, f32)) -> bool {
    v >= r.0 && v <= r.1
}

impl VcfBank {
    pub fn part(&self, bus: Bus) -> &VcfPartition {
        &self.parts[bus.index()]
    }

    /// Apply a change (`commands.md` 8.19 "Apply"); on success returns the target applied.
    /// On failure the bank is unchanged.
    pub fn apply(&mut self, c: &VcfChange) -> Result<Bus, String> {
        let target = c.target.unwrap_or(self.focus);
        let cur = self.parts[target.index()];
        let mut p = cur;
        if let Some(vc) = c.cutoff {
            let (v, s) = vc.apply_stepped(p.cutoff, p.cutoff_step)?;
            p.cutoff = v;
            p.cutoff_step = s;
        }
        if let Some(vc) = c.resonance {
            let (v, s) = vc.apply_stepped(p.resonance, p.resonance_step)?;
            p.resonance = v;
            p.resonance_step = s;
        }
        if let Some(vc) = c.drive {
            let (v, s) = vc.apply_stepped(p.drive, p.drive_step)?;
            p.drive = v;
            p.drive_step = s;
        }
        if !in_range(p.cutoff, VCF_CUTOFF) {
            return Err(format!("vcf cutoff {} Hz out of range 10..22000", short32(p.cutoff)));
        }
        if !in_range(p.resonance, VCF_RESONANCE) {
            return Err(format!("vcf resonance {} out of range 0..0.98", short32(p.resonance)));
        }
        if !in_range(p.drive, VCF_DRIVE) {
            return Err(format!("vcf drive {} out of range 0.1..12", short32(p.drive)));
        }
        p.enabled = c.enabled.unwrap_or(cur.enabled);
        p.wave = match target {
            Bus::All => cur.wave,
            Bus::Mic => Wave::Mic,
            _ => c.wave.unwrap_or(cur.wave),
        };
        self.focus = target;
        if target == Bus::All {
            for (i, part) in self.parts.iter_mut().enumerate() {
                if i != 0 {
                    part.enabled = false;
                }
            }
            self.parts[0] = p;
        } else {
            self.parts[0].enabled = false;
            self.parts[target.index()] = p;
        }
        Ok(target)
    }

    /// DESCRIBE_VCF of the partition `target` (`commands.md` 10.1).
    pub fn describe(&self, target: Bus) -> String {
        let p = self.part(target);
        if !p.enabled {
            if target == Bus::All {
                "vcf off".to_string()
            } else {
                format!("vcf {} off", target.name())
            }
        } else {
            format!(
                "vcf {} cut {} Hz  res {}  drive {}  {}",
                target.name(),
                fixed(p.cutoff as f64, 1),
                fixed(p.resonance as f64, 2),
                fixed(p.drive as f64, 2),
                p.wave.name()
            )
        }
    }

    /// The per-tick automation (`commands.md` 5.3): every enabled partition adds its steps and
    /// clamps to the ranges. Allocation-free (audio side).
    pub fn tick(&mut self) {
        for p in self.parts.iter_mut() {
            if !p.enabled {
                continue;
            }
            p.cutoff = step_clamp(p.cutoff, p.cutoff_step, VCF_CUTOFF);
            p.resonance = step_clamp(p.resonance, p.resonance_step, VCF_RESONANCE);
            p.drive = step_clamp(p.drive, p.drive_step, VCF_DRIVE);
        }
    }
}

fn step_clamp(v: f32, step: f64, r: (f32, f32)) -> f32 {
    if step == 0.0 {
        return v;
    }
    // commands.md 5.3: a tick widens the value to 64 bits, adds the step, rounds to 32 bits, then clamps.
    let x = (v as f64 + step) as f32;
    x.clamp(r.0, r.1)
}

impl VcfChange {
    /// VCFSRC (`commands.md` 9.1).
    pub fn src(&self) -> String {
        if self.enabled == Some(false) {
            return match self.target {
                None | Some(Bus::All) => "vcf off".to_string(),
                Some(t) => format!("vcf {} off", t.name()),
            };
        }
        let mut parts = vec!["vcf".to_string()];
        if let Some(t) = self.target {
            parts.push(t.name().to_string());
        }
        if let Some(v) = self.cutoff {
            parts.push(format!("cut {}", v.src()));
        }
        if let Some(v) = self.resonance {
            parts.push(format!("res {}", v.src()));
        }
        if let Some(v) = self.drive {
            parts.push(format!("drive {}", v.src()));
        }
        if let Some(w) = self.wave {
            if !matches!(self.target, Some(Bus::All) | Some(Bus::Mic)) {
                parts.push(format!("wave {}", w.name()));
            }
        }
        parts.join(" ")
    }
}

/// USAGE_VCF (`commands.md` 8.19).
pub const USAGE_VCF: &str = "usage: vcf [all|mic|bass|kanun|drums|kick|sym] <cutoff> [res] [drive] | vcf [target] off | vcf <target> cut=<hz|+n|-n|+nt> res=<0..1|+n|-n|+nt> drive=<n|+n|-n|+nt> wave=<sin|tri|squ|saw|mic> | cut <hz> | res <0..1> | drive <n>";

fn is_vcf_key(t: &str) -> bool {
    matches!(
        t.to_ascii_lowercase().as_str(),
        "cut" | "cutoff" | "freq" | "frequency" | "res" | "q" | "reso" | "resonance" | "drive" | "drv" | "wave" | "wav" | "shape"
    )
}

/// Parse a VCF command (`commands.md` 8.19 "Parse"); `head` is the lowercase alpha head and
/// `args` the tokens after the first.
pub fn parse_vcf(head: &str, args: &[&str]) -> Result<VcfChange, String> {
    let usage = || USAGE_VCF.to_string();
    let vc = |t: &str| ValueChange::parse(t).ok_or_else(usage);
    let mut c = VcfChange::default();
    match head {
        "cut" | "cutoff" | "filt" | "filter" => {
            let t = args.first().ok_or_else(usage)?;
            c.enabled = Some(true);
            c.cutoff = Some(vc(t)?);
            return Ok(c);
        }
        "res" | "q" => {
            let t = args.first().ok_or_else(usage)?;
            c.enabled = Some(true);
            c.resonance = Some(vc(t)?);
            return Ok(c);
        }
        "drive" | "drv" => {
            let t = args.first().ok_or_else(usage)?;
            c.enabled = Some(true);
            c.drive = Some(vc(t)?);
            return Ok(c);
        }
        _ => {}
    }
    let mut r: Vec<&str> = args.to_vec();
    if r.is_empty() {
        c.enabled = Some(true);
        return Ok(c);
    }
    if let Some(t) = Bus::parse(r[0]) {
        c.target = Some(t);
        r.remove(0);
        if r.is_empty() {
            return Err(usage());
        }
    }
    if r.len() == 1 && r[0].eq_ignore_ascii_case("off") {
        c.enabled = Some(false);
        if c.target.is_none() {
            c.target = Some(Bus::All);
        }
        return Ok(c);
    }
    let named = r.iter().any(|t| t.contains('=') || is_vcf_key(t));
    if !named {
        c.enabled = Some(true);
        c.cutoff = Some(vc(r[0])?);
        if let Some(t) = r.get(1) {
            c.resonance = Some(vc(t)?);
        }
        if let Some(t) = r.get(2) {
            c.drive = Some(vc(t)?);
        }
        if r.len() > 3 {
            return Err(usage());
        }
        return Ok(c);
    }
    let npos = r.iter().position(|t| t.contains('=') || is_vcf_key(t)).unwrap_or(r.len());
    if npos > 3 {
        return Err(usage());
    }
    if npos > 0 {
        c.enabled = Some(true);
        c.cutoff = Some(vc(r[0])?);
        if npos > 1 {
            c.resonance = Some(vc(r[1])?);
        }
        if npos > 2 {
            c.drive = Some(vc(r[2])?);
        }
    }
    let mut i = npos;
    while i < r.len() {
        c.enabled = Some(true);
        let tok = r[i];
        let (name, value): (String, &str) = if let Some((n, v)) = tok.split_once('=') {
            (n.to_ascii_lowercase(), v)
        } else {
            let name = tok.to_ascii_lowercase();
            i += 1;
            if i >= r.len() {
                if name == "drive" || name == "drv" {
                    break;
                }
                return Err(usage());
            }
            if (name == "drive" || name == "drv") && (is_vcf_key(r[i]) || r[i].contains('=')) {
                continue;
            }
            (name, r[i])
        };
        match name.as_str() {
            "cut" | "cutoff" | "freq" | "frequency" => c.cutoff = Some(vc(value)?),
            "res" | "q" | "reso" | "resonance" => c.resonance = Some(vc(value)?),
            "drive" | "drv" => c.drive = Some(vc(value)?),
            "wave" | "wav" | "shape" => c.wave = Some(Wave::parse(value).ok_or_else(usage)?),
            _ => return Err(format!("unknown vcf parameter '{}'", name)),
        }
        i += 1;
    }
    Ok(c)
}

/// The five effects in their canonical order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Flanger = 0,
    Chorus = 1,
    Reverb = 2,
    Delay = 3,
    Cab = 4,
}

impl Effect {
    pub const ALL: [Effect; 5] = [Effect::Flanger, Effect::Chorus, Effect::Reverb, Effect::Delay, Effect::Cab];

    pub fn parse_head(s: &str) -> Option<Effect> {
        Some(match s.to_ascii_lowercase().as_str() {
            "flanger" | "flange" => Effect::Flanger,
            "chorus" | "choir" => Effect::Chorus,
            "reverb" | "rev" => Effect::Reverb,
            "delay" | "pingpong" => Effect::Delay,
            "cab" | "cabinet" => Effect::Cab,
            _ => return None,
        })
    }

    /// The written head of FXSRC.
    pub fn head(self) -> &'static str {
        match self {
            Effect::Flanger => "flanger",
            Effect::Chorus => "chorus",
            Effect::Reverb => "reverb",
            Effect::Delay => "delay",
            Effect::Cab => "cab",
        }
    }
}

/// Cabinet models.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CabModel {
    Vintage,
    Modern,
    Open,
}

impl CabModel {
    pub fn parse(s: &str) -> Option<CabModel> {
        Some(match s.to_ascii_lowercase().as_str() {
            "vintage" | "4x12" => CabModel::Vintage,
            "modern" | "tight" => CabModel::Modern,
            "open" | "1x12" | "open-back" => CabModel::Open,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            CabModel::Vintage => "vintage",
            CabModel::Modern => "modern",
            CabModel::Open => "open",
        }
    }
}

/// The 15 effect parameters, in the order changes are applied and validated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FxParam {
    FlangerRate = 0,
    FlangerDepth,
    FlangerDelay,
    FlangerFeedback,
    FlangerMix,
    ChorusRate,
    ChorusDepth,
    ChorusDelay,
    ChorusMix,
    ReverbMix,
    ReverbDecay,
    DelayTime,
    DelayFeedback,
    DelayMix,
    CabMix,
}

struct ParamMeta {
    effect: Effect,
    name: &'static str,
    label: &'static str,
    unit: &'static str,
    range_text: &'static str,
    lo: f32,
    hi: f32,
    default: f32,
}

const PARAMS: [ParamMeta; 15] = [
    ParamMeta { effect: Effect::Flanger, name: "rate", label: "flanger rate", unit: "Hz", range_text: "0.01..8", lo: 0.01, hi: 8.0, default: 0.22 },
    ParamMeta { effect: Effect::Flanger, name: "depth", label: "flanger depth", unit: "", range_text: "0..1", lo: 0.0, hi: 1.0, default: 0.75 },
    ParamMeta { effect: Effect::Flanger, name: "delay", label: "flanger delay", unit: "ms", range_text: "0.1..10", lo: 0.1, hi: 10.0, default: 2.8 },
    ParamMeta { effect: Effect::Flanger, name: "feedback", label: "flanger feedback", unit: "", range_text: "-0.95..0.95", lo: -0.95, hi: 0.95, default: 0.45 },
    ParamMeta { effect: Effect::Flanger, name: "mix", label: "flanger mix", unit: "", range_text: "0..1", lo: 0.0, hi: 1.0, default: 0.35 },
    ParamMeta { effect: Effect::Chorus, name: "rate", label: "chorus rate", unit: "Hz", range_text: "0.01..8", lo: 0.01, hi: 8.0, default: 0.7 },
    ParamMeta { effect: Effect::Chorus, name: "depth", label: "chorus depth", unit: "", range_text: "0..1", lo: 0.0, hi: 1.0, default: 0.55 },
    ParamMeta { effect: Effect::Chorus, name: "delay", label: "chorus delay", unit: "ms", range_text: "5..35", lo: 5.0, hi: 35.0, default: 18.0 },
    ParamMeta { effect: Effect::Chorus, name: "mix", label: "chorus mix", unit: "", range_text: "0..1", lo: 0.0, hi: 1.0, default: 0.32 },
    ParamMeta { effect: Effect::Reverb, name: "mix", label: "reverb mix", unit: "", range_text: "0..1", lo: 0.0, hi: 1.0, default: 0.18 },
    ParamMeta { effect: Effect::Reverb, name: "decay", label: "reverb decay", unit: "", range_text: "0..0.98", lo: 0.0, hi: 0.98, default: 0.65 },
    ParamMeta { effect: Effect::Delay, name: "time", label: "delay time", unit: "s", range_text: "0.01..2", lo: 0.01, hi: 2.0, default: 0.28 },
    ParamMeta { effect: Effect::Delay, name: "feedback", label: "delay feedback", unit: "", range_text: "0..0.95", lo: 0.0, hi: 0.95, default: 0.42 },
    ParamMeta { effect: Effect::Delay, name: "mix", label: "delay mix", unit: "", range_text: "0..1", lo: 0.0, hi: 1.0, default: 0.22 },
    ParamMeta { effect: Effect::Cab, name: "mix", label: "cabinet mix", unit: "", range_text: "0..1", lo: 0.0, hi: 1.0, default: 1.0 },
];

impl FxParam {
    pub const ALL: [FxParam; 15] = [
        FxParam::FlangerRate,
        FxParam::FlangerDepth,
        FxParam::FlangerDelay,
        FxParam::FlangerFeedback,
        FxParam::FlangerMix,
        FxParam::ChorusRate,
        FxParam::ChorusDepth,
        FxParam::ChorusDelay,
        FxParam::ChorusMix,
        FxParam::ReverbMix,
        FxParam::ReverbDecay,
        FxParam::DelayTime,
        FxParam::DelayFeedback,
        FxParam::DelayMix,
        FxParam::CabMix,
    ];

    pub fn effect(self) -> Effect {
        PARAMS[self as usize].effect
    }

    /// The canonical parameter name written by FXSRC.
    pub fn name(self) -> &'static str {
        PARAMS[self as usize].name
    }

    /// Inclusive range.
    pub fn range(self) -> (f32, f32) {
        let m = &PARAMS[self as usize];
        (m.lo, m.hi)
    }

    fn by_name(effect: Effect, name: &str) -> Option<FxParam> {
        use FxParam::*;
        Some(match (effect, name) {
            (Effect::Flanger, "rate" | "hz" | "speed") => FlangerRate,
            (Effect::Flanger, "depth" | "width") => FlangerDepth,
            (Effect::Flanger, "delay" | "time" | "ms") => FlangerDelay,
            (Effect::Flanger, "feedback" | "fb" | "regen") => FlangerFeedback,
            (Effect::Flanger, "mix") => FlangerMix,
            (Effect::Chorus, "rate" | "hz" | "speed") => ChorusRate,
            (Effect::Chorus, "depth" | "width") => ChorusDepth,
            (Effect::Chorus, "delay" | "time" | "ms") => ChorusDelay,
            (Effect::Chorus, "mix") => ChorusMix,
            (Effect::Reverb, "mix") => ReverbMix,
            (Effect::Reverb, "decay" | "room" | "feedback") => ReverbDecay,
            (Effect::Delay, "time" | "t" | "secs" | "seconds") => DelayTime,
            (Effect::Delay, "feedback" | "fb") => DelayFeedback,
            (Effect::Delay, "mix") => DelayMix,
            (Effect::Cab, "mix") => CabMix,
            _ => return None,
        })
    }
}

/// All effect settings (`commands.md` 6.1): 32-bit values with their steps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FxSettings {
    /// Enabled flag per [`Effect`].
    pub enabled: [bool; 5],
    pub cab_model: CabModel,
    /// Value per [`FxParam`].
    pub values: [f32; 15],
    /// Step per [`FxParam`] (the cabinet mix never has one).
    pub steps: [f64; 15],
}

impl Default for FxSettings {
    fn default() -> Self {
        let mut values = [0f32; 15];
        for (i, m) in PARAMS.iter().enumerate() {
            values[i] = m.default;
        }
        FxSettings { enabled: [false; 5], cab_model: CabModel::Vintage, values, steps: [0.0; 15] }
    }
}

/// A parsed effects change.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct FxChange {
    pub enabled: [Option<bool>; 5],
    pub cab_model: Option<CabModel>,
    pub values: [Option<ValueChange>; 15],
}

impl FxSettings {
    pub fn get(&self, p: FxParam) -> f32 {
        self.values[p as usize]
    }

    pub fn is_on(&self, e: Effect) -> bool {
        self.enabled[e as usize]
    }

    /// Apply a change (`commands.md` 8.20 "Apply"). On failure the settings are unchanged.
    pub fn apply(&mut self, c: &FxChange) -> Result<(), String> {
        let mut s = *self;
        for (i, e) in c.enabled.iter().enumerate() {
            if let Some(b) = e {
                s.enabled[i] = *b;
            }
        }
        if let Some(m) = c.cab_model {
            s.cab_model = m;
        }
        for p in FxParam::ALL {
            let i = p as usize;
            if let Some(vc) = c.values[i] {
                if p == FxParam::CabMix {
                    s.values[i] = vc.apply(s.values[i] as f64)? as f32;
                } else {
                    let (v, st) = vc.apply_stepped(s.values[i], s.steps[i])?;
                    s.values[i] = v;
                    s.steps[i] = st;
                }
            }
        }
        for p in FxParam::ALL {
            let m = &PARAMS[p as usize];
            let v = s.values[p as usize];
            if !(v >= m.lo && v <= m.hi) {
                return Err(format!("{} {}{} out of range {}", m.label, short32(v), m.unit, m.range_text));
            }
        }
        *self = s;
        Ok(())
    }

    /// DESCRIBE_FX (`commands.md` 10.2).
    pub fn describe(&self) -> String {
        let v = |p: FxParam, n: usize| fixed(self.get(p) as f64, n);
        use FxParam::*;
        let fl = if self.is_on(Effect::Flanger) {
            format!(
                "flanger {}Hz/{}/{}ms/{}/{}",
                v(FlangerRate, 2),
                v(FlangerDepth, 2),
                v(FlangerDelay, 1),
                v(FlangerFeedback, 2),
                v(FlangerMix, 2)
            )
        } else {
            "flanger off".to_string()
        };
        let ch = if self.is_on(Effect::Chorus) {
            format!("chorus {}Hz/{}/{}ms/{}", v(ChorusRate, 2), v(ChorusDepth, 2), v(ChorusDelay, 1), v(ChorusMix, 2))
        } else {
            "chorus off".to_string()
        };
        let rv = if self.is_on(Effect::Reverb) {
            format!("rev {}/{}", v(ReverbMix, 2), v(ReverbDecay, 2))
        } else {
            "rev off".to_string()
        };
        let dl = if self.is_on(Effect::Delay) {
            format!("delay {}s/{}/{}", v(DelayTime, 2), v(DelayFeedback, 2), v(DelayMix, 2))
        } else {
            "delay off".to_string()
        };
        let cab = if self.is_on(Effect::Cab) {
            format!("cab {} {}", self.cab_model.name(), v(CabMix, 2))
        } else {
            "cab off".to_string()
        };
        format!("{} {} {} {} {}", fl, ch, rv, dl, cab)
    }

    /// The per-tick automation: every enabled effect adds its steps and clamps (audio side).
    pub fn tick(&mut self) {
        for p in FxParam::ALL {
            if p == FxParam::CabMix || !self.enabled[p.effect() as usize] {
                continue;
            }
            let i = p as usize;
            self.values[i] = step_clamp(self.values[i], self.steps[i], p.range());
        }
    }
}

impl FxChange {
    /// FXSRC (`commands.md` 9.2).
    pub fn src(&self) -> String {
        if self.enabled.iter().all(|e| *e == Some(false)) {
            return "fx off".to_string();
        }
        for e in Effect::ALL {
            let has_values = FxParam::ALL.iter().any(|p| p.effect() == e && self.values[*p as usize].is_some());
            let has = self.enabled[e as usize].is_some() || has_values || (e == Effect::Cab && self.cab_model.is_some());
            if !has {
                continue;
            }
            let mut parts = vec![e.head().to_string()];
            if self.enabled[e as usize] == Some(false) {
                return format!("{} off", e.head());
            }
            if e == Effect::Cab {
                if let Some(m) = self.cab_model {
                    parts.push(m.name().to_string());
                }
            }
            for p in FxParam::ALL {
                if p.effect() == e {
                    if let Some(v) = self.values[p as usize] {
                        parts.push(format!("{} {}", p.name(), v.src()));
                    }
                }
            }
            return parts.join(" ");
        }
        "fx".to_string()
    }
}

/// USAGE_FX (`commands.md` 8.20).
pub const USAGE_FX: &str = "usage: flanger ... | chorus ... | reverb ... | delay ... | cab <vintage|modern|open> [mix=<0..1>] | cab off | fx off";

/// Parse an effects command (`commands.md` 8.20 "Parse"); `head` is the lowercase alpha head.
pub fn parse_fx(head: &str, args: &[&str]) -> Result<FxChange, String> {
    let usage = || USAGE_FX.to_string();
    let mut c = FxChange::default();
    if head == "fx" {
        if args.len() == 1 && args[0].eq_ignore_ascii_case("off") {
            c.enabled = [Some(false); 5];
            return Ok(c);
        }
        return Err(usage());
    }
    let effect = Effect::parse_head(head).ok_or_else(usage)?;
    let ei = effect as usize;
    // commands.md 8.20 steps 3-4: one token `off`/`on`, case-insensitive.
    if args.len() == 1 && args[0].eq_ignore_ascii_case("off") {
        c.enabled[ei] = Some(false);
        return Ok(c);
    }
    if args.is_empty() || (args.len() == 1 && args[0].eq_ignore_ascii_case("on")) {
        c.enabled[ei] = Some(true);
        return Ok(c);
    }
    c.enabled[ei] = Some(true);
    let mut r: &[&str] = args;
    if effect == Effect::Cab && !r[0].contains('=') && r[0] != "mix" {
        match CabModel::parse(r[0]) {
            Some(m) => c.cab_model = Some(m),
            None => return Err(format!("unknown cabinet '{}'; use vintage, modern, or open", r[0])),
        }
        r = &r[1..];
    }
    let mut i = 0;
    while i < r.len() {
        let tok = r[i];
        let (name, value) = if let Some((n, v)) = tok.split_once('=') {
            i += 1;
            (n.to_ascii_lowercase(), v)
        } else {
            let v = r.get(i + 1).ok_or_else(usage)?;
            i += 2;
            (tok.to_ascii_lowercase(), *v)
        };
        let vc = ValueChange::parse(value).ok_or_else(usage)?;
        let p = FxParam::by_name(effect, &name).ok_or_else(|| format!("unknown fx parameter '{}'", name))?;
        c.values[p as usize] = Some(vc);
    }
    Ok(c)
}

/// The sym partitions that a sym line can target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymPart {
    All,
    Mic,
    Kanun,
    Bass,
    Drums,
}

impl SymPart {
    pub fn parse(s: &str) -> Option<SymPart> {
        Some(match s.to_ascii_lowercase().as_str() {
            "all" | "mix" | "master" => SymPart::All,
            "mic" | "input" | "live" => SymPart::Mic,
            "kanun" | "qanun" | "melody" => SymPart::Kanun,
            "bass" | "sub" | "subbass" => SymPart::Bass,
            "drums" | "drum" | "kick" | "kicks" => SymPart::Drums,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            SymPart::All => "all",
            SymPart::Mic => "mic",
            SymPart::Kanun => "kanun",
            SymPart::Bass => "bass",
            SymPart::Drums => "drums",
        }
    }
}

/// At most 8 harmony components `(ratio, weight)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Harmony {
    pub len: u8,
    pub comps: [(f64, f32); 8],
}

impl Harmony {
    pub fn components(&self) -> &[(f64, f32)] {
        &self.comps[..self.len as usize]
    }
}

/// A parsed sym change (`commands.md` 8.21).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct SymChange {
    pub target: Option<SymPart>,
    pub enabled: Option<bool>,
    pub decay: Option<f32>,
    pub drive: Option<f32>,
    pub amount: Option<f32>,
    pub mic: Option<f32>,
    pub kanun: Option<f32>,
    pub bass: Option<f32>,
    pub drums: Option<f32>,
    pub interval: Option<f64>,
    pub harmony: Option<Harmony>,
}

/// A classified sym command (`commands.md` 8.21 "Classify").
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SymCmd {
    On(bool),
    Decay(f32),
    Drive(f32),
    Change(SymChange),
}

/// USAGE_SYM (`commands.md` 8.21).
pub const USAGE_SYM: &str = "usage: sym [all|mic|kanun|bass|drums] [on|off] [decay <0.9..0.99999>] [drive <0..512>] [up|down <interval>] [interval <ratio>] [amount <0..512>] [mic <0..512>] [kanun <0..512>] [bass <0..512>] [drums <0..512>]";

fn is_sym_setting(t: &str) -> bool {
    matches!(
        t.to_ascii_lowercase().as_str(),
        "on" | "off" | "decay" | "gain" | "drive" | "amount" | "amt" | "level" | "send" | "up" | "down" | "interval" | "transpose" | "harmony" | "harm" | "chord"
    )
}

const INTERVAL_NAMES: [(&[&str], f64); 13] = [
    (&["unison", "root", "fundamental", "f0"], 1.0),
    (&["minorsecond", "minor2", "m2", "b2", "semitone", "halfstep"], 16.0 / 15.0),
    (&["second", "majorsecond", "major2", "wholestep", "whole"], 9.0 / 8.0),
    (&["third", "minorthird", "minor3", "min3", "m3", "b3"], 6.0 / 5.0),
    (&["majorthird", "major3", "maj3"], 5.0 / 4.0),
    (&["fourth", "perfectfourth", "p4"], 4.0 / 3.0),
    (&["tritone", "flatfifth", "sharpfourth", "b5", "#4"], 45.0 / 32.0),
    (&["fifth", "perfectfifth", "p5"], 3.0 / 2.0),
    (&["sixth", "minorsixth", "minor6", "min6", "m6", "b6"], 8.0 / 5.0),
    (&["majorsixth", "major6", "maj6"], 5.0 / 3.0),
    (&["minorseventh", "m7", "b7"], 9.0 / 5.0),
    (&["seventh", "majorseventh", "major7"], 15.0 / 8.0),
    (&["octave", "oct", "8ve"], 2.0),
];

/// ratio(I) of `commands.md` 8.21, range-checked.
pub fn sym_ratio(i: &str) -> Result<f64, String> {
    let l = i.to_ascii_lowercase();
    let r = if let Some((n, d)) = l.split_once('/') {
        let n = parse_f64(n).ok_or_else(|| USAGE_SYM.to_string())?;
        let d = parse_f64(d).ok_or_else(|| USAGE_SYM.to_string())?;
        if d == 0.0 {
            return Err("sym interval ratio cannot divide by zero".to_string());
        }
        n / d
    } else if let Some(v) = parse_f64(&l) {
        v
    } else {
        let key: String = l.chars().filter(|c| !matches!(c, '-' | '_' | ' ')).collect();
        INTERVAL_NAMES
            .iter()
            .find(|(names, _)| names.contains(&key.as_str()))
            .map(|(_, r)| *r)
            .ok_or_else(|| USAGE_SYM.to_string())?
    };
    if !(0.25..=4.0).contains(&r) {
        return Err("sym interval ratio out of range 1/4..4/1".to_string());
    }
    Ok(r)
}

/// Parse a sym command (`commands.md` 8.21); `args` are the tokens after the first.
pub fn parse_sym(args: &[&str]) -> Result<SymCmd, String> {
    let usage = || USAGE_SYM.to_string();
    let mut c = SymChange::default();
    let mut r: &[&str] = args;
    if r.is_empty() {
        c.enabled = Some(true);
    } else if r.len() >= 2 && is_sym_setting(r[1]) {
        if let Some(t) = SymPart::parse(r[0]) {
            c.target = Some(t);
            r = &r[1..];
        }
    }
    let send = |v: f32| -> Result<f32, String> {
        if (0.0..=512.0).contains(&v) {
            Ok(v)
        } else {
            Err("sym gain out of range 0..512".to_string())
        }
    };
    let mut i = 0;
    while i < r.len() {
        let key = r[i].to_ascii_lowercase();
        i += 1;
        let mut value = || -> Result<f32, String> {
            let t = r.get(i).ok_or_else(usage)?;
            i += 1;
            parse_f32(t).ok_or_else(usage)
        };
        match key.as_str() {
            "on" => c.enabled = Some(true),
            "off" => c.enabled = Some(false),
            "decay" => {
                let v = value()?;
                if !(0.9f32..=0.99999f32).contains(&v) {
                    return Err("sym decay out of range 0.9..0.99999".to_string());
                }
                c.decay = Some(v);
            }
            "gain" | "drive" => c.drive = Some(send(value()?)?),
            "amount" | "amt" | "level" | "send" => c.amount = Some(send(value()?)?),
            "mic" | "input" | "live" => c.mic = Some(send(value()?)?),
            "kanun" | "qanun" | "melody" => c.kanun = Some(send(value()?)?),
            "bass" | "sub" | "subbass" => c.bass = Some(send(value()?)?),
            "drums" | "drum" | "kick" | "kicks" => c.drums = Some(send(value()?)?),
            "up" | "interval" | "transpose" | "down" => {
                let t = r.get(i).ok_or_else(usage)?;
                i += 1;
                let ratio = sym_ratio(t)?;
                c.interval = Some(if key == "down" { 1.0 / ratio } else { ratio });
            }
            "harmony" | "harm" | "chord" => {
                let mut h = Harmony { len: 0, comps: [(0.0, 0.0); 8] };
                while i < r.len() {
                    if is_sym_setting(r[i]) && h.len > 0 {
                        break;
                    }
                    if h.len as usize >= 8 {
                        return Err("sym harmony can contain at most 8 intervals".to_string());
                    }
                    let ratio = sym_ratio(r[i])?;
                    i += 1;
                    let mut weight = 1.0f32;
                    if i < r.len() && !is_sym_setting(r[i]) {
                        if let Some(w) = parse_f32(r[i]) {
                            if !(0.0..=512.0).contains(&w) {
                                return Err("sym harmony weight out of range 0..512".to_string());
                            }
                            weight = w;
                            i += 1;
                        }
                    }
                    h.comps[h.len as usize] = (ratio, weight);
                    h.len += 1;
                }
                if h.len == 0 {
                    return Err(usage());
                }
                c.harmony = Some(h);
            }
            "sym" | "sympathetics" | "tanbura" | "tambura" => {}
            _ => return Err(usage()),
        }
    }
    let sends = c.amount.is_some() || c.mic.is_some() || c.kanun.is_some() || c.bass.is_some() || c.drums.is_some();
    let others = |enabled: bool, decay: bool, drive: bool| {
        c.target.is_none() && !sends && (enabled || c.enabled.is_none()) && (decay || c.decay.is_none()) && (drive || c.drive.is_none())
    };
    Ok(match (c.enabled, c.decay, c.drive) {
        (Some(b), None, None) if others(true, false, false) => SymCmd::On(b),
        (None, Some(d), None) if others(false, true, false) => SymCmd::Decay(d),
        (None, None, Some(g)) if others(false, false, true) => SymCmd::Drive(g),
        _ => SymCmd::Change(c),
    })
}

/// NAME(r) of `commands.md` 9.3.
pub fn interval_name(r: f64) -> String {
    const NAMES: [(f64, &str); 13] = [
        (1.0, "unison"),
        (16.0 / 15.0, "minor-second"),
        (9.0 / 8.0, "second"),
        (6.0 / 5.0, "third"),
        (5.0 / 4.0, "major-third"),
        (4.0 / 3.0, "fourth"),
        (45.0 / 32.0, "tritone"),
        (3.0 / 2.0, "fifth"),
        (8.0 / 5.0, "sixth"),
        (5.0 / 3.0, "major-sixth"),
        (9.0 / 5.0, "minor-seventh"),
        (15.0 / 8.0, "seventh"),
        (2.0, "octave"),
    ];
    for (v, n) in NAMES {
        if (r - v).abs() <= 0.000001 {
            return n.to_string();
        }
    }
    fixed(r, 5)
}

fn harmony_name(r: f64) -> String {
    if (r - 1.0).abs() <= 0.000001 {
        "root".to_string()
    } else {
        interval_name(r)
    }
}

impl SymChange {
    /// SYMSRC (`commands.md` 9.3).
    pub fn src(&self) -> String {
        let mut t = vec!["sym".to_string()];
        if let Some(p) = self.target {
            t.push(p.name().to_string());
        }
        if let Some(b) = self.enabled {
            t.push(if b { "on" } else { "off" }.to_string());
        }
        if let Some(d) = self.decay {
            t.push(format!("decay {}", short32(d)));
        }
        if let Some(g) = self.drive {
            t.push(format!("drive {}", short32(g)));
        }
        if let Some(r) = self.interval {
            if r < 1.0 {
                t.push(format!("down {}", interval_name(1.0 / r)));
            } else {
                t.push(format!("up {}", interval_name(r)));
            }
        }
        if let Some(h) = self.harmony {
            t.push("harmony".to_string());
            for (r, w) in h.components() {
                t.push(format!("{} {}", harmony_name(*r), fixed(*w as f64, 2)));
            }
        }
        for (name, v) in [("amount", self.amount), ("mic", self.mic), ("kanun", self.kanun), ("bass", self.bass), ("drums", self.drums)] {
            if let Some(v) = v {
                t.push(format!("{} {}", name, short32(v)));
            }
        }
        t.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vcf(line: &str) -> Result<VcfChange, String> {
        let toks: Vec<&str> = line.split_whitespace().collect();
        let head = toks[0].to_ascii_lowercase();
        parse_vcf(&head, &toks[1..])
    }
    fn fx(line: &str) -> Result<FxChange, String> {
        let toks: Vec<&str> = line.split_whitespace().collect();
        let head = toks[0].to_ascii_lowercase();
        parse_fx(&head, &toks[1..])
    }
    fn sym(line: &str) -> Result<SymCmd, String> {
        let toks: Vec<&str> = line.split_whitespace().collect();
        parse_sym(&toks[1..])
    }

    #[test]
    fn value_change_parse() {
        use ValueChange::*;
        let p = ValueChange::parse;
        assert_eq!(p("+2t"), Some(Tick(2.0)));
        assert_eq!(p("2t"), Some(Tick(2.0)));
        assert_eq!(p("-0.5t"), Some(Tick(-0.5)));
        assert_eq!(p("t"), None);
        assert_eq!(p("120"), Some(Set(120.0)));
        assert_eq!(p(".5"), Some(Set(0.5)));
        assert_eq!(p("1.5"), Some(Set(1.5)));
        assert_eq!(p("12e3"), Some(Set(12000.0)));
        assert_eq!(p("+inf"), Some(Add(f64::INFINITY)));
        assert_eq!(p("--5"), Some(Add(5.0)));
        assert_eq!(p("+-5"), Some(Add(-5.0)));
        assert_eq!(p("*-2"), Some(Mul(-2.0)));
        assert_eq!(p("/0"), Some(Div(0.0)));
        for bad in ["1e2", "1.", "nan", "inf", "é1", "x", "", "e"] {
            assert_eq!(p(bad), None, "{}", bad);
        }
        assert_eq!(Div(0.0).apply(3.0), Err("division by zero".to_string()));
        assert_eq!(Div(-0.0).apply(3.0), Err("division by zero".to_string()));
    }

    #[test]
    fn valsrc() {
        use ValueChange::*;
        assert_eq!(Set(100.0).src(), "100");
        assert_eq!(Add(-0.1).src(), "-0.1");
        assert_eq!(Add(100.0).src(), "+100");
        assert_eq!(Add(-0.0).src(), "+0");
        assert_eq!(Mul(1.1).src(), "*1.1");
        assert_eq!(Div(4.0).src(), "/4");
        assert_eq!(Tick(-5.0).src(), "-5t");
        assert_eq!(Tick(2.0).src(), "+2t");
        assert_eq!(Tick(-0.0).src(), "+0t");
        assert_eq!(ValueChange::parse(&Tick(-0.0).src()), Some(Tick(0.0)));
    }

    #[test]
    fn vcf_sources_and_describe() {
        assert_eq!(vcf("vcf bass 900 0.65 3.5").unwrap().src(), "vcf bass cut 900 res 0.65 drive 3.5");
        assert_eq!(vcf("vcf kanun cut=+100 wave=SAW").unwrap().src(), "vcf kanun cut +100 wave saw");
        assert_eq!(vcf("res 0.5").unwrap().src(), "vcf res 0.5");
        assert_eq!(vcf("vcf mic cut 800 wave saw").unwrap().src(), "vcf mic cut 800");
        assert_eq!(vcf("vcf mix off").unwrap().src(), "vcf off");
        assert_eq!(vcf("vcf").unwrap().src(), "vcf");
        assert_eq!(vcf("vcf bass").unwrap_err(), USAGE_VCF);
        assert_eq!(vcf("vcf on").unwrap_err(), USAGE_VCF);
        assert_eq!(vcf("vcf kanun foo=3").unwrap_err(), "unknown vcf parameter 'foo'");
        assert_eq!(vcf("vcf kanun cut 800 res").unwrap_err(), USAGE_VCF);
        assert_eq!(vcf("vcf kanun cut 800 drive").unwrap().src(), "vcf kanun cut 800");
        assert_eq!(vcf("vcf kanun drive cut 800").unwrap().src(), "vcf kanun cut 800");
        assert_eq!(vcf("filter mic 800").unwrap_err(), USAGE_VCF);
        assert_eq!(vcf("vcf cut -0").unwrap().src(), "vcf cut +0");
        let mut b = VcfBank::default();
        let t = b.apply(&vcf("vcf").unwrap()).unwrap();
        assert_eq!(b.describe(t), "vcf all cut 1200.0 Hz  res 0.35  drive 1.50  sin");
        let mut b = VcfBank::default();
        let t = b.apply(&vcf("vcf bass 900 0.65 3.5").unwrap()).unwrap();
        assert_eq!(b.describe(t), "vcf bass cut 900.0 Hz  res 0.65  drive 3.50  sin");
        assert_eq!(b.focus, Bus::Bass);
        assert!(!b.part(Bus::All).enabled);
        assert_eq!(b.apply(&vcf("vcf cut 25000").unwrap()).unwrap_err(), "vcf cutoff 25000 Hz out of range 10..22000");
        let mut b = VcfBank::default();
        b.apply(&vcf("vcf cut +2t").unwrap()).unwrap();
        assert_eq!(b.part(Bus::All).cutoff, 1200.0);
        assert_eq!(b.part(Bus::All).cutoff_step, 2.0);
        b.tick();
        assert_eq!(b.part(Bus::All).cutoff, 1202.0);
        b.apply(&vcf("vcf cut +0").unwrap()).unwrap();
        assert_eq!(b.part(Bus::All).cutoff_step, 0.0);
    }

    #[test]
    fn fx_sources_and_describe() {
        assert_eq!(fx("rev mix=0.3 room 0.5").unwrap().src(), "reverb mix 0.3 decay 0.5");
        assert_eq!(fx("cab 4x12 mix 0.5").unwrap().src(), "cab vintage mix 0.5");
        assert_eq!(fx("pingpong t 0.5").unwrap().src(), "delay time 0.5");
        assert_eq!(fx("flanger rate +0.1t").unwrap().src(), "flanger rate +0.1t");
        assert_eq!(fx("rev on").unwrap().src(), "reverb");
        assert_eq!(fx("reverb").unwrap().src(), "reverb");
        assert_eq!(fx("fx off").unwrap().src(), "fx off");
        assert_eq!(fx("fx on").unwrap_err(), USAGE_FX);
        assert_eq!(fx("cab bogus").unwrap_err(), "unknown cabinet 'bogus'; use vintage, modern, or open");
        assert_eq!(fx("cab MIX 0.5").unwrap_err(), "unknown cabinet 'MIX'; use vintage, modern, or open");
        assert_eq!(fx("chorus wobble 1").unwrap_err(), "unknown fx parameter 'wobble'");
        assert_eq!(fx("chorus wobble x").unwrap_err(), USAGE_FX);
        assert_eq!(fx("flanger on rate 0.5").unwrap_err(), USAGE_FX);
        assert_eq!(fx("cab off").unwrap().src(), "cab off");
        let mut s = FxSettings::default();
        s.apply(&fx("reverb mix 0.3").unwrap()).unwrap();
        assert_eq!(s.describe(), "flanger off chorus off rev 0.30/0.65 delay off cab off");
        let mut s = FxSettings::default();
        assert_eq!(s.apply(&fx("reverb decay 0.99").unwrap()).unwrap_err(), "reverb decay 0.99 out of range 0..0.98");
        assert_eq!(s.apply(&fx("flanger speed 9").unwrap()).unwrap_err(), "flanger rate 9Hz out of range 0.01..8");
        s.apply(&fx("pingpong t=0.5").unwrap()).unwrap();
        assert_eq!(s.describe(), "flanger off chorus off rev off delay 0.50s/0.42/0.22 cab off");
        let mut s = FxSettings::default();
        s.apply(&fx("cab 4x12 mix 0.5").unwrap()).unwrap();
        assert_eq!(s.describe(), "flanger off chorus off rev off delay off cab vintage 0.50");
    }

    #[test]
    fn sym_parse_classify_src() {
        assert_eq!(sym("sym").unwrap(), SymCmd::On(true));
        assert_eq!(sym("sym off").unwrap(), SymCmd::On(false));
        assert_eq!(sym("sym decay 0.999").unwrap(), SymCmd::Decay(0.999));
        assert_eq!(sym("sym drive 4").unwrap(), SymCmd::Drive(4.0));
        assert_eq!(sym("sym decay 0.5").unwrap_err(), "sym decay out of range 0.9..0.99999");
        let src = |l: &str| match sym(l).unwrap() {
            SymCmd::Change(c) => c.src(),
            other => panic!("{:?}", other),
        };
        assert_eq!(src("sym mic decay 0.9999 gain 8 amt 1.5"), "sym mic decay 0.9999 drive 8 amount 1.5");
        assert_eq!(src("sym MIC decay 0.9999 gain 8 amt 1.5"), "sym mic decay 0.9999 drive 8 amount 1.5");
        assert_eq!(src("sym mic 0.5"), "sym mic 0.5");
        assert_eq!(src("sym interval 7/4"), "sym up 1.75000");
        assert_eq!(src("sym interval 3/2"), "sym up fifth");
        assert_eq!(src("sym down fifth"), "sym down fifth");
        assert_eq!(sym("sym interval 5").unwrap_err(), "sym interval ratio out of range 1/4..4/1");
        assert_eq!(src("sym harmony root third fourth octave"), "sym harmony root 1.00 third 1.00 fourth 1.00 octave 1.00");
        assert_eq!(
            sym("sym harmony root root root root root root root root root").unwrap_err(),
            "sym harmony can contain at most 8 intervals"
        );
        assert_eq!(sym("sym on up fifth").unwrap(), SymCmd::On(true));
        assert_eq!(sym("sym decay 0.999 up fifth").unwrap(), SymCmd::Decay(0.999));
        assert_eq!(sym("sym harmony root mic 1").unwrap_err(), USAGE_SYM);
        assert_eq!(sym("sym interval 1/0").unwrap_err(), "sym interval ratio cannot divide by zero");
        assert_eq!(src("sym on decay 0.999 drive 1 amount 0.99"), "sym on decay 0.999 drive 1 amount 0.99");
        assert_eq!(src("sym harmony root 0.50 third 0.25 fifth 0.10 octave 0.15"), "sym harmony root 0.50 third 0.25 fifth 0.10 octave 0.15");
    }
}
