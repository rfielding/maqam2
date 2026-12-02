//! The carpet still layers of a recording (`terminal.md` 5.2-5.5, `services.md` 1.7): the woven
//! background with its Hilbert border, score ring, tick knots, label boxes and frame; the centre
//! Gosper overlay; the jump-arrows overlay. Binary PPM 1280 x 720 (exact); the pixels follow the
//! reference drawing (free tier, compared by eye).

use maqam_core::timeline::{Row, RowKind};

use super::geometry::{point, Score, CX, CY, R_B, R_I, R_L};

pub const W: usize = 1280;
pub const H: usize = 720;

type Rgb = (u8, u8, u8);

/// An RGB image.
pub struct Canvas {
    pub px: Vec<u8>,
}

impl Default for Canvas {
    fn default() -> Self {
        Canvas::new()
    }
}

#[allow(clippy::too_many_arguments)]
impl Canvas {
    pub fn new() -> Canvas {
        Canvas { px: vec![0; W * H * 3] }
    }

    /// `P6\n1280 720\n255\n` then the rows.
    pub fn ppm(&self) -> Vec<u8> {
        let mut v = b"P6\n1280 720\n255\n".to_vec();
        v.extend_from_slice(&self.px);
        v
    }

    pub fn blend(&mut self, x: i64, y: i64, c: Rgb, a: f32) {
        if x < 0 || y < 0 || x >= W as i64 || y >= H as i64 {
            return;
        }
        let a = a.clamp(0.0, 1.0);
        let i = (y as usize * W + x as usize) * 3;
        for (k, n) in [c.0, c.1, c.2].into_iter().enumerate() {
            let old = self.px[i + k] as f32;
            self.px[i + k] = (old * (1.0 - a) + n as f32 * a).round().clamp(0.0, 255.0) as u8;
        }
    }

