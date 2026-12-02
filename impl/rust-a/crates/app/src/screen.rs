//! The screen (`terminal.md` 3): every cell of a frame, drawn into a [`Frame`] buffer for the
//! current [`View`]. The terminal module turns frames into escape sequences; tests read cells.

use std::sync::OnceLock;

use maqam_core::app::AppCore;
use maqam_core::num::{fixed, short64};
use maqam_core::reference::LANGUAGE_REFERENCE;
use maqam_core::sequencer::Position;
use maqam_core::settings::{Bus, Effect, FxParam, FxSettings, VcfBank};
use maqam_core::timeline::{Control, Id, RowKind};
use maqam_core::tuning::{jins_color, ratios_text, Registry};
use maqam_dsp::shared::Meters;

use crate::app::UiState;
use crate::text::{char_width, display_char, pad_right, str_width, take_cells, wrap};

/// The help document (`docs/help.md`, shared by every implementation), embedded at build time.
pub const HELP_TEXT: &str = include_str!("../../../../../docs/help.md");

/// A 24-bit color.
pub type Rgb = (u8, u8, u8);

pub const BG: Rgb = (0, 0, 0);
pub const BORDER: Rgb = (0, 255, 0);
pub const ACCENT: Rgb = BORDER;
pub const CMD: Rgb = BORDER;
pub const DIM: Rgb = (0, 180, 0);
pub const ERR: Rgb = (255, 80, 80);
pub const CURRENT_GREEN: Rgb = (80, 255, 120);
pub const NEXT_BLUE: Rgb = (70, 150, 255);
pub const NEXT_DIFFERENT_BLUE: Rgb = (95, 125, 230);
pub const INACTIVE_GRAY: Rgb = (128, 128, 128);
pub const ROW_GUARD: Rgb = (0, 0, 0);

/// Colors of the jump rows with a missing target and of the progress line.
pub const MISSING_STATUS: Rgb = (255, 120, 120);
pub const MISSING_BODY: Rgb = (255, 80, 80);
pub const MISSING_NOTE: Rgb = (255, 100, 100);
pub const REC_RED: Rgb = (200, 80, 80);
pub const BAR_GREEN: Rgb = (0, 200, 100);
pub const PROGRESS_TEXT: Rgb = (160, 160, 180);
pub const NAM_BLUE: Rgb = (120, 170, 255);
pub const HINT: Rgb = (55, 55, 70);
pub const JINS_HELP: Rgb = (0, 160, 0);

/// A cell's colors and attributes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub fg: Rgb,
    pub bg: Rgb,
    pub bold: bool,
    pub underline: bool,
}

impl Style {
    pub const fn fg(fg: Rgb) -> Style {
        Style { fg, bg: BG, bold: false, underline: false }
    }
    pub const fn bold(self) -> Style {
        Style { bold: true, ..self }
    }
    pub const fn underline(self) -> Style {
        Style { underline: true, ..self }
    }
    pub const fn bold_if(self, b: bool) -> Style {
        Style { bold: b, ..self }
    }
}

/// One cell. `text` is the glyph (with any combining marks); empty for the second cell of a
/// wide character.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub text: String,
    pub style: Style,
}

/// A rectangle of cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Rect {
    pub const fn new(x: usize, y: usize, w: usize, h: usize) -> Rect {
        Rect { x, y, w, h }
    }

    /// The interior of a box (`terminal.md` 3.3): empty when w < 3 or h < 3.
    pub fn interior(self) -> Rect {
        if self.w < 3 || self.h < 3 {
            Rect::new(self.x + 1, self.y + 1, 0, 0)
        } else {
            Rect::new(self.x + 1, self.y + 1, self.w - 2, self.h - 2)
        }
    }
}

/// A whole screen of cells and where the hardware cursor goes (`None`: hidden).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub cells: Vec<Cell>,
    pub cursor: Option<(usize, usize)>,
}

impl Frame {
    /// Every cell a space in INACTIVE_GRAY on BG (`terminal.md` 3.1).
    pub fn new(w: usize, h: usize) -> Frame {
        Frame { w, h, cells: vec![Cell { text: " ".to_string(), style: Style::fg(INACTIVE_GRAY) }; w * h], cursor: None }
    }

