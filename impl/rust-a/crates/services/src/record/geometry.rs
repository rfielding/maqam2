//! The ring geometry of a recording (`services.md` 1.7, `terminal.md` 5.1): score ticks, jump
//! routes, jump-link cells and counter positions, all in f32 as the reference computes them.

use maqam_core::timeline::{Id, Row, RowKind};

pub const CX: f32 = 640.0;
pub const CY: f32 = 360.0;
/// Inner, beat and label radii (`terminal.md` 5.1).
pub const R_I: f32 = 175.0;
pub const R_B: f32 = 214.0;
pub const R_L: f32 = 328.0;

/// `point(r, t)`: t = 0 is the top, t grows clockwise on screen.
pub fn point(r: f32, t: f32) -> (f32, f32) {
    let a = (t - 0.25) * std::f32::consts::TAU;
    (CX + r * a.cos(), CY + r * a.sin())
}

/// One score tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tick {
    pub row_id: Id,
    /// Position of the row in the timeline.
    pub row: usize,
    /// Index of the tick within its row.
    pub score_tick: usize,
    pub start_t: f32,
    pub end_t: f32,
    pub x: f32,
    pub y: f32,
    pub kick: bool,
}

/// One jump route.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Route {
    pub order: usize,
    /// Position and id of the jump row.
    pub jump_row: usize,
    pub jump_id: Id,
    /// Position of the source and target phrase rows.
    pub source_row: usize,
    pub target_row: usize,
    pub source_t: f32,
    /// The target's start, not reduced.
    pub target_t: f32,
}

/// One jump-link cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub x: f32,
    pub y: f32,
    pub size: u32,
}

/// The score geometry of a timeline.
#[derive(Clone, Debug, Default)]
pub struct Score {
    pub ticks: Vec<Tick>,
    pub routes: Vec<Route>,
    /// Per row position: (first tick index, tick count).
    ranges: Vec<(usize, usize)>,
}

impl Score {
    pub fn new(rows: &[Row]) -> Score {
        let mut raw: Vec<(Id, usize, usize, bool)> = Vec::new();
        for (pos, r) in rows.iter().enumerate() {
            if let RowKind::Phrase(p) = &r.kind {
                let mut k = 0;
                for &g in &p.bar.groups {
                    for i in 0..g as usize {
                        raw.push((r.id, pos, k, i == 0));
                        k += 1;
                    }
                }
            }
        }
        let n = raw.len() as f32;
        let ticks: Vec<Tick> = raw
            .iter()
            .enumerate()
            .map(|(k, &(row_id, row, score_tick, kick))| {
                let start_t = k as f32 / n;
                let end_t = (k + 1) as f32 / n;
                let (x, y) = point(R_B, (start_t + end_t) / 2.0);
                Tick { row_id, row, score_tick, start_t, end_t, x, y, kick }
            })
            .collect();
        let mut ranges = vec![(0usize, 0usize); rows.len()];
        for (k, t) in ticks.iter().enumerate() {
            if ranges[t.row].1 == 0 {
                ranges[t.row].0 = k;
            }
            ranges[t.row].1 += 1;
        }
        let mut s = Score { ticks, routes: Vec::new(), ranges };
        let musical: Vec<usize> = (0..rows.len()).filter(|&i| s.has_ticks(i)).collect();
        let mut last: Option<usize> = None;
        for (pos, r) in rows.iter().enumerate() {
            match &r.kind {
                RowKind::Phrase(_) => {
                    if s.has_ticks(pos) {
                        last = Some(pos);
                    }
                }
                RowKind::Jump { target, .. } => {
                    let Some(src) = last else { continue };
                    let tgt = musical
                        .iter()
                        .copied()
                        .find(|&i| rows[i].id == *target)
                        .or_else(|| musical.iter().copied().find(|&i| rows[i].id >= *target))
                        .or_else(|| musical.first().copied());
                    let Some(tgt) = tgt else { continue };
                    let source_t = s.row_ticks(src).last().map(|t| t.end_t).unwrap_or(0.0);
                    let target_t = s.row_ticks(tgt).first().map(|t| t.start_t).unwrap_or(0.0);
                    let order = s.routes.len();
                    s.routes.push(Route { order, jump_row: pos, jump_id: r.id, source_row: src, target_row: tgt, source_t, target_t });
                }
                _ => {}
            }
        }
        s
    }

    fn has_ticks(&self, pos: usize) -> bool {
        self.tick_count(pos) > 0
    }

    /// The ticks of the row at `pos`, in order.
    pub fn row_ticks(&self, pos: usize) -> &[Tick] {
        match self.ranges.get(pos) {
            Some(&(a, n)) => &self.ticks[a..a + n],
            None => &[],
        }
    }

    pub fn tick_count(&self, pos: usize) -> usize {
        self.ranges.get(pos).map(|r| r.1).unwrap_or(0)
    }

    /// Tick `j` of the row at `pos`.
    pub fn tick(&self, pos: usize, j: usize) -> Option<&Tick> {
        self.row_ticks(pos).get(j)
    }

    /// The route of a jump row id.
    pub fn route_of(&self, jump_id: Id) -> Option<&Route> {
        self.routes.iter().find(|r| r.jump_id == jump_id)
    }
}

impl Route {
    /// The target reduced below the source (routes run backwards).
    pub fn reduced_target(&self) -> f32 {
        let mut t = self.target_t;
        while t >= self.source_t {
            t -= 1.0;
        }
        t
    }

    /// The link cells (`services.md` 1.7).
    pub fn cells(&self) -> Vec<Cell> {
        let r = (R_I - 22.0 - 18.0 * self.order as f32).max(58.0);
        let t1 = self.reduced_target();
        let steps = (((self.source_t - t1).abs() * 130.0).ceil() as i64).max(12) as usize;
        (0..=steps)
            .map(|step| {
                let (x, y) = point(r, self.source_t + (t1 - self.source_t) * step as f32 / steps as f32);
                Cell { x, y, size: if step == steps { 7 } else { 5 } }
            })
            .collect()
    }

    /// The jump counter position.
    pub fn counter(&self) -> (f32, f32) {
        point((R_I - 48.0 - 20.0 * self.order as f32).max(46.0), self.source_t)
    }
}
