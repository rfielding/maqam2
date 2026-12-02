//! Phrase lines: the repeat suffix, specs, rhythms and the remembered rhythm, the scale, the
//! bar (waypoints, degrees, events), melody evolution and the audition walk
//! (`tuning.md` 4-8, `synthesis.md` 4).

use crate::rng::Lcg;
use crate::tuning::{ratios_text, Pitch, Ratio, Registry, Tuning};

/// The rhythm remembered at startup (`tuning.md` 4.4).
pub const DEFAULT_RHYTHM: [u8; 3] = [3, 3, 2];
/// Bounds (`tuning.md` 4.2, 4.3).
pub const MAX_REPEAT: u64 = 20;
pub const MAX_SPECS: usize = 8;
pub const MAX_GROUPS: usize = 64;

/// The message of an unknown jins in a phrase spec.
pub fn unknown_maqam(word: &str) -> String {
    format!("unknown maqam '{}'  (nah bay hij rast kurd saba ajam major minor modes)", word)
}

/// The message of a repeat above 20.
pub fn repeat_too_many(n: u64) -> String {
    format!("repeat {} is too many; a phrase repeats at most r20 (use a jump for longer loops)", n)
}

/// One parsed spec `<root> <jins> [rhythm]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub root: Pitch,
    /// Canonical (registry) name of the jins.
    pub jins: String,
    /// The jins' ratios as they were in the registry when the phrase was parsed.
    pub ratios: Vec<Ratio>,
    /// The spec's own rhythm, if it has one.
    pub rhythm: Option<Vec<u8>>,
    /// The spec text, trimmed.
    pub source: String,
}

impl Spec {
    /// The ratio text `p/q` joined by single spaces (`tuning.md` 5).
    pub fn ratio_text(&self) -> String {
        ratios_text(&self.ratios, " ")
    }
}

/// A parsed phrase line (before rhythm resolution and building).
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedPhrase {
    /// The whole trimmed line, repeat suffix included.
    pub source: String,
    /// Passes per visit, 1..20.
    pub repeat: u32,
    pub specs: Vec<Spec>,
}