    pub fn cell(&self, x: usize, y: usize) -> &Cell {
        &self.cells[y * self.w + x]
    }

    /// The text of row `y` (wide characters once).
    pub fn row_text(&self, y: usize) -> String {
        (0..self.w).map(|x| self.cell(x, y).text.as_str()).collect()
    }

    /// The cell index of the `n`-th character of row `y`'s text (for tests on styled text).
    pub fn find(&self, y: usize, needle: &str) -> Option<usize> {
        let text = self.row_text(y);
        let byte = text.find(needle)?;
        let chars_before = text[..byte].chars().count();
        // map characters back to cells
        let mut seen = 0;
        for x in 0..self.w {
            let t = &self.cell(x, y).text;
            if t.is_empty() {
                continue;
            }
            if seen == chars_before {
                return Some(x);
            }
            seen += t.chars().count();
        }
        None
    }

    fn unwide(&mut self, x: usize, y: usize) {
        if x >= self.w {
            return;
        }
        let i = y * self.w + x;
        if self.cells[i].text.is_empty() {
            if x > 0 {
                self.cells[i - 1].text = " ".to_string();
            }
            self.cells[i].text = " ".to_string();
        } else if x + 1 < self.w && self.cells[i + 1].text.is_empty() {
            self.cells[i + 1].text = " ".to_string();
        }
    }

    fn set(&mut self, x: usize, y: usize, c: char, st: Style, wide: bool) {
        self.unwide(x, y);
        if wide {
            self.unwide(x + 1, y);
        }
        let i = y * self.w + x;
        self.cells[i] = Cell { text: c.to_string(), style: st };
        if wide {
            self.cells[i + 1] = Cell { text: String::new(), style: st };
        }
    }

    /// Draw `s` from column `x` on row `y`, clipped to `clip`; returns the column after it (past
    /// the clip's right edge once the text is cut).
    pub fn put(&mut self, clip: Rect, mut x: usize, y: usize, s: &str, st: Style) -> usize {
        let visible = y >= clip.y && y < clip.y + clip.h && y < self.h;
        let right = (clip.x + clip.w).min(self.w);
        for c in s.chars() {
            let cw = char_width(c);
            if cw == 0 {
                if visible && x > clip.x && x <= right {
                    let mut px = x - 1;
                    if self.cell(px, y).text.is_empty() && px > 0 {
                        px -= 1;
                    }
                    let i = y * self.w + px;
                    self.cells[i].text.push(c);
                }
                continue;
            }
            if x < clip.x {
                x += cw;
                continue;
            }
            if x + cw > right {
                return right.max(x) + cw;
            }
            if visible {
                self.set(x, y, display_char(c), st, cw == 2);
            }
            x += cw;
        }
        x
    }
}

/// The region heights (T, C, R, P) for a terminal of `h` rows (`terminal.md` 3.2).
pub fn layout(h: usize) -> [usize; 4] {
    const SMALL: [[usize; 4]; 11] = [
        [0, 0, 0, 0],
        [1, 0, 0, 0],
        [2, 0, 0, 0],
        [3, 0, 0, 0],
        [3, 0, 1, 0],
        [3, 1, 0, 1],
        [3, 1, 1, 1],
        [3, 2, 1, 1],
        [3, 2, 2, 1],
        [3, 3, 2, 1],
        [3, 3, 3, 1],
    ];
    if h >= 11 {
        [h - 8, 3, 4, 1]
    } else {
        SMALL[h]
    }
}

/// What the recording or a download shows on the progress line (`terminal.md` 3.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    Rendering { done: u64, total: u64 },
    Download { downloaded: u64, total: Option<u64>, load_after: bool, name: String },
    Finished(String),
    Idle,
}

/// Everything a frame shows (`terminal.md` 3.10).
pub struct View<'a> {
    pub core: &'a AppCore,
    pub ui: &'a UiState,
    pub pos: Position,
    pub counters: Vec<(Id, u32)>,
    pub underruns: u64,
    pub meters: Meters,
    pub nam: &'static str,
    pub progress: Progress,
}