    /// Bresenham, both ends inclusive.
    pub fn line(&mut self, x0: i64, y0: i64, x1: i64, y1: i64, c: Rgb, a: f32) {
        let (mut x, mut y) = (x0, y0);
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        let mut guard = 0;
        loop {
            self.blend(x, y, c, a);
            if (x == x1 && y == y1) || guard > 20000 {
                break;
            }
            guard += 1;
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    pub fn thick(&mut self, x0: i64, y0: i64, x1: i64, y1: i64, t: i64, c: Rgb, a: f32) {
        let h = t.max(1) / 2;
        for o in -h..=h {
            self.line(x0 + o, y0, x1 + o, y1, c, a);
            self.line(x0, y0 + o, x1, y1 + o, c, a);
        }
    }

    pub fn thick_f(&mut self, p0: (f32, f32), p1: (f32, f32), t: i64, c: Rgb, a: f32) {
        self.thick(r(p0.0), r(p0.1), r(p1.0), r(p1.1), t, c, a);
    }

    pub fn dot(&mut self, cx: i64, cy: i64, rad: i64, c: Rgb, a: f32) {
        let rad = rad.max(1);
        let r2 = (rad * rad) as f32;
        for dy in -rad..=rad {
            for dx in -rad..=rad {
                let d2 = (dx * dx + dy * dy) as f32;
                if d2 <= r2 {
                    self.blend(cx + dx, cy + dy, c, a * (0.35 + 0.65 * (1.0 - (d2 / r2).sqrt())));
                }
            }
        }
    }

    /// Clockwise or counter-clockwise arc.
    pub fn arc(&mut self, rad: f32, t0: f32, t1: f32, thick: i64, ccw: bool, c: Rgb, a: f32) {
        let (end, span) = arc_span(t0, t1, ccw);
        let steps = ((180.0 * span.abs()).ceil() as i64).max(8);
        let at = |i: i64| -> (f32, f32) {
            let f = i as f32 / steps as f32;
            if ccw {
                point(rad, t0 - span * f)
            } else {
                point(rad, t0 + (end - t0) * f)
            }
        };
        let mut prev = at(0);
        for i in 1..=steps {
            let p = at(i);
            self.thick_f(prev, p, thick, c, a);
            prev = p;
        }
    }

    pub fn chevrons(&mut self, rad: f32, t0: f32, t1: f32, scale: f32, ccw: bool, c: Rgb, a: f32) {
        let (_, span) = arc_span(t0, t1, ccw);
        let steps = ((70.0 * span.abs()).ceil() as i64).max(3);
        for i in 1..steps {
            let f = i as f32 / steps as f32;
            let t = if ccw { t0 - span * f } else { t0 + span * f };
            let p = point(rad, t);
            let ang = (t - 0.25) * std::f32::consts::TAU;
            let d = if ccw { (ang.sin(), -ang.cos()) } else { (-ang.sin(), ang.cos()) };
            let n = (-d.1, d.0);
            let tip = (p.0 + d.0 * scale, p.1 + d.1 * scale);
            let base = (p.0 - d.0 * 0.8 * scale, p.1 - d.1 * 0.8 * scale);
            let off = (n.0 * 0.65 * scale, n.1 * 0.65 * scale);
            self.thick_f((base.0 + off.0, base.1 + off.1), tip, 2, c, a);
            self.thick_f((base.0 - off.0, base.1 - off.1), tip, 2, c, a);
        }
    }

    pub fn text(&mut self, s: &str, x: i64, y: i64, scale: i64, c: Rgb, a: f32) {
        let mut cx = x;
        for ch in s.chars() {
            if let Some(g) = glyph(ch.to_ascii_uppercase()) {
                for (row, bits) in g.iter().enumerate() {
                    for col in 0..5 {
                        if bits & (16 >> col) != 0 {
                            for yy in 0..scale {
                                for xx in 0..scale {
                                    self.blend(cx + col * scale + xx, y + row as i64 * scale + yy, c, a);
                                }
                            }
                        }
                    }
                }
            }
            cx += 6 * scale;
        }
    }
}

fn r(v: f32) -> i64 {
    v.round() as i64
}

/// (end, span) of an arc: clockwise end = t1 (+1 if t1 < t0), span = end - t0;
/// counter-clockwise end = t1 reduced below t0, span = t0 - end.
fn arc_span(t0: f32, t1: f32, ccw: bool) -> (f32, f32) {
    if ccw {
        let mut end = t1;
        while end >= t0 {
            end -= 1.0;
        }
        (end, t0 - end)
    } else {
        let end = if t1 < t0 { t1 + 1.0 } else { t1 };
        (end, end - t0)
    }
}

/// `hash(x)` on u32.
pub fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846ca68b);
    x ^= x >> 16;
    x
}

pub fn hash01(x: u32) -> f32 {
    (hash(x) as f64 / 4294967295.0) as f32
}

const PALETTE: [Rgb; 8] =
    [(88, 44, 122), (32, 110, 78), (30, 104, 132), (148, 74, 46), (132, 105, 42), (78, 92, 126), (118, 70, 112), (108, 78, 48)];

pub fn phrase_color(id: u64) -> Rgb {
    PALETTE[(id % 8) as usize]
}

pub fn dark(c: Rgb, k: f32) -> Rgb {
    let f = |v: u8| (v as f32 * (1.0 - k)).round().clamp(0.0, 255.0) as u8;
    (f(c.0), f(c.1), f(c.2))
}

pub fn light(c: Rgb, k: f32) -> Rgb {
    let f = |v: u8| (v as f32 * (1.0 - k) + 255.0 * k).round().min(255.0) as u8;
    (f(c.0), f(c.1), f(c.2))
}

fn glyph(c: char) -> Option<[u8; 7]> {
    Some(match c {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 14],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 18, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 21, 10],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 16, 30, 1, 1, 30],
        '6' => [14, 16, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 1, 14],
        '/' => [1, 1, 2, 4, 8, 16, 16],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '+' => [0, 4, 4, 31, 4, 4, 0],
        _ => return None,
    })
}

/// `angle(x, y)` in turns, 0 at the top, clockwise.
pub fn angle(x: f32, y: f32) -> f32 {
    ((y - CY).atan2(x - CX) / std::f32::consts::TAU + 1.25).rem_euclid(1.0)
}

