//! Pitch names, the D-based oud lattice, snapping, `tuneto`, the jins registry, custom ajnas
//! and jins colors (`tuning.md` 1-3).

use crate::num::pow2;

/// A parsed pitch token (`tuning.md` 2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pitch {
    /// ASCII lower-case letter `a`..`g`.
    pub letter: u8,
    /// -1, 0 or +1.
    pub accidental: i8,
    /// 0..9 (default 4).
    pub octave: u8,
}

impl Pitch {
    /// Parse a pitch token; `None` when the token is not a pitch.
    pub fn parse(tok: &str) -> Option<Pitch> {
        let b = tok.as_bytes();
        let first = b.first()?.to_ascii_lowercase();
        if !b"cdefgab".contains(&first) {
            return None;
        }
        let mut i = 1;
        let mut accidental = 0i8;
        if i < b.len() {
            match b[i] {
                b'+' | b'#' => {
                    accidental = 1;
                    i += 1;
                }
                b'-' => {
                    accidental = -1;
                    i += 1;
                }
                _ => {}
            }
        }
        let octave = if i >= b.len() {
            4
        } else if b[i].is_ascii_digit() {
            b[i] - b'0'
        } else {
            return None;
        };
        Some(Pitch { letter: first, accidental, octave })
    }

    /// The canonical spelling (source token): `D#4` is `d+`, `b-5` is `b-5`.
    pub fn token(&self) -> String {
        let mut s = String::new();
        s.push(self.letter as char);
        match self.accidental {
            1 => s.push('+'),
            -1 => s.push('-'),
            _ => {}
        }
        if self.octave != 4 {
            s.push((b'0' + self.octave) as char);
        }
        s
    }

    /// Natural pitch class plus the accidental, mod 12 (`tuning.md` 2.5, 9).
    pub fn pitch_class(&self) -> i32 {
        (natural_pc(self.letter) + self.accidental as i32).rem_euclid(12)
    }

    /// MIDI number of `tuning.md` 2.5.
    pub fn midi(&self) -> i32 {
        (self.octave as i32 + 1) * 12 + natural_pc(self.letter) + self.accidental as i32
    }

    /// The lattice ratio `(p, q)` of this pitch (`tuning.md` 2.2).
    pub fn ratio(&self) -> (u32, u32) {
        lattice_ratio(self.letter, self.accidental)
    }
}

fn natural_pc(letter: u8) -> i32 {
    match letter {
        b'c' => 0,
        b'd' => 2,
        b'e' => 4,
        b'f' => 5,
        b'g' => 7,
        b'a' => 9,
        _ => 11,
    }
}

/// The pitch table in its exact order (`tuning.md` 2.2). Order matters for snapping ties.
pub const LATTICE: [(&str, u32, u32); 18] = [
    ("d", 1, 1),
    ("d+", 256, 243),
    ("e-", 256, 243),
    ("e\u{be}", 12, 11),
    ("e", 9, 8),
    ("f", 32, 27),
    ("f+", 81, 64),
    ("g-", 81, 64),
    ("g", 4, 3),
    ("g+", 1024, 729),
    ("a-", 1024, 729),
    ("a", 3, 2),
    ("a+", 128, 81),
    ("b-", 128, 81),
    ("b", 27, 16),
    ("c-", 27, 16),
    ("c", 16, 9),
    ("c+", 1, 1),
];

fn lattice_ratio(letter: u8, accidental: i8) -> (u32, u32) {
    let mut name = String::new();
    name.push(letter as char);
    match accidental {
        1 => name.push('+'),
        -1 => name.push('-'),
        _ => {}
    }
    for (n, p, q) in LATTICE.iter() {
        if *n == name {
            return (*p, *q);
        }
    }
    let bare = (letter as char).to_string();
    for (n, p, q) in LATTICE.iter() {
        if *n == bare {
            return (*p, *q);
        }
    }
    (1, 1)
}

/// The startup base frequency of d4 (`tuning.md` 2.5).
pub const STARTUP_BASE: f64 = 293.6648;

/// The tuning state: the base `B` and the stored `tuneto` pitch token.
#[derive(Clone, Debug, PartialEq)]
pub struct Tuning {
    pub base: f64,
    /// The source token of the last accepted `tuneto` (`d` at startup).
    pub tuneto: String,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning { base: STARTUP_BASE, tuneto: "d".to_string() }
    }
}

impl Tuning {
    /// `hz(letter, accidental, octave)` (`tuning.md` 2.3).
    pub fn hz(&self, p: &Pitch) -> f64 {
        let (n, d) = p.ratio();
        (self.base * (n as f64 / d as f64)) * pow2(p.octave as i32 - 4)
    }