/// Draw a box (`terminal.md` 3.3).
pub fn draw_box(f: &mut Frame, r: Rect, border: Rgb, title: Option<(&str, Style)>) {
    if r.w == 0 || r.h == 0 {
        return;
    }
    let st = Style::fg(border);
    let right = r.x + r.w - 1;
    let line = |f: &mut Frame, y: usize, l: &str, m: &str, rr: &str| {
        f.put(r, r.x, y, l, st);
        if r.w >= 2 {
            for x in r.x + 1..right {
                f.put(r, x, y, m, st);
            }
            f.put(r, right, y, rr, st);
        }
    };
    line(f, r.y, "┌", "─", "┐");
    if r.h >= 2 {
        for y in r.y + 1..r.y + r.h - 1 {
            f.put(r, r.x, y, "│", st);
            if r.w >= 2 {
                f.put(r, right, y, "│", st);
            }
        }
        line(f, r.y + r.h - 1, "└", "─", "┘");
    }
    if let Some((t, tst)) = title {
        if r.w >= 3 {
            f.put(Rect::new(r.x + 1, r.y, r.w - 2, 1), r.x + 1, r.y, t, tst);
        }
    }
}

/// Draw the whole screen for `v` at `w` x `h` cells.
pub fn draw(v: &View, w: usize, h: usize) -> Frame {
    let mut f = Frame::new(w, h);
    if v.ui.help || v.ui.jins {
        overlay(&mut f, v);
        f.cursor = None;
        return f;
    }
    let [t, c, r, p] = layout(h);
    timeline(&mut f, Rect::new(0, 0, w, t), v);
    command(&mut f, Rect::new(0, t, w, c), v);
    response(&mut f, Rect::new(0, t + c, w, r), v);
    progress(&mut f, Rect::new(0, t + c + r, w, p), v);
    f
}

fn final_component(p: &str) -> String {
    std::path::Path::new(p).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string())
}

/// The header's title (`terminal.md` 3.4).
pub fn title_text(core: &AppCore) -> String {
    let g = final_component(&core.globals_path.to_string_lossy());
    match &core.session_path {
        Some(s) => format!(" maqam-live {} {} ", final_component(s), g),
        None => format!(" maqam-live {} ", g),
    }
}

/// A peak level as the header shows it (`terminal.md` 3.4).
pub fn level_text(raw: u32) -> String {
    if raw == 0 {
        "-∞".to_string()
    } else {
        fixed(20.0 * (raw as f64 / 1_000_000.0).log10(), 0)
    }
}

/// A latency as the header shows it (`--` while unknown).
pub fn latency_text(us: u32) -> String {
    if us == 0 {
        "--".to_string()
    } else {
        format!("{}ms", fixed(us as f64 / 1000.0, 1))
    }
}

/// The header's meter (`terminal.md` 3.4).
pub fn meter_text(v: &View) -> String {
    let xrun = if v.underruns == 0 { String::new() } else { format!("xrun:{}  ", v.underruns) };
    let m = &v.meters;
    format!(
        " {}lat L:{} R:{}  in L:{} R:{}dB post:{}dB NAM:{} ",
        xrun,
        latency_text(m.latency_us[0]),
        latency_text(m.latency_us[1]),
        level_text(m.input[0]),
        level_text(m.input[1]),
        level_text(m.nam),
        v.nam
    )
}

fn header(f: &mut Frame, r: Rect, v: &View) {
    if r.w < 3 {
        return;
    }
    let l = r.w - 2;
    let clip = Rect::new(r.x + 1, r.y, l, 1);
    let title = title_text(v.core);
    let meter = meter_text(v);
    let (tw, mw) = (str_width(&title), str_width(&meter));
    let tst = Style::fg(ACCENT).bold();
    let mst = Style::fg(DIM);
    if mw > l {
        f.put(clip, r.x + 1, r.y, &take_cells(&meter, l), mst);
        return;
    }
    for x in r.x + 1..r.x + 1 + l {
        f.put(clip, x, r.y, " ", Style::fg(BORDER));
    }
    let shown = if tw + mw <= l { title } else { take_cells(&title, l - mw) };
    f.put(clip, r.x + 1, r.y, &shown, tst);
    f.put(clip, r.x + 1 + l - mw, r.y, &meter, mst);
}

fn timeline(f: &mut Frame, r: Rect, v: &View) {
    draw_box(f, r, BORDER, None);
    if r.h == 0 {
        return;
    }
    header(f, r, v);
    rows(f, r.interior(), v);
}