/// A weave phrase: its row id, bounds and the row.
struct Phrase<'a> {
    id: u64,
    t0: f32,
    t1: f32,
    row: &'a Row,
}

fn phrases<'a>(rows: &'a [Row], score: &Score) -> Vec<Phrase<'a>> {
    let mut v = Vec::new();
    for (pos, row) in rows.iter().enumerate() {
        let ticks = score.row_ticks(pos);
        if let (Some(f), Some(l)) = (ticks.first(), ticks.last()) {
            v.push(Phrase { id: row.id, t0: f.start_t, t1: l.end_t, row });
        }
    }
    v
}

/// The title of a label box (`terminal.md` 5.5).
pub fn label_title(row: &Row) -> String {
    let mut parts = Vec::new();
    for part in row.source.split(',') {
        let toks: Vec<&str> = part
            .split_whitespace()
            .filter(|t| !t.bytes().all(|b| b.is_ascii_digit()) && !t.starts_with('r'))
            .collect();
        match toks.len() {
            0 => {}
            1 => parts.push(toks[0].to_uppercase()),
            _ => parts.push(format!("{} {}", toks[0], toks[1]).to_uppercase()),
        }
    }
    let t = parts.join("+");
    if !t.is_empty() {
        return t;
    }
    if let RowKind::Phrase(p) = &row.kind {
        if !p.specs.is_empty() {
            return p.specs.iter().map(|s| s.jins.as_str()).collect::<Vec<_>>().join("+").to_uppercase();
        }
    }
    row.source
        .split_whitespace()
        .filter(|t| !t.bytes().all(|b| b.is_ascii_digit()))
        .take(3)
        .collect::<Vec<_>>()
        .join(" ")
        .to_uppercase()
}