/// Token spans `(start, end)` of whitespace-separated words.
pub fn token_spans(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in s.char_indices() {
        if c.is_whitespace() {
            if let Some(st) = start.take() {
                out.push((st, i));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(st) = start {
        out.push((st, s.len()));
    }
    out
}

/// The repeat suffix (`tuning.md` 4.2): returns the body and the repeat.
pub fn split_repeat(line: &str) -> Result<(&str, u32), String> {
    let spans = token_spans(line);
    let Some(&(ls, le)) = spans.last() else {
        return Err("empty phrase".to_string());
    };
    let lw = line[ls..le].to_ascii_lowercase();
    let alpha_len = lw.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
    let (a, d) = lw.split_at(alpha_len);
    let mut repeat: Option<u64> = None;
    if !d.is_empty() && (a == "r" || a.is_empty()) {
        if let Some(n) = crate::num::parse_digits_u64(d) {
            if a == "r" {
                // tuning.md 4.2: the repeat bound is checked before the empty-body rule (`r25`).
                if n > MAX_REPEAT {
                    return Err(repeat_too_many(n));
                }
                repeat = Some(n);
            } else if n <= MAX_REPEAT {
                repeat = Some(n);
            }
        }
    }
    match repeat {
        Some(n) => {
            let body = line[..ls].trim_end();
            if body.is_empty() {
                return Err("empty phrase".to_string());
            }
            Ok((body, n.max(1) as u32))
        }
        None => Ok((line, 1)),
    }
}

/// The digits `1`..`9` of a rhythm word, other characters dropped (`tuning.md` 4.3).
pub fn parse_rhythm(word: &str) -> Result<Vec<u8>, String> {
    let groups: Vec<u8> = word.bytes().filter(|b| (b'1'..=b'9').contains(b)).map(|b| b - b'0').collect();
    if groups.is_empty() {
        return Err(format!("rhythm '{}' must be non-zero digits", word));
    }
    if groups.len() > MAX_GROUPS {
        return Err(format!("rhythm '{}' has more than 64 groups", word));
    }
    Ok(groups)
}

/// Parse one spec (`tuning.md` 4.3, `commands.md` 8.8).
pub fn parse_spec(piece: &str, reg: &Registry) -> Result<Spec, String> {
    let mut words = piece.split_whitespace();
    let w0 = words.next().ok_or_else(|| "missing pitch".to_string())?;
    let root = Pitch::parse(w0).ok_or_else(|| format!("unknown pitch '{}'", w0))?;
    let w1 = words.next().ok_or_else(|| "missing maqam".to_string())?;
    let (name, ratios) = reg.lookup(w1).ok_or_else(|| unknown_maqam(w1))?;
    let rhythm = match words.next() {
        Some(w2) => Some(parse_rhythm(w2)?),
        None => None,
    };
    Ok(Spec { root, jins: name.to_string(), ratios: ratios.to_vec(), rhythm, source: piece.trim().to_string() })
}

/// Parse a phrase line (already trimmed, non-empty).
pub fn parse_phrase(line: &str, reg: &Registry) -> Result<ParsedPhrase, String> {
    let (body, repeat) = split_repeat(line)?;
    let pieces: Vec<&str> = body.split(',').collect();
    if pieces.len() > MAX_SPECS {
        return Err("a phrase stacks at most 8 ajnas".to_string());
    }
    let mut specs = Vec::with_capacity(pieces.len());
    for p in pieces {
        specs.push(parse_spec(p, reg)?);
    }
    Ok(ParsedPhrase { source: line.to_string(), repeat, specs })
}

/// Resolve every spec's rhythm right to left (`tuning.md` 4.4).
pub fn resolve_rhythms(specs: &[Spec], remembered: &[u8]) -> Vec<Vec<u8>> {
    let mut out = vec![Vec::new(); specs.len()];
    let mut carry: Vec<u8> = remembered.to_vec();
    for i in (0..specs.len()).rev() {
        if let Some(r) = &specs[i].rhythm {
            carry = r.clone();
        }
        out[i] = carry.clone();
    }
    out
}

/// A note event of a subdivision: its frequency and kick (else snare).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoteEvent {
    pub hz: f64,
    pub kick: bool,
}

/// A built bar (`tuning.md` 5, 6).
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    /// The scale `F[0..n)`.
    pub scale: Vec<f64>,
    /// Owner spec of each scale note.
    pub owners: Vec<u8>,
    /// Jins boundaries (display only).
    pub boundaries: Vec<usize>,
    /// Rhythm groups (the last spec's resolved rhythm).
    pub groups: Vec<u8>,
    /// The bar's peak `p`.
    pub peak: usize,
    /// Waypoints `W[0..G]`.
    pub waypoints: Vec<u16>,
    /// One degree per subdivision.
    pub degrees: Vec<u16>,
    /// One event per subdivision.
    pub events: Vec<NoteEvent>,
    /// `R_0`, the bar's root frequency.
    pub root_hz: f64,
}

impl Bar {
    /// Total subdivisions `T`.
    pub fn subdivisions(&self) -> usize {
        self.events.len()
    }

    /// The rhythm display: `X` kick, `.` snare.
    pub fn rhythm_display(&self) -> String {
        self.events.iter().map(|e| if e.kick { 'X' } else { '.' }).collect()
    }

    /// The rhythm groups display: the digits concatenated.
    pub fn groups_display(&self) -> String {
        self.groups.iter().map(|g| (b'0' + g) as char).collect()
    }
}

/// The scale of stacked specs (`tuning.md` 5): `(scale, owners, boundaries, root_hz)`.
pub fn build_scale(specs: &[Spec], tuning: &Tuning) -> (Vec<f64>, Vec<u8>, Vec<usize>, f64) {
    let k = specs.len();
    let roots: Vec<f64> = specs.iter().map(|s| tuning.snap(tuning.hz(&s.root))).collect();
    let r0 = roots[0];
    let u = 2.0 * r0;
    let t = if k > 1 { 50.0 / 1200.0 } else { 23.0 / 1200.0 };
    let mut kept: Vec<(f64, u8)> = Vec::new();
    for (i, s) in specs.iter().enumerate() {
        for &(p, q) in s.ratios.iter() {
            let f = (roots[i] * p as f64) / q as f64;
            if f > u * 1.001 {
                continue;
            }
            if i + 1 < k && (f / roots[i + 1]).log2().abs() < 70.0 / 1200.0 {
                continue;
            }
            if kept.iter().all(|&(g, _)| (f / g).log2().abs() > t) {
                kept.push((f, i as u8));
            }
        }
    }
    kept.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    if let Some(pos) = kept.iter().position(|&(f, _)| (f / r0).log2().abs() < 1.0 / 1200.0) {
        kept.rotate_left(pos);
    }
    let scale: Vec<f64> = kept.iter().map(|x| x.0).collect();
    let owners: Vec<u8> = kept.iter().map(|x| x.1).collect();
    let boundaries: Vec<usize> = (1..owners.len()).filter(|&j| owners[j] != owners[j - 1]).collect();
    (scale, owners, boundaries, r0)
}

/// The waypoints for `G` groups and peak `p` (`tuning.md` 6.2, `zigzag` of `synthesis.md` 4).
pub fn waypoints_into(w: &mut [u16], peak: usize) {
    let g = w.len().saturating_sub(1);
    let pp = peak.min(4) as u16;
    if w.is_empty() {
        return;
    }
    w[0] = 0;
    for (i, slot) in w.iter_mut().enumerate().take(g).skip(1) {
        *slot = if i % 2 == 1 { pp } else { (pp / 2).max(1) };
    }
    w[g] = 0;
}

/// Allocating form of [`waypoints_into`].
pub fn waypoints(groups: usize, peak: usize) -> Vec<u16> {
    let mut w = vec![0u16; groups + 1];
    waypoints_into(&mut w, peak);
    w
}

/// Degrees and events from waypoints (`tuning.md` 6.3, 6.4), in place, no allocation.
pub fn expand_into(waypoints: &[u16], groups: &[u8], scale: &[f64], degrees: &mut [u16], events: &mut [NoteEvent]) {
    let n = scale.len();
    let mut t = 0usize;
    for (j, &g) in groups.iter().enumerate() {
        let from = waypoints.get(j).copied().unwrap_or(0);
        let to = waypoints.get(j + 1).copied().unwrap_or(from);
        for s in 0..g as usize {
            let d = if s == 0 {
                from
            } else {
                let x = from as f64 + (s as f64 / g as f64) * (to as f64 - from as f64);
                (x.round().min(7.0)) as u16
            };
            if t < degrees.len() {
                degrees[t] = d;
                let hz = if n == 0 { 0.0 } else { scale[(d as usize).min(n - 1)] };
                events[t] = NoteEvent { hz, kick: s == 0 && g >= 2 };
            }
            t += 1;
        }
    }
}

/// The bar's peak from the peak degree `P` (`tuning.md` 6.1).
pub fn bar_peak(peak_degree: usize, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let hi = n - 1;
    let lo = 2.min(hi);
    ((peak_degree * n) / 8).clamp(lo, hi)
}

/// Build a bar from resolved specs (`tuning.md` 5, 6).
pub fn build_bar(specs: &[Spec], rhythms: &[Vec<u8>], tuning: &Tuning, peak_degree: usize) -> Bar {
    let (scale, owners, boundaries, root_hz) = build_scale(specs, tuning);
    let groups = rhythms.last().cloned().unwrap_or_else(|| DEFAULT_RHYTHM.to_vec());
    let n = scale.len();
    let peak = bar_peak(peak_degree, n);
    let w = waypoints(groups.len(), peak);
    let total: usize = groups.iter().map(|&g| g as usize).sum();
    let mut degrees = vec![0u16; total];
    let mut events = vec![NoteEvent { hz: 0.0, kick: false }; total];
    expand_into(&w, &groups, &scale, &mut degrees, &mut events);
    Bar { scale, owners, boundaries, groups, peak, waypoints: w, degrees, events, root_hz }
}

/// The peak degree of a typed, appended phrase (`tuning.md` 6.1): `rows` rows of every kind
/// with `subdivisions` summed (controls and jumps count 0).
pub fn append_peak_degree(rows: usize, subdivisions: usize) -> usize {
    if rows == 0 {
        4
    } else {
        ((subdivisions / rows) / 2).clamp(2, 4)
    }
}

/// The audition bar (`tuning.md` 8): degrees `0,0,1,1,...,n-1,n-1,n-2,n-2,...,0,0`, every
/// group of one subdivision (all snares).
pub fn audition_bar(specs: &[Spec], tuning: &Tuning) -> Bar {
    let rhythms = resolve_rhythms(specs, &[1]);
    let mut bar = build_bar(specs, &rhythms, tuning, 4);
    let n = bar.scale.len().max(1);
    let mut walk: Vec<u16> = Vec::new();
    for d in 0..n {
        walk.push(d as u16);
        walk.push(d as u16);
    }
    if n > 1 {
        for d in (0..n - 1).rev() {
            walk.push(d as u16);
            walk.push(d as u16);
        }
    }
    let m = bar.scale.len();
    bar.events = walk
        .iter()
        .map(|&d| NoteEvent { hz: if m == 0 { 0.0 } else { bar.scale[(d as usize).min(m - 1)] }, kick: false })
        .collect();
    bar.groups = vec![1; walk.len()];
    let mut w = walk.clone();
    w.push(0);
    bar.waypoints = w;
    bar.degrees = walk;
    bar
}

/// One melody evolution step (`tuning.md` 7.2, `synthesis.md` 4), in place, no allocation.
/// Draws from `e` exactly where the specification writes them.
pub fn evolve(
    waypoints: &mut [u16],
    groups: &[u8],
    scale: &[f64],
    degrees: &mut [u16],
    events: &mut [NoteEvent],
    e: &mut Lcg,
) {
    let m = waypoints.len();
    let n = scale.len();
    if m < 2 || n == 0 {
        return;
    }
    let mid = (n / 2).max(1);
    let r = e.rand_unit();
    if r < 0.08f32 {
        let lo = mid.saturating_sub(1) as u64;
        let hi = (mid + 2).min(n - 1) as u64;
        let peak = e.rand_range(lo, hi) as usize;
        waypoints_into(waypoints, peak);
    } else if r < 0.20f32 {
        for i in 1..m - 1 {
            if waypoints[i] > 0 {
                waypoints[i] = (waypoints[i] as usize + 1).min(n - 1) as u16;
            }
        }
    } else {
        for i in 1..m - 1 {
            if waypoints[i] > 0 && e.rand_bool(0.15f32) {
                let shift: i64 = if e.rand_bool(0.5f32) { 1 } else { -1 };
                let hi = (n as i64 - 1).max(1);
                waypoints[i] = (waypoints[i] as i64 + shift).clamp(1, hi) as u16;
            }
        }
    }
    waypoints[0] = 0;
    waypoints[m - 1] = 0;
    if m >= 3 && e.rand_bool(0.5f32) {
        waypoints[m - 2] = mid as u16;
    }
    expand_into(waypoints, groups, scale, degrees, events);
}

/// `DISPLAYSRC` of a phrase (`commands.md` 9.5, `timeline.md` 1).
pub fn display_source(source: &str, repeat: u32) -> String {
    if repeat <= 1 {
        return source.to_string();
    }
    let t = source.trim_end();
    let spans = token_spans(t);
    if let Some(&(ls, le)) = spans.last() {
        let last = t[ls..le].to_ascii_lowercase();
        if last.len() > 1 && last.starts_with('r') && last[1..].bytes().all(|b| b.is_ascii_digit()) {
            return source.to_string();
        }
        if last == "r" {
            return format!("{} r{}", t[..ls].trim_end(), repeat);
        }
    }
    format!("{} r{}", t, repeat)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f4(v: &[f64]) -> String {
        v.iter().map(|x| format!("{:.4}", x)).collect::<Vec<_>>().join(" ")
    }
    fn degs(b: &Bar) -> String {
        b.degrees.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(" ")
    }
    fn ws(b: &Bar) -> String {
        b.waypoints.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(" ")
    }
    fn build(line: &str, reg: &Registry, t: &Tuning, remembered: &[u8], peak: usize) -> (ParsedPhrase, Bar) {
        let p = parse_phrase(line, reg).unwrap();
        let r = resolve_rhythms(&p.specs, remembered);
        let b = build_bar(&p.specs, &r, t, peak);
        (p, b)
    }
    fn fresh(line: &str) -> (ParsedPhrase, Bar) {
        build(line, &Registry::builtins(), &Tuning::default(), &DEFAULT_RHYTHM, 4)
    }
    fn events(b: &Bar) -> String {
        b.events
            .iter()
            .map(|e| format!("{}{:.4}", if e.kick { 'K' } else { 'S' }, e.hz))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn tuning_t10_worked_example() {
        let (p, b) = fresh("d bayati 4444");
        assert_eq!(f4(&b.scale), "293.6648 320.3616 348.0472 391.5531 440.4972");
        assert_eq!(b.peak, 2);
        assert_eq!(ws(&b), "0 2 1 2 0");
        assert_eq!(degs(&b), "0 1 1 2 2 2 2 1 1 1 2 2 2 2 1 1");
        assert_eq!(
            events(&b),
            "K293.6648 S320.3616 S320.3616 S348.0472 K348.0472 S348.0472 S348.0472 S320.3616 K320.3616 S320.3616 S348.0472 S348.0472 K348.0472 S348.0472 S320.3616 S320.3616"
        );
        assert_eq!(b.rhythm_display(), "X...X...X...X...");
        assert_eq!(p.specs[0].ratio_text(), "1/1 12/11 32/27 4/3 3/2");
    }

    #[test]
    fn tuning_t5_t6_t8_rebased_scales() {
        let reg = Registry::builtins();
        let mut t = Tuning::default();
        t.tune_to(&Pitch::parse("c").unwrap());
        let (_, b) = build("g hijaz 4444", &reg, &t, &DEFAULT_RHYTHM, 4);
        assert_eq!(f4(&b.scale), "196.2192 206.7165 248.3399 261.6256 294.3288");
        let mut t = Tuning::default();
        t.tune_to(&Pitch::parse("b-").unwrap());
        let (_, b) = build("c rast 4444", &reg, &t, &DEFAULT_RHYTHM, 4);
        assert_eq!(f4(&b.scale), "524.4342 589.9885 643.6238 699.2456 786.6513");
        let mut t = Tuning::default();
        t.tune_to(&Pitch::parse("d").unwrap());
        let (_, b) = build("d bayati 4444", &reg, &t, &DEFAULT_RHYTHM, 4);
        assert_eq!(f4(&b.scale), "293.6648 320.3616 348.0471 391.5530 440.4972");
    }

    #[test]
    fn tuning_t11_stacked() {
        let (_, b) = fresh("d bayati, a nahawand 332");
        assert_eq!(f4(&b.scale), "293.6648 320.3616 348.0472 391.5531 440.4972 495.5593 522.0708 587.3296");
        assert_eq!(b.boundaries, vec![4]);
        assert_eq!(ws(&b), "0 4 2 0");
        assert_eq!(degs(&b), "0 1 3 4 3 3 2 1");
        assert_eq!(
            events(&b),
            "K293.6648 S320.3616 S391.5531 K440.4972 S391.5531 S391.5531 K348.0472 S320.3616"
        );
    }

    #[test]
    fn tuning_t12_to_t16() {
        let (_, b) = fresh("g hijaz 4444");
        assert_eq!(f4(&b.scale), "391.5531 412.5004 495.5593 522.0708 587.3296");
        assert_eq!(degs(&b), "0 1 1 2 2 2 2 1 1 1 2 2 2 2 1 1");
        let (_, b) = fresh("c rast 332332");
        assert_eq!(f4(&b.scale), "522.0708 587.3296 640.7232 696.0943 783.1061");
        assert_eq!(ws(&b), "0 2 1 2 1 2 0");
        assert_eq!(degs(&b), "0 1 1 2 2 1 1 2 2 2 1 1 1 2 2 1");
        assert_eq!(b.rhythm_display(), "X..X..X.X..X..X.");
        let (_, b) = fresh("d saba, b- saba 664");
        assert_eq!(f4(&b.scale), "293.6648 318.1369 348.0472 367.0810 464.0629 502.7348 550.0005 580.0786");
        assert_eq!(ws(&b), "0 4 2 0");
        assert_eq!(degs(&b), "0 1 1 2 3 3 4 4 3 3 3 2 2 2 1 1");
        let mut reg = Registry::builtins();
        reg.create("bayati2", &[(8, 9), (1, 1), (12, 11), (32, 27), (4, 3), (3, 2)]).unwrap();
        let (_, b) = build("d bayati2 44422", &reg, &Tuning::default(), &DEFAULT_RHYTHM, 4);
        assert_eq!(f4(&b.scale), "293.6648 320.3616 348.0472 391.5531 440.4972 261.0354");
        assert_eq!(ws(&b), "0 3 1 3 1 0");
        assert_eq!(degs(&b), "0 1 2 2 3 3 2 2 1 2 2 3 3 2 1 1");
        reg.create("tri", &[(1, 1), (5, 4), (3, 2)]).unwrap();
        let (_, b) = build("d tri 4444", &reg, &Tuning::default(), &DEFAULT_RHYTHM, 4);
        assert_eq!(f4(&b.scale), "293.6648 367.0810 440.4972");
        assert_eq!(degs(&b), "0 1 1 2 2 2 2 1 1 1 2 2 2 2 1 1");
        assert!(events(&b).starts_with("K293.6648 S367.0810 S367.0810 S440.4972 K440.4972"));
    }

    #[test]
    fn tuning_t17_t18_repeat_and_ones() {
        let (p, b) = fresh("d bayati 4");
        assert_eq!(p.repeat, 4);
        assert_eq!(b.groups, vec![3, 3, 2]);
        assert_eq!(ws(&b), "0 2 1 0");
        assert_eq!(degs(&b), "0 1 1 2 2 1 1 1");
        assert_eq!(display_source(&p.source, p.repeat), "d bayati 4 r4");
        let (_, b) = fresh("d bayati 1111");
        assert_eq!(b.groups, vec![1, 1, 1, 1]);
        assert_eq!(degs(&b), "0 2 1 2");
        assert_eq!(events(&b), "S293.6648 S348.0472 S320.3616 S348.0472");
        assert_eq!(b.rhythm_display(), "....");
    }

    #[test]
    fn tuning_t19_t20_t21_rhythm_flow() {
        let reg = Registry::builtins();
        let p = parse_phrase("d bayati 4444, a hijaz", &reg).unwrap();
        let r = resolve_rhythms(&p.specs, &DEFAULT_RHYTHM);
        assert_eq!(r.last().unwrap(), &vec![3, 3, 2]);
        let b = build_bar(&p.specs, &r, &Tuning::default(), 4);
        assert_eq!(b.groups, vec![3, 3, 2]);
        assert_eq!(f4(&b.scale), "293.6648 320.3616 348.0472 391.5531 440.4972 464.0629 557.5043 587.3296");
        let (_, b) = fresh("d bayati, a hijaz 4444");
        assert_eq!(b.groups, vec![4, 4, 4, 4]);
        assert_eq!(ws(&b), "0 4 2 4 0");
        assert_eq!(degs(&b), "0 1 2 3 4 4 3 3 2 3 3 4 4 3 2 1");
        let (_, b) = fresh("a hijaz, d hijaz 332332");
        assert_eq!(
            f4(&b.scale),
            "440.4972 464.0629 557.5043 587.3296 660.7458 293.6648 309.3753 371.6695 391.5531"
        );
        assert_eq!(b.boundaries, vec![5]);
        assert_eq!(ws(&b), "0 4 2 4 2 4 0");
    }

    #[test]
    fn tuning_t22_t23_bright() {
        let mut reg = Registry::builtins();
        reg.create(
            "bright",
            &[(1, 1), (13, 12), (12, 11), (11, 10), (10, 9), (9, 8), (8, 7), (7, 6), (6, 5), (5, 4), (4, 3), (3, 2)],
        )
        .unwrap();
        let (_, b) = build("d bright 864332", &reg, &Tuning::default(), &DEFAULT_RHYTHM, 4);
        assert_eq!(b.scale.len(), 10);
        assert_eq!(
            f4(&b.scale),
            "293.6648 318.1369 323.0313 330.3729 335.6169 342.6089 352.3978 367.0810 391.5531 440.4972"
        );
        assert_eq!(ws(&b), "0 4 2 4 2 4 0");
        assert_eq!(b.subdivisions(), 26);
        let pd = append_peak_degree(1, 3);
        assert_eq!(pd, 2);
        let (_, b) = build("d bright 4444", &reg, &Tuning::default(), &DEFAULT_RHYTHM, pd);
        assert_eq!(b.peak, 2);
        assert_eq!(ws(&b), "0 2 1 2 0");
    }

    #[test]
    fn tuning_t24_to_t28() {
        let reg = Registry::builtins();
        let p = parse_phrase("e- kurd 4040", &reg).unwrap();
        let r = resolve_rhythms(&p.specs, &DEFAULT_RHYTHM);
        let b = build_bar(&p.specs, &r, &Tuning::default(), 4);
        assert_eq!(b.groups, vec![4, 4]);
        assert_eq!(f4(&b.scale), "309.3753 325.9262 366.6670 412.5004 464.0629");
        let p2 = parse_phrase("f+ ajam 9", &reg).unwrap();
        assert_eq!(p2.repeat, 9);
        let r2 = resolve_rhythms(&p2.specs, r.last().unwrap());
        let b2 = build_bar(&p2.specs, &r2, &Tuning::default(), 4);
        assert_eq!(b2.groups, vec![4, 4]);
        assert_eq!(f4(&b2.scale), "371.6695 418.1282 464.5869 495.5593 557.5043");
        let (_, a) = fresh("D4 BAYATI 4444");
        let (_, b) = fresh("d bayati 4444");
        assert_eq!(a, b);
        let (_, c) = fresh("c+ rast 4444");
        assert_eq!(format!("{:.4}", c.root_hz), "293.6648");
        assert_eq!(f4(&c.scale), "293.6648 330.3729 360.4068 391.5531 440.4972");
        let (_, d) = fresh("d4 major 1234567");
        assert_eq!(f4(&d.scale), "293.6648 330.3729 367.0810 391.5531 440.4972 489.4413 550.6215");
        assert_eq!(ws(&d), "0 3 1 3 1 3 1 0");
        assert_eq!(d.rhythm_display(), ".X.X..X...X....X.....X......");
        let mut reg = Registry::builtins();
        reg.create("Drone", &[(1, 1)]).unwrap();
        let (_, b) = build("d drone 44", &reg, &Tuning::default(), &DEFAULT_RHYTHM, 4);
        assert_eq!(f4(&b.scale), "293.6648");
        assert_eq!(b.peak, 0);
        assert_eq!(ws(&b), "0 0 0");
        assert_eq!(events(&b), "K293.6648 S293.6648 S293.6648 S293.6648 K293.6648 S293.6648 S293.6648 S293.6648");
        reg.create("Pair", &[(1, 1), (3, 2)]).unwrap();
        let (_, b) = build("d pair 4444", &reg, &Tuning::default(), &DEFAULT_RHYTHM, 4);
        assert_eq!(f4(&b.scale), "293.6648 440.4972");
        assert_eq!(b.peak, 1);
        assert_eq!(ws(&b), "0 1 1 1 0");
        assert_eq!(degs(&b), "0 0 1 1 1 1 1 1 1 1 1 1 1 1 1 0");
    }

    #[test]
    fn tuning_t29_rejections() {
        let reg = Registry::builtins();
        let e = |s: &str| parse_phrase(s, &reg).unwrap_err();
        assert_eq!(e("h bayati"), "unknown pitch 'h'");
        assert_eq!(e("d"), "missing maqam");
        assert_eq!(e("d bayati,"), "missing pitch");
        assert_eq!(e("r3"), "empty phrase");
        assert_eq!(e("5"), "empty phrase");
        assert_eq!(e("25"), "unknown pitch '25'");
        assert_eq!(e("d bayati x"), "rhythm 'x' must be non-zero digits");
        assert_eq!(e("d bayati 4444 r25"), repeat_too_many(25));
        // the repeat bound is checked before the empty-body rule (tuning.md 4.2, test 29)
        assert_eq!(e("r25"), repeat_too_many(25));
        assert_eq!(e("d b 44"), unknown_maqam("b"));
    }

    #[test]
    fn tuning_t30_t38_repeats() {
        let reg = Registry::builtins();
        let p = |s: &str| parse_phrase(s, &reg).unwrap();
        assert_eq!(p("d bayati 4444 r0").repeat, 1);
        let x = p("d bayati 4444 3");
        assert_eq!(x.repeat, 3);
        assert_eq!(display_source(&x.source, x.repeat), "d bayati 4444 3 r3");
        assert_eq!(p("d bayati 4444 21").repeat, 1);
        let z = p("d bayati 000");
        assert_eq!(z.repeat, 1);
        assert_eq!(z.specs[0].rhythm, None);
        let y = p("d bayati r+3");
        assert_eq!(y.repeat, 1);
        assert_eq!(y.specs[0].rhythm, Some(vec![3]));
        assert_eq!(p("d bayati 4444 +5").repeat, 1);
        let w = p("d bayati 4444 R2");
        assert_eq!(w.repeat, 2);
        assert_eq!(w.source, "d bayati 4444 R2");
        assert_eq!(w.specs[0].source, "d bayati 4444");
        assert_eq!(p("d bayati 21").specs[0].rhythm, Some(vec![2, 1]));
        assert_eq!(p("d bayati 12").repeat, 12);
        assert_eq!(p("d bayati 4").specs[0].rhythm, None);
    }

    #[test]
    fn tuning_t33_case() {
        let mut reg = Registry::builtins();
        reg.create("bayati", &[(1, 1), (9, 8), (5, 4)]).unwrap();
        let (_, b) = build("d bayati 4444", &reg, &Tuning::default(), &DEFAULT_RHYTHM, 4);
        assert_eq!(f4(&b.scale), "293.6648 330.3729 367.0810");
        let (_, b) = build("d Bayati 4444", &reg, &Tuning::default(), &DEFAULT_RHYTHM, 4);
        assert_eq!(b.scale.len(), 5);
    }

    #[test]
    fn tuning_t34_audition_walk() {
        let reg = Registry::builtins();
        let spec = Spec {
            root: Pitch::parse("d").unwrap(),
            jins: "Bayati".into(),
            ratios: reg.get("Bayati").unwrap().to_vec(),
            rhythm: None,
            source: "d Bayati".into(),
        };
        let b = audition_bar(&[spec], &Tuning::default());
        let hz: Vec<String> = b.events.iter().map(|e| format!("{:.4}", e.hz)).collect();
        assert_eq!(
            hz.join(" "),
            "293.6648 293.6648 320.3616 320.3616 348.0472 348.0472 391.5531 391.5531 440.4972 440.4972 391.5531 391.5531 348.0472 348.0472 320.3616 320.3616 293.6648 293.6648"
        );
        assert!(b.events.iter().all(|e| !e.kick));
        assert_eq!(b.subdivisions(), 18);
    }

    #[test]
    fn tuning_t35_evolution_from_start() {
        let (_, mut b) = fresh("d bayati 4444 r4");
        let mut e = Lcg::new();
        let mut seen = vec![ws(&b)];
        for _ in 0..6 {
            evolve(&mut b.waypoints, &b.groups, &b.scale, &mut b.degrees, &mut b.events, &mut e);
            seen.push(ws(&b));
        }
        // plays 1, 2, 3 use 0 2 1 2 0; play 4 uses 0 3 1 2 0
        assert_eq!(seen[0], "0 2 1 2 0");
        assert_eq!(seen[1], "0 2 1 2 0");
        assert_eq!(seen[2], "0 2 1 2 0");
        assert_eq!(seen[3], "0 3 1 2 0");
        assert_eq!(seen[4], "0 3 1 2 0");
        assert_eq!(seen[5], "0 4 2 2 0");
        assert_eq!(seen[6], "0 4 3 2 0");
    }

    #[test]
    fn spec_bounds() {
        let reg = Registry::builtins();
        assert_eq!(
            parse_phrase("d ba, d ba, d ba, d ba, d ba, d ba, d ba, d ba, d ba", &reg).unwrap_err(),
            "a phrase stacks at most 8 ajnas"
        );
        let tok = "1".repeat(65);
        assert_eq!(
            parse_phrase(&format!("d bayati {}", tok), &reg).unwrap_err(),
            format!("rhythm '{}' has more than 64 groups", tok)
        );
    }

    #[test]
    fn display_source_rules() {
        assert_eq!(display_source("f saba 62332 r", 4), "f saba 62332 r4");
        assert_eq!(display_source("d bayati 4 ", 4), "d bayati 4 r4");
        assert_eq!(display_source("d rast 332 r7", 2), "d rast 332 r7");
        assert_eq!(display_source("d rast 332", 1), "d rast 332");
    }
}