/// The status width S (`terminal.md` 3.4).
pub fn status_width(core: &AppCore) -> usize {
    let mut s = 10;
    for row in &core.timeline.rows {
        let l = match &row.kind {
            RowKind::Phrase(p) => format!("[{0}/{0}]", p.repeat.max(1)).len(),
            RowKind::Jump { times: 0, .. } => "[always]".len(),
            RowKind::Jump { times, .. } => format!("[{0}/{0}]", times).len(),
            _ => 0,
        };
        s = s.max(l);
    }
    s
}

struct Lane {
    t: usize,
    s: usize,
    fail: bool,
}

fn rows(f: &mut Frame, inner: Rect, v: &View) {
    let rows = &v.core.timeline.rows;
    let n = rows.len();
    if n == 0 || inner.w == 0 || inner.h == 0 {
        return;
    }
    let index_of = |id: Id| rows.iter().position(|r| r.id == id);
    let counter = |id: Id| v.counters.iter().find(|(i, _)| *i == id).map(|(_, c)| *c as u64).unwrap_or(0);
    let playing = v.pos.cur % n;
    let cur_repeat = rows[playing].phrase().map(|p| p.repeat.max(1)).unwrap_or(1);
    let last_repeat = v.pos.passes as u64 + 1 >= cur_repeat as u64;
    let next = v.pos.next.filter(|&i| i < n && i != playing);
    let exit = v.pos.exit.filter(|&i| i < n && i != playing);
    let sw = status_width(v.core);
    let mut lanes = Vec::new();
    for (s, row) in rows.iter().enumerate() {
        if let RowKind::Jump { target, fail, .. } = &row.kind {
            if let Some(t) = index_of(*target) {
                if t != s {
                    lanes.push(Lane { t, s, fail: false });
                }
            }
            if let Some(fi) = fail.and_then(index_of) {
                if fi != s {
                    lanes.push(Lane { t: fi, s, fail: true });
                }
            }
        }
    }
    let mut upcoming = None;
    for k in 1..=n {
        let i = (playing + k) % n;
        match rows[i].kind {
            RowKind::Jump { .. } => {
                upcoming = Some(i);
                break;
            }
            RowKind::Phrase(_) => break,
            _ => {}
        }
    }
    let success = |i: usize| match &rows[i].kind {
        RowKind::Jump { times, .. } => *times == 0 || counter(rows[i].id) + 1 < (*times).max(1),
        _ => false,
    };
    let gray = Style::fg(INACTIVE_GRAY);
    for (i, row) in rows.iter().enumerate().take(inner.h) {
        let y = inner.y + i;
        let color = if i == playing {
            CURRENT_GREEN
        } else if Some(i) == next {
            NEXT_BLUE
        } else if Some(i) == exit {
            NEXT_DIFFERENT_BLUE
        } else {
            INACTIVE_GRAY
        };
        let marker = if i == playing {
            "▶ "
        } else if Some(i) == next {
            "▸ "
        } else if Some(i) == exit {
            if last_repeat {
                "▷ "
            } else {
                "◇ "
            }
        } else {
            "· "
        };
        let st = Style::fg(color);
        let mut x = inner.x;
        x = f.put(inner, x, y, "•", Style::fg(ROW_GUARD));
        x = f.put(inner, x, y, &format!("{:>3}: ", row.id), st);
        x = f.put(inner, x, y, marker, st.bold());
        for lane in &lanes {
            let (lo, hi) = (lane.t.min(lane.s), lane.t.max(lane.s));
            let will = upcoming == Some(lane.s) && success(lane.s) != lane.fail;
            let (txt, lst) = if i < lo || i > hi {
                ("    ", gray)
            } else if i == lane.t {
                (if lane.t < lane.s { "┌──>" } else { "└──>" }, if will { Style::fg(NEXT_DIFFERENT_BLUE) } else { gray })
            } else if i == lane.s && will && last_repeat {
                ("●   ", Style::fg(NEXT_BLUE))
            } else {
                ("│   ", gray)
            };
            x = f.put(inner, x, y, txt, lst);
        }
        match &row.kind {
            RowKind::Phrase(p) => {
                let r = p.repeat.max(1);
                let pl = if i == playing { (v.pos.passes + 1).min(r) } else { 1 };
                x = f.put(inner, x, y, &format!("{:<w$} ", format!("[{}/{}]", pl, r), w = sw), st.bold_if(i == playing));
                x = f.put(inner, x, y, &pad_right(&row.display_source(), 28), st);
                x = f.put(inner, x, y, " ", gray);
                for (k, ch) in p.bar.rhythm_display().chars().enumerate() {
                    let cst = if i == playing && k == v.pos.sub as usize { st.bold().underline() } else { st };
                    x = f.put(inner, x, y, &ch.to_string(), cst);
                }
                let ratios: Vec<String> = p.specs.iter().map(|s| s.ratio_text()).collect();
                if !ratios.is_empty() {
                    f.put(inner, x, y, &format!("  {}", ratios.join(" | ")), Style::fg(DIM));
                }
            }
            RowKind::Jump { target, fail, times } => {
                let status = if *times == 0 {
                    "[always]".to_string()
                } else {
                    format!("[{}/{}]", (counter(row.id) + 1).min(*times), times)
                };
                let missing = index_of(*target).is_none() || fail.map(|f| index_of(f).is_none()).unwrap_or(false);
                let (sst, bst) = if missing {
                    (Style::fg(MISSING_STATUS).bold(), Style::fg(MISSING_BODY).bold())
                } else {
                    (st.bold(), st.bold())
                };
                x = f.put(inner, x, y, &format!("{:<w$} ", status, w = sw), sst);
                x = f.put(inner, x, y, &row.source, bst);
                if missing {
                    f.put(inner, x, y, "  [missing target]", Style::fg(MISSING_NOTE).bold());
                }
            }
            RowKind::Control(_) | RowKind::Nam(_) => {
                let status = if matches!(row.kind, RowKind::Control(Control::Stop)) { "[stop]" } else { "[settings]" };
                x = f.put(inner, x, y, &format!("{:<w$} ", status, w = sw), st);
                f.put(inner, x, y, &row.source, st.bold());
            }
        }
    }
}