/// The ratio line of a label box.
pub fn label_ratios(row: &Row) -> String {
    match &row.kind {
        RowKind::Phrase(p) => p
            .specs
            .iter()
            .flat_map(|s| s.ratios.iter())
            .filter(|r| **r != (1, 1))
            .map(|(a, b)| format!("{}/{}", a, b))
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

fn label_box(cv: &mut Canvas, x: i64, y: i64, title: &str, ratios: &str) {
    let tw = (12 * title.chars().count() as i64).max(6 * ratios.chars().count() as i64).max(48);
    let bw = tw + 16;
    let bh = 42;
    let clampi = |v: i64, lo: i64, hi: i64| if hi < lo { lo } else { v.clamp(lo, hi) };
    let x0 = clampi(x - bw / 2, 74, W as i64 - bw - 74);
    let y0 = clampi(y - bh / 2, 58, H as i64 - bh - 58);
    for yy in y0..y0 + bh {
        for xx in x0..x0 + bw {
            cv.blend(xx, yy, (0, 0, 0), 0.96);
        }
    }
    let edge = (48, 36, 18);
    cv.thick(x0, y0, x0 + bw, y0, 2, edge, 0.82);
    cv.thick(x0, y0 + bh, x0 + bw, y0 + bh, 2, edge, 0.82);
    cv.thick(x0, y0, x0, y0 + bh, 2, edge, 0.82);
    cv.thick(x0 + bw, y0, x0 + bw, y0 + bh, 2, edge, 0.82);
    cv.text(title, x0 + 8, y0 + 7, 2, (150, 112, 54), 0.78);
    cv.text(ratios, x0 + 8, y0 + 26, 1, (118, 88, 42), 0.72);
}

fn hilbert_d2xy(n: i64, d: i64) -> (i64, i64) {
    let (mut x, mut y) = (0i64, 0i64);
    let mut t = d;
    let mut s = 1;
    while s < n {
        let rx = 1 & (t / 2);
        let ry = 1 & (t ^ rx);
        if ry == 0 {
            if rx == 1 {
                x = s - 1 - x;
                y = s - 1 - y;
            }
            std::mem::swap(&mut x, &mut y);
        }
        x += s * rx;
        y += s * ry;
        t /= 4;
        s *= 2;
    }
    (x, y)
}

/// The background image (`terminal.md` 5.3).
pub fn background(rows: &[Row], score: &Score) -> Canvas {
    let mut cv = Canvas::new();
    for y in 0..H {
        for x in 0..W {
            let n = hash01((x as u32).wrapping_mul(73856093) ^ (y as u32).wrapping_mul(19349663));
            let warp = if x % 4 < 2 { 1.08f32 } else { 0.92 };
            let weft = if y % 4 < 2 { 1.04f32 } else { 0.96 };
            let i = (y * W + x) * 3;
            cv.px[i] = (6.0 * warp * weft + 3.0 * n) as u8;
            cv.px[i + 1] = (5.0 * warp * weft + 2.5 * n) as u8;
            cv.px[i + 2] = (4.0 * warp * weft + 2.0 * n) as u8;
        }
    }
    let ph = phrases(rows, score);
    let scale = (2560.0f32 / 63.0).min(1440.0 / 63.0);
    let ox = -640.0 + (2560.0 - 63.0 * scale) / 2.0;
    let oy = -360.0 + (1440.0 - 63.0 * scale) / 2.0;
    let pts: Vec<(f32, f32)> = (0..4096)
        .map(|d| {
            let (gx, gy) = hilbert_d2xy(64, d);
            (ox + gx as f32 * scale, oy + gy as f32 * scale)
        })
        .collect();
    for w in pts.windows(2) {
        let m = ((w[0].0 + w[1].0) / 2.0, (w[0].1 + w[1].1) / 2.0);
        if !(64.0..=1216.0).contains(&m.0) || !(50.0..=670.0).contains(&m.1) || ((m.0 - CX).powi(2) + (m.1 - CY).powi(2)).sqrt() < 248.0 {
            continue;
        }
        let id = if ph.is_empty() {
            0
        } else {
            let k = ((angle(m.0, m.1) * ph.len() as f32).floor() as usize).min(ph.len() - 1);
            ph[k].id
        };
        let c = dark(phrase_color(id), 0.55);
        cv.thick_f(w[0], w[1], 5, dark(c, 0.75), 0.24);
        cv.thick_f(w[0], w[1], 3, c, 0.42);
    }
    cv.dot(CX as i64, CY as i64, 189, (0, 0, 0), 0.78);
    cv.dot(CX as i64, CY as i64, 171, (6, 5, 4), 0.64);
    for p in &ph {
        let lane = dark(phrase_color(p.id), 0.34);
        cv.arc(R_I, p.t0, p.t1, 13, false, lane, 0.84);
        cv.arc(R_I - 16.0, p.t0, p.t1, 4, false, (22, 17, 12), 0.68);
        cv.chevrons(R_I, p.t0, p.t1, 6.0, false, light(lane, 0.18), 0.54);
    }
    for t in &score.ticks {
        let (x, y) = (r(t.x), r(t.y));
        cv.dot(x, y, if t.kick { 4 } else { 3 }, (6, 4, 3), 0.96);
        let c = if t.kick { (194, 142, 80) } else { light(dark(phrase_color(t.row_id), 0.20), 0.08) };
        cv.dot(x, y, if t.kick { 3 } else { 2 }, c, 0.90);
    }
    for p in &ph {
        let (x, y) = point(R_L, ((p.t0 + p.t1) / 2.0).rem_euclid(1.0));
        label_box(&mut cv, r(x), r(y), &label_title(p.row), &label_ratios(p.row));
    }
    let fc = (84, 70, 52);
    let mut x = 24i64;
    while x < 1256 {
        let len = 15 + (18.0 * hash01(x as u32)) as i64;
        cv.line(x, 28, x + (12.0 * hash01(x as u32 + 7) - 6.0) as i64, 28 - len, fc, 0.58);
        cv.line(x, 692, x + (12.0 * hash01(x as u32 + 13) - 6.0) as i64, 692 + len, fc, 0.58);
        x += 8;
    }
    let mut y = 36i64;
    while y < 684 {
        let len = 12 + (16.0 * hash01(y as u32 + 99)) as i64;
        cv.line(38, y, 38 - len, y + (12.0 * hash01(y as u32 + 3) - 6.0) as i64, fc, 0.50);
        cv.line(1242, y, 1242 + len, y + (12.0 * hash01(y as u32 + 5) - 6.0) as i64, fc, 0.50);
        y += 8;
    }
    let bc = (50, 34, 22);
    cv.thick(52, 40, 1228, 40, 8, bc, 0.62);
    cv.thick(52, 680, 1228, 680, 8, bc, 0.62);
    cv.thick(52, 40, 52, 680, 8, bc, 0.62);
    cv.thick(1228, 40, 1228, 680, 8, bc, 0.62);
    cv
}

/// The Gosper curve's points (axiom A, 4 rewrites, 60° turns).
fn gosper_points() -> Vec<(f32, f32)> {
    let mut s = String::from("A");
    for _ in 0..4 {
        let mut n = String::with_capacity(s.len() * 8);
        for c in s.chars() {
            match c {
                'A' => n.push_str("A-B--B+A++AA+B-"),
                'B' => n.push_str("+A-BB--B-A++A+B"),
                o => n.push(o),
            }
        }
        s = n;
    }
    let mut pts = vec![(0.0f64, 0.0f64)];
    let (mut x, mut y, mut h) = (0.0f64, 0.0f64, 0.0f64);
    for c in s.chars() {
        match c {
            'A' | 'B' => {
                x += h.to_radians().cos();
                y += h.to_radians().sin();
                pts.push((x, y));
            }
            '+' => h += 60.0,
            '-' => h -= 60.0,
            _ => {}
        }
    }
    let (minx, maxx) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)));
    let (miny, maxy) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
    let (w, h) = (maxx - minx, maxy - miny);
    let sc = (2.0 * (145.0 - 8.0) / w.max(h).max(0.001)).max(0.001);
    let (mx, my) = ((minx + maxx) / 2.0, (miny + maxy) / 2.0);
    pts.iter().map(|p| ((CX as f64 + (p.0 - mx) * sc) as f32, (CY as f64 + (p.1 - my) * sc) as f32)).collect()
}