    /// `snap(f)` (`tuning.md` 2.4): always in `[B, 2B)`.
    pub fn snap(&self, f: f64) -> f64 {
        snap_to(self.base, f)
    }

    /// The base that `tuneto p` would set (`tuning.md` 2.5).
    pub fn base_for(p: &Pitch) -> f64 {
        let std = 440.0 * 2f64.powf((p.midi() - 69) as f64 / 12.0);
        let (n, d) = p.ratio();
        std / ((n as f64 / d as f64) * pow2(p.octave as i32 - 4))
    }

    /// Apply `tuneto p`: rebase the lattice and store the token.
    pub fn tune_to(&mut self, p: &Pitch) {
        self.base = Tuning::base_for(p);
        self.tuneto = p.token();
    }
}

/// `snap` against an explicit base.
pub fn snap_to(base: f64, f: f64) -> f64 {
    if !(f.is_finite() && f > 0.0) {
        return base;
    }
    let mut f = f;
    while f < base {
        f *= 2.0;
    }
    while f >= 2.0 * base {
        f /= 2.0;
    }
    let r = f / base;
    let mut best = 0usize;
    let mut best_d = f64::INFINITY;
    for (i, (_, p, q)) in LATTICE.iter().enumerate() {
        let ratio = *p as f64 / *q as f64;
        let d = (ratio / r).log2().abs();
        if d < best_d {
            best_d = d;
            best = i;
        }
    }
    let (_, p, q) = LATTICE[best];
    base * (p as f64 / q as f64)
}

/// A ratio `p/q` of a jins.
pub type Ratio = (u32, u32);

/// Parse a ratio token of `create` (`tuning.md` 3.3, `commands.md` 1.3).
pub fn parse_ratio(tok: &str) -> Option<Ratio> {
    fn term(s: &str) -> Option<u32> {
        let d = s.strip_prefix('+').unwrap_or(s);
        if d.is_empty() || !d.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mut v: u64 = 0;
        for b in d.bytes() {
            v = v * 10 + (b - b'0') as u64;
            if v > u32::MAX as u64 {
                return None;
            }
        }
        if v == 0 {
            None
        } else {
            Some(v as u32)
        }
    }
    match tok.split_once('/') {
        Some((p, q)) => Some((term(p)?, term(q)?)),
        None => Some((term(tok)?, 1)),
    }
}

/// `p/q` joined by `sep`.
pub fn ratios_text(ratios: &[Ratio], sep: &str) -> String {
    ratios.iter().map(|(p, q)| format!("{}/{}", p, q)).collect::<Vec<_>>().join(sep)
}

/// The 22 built-in ajnas (`tuning.md` 3.1).
pub const BUILTIN_AJNAS: [(&str, &[Ratio]); 22] = [
    ("Ajam", &[(1, 1), (9, 8), (5, 4), (4, 3), (3, 2)]),
    ("Aeolian", &[(1, 1), (9, 8), (32, 27), (4, 3), (3, 2), (128, 81), (16, 9)]),
    ("Bayati", &[(1, 1), (12, 11), (32, 27), (4, 3), (3, 2)]),
    ("Diminished", &[(1, 1), (9, 8), (6, 5), (4, 3), (64, 45), (8, 5), (5, 3), (15, 8)]),
    ("Dorian", &[(1, 1), (9, 8), (32, 27), (4, 3), (3, 2), (27, 16), (16, 9)]),
    ("Hijaz", &[(1, 1), (256, 243), (81, 64), (4, 3), (3, 2)]),
    ("Ionian", &[(1, 1), (9, 8), (81, 64), (4, 3), (3, 2), (27, 16), (243, 128)]),
    ("Jiharkah", &[(1, 1), (9, 8), (5, 4), (4, 3), (3, 2)]),
    ("Kurd", &[(1, 1), (256, 243), (32, 27), (4, 3), (3, 2)]),
    ("Locrian", &[(1, 1), (256, 243), (32, 27), (4, 3), (1024, 729), (128, 81), (16, 9)]),
    ("Lydian", &[(1, 1), (9, 8), (81, 64), (729, 512), (3, 2), (27, 16), (243, 128)]),
    ("Major", &[(1, 1), (9, 8), (5, 4), (4, 3), (3, 2), (5, 3), (15, 8)]),
    ("Minor", &[(1, 1), (9, 8), (32, 27), (4, 3), (3, 2), (27, 16), (16, 9)]),
    ("Mixolydian", &[(1, 1), (9, 8), (81, 64), (4, 3), (3, 2), (27, 16), (16, 9)]),
    ("Nahawand", &[(1, 1), (9, 8), (32, 27), (4, 3), (3, 2)]),
    ("Nikriz", &[(1, 1), (256, 243), (81, 64), (4, 3), (3, 2)]),
    ("Phrygian", &[(1, 1), (256, 243), (32, 27), (4, 3), (3, 2), (128, 81), (16, 9)]),
    ("Rast", &[(1, 1), (9, 8), (27, 22), (4, 3), (3, 2)]),
    ("Saba", &[(1, 1), (13, 12), (32, 27), (5, 4)]),
    ("Suznak", &[(1, 1), (9, 8), (27, 22), (4, 3), (3, 2)]),
    ("Zaba", &[(1, 1), (12, 11), (32, 27), (11, 8)]),
    ("Zamzam", &[(1, 1), (16, 15), (32, 27), (6, 5)]),
];