fn command(f: &mut Frame, r: Rect, v: &View) {
    draw_box(f, r, BORDER, Some((" cmd ", Style::fg(DIM))));
    let inner = r.interior();
    if inner.w == 0 || inner.h == 0 {
        return;
    }
    let y = inner.y;
    let mut x = f.put(inner, inner.x, y, "> ", Style::fg(DIM));
    let inv = Style { fg: BG, bg: CMD, bold: true, underline: false };
    let input = &v.ui.input;
    let cursor = v.ui.cursor.min(input.len());
    for (k, c) in input.iter().enumerate() {
        x = f.put(inner, x, y, &c.to_string(), if k == cursor { inv } else { Style::fg(CMD) });
    }
    if cursor >= input.len() {
        f.put(inner, x, y, " ", inv);
    }
    let before: usize = input[..cursor].iter().map(|c| char_width(*c)).sum();
    f.cursor = Some(((r.x + 3 + before).min(r.x + r.w - 2), r.y + 1));
}

/// The VCF part of the status line (`terminal.md` 3.6).
pub fn vcf_status(bank: &VcfBank) -> String {
    let st = |b: Bus| {
        let p = bank.part(b);
        format!(
            "{}:{}/{}/{}/{}",
            b.name(),
            fixed(p.cutoff as f64, 0),
            fixed(p.resonance as f64, 2),
            fixed(p.drive as f64, 1),
            p.wave.name()
        )
    };
    if bank.part(Bus::All).enabled {
        return st(Bus::All);
    }
    let on: Vec<String> =
        [Bus::Mic, Bus::Bass, Bus::Kanun, Bus::Drums, Bus::Sym].into_iter().filter(|b| bank.part(*b).enabled).map(st).collect();
    if on.is_empty() {
        "off".to_string()
    } else {
        on.join(" ")
    }
}