/// The centre Gosper overlay (`terminal.md` 5.4).
pub fn gosper(rows: &[Row], score: &Score) -> Canvas {
    let mut cv = Canvas::new();
    let ph = phrases(rows, score);
    let thread = match ph.first() {
        Some(p) => light(dark(phrase_color(p.id), 0.36), 0.18),
        None => (122, 84, 42),
    };
    let pts = gosper_points();
    for w in pts.windows(2) {
        let m = ((w[0].0 + w[1].0) / 2.0, (w[0].1 + w[1].1) / 2.0);
        if ((m.0 - CX).powi(2) + (m.1 - CY).powi(2)).sqrt() > 153.0 {
            continue;
        }
        cv.thick_f(w[0], w[1], 9, (0, 0, 0), 0.74);
        cv.thick_f(w[0], w[1], 5, thread, 0.82);
    }
    cv
}

/// The jump-arrows overlay (`terminal.md` 5.4).
pub fn jumps(score: &Score) -> Canvas {
    let mut cv = Canvas::new();
    for rt in &score.routes {
        let k = rt.order;
        let rad = (153.0 - 18.0 * k as f32).max(58.0);
        let color = if k % 2 == 0 { (170, 126, 72) } else { (150, 104, 60) };
        cv.arc(rad, rt.source_t, rt.target_t, 8, true, (5, 4, 3), 0.76);
        cv.arc(rad, rt.source_t, rt.target_t, 4, true, color, 0.66);
        cv.chevrons(rad, rt.source_t, rt.target_t, 7.5, true, light(color, 0.24), 0.58);
        let (x, y) = point(R_B, rt.target_t.rem_euclid(1.0));
        cv.dot(r(x), r(y), 5, color, 0.88);
    }
    cv
}