/// Bounds of the registry (`tuning.md` 3.3).
pub const MAX_JINS_NAMES: usize = 256;
pub const MAX_JINS_RATIOS: usize = 64;

/// The jins registry: names (case kept) to non-empty ratio lists, kept sorted by name in
/// byte order (`tuning.md` 3).
#[derive(Clone, Debug, PartialEq)]
pub struct Registry {
    entries: Vec<(String, Vec<Ratio>)>,
}

impl Default for Registry {
    fn default() -> Self {
        Registry::builtins()
    }
}

impl Registry {
    /// The 22 built-in entries.
    pub fn builtins() -> Registry {
        let mut entries: Vec<(String, Vec<Ratio>)> =
            BUILTIN_AJNAS.iter().map(|(n, r)| (n.to_string(), r.to_vec())).collect();
        entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        Registry { entries }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every entry, sorted by name in byte order (the `ls` listing order).
    pub fn entries(&self) -> &[(String, Vec<Ratio>)] {
        &self.entries
    }

    /// Exact (case-sensitive) lookup.
    pub fn get(&self, name: &str) -> Option<&[Ratio]> {
        self.entries.iter().find(|(n, _)| n == name).map(|(_, r)| r.as_slice())
    }

    /// `lookup(s)` (`tuning.md` 3.2): returns the canonical name and its ratios.
    pub fn lookup(&self, s: &str) -> Option<(&str, &[Ratio])> {
        if s.len() < 2 {
            return None;
        }
        if let Some((n, r)) = self.entries.iter().find(|(n, _)| n == s) {
            return Some((n.as_str(), r.as_slice()));
        }
        // entries are sorted in byte order: the first case-insensitive match is the smallest
        if let Some((n, r)) = self.entries.iter().find(|(n, _)| n.eq_ignore_ascii_case(s)) {
            return Some((n.as_str(), r.as_slice()));
        }
        let sb = s.as_bytes();
        let mut best: Option<&(String, Vec<Ratio>)> = None;
        for e in self.entries.iter() {
            let nb = e.0.as_bytes();
            if nb.len() >= sb.len() && nb[..sb.len()].eq_ignore_ascii_case(sb) {
                match best {
                    Some(b) if b.0.len() <= e.0.len() => {}
                    _ => best = Some(e),
                }
            }
        }
        best.map(|(n, r)| (n.as_str(), r.as_slice()))
    }

    /// The execution checks of `create` (`tuning.md` 3.3 steps 6-8), without changing anything.
    pub fn check_create(&self, name: &str, ratios: &[Ratio]) -> Result<(), String> {
        if !ratios.iter().any(|(p, q)| p == q) {
            return Err("scale must include 1/1".to_string());
        }
        for w in ratios.windows(2) {
            let a = w[0].0 as f64 / w[0].1 as f64;
            let b = w[1].0 as f64 / w[1].1 as f64;
            if !(b > a) {
                return Err("scale ratios must be strictly ascending".to_string());
            }
        }
        if self.get(name).is_none() && self.entries.len() >= MAX_JINS_NAMES {
            return Err(format!("too many jins ({}); delete one first", MAX_JINS_NAMES));
        }
        Ok(())
    }

    /// `create` execution: checks then adds or replaces. Returns the success message.
    pub fn create(&mut self, name: &str, ratios: &[Ratio]) -> Result<String, String> {
        self.check_create(name, ratios)?;
        match self.entries.binary_search_by(|e| e.0.as_bytes().cmp(name.as_bytes())) {
            Ok(i) => self.entries[i].1 = ratios.to_vec(),
            Err(i) => self.entries.insert(i, (name.to_string(), ratios.to_vec())),
        }
        Ok(format!("created jins {}", name))
    }

    /// `delete` execution (exact name).
    pub fn delete(&mut self, name: &str) -> Result<String, String> {
        match self.entries.iter().position(|(n, _)| n == name) {
            Some(i) => {
                self.entries.remove(i);
                Ok(format!("deleted jins {}", name))
            }
            None => Err(format!("no jins '{}'", name)),
        }
    }

    /// Entries saved in a session (`tuning.md` 3.3): ratios differing from the built-in of the
    /// same name, or no built-in of that name; sorted by name in byte order.
    pub fn custom_entries(&self) -> Vec<(&str, &[Ratio])> {
        self.entries
            .iter()
            .filter(|(n, r)| {
                match BUILTIN_AJNAS.iter().find(|(b, _)| *b == n.as_str()) {
                    Some((_, br)) => *br != r.as_slice(),
                    None => true,
                }
            })
            .map(|(n, r)| (n.as_str(), r.as_slice()))
            .collect()
    }
}

/// `create` name rule (`tuning.md` 3.3 step 2).
pub fn valid_jins_name(name: &str) -> bool {
    let b = name.as_bytes();
    (2..=32).contains(&b.len())
        && b[0].is_ascii_alphabetic()
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

/// The color of a ratio list (`tuning.md` 3.4).
pub fn jins_color(ratios: &[Ratio]) -> (u8, u8, u8) {
    let key = ratios_text(ratios, "|");
    let mut h: u32 = 2166136261;
    for b in key.bytes() {
        h = h.wrapping_mul(16777619);
        h ^= b as u32;
    }
    const PALETTE: [(f64, f64, f64); 8] = [
        (188.0, 72.0, 84.0),
        (58.0, 136.0, 92.0),
        (72.0, 116.0, 184.0),
        (188.0, 136.0, 52.0),
        (120.0, 86.0, 188.0),
        (48.0, 154.0, 154.0),
        (196.0, 92.0, 44.0),
        (150.0, 124.0, 60.0),
    ];
    let base = PALETTE[(h % 8) as usize];
    let bump = ((h >> 8) % 23) as f64 - 11.0;
    let c = |x: f64| -> u8 { x.round().clamp(0.0, 255.0) as u8 };
    (c(base.0 + bump), c(base.1 - bump * 0.4), c(base.2 + bump * 0.2))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Pitch {
        Pitch::parse(s).unwrap()
    }
    fn r4(x: f64) -> String {
        format!("{:.4}", x)
    }

    #[test]
    fn tuning_t1_pitch_tokens() {
        assert_eq!(Pitch::parse("d"), Some(Pitch { letter: b'd', accidental: 0, octave: 4 }));
        assert_eq!(Pitch::parse("D#3"), Some(Pitch { letter: b'd', accidental: 1, octave: 3 }));
        assert_eq!(Pitch::parse("b-"), Some(Pitch { letter: b'b', accidental: -1, octave: 4 }));
        assert_eq!(Pitch::parse("e45"), Some(Pitch { letter: b'e', accidental: 0, octave: 4 }));
        assert_eq!(Pitch::parse("c"), Some(Pitch { letter: b'c', accidental: 0, octave: 4 }));
        for t in ["h", "dx", "d+-", "d++", "clockin", ""] {
            assert_eq!(Pitch::parse(t), None, "{}", t);
        }
        assert_eq!(p("D#4").token(), "d+");
        assert_eq!(p("b-5").token(), "b-5");
        assert_eq!(p("d4x").token(), "d");
    }

    #[test]
    fn tuning_t2_hz() {
        let t = Tuning::default();
        let cases = [
            ("d4", "293.6648"),
            ("D#3", "154.6876"),
            ("b-4", "464.0629"),
            ("c4", "522.0708"),
            ("c+4", "293.6648"),
            ("e+4", "330.3729"),
            ("a5", "880.9944"),
            ("d0", "18.3541"),
            ("g-2", "92.9174"),
        ];
        for (s, want) in cases {
            assert_eq!(r4(t.hz(&p(s))), want, "{}", s);
        }
    }

    #[test]
    fn tuning_t3_snap() {
        let t = Tuning::default();
        let cases = [
            (300.0, "293.6648"),
            (580.0, "522.0708"),
            (100.0, "391.5531"),
            (1000.0, "495.5593"),
            (311.0, "309.3753"),
            (415.0, "412.5004"),
        ];
        for (f, want) in cases {
            assert_eq!(r4(t.snap(f)), want, "{}", f);
        }
        assert_eq!(t.snap(f64::NAN), t.base);
        assert_eq!(t.snap(-1.0), t.base);
    }

    #[test]
    fn tuning_t4_t6_tuneto_bases() {
        let mut t = Tuning::default();
        t.tune_to(&p("a"));
        assert_eq!(r4(t.hz(&p("d4"))), "293.3333");
        assert_eq!(r4(t.hz(&p("a4"))), "440.0000");
        assert_eq!(r4(Tuning::base_for(&p("c"))), "147.1644");
        assert_eq!(r4(Tuning::base_for(&p("b-"))), "294.9943");
        assert_eq!(r4(Tuning::base_for(&p("c+5"))), "277.1826");
        assert_eq!(r4(Tuning::base_for(&p("e+"))), "310.4251");
        assert_eq!(Tuning::base_for(&p("d")), 293.66476791740756);
        assert_eq!(Tuning::base_for(&p("a2")), Tuning::base_for(&p("a7")));
    }

    #[test]
    fn tuning_t9_lookup() {
        let r = Registry::builtins();
        let name = |s: &str| r.lookup(s).map(|(n, _)| n.to_string());
        assert_eq!(name("ba").as_deref(), Some("Bayati"));
        assert_eq!(name("ma").as_deref(), Some("Major"));
        assert_eq!(name("mi").as_deref(), Some("Minor"));
        assert_eq!(name("za").as_deref(), Some("Zaba"));
        assert_eq!(name("zam").as_deref(), Some("Zamzam"));
        assert_eq!(name("aj").as_deref(), Some("Ajam"));
        assert_eq!(name("ae").as_deref(), Some("Aeolian"));
        assert_eq!(name("b"), None);
        assert_eq!(name("xx"), None);
        let mut r2 = r.clone();
        r2.create("bayati2", &[(8, 9), (1, 1), (12, 11)]).unwrap();
        assert_eq!(r2.lookup("bay").unwrap().0, "Bayati");
        assert_eq!(r2.lookup("bayati2").unwrap().0, "bayati2");
        r2.create("minor", &[(1, 1), (9, 8)]).unwrap();
        assert_eq!(r2.lookup("minor").unwrap().0, "minor");
        assert_eq!(r2.lookup("Minor").unwrap().0, "Minor");
        assert_eq!(r2.lookup("MINOR").unwrap().0, "Minor");
    }

    #[test]
    fn tuning_t36_colors() {
        let r = Registry::builtins();
        let col = |n: &str| jins_color(r.get(n).unwrap());
        assert_eq!(col("Bayati"), (59, 150, 156));
        assert_eq!(col("Hijaz"), (52, 138, 91));
        assert_eq!(col("Major"), (68, 118, 183));
        let all = [
            ("Aeolian", (195, 133, 53)),
            ("Ajam", (182, 74, 83)),
            ("Diminished", (193, 70, 85)),
            ("Dorian", (152, 123, 60)),
            ("Ionian", (111, 90, 186)),
            ("Jiharkah", (182, 74, 83)),
            ("Kurd", (115, 88, 187)),
            ("Locrian", (187, 72, 84)),
            ("Lydian", (179, 140, 50)),
            ("Minor", (152, 123, 60)),
            ("Mixolydian", (197, 68, 86)),
            ("Nahawand", (157, 121, 61)),
            ("Nikriz", (52, 138, 91)),
            ("Phrygian", (118, 87, 188)),
            ("Rast", (126, 84, 189)),
            ("Saba", (192, 134, 53)),
            ("Suznak", (126, 84, 189)),
            ("Zaba", (71, 116, 184)),
            ("Zamzam", (60, 135, 92)),
        ];
        for (n, c) in all {
            assert_eq!(col(n), c, "{}", n);
        }
    }

    #[test]
    fn ratio_grammar() {
        assert_eq!(parse_ratio("3"), Some((3, 1)));
        assert_eq!(parse_ratio("+3/+2"), Some((3, 2)));
        for bad in ["3/", "3/x", "1/2/3", "0/1", "1/0", "4294967296", "", "/2"] {
            assert_eq!(parse_ratio(bad), None, "{}", bad);
        }
        assert_eq!(parse_ratio("4294967295/1"), Some((4294967295, 1)));
    }

    #[test]
    fn registry_listing_sorted() {
        let mut r = Registry::builtins();
        r.create("abc", &[(1, 1)]).unwrap();
        let names: Vec<_> = r.entries().iter().map(|e| e.0.clone()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        assert_eq!(names.last().unwrap(), "abc");
    }
}