/// The effects part of the status line (`terminal.md` 3.6).
pub fn fx_status(fx: &FxSettings) -> String {
    let v = |p: FxParam| fixed(fx.get(p) as f64, 2);
    use FxParam::*;
    let mut on = Vec::new();
    if fx.is_on(Effect::Flanger) {
        on.push(format!("flg:{}/{}/{}", v(FlangerRate), v(FlangerFeedback), v(FlangerMix)));
    }
    if fx.is_on(Effect::Chorus) {
        on.push(format!("chr:{}/{}/{}", v(ChorusRate), v(ChorusDepth), v(ChorusMix)));
    }
    if fx.is_on(Effect::Reverb) {
        on.push(format!("rev:{}/{}", v(ReverbMix), v(ReverbDecay)));
    }
    if fx.is_on(Effect::Delay) {
        on.push(format!("delay:{}/{}/{}", v(DelayTime), v(DelayFeedback), v(DelayMix)));
    }
    if fx.is_on(Effect::Cab) {
        on.push(format!("cab:{}/{}", fx.cab_model.name(), v(CabMix)));
    }
    if on.is_empty() {
        "off".to_string()
    } else {
        on.join(" ")
    }
}

/// The status line shown when there is no message (`terminal.md` 3.6).
pub fn status_line(core: &AppCore) -> String {
    format!(
        "  {}BPM:{} sus:{}s vcf:{} fx:{} vol:{} phrases:{}  [?] help  [z] sound  [z id] jump",
        if core.paused { "⏸ PAUSED  " } else { "" },
        short64(core.bpm),
        fixed(core.sustain, 1),
        vcf_status(&core.vcf),
        fx_status(&core.fx),
        fixed(core.vol as f64, 2),
        core.timeline.len()
    )
}

fn response(f: &mut Frame, r: Rect, v: &View) {
    if r.h == 0 {
        return;
    }
    match &v.core.message {
        Some(m) => {
            draw_box(f, r, BORDER, Some((" response PgUp/PgDn ", Style::fg(DIM))));
            let inner = r.interior();
            if inner.w == 0 || inner.h == 0 {
                return;
            }
            let st = Style::fg(if m.starts_with('✗') { ERR } else { DIM });
            for (k, line) in wrap(m, inner.w).iter().skip(v.ui.msg_scroll).take(inner.h).enumerate() {
                f.put(inner, inner.x, inner.y + k, line, st);
            }
        }
        None => {
            let w = f.w;
            f.put(Rect::new(0, r.y, w, 1), 0, r.y, &status_line(v.core), Style::fg(DIM));
        }
    }
}

/// A progress bar of `b` cells with `filled` cells done (`terminal.md` 3.7).
pub fn bar(b: usize, filled: usize) -> String {
    let mut s = "=".repeat(filled);
    if filled < b {
        s.push('>');
    }
    while s.chars().count() < b {
        s.push(' ');
    }
    s
}

/// A byte count as the download line shows it (`nam.md` 7.4).
pub fn size_text(n: u64) -> String {
    if n >= 1_048_576 {
        format!("{} MiB", fixed(n as f64 / 1_048_576.0, 1))
    } else if n >= 1024 {
        format!("{} KiB", fixed(n as f64 / 1024.0, 0))
    } else {
        format!("{} B", n)
    }
}

fn progress(f: &mut Frame, r: Rect, v: &View) {
    if r.h == 0 {
        return;
    }
    let w = f.w;
    let clip = Rect::new(0, r.y, w, 1);
    let y = r.y;
    match &v.progress {
        Progress::Rendering { done, total } => {
            let pct = (done.saturating_mul(100) / (*total).max(1)).min(100) as usize;
            let b = w.saturating_sub(22).max(4);
            let x = f.put(clip, 0, y, "  ◉ rendering [", Style::fg(REC_RED));
            let x = f.put(clip, x, y, &bar(b, b * pct / 100), Style::fg(BAR_GREEN));
            f.put(clip, x, y, &format!("] {:>3}%", pct), Style::fg(PROGRESS_TEXT));
        }
        Progress::Download { downloaded, total, load_after, name } => {
            let b = w.saturating_sub(36).max(4);
            let action = if *load_after { "load" } else { "cache" };
            let (filled, suffix) = match total {
                Some(t) if *t > 0 => {
                    let pct = (downloaded.saturating_mul(100) / t).min(100) as usize;
                    (b * pct / 100, format!("] {:>3}% {} {}", pct, action, name))
                }
                _ => (0, format!("] {} {} {}", size_text(*downloaded), action, name)),
            };
            let x = f.put(clip, 0, y, "  ↓ NAM [", Style::fg(NAM_BLUE));
            let x = f.put(clip, x, y, &bar(b, filled), Style::fg(BAR_GREEN));
            f.put(clip, x, y, &suffix, Style::fg(PROGRESS_TEXT));
        }
        Progress::Finished(p) => {
            let x = f.put(clip, 0, y, "  ◉ ", Style::fg(REC_RED));
            f.put(clip, x, y, p, Style::fg(PROGRESS_TEXT));
        }
        Progress::Idle => {
            // terminal.md 3.7 case 4: `<ts>` is written literally.
            f.put(clip, 0, y, "  m → record cycle to ./maqam-<ts>.mp4", Style::fg(HINT));
        }
    }
}

/// One line of an overlay: styled segments.
pub type Line = Vec<(String, Style)>;

fn line(prefix: bool, text: &str, st: Style) -> Line {
    let mut l = Vec::new();
    // terminal.md 3.8: the two-space prefix is plain ACCENT; the line's attributes start at the text.
    if prefix {
        l.push(("  ".to_string(), Style::fg(ACCENT)));
    }
    l.push((text.to_string(), st));
    l
}

/// The help overlay's lines (`terminal.md` 3.8).
pub fn help_lines() -> &'static [Line] {
    static LINES: OnceLock<Vec<Line>> = OnceLock::new();
    LINES.get_or_init(|| {
        let acc = Style::fg(ACCENT);
        let head = acc.bold().underline();
        let dim = Style::fg(DIM);
        let mut out = vec![line(true, "maqam-live — README", head), line(true, "Esc closes, Up/Down scroll", dim), Vec::new()];
        for raw in HELP_TEXT.lines() {
            let l = raw.trim_end();
            if l == "```" {
                continue;
            }
            out.push(if l.starts_with("![") {
                line(true, l, dim)
            } else if let Some(rest) = l.strip_prefix("### ") {
                line(true, rest, acc.bold())
            } else if l.starts_with("## ") || l.starts_with("# ") {
                line(true, l.trim_start_matches('#').trim(), head)
            } else if l.starts_with("- ") {
                line(true, l, dim)
            } else {
                line(true, l, acc)
            });
        }
        out.push(Vec::new());
        for l in LANGUAGE_REFERENCE.lines() {
            out.push(if l.ends_with(':') {
                line(true, l, head)
            } else if l.starts_with("- ") || l.starts_with("  - ") || l.starts_with("  note:") {
                line(true, l, dim)
            } else {
                line(true, l, acc)
            });
        }
        out
    })
}

/// The jins registry overlay's lines (`terminal.md` 3.8).
pub fn jins_lines(reg: &Registry) -> Vec<Line> {
    let mut out = vec![
        line(true, "maqam-live — jins registry", Style::fg(ACCENT).bold().underline()),
        line(true, "Esc closes, Up/Down scroll", Style::fg(DIM)),
        Vec::new(),
        line(false, "  audition <Name>|<root> <Name>[, ...]   create <Name> <p/q> …   delete <Name>   ls", Style::fg(JINS_HELP)),
        Vec::new(),
    ];
    let mut entries: Vec<_> = reg.entries().iter().collect();
    entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    for (name, ratios) in entries {
        let c = Style::fg(jins_color(ratios));
        out.push(vec![(format!("  {}", pad_right(name, 14)), c.bold()), (ratios_text(ratios, "  "), c)]);
    }
    out
}

fn overlay(f: &mut Frame, v: &View) {
    let r = Rect::new(0, 0, f.w, f.h);
    draw_box(f, r, ACCENT, None);
    let inner = r.interior();
    if inner.w == 0 || inner.h == 0 {
        return;
    }
    let jins;
    let (lines, scroll): (&[Line], usize) = if v.ui.help {
        (help_lines(), v.ui.help_scroll)
    } else {
        jins = jins_lines(&v.core.registry);
        (&jins, v.ui.jins_scroll)
    };
    for (k, l) in lines.iter().skip(scroll).take(inner.h).enumerate() {
        let mut x = inner.x;
        for (t, st) in l {
            x = f.put(inner, x, inner.y + k, t, *st);
        }
    }
}
