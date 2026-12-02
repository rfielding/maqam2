//! The ffmpeg filter graphs of a recording (`services.md` 1.9): the tick highlights as drawbox
//! filters, the Gosper rotation expression, and the graphs with and without subtitles.

use std::collections::BTreeMap;

use maqam_core::num::fixed;
use maqam_core::timeline::Row;
use maqam_dsp::recorder::RecordEntry;

use super::geometry::{Score, Tick};

const SR: f64 = 44100.0;

/// A highlight box key: (layer, x, y, w, h, colour).
type Key = (u32, i64, i64, i64, i64, &'static str);

/// A box (x, y, w, h).
type Rect = (i64, i64, i64, i64);

fn boxes(t: &Tick) -> (Rect, Rect) {
    let (o, i) = if t.kick { (6i64, 3i64) } else { (4, 2) };
    let rx = (t.x as f64).round() as i64;
    let ry = (t.y as f64).round() as i64;
    ((rx - o / 2, ry - o / 2, o, o), (rx - i / 2, ry - i / 2, i, i))
}

fn add(map: &mut BTreeMap<Key, Vec<(f64, f64)>>, layer: u32, b: Rect, colour: &'static str, range: (f64, f64)) {
    map.entry((layer, b.0, b.1, b.2, b.3, colour)).or_default().push(range);
}

/// The highlight chain (`null` when there are no boxes).
pub fn highlight_chain(rows: &[Row], entries: &[RecordEntry], bar_frames: u64, score: &Score) -> String {
    let _ = rows;
    let mut map: BTreeMap<Key, Vec<(f64, f64)>> = BTreeMap::new();
    let bar_total = bar_frames as f64 / SR;
    for t in &score.ticks {
        let (o, i) = boxes(t);
        add(&mut map, 0, o, "0x666666@0.72", (0.0, bar_total));
        add(&mut map, 1, i, "0xA0A0A0@0.88", (0.0, bar_total));
    }
    for (idx, e) in entries.iter().enumerate() {
        let start_s = e.start_frame as f64 / SR;
        let end_s = (e.start_frame + e.frames) as f64 / SR;
        let sub_s = 60.0 / (e.bpm * 2.0);
        if let Some(next) = entries[idx + 1..].iter().find(|x| x.row != e.row) {
            for t in score.row_ticks(next.row) {
                let (o, i) = boxes(t);
                add(&mut map, 2, o, "0x8080FF@0.42", (start_s, end_s - 0.0001));
                add(&mut map, 3, i, "0xD0D0FF@0.88", (start_s, end_s - 0.0001));
            }
        }
        let count = score.tick_count(e.row);
        for j in 0..e.subdivisions {
            let range = (start_s + j as f64 * sub_s, start_s + j as f64 * sub_s + sub_s - 0.0001);
            if count > 0 {
                if let Some(t) = score.tick(e.row, j % count) {
                    let (o, i) = boxes(t);
                    add(&mut map, 4, o, "0x44FF88@0.20", range);
                    add(&mut map, 5, i, "0xD8FFAA@0.82", range);
                }
            }
            if j == 0 {
                if let Some(route) = e.arrived.and_then(|jid| score.route_of(jid)) {
                    for c in route.cells().iter().step_by(7) {
                        let z = (c.size as i64 + 3).max(8);
                        let b = ((c.x as f64).round() as i64 - z / 2, (c.y as f64).round() as i64 - z / 2, z, z);
                        add(&mut map, 6, b, "0xD8B060@0.70", range);
                    }
                }
            }
        }
    }
    let mut filters = Vec::new();
    for (k, ranges) in &map {
        for chunk in ranges.chunks(64) {
            let e: Vec<String> = chunk.iter().map(|(a, b)| format!("between(t,{},{})", fixed(*a, 6), fixed(*b, 6))).collect();
            filters.push(format!(
                "drawbox=x={}:y={}:w={}:h={}:color={}:t=fill:enable='{}'",
                k.1,
                k.2,
                k.3,
                k.4,
                k.5,
                e.join("+")
            ));
        }
    }
    if filters.is_empty() {
        "null".to_string()
    } else {
        filters.join(",")
    }
}

/// The Gosper rotation expression ρ.
pub fn rotation(entries: &[RecordEntry], cycles: u64, score: &Score) -> String {
    let ec = ((entries.len() as u64 / cycles.max(1)) as usize).max(1).min(entries.len());
    let cycle_secs = entries[..ec].iter().map(|e| e.frames).sum::<u64>() as f64 / SR;
    let clock = if cycles > 1 && cycle_secs > 0.0 { format!("mod(t,{})", fixed(cycle_secs, 6)) } else { "t".to_string() };
    let mut terms: Vec<String> = Vec::new();
    for e in &entries[..ec] {
        let start_s = e.start_frame as f64 / SR;
        let sub_s = 60.0 / (e.bpm * 2.0);
        let count = score.tick_count(e.row);
        if count == 0 {
            continue;
        }
        for j in 0..e.subdivisions {
            if let Some(t) = score.tick(e.row, j % count) {
                let alpha = ((t.start_t + t.end_t) / 2.0) as f64 * std::f64::consts::TAU;
                let a = start_s + j as f64 * sub_s;
                let b = a + sub_s - 0.0001;
                terms.push(format!("{}*between({},{},{})", fixed(alpha, 6), clock, fixed(a, 6), fixed(b, 6)));
            }
        }
    }
    if terms.is_empty() {
        return "0".to_string();
    }
    while terms.len() > 1 {
        let mut next = Vec::with_capacity(terms.len().div_ceil(2));
        let mut it = terms.into_iter();
        while let Some(l) = it.next() {
            match it.next() {
                Some(r) => next.push(format!("({}+{})", l, r)),
                None => next.push(l),
            }
        }
        terms = next;
    }
    terms.pop().unwrap_or_else(|| "0".to_string())
}

/// G, the Gosper chain.
pub fn gosper_chain(rho: &str, highlights: &str) -> String {
    format!(
        "[2:v]format=rgba,colorkey=0x000000:0.02:0.05,rotate='{}':ow=iw:oh=ih:c=black@0[gosper];[3:v]format=rgba,colorkey=0x000000:0.003:0.02[jumps];[1:v][gosper]overlay=format=auto[carpet0];[carpet0][jumps]overlay=format=auto[carpet1];[carpet1]{}[carpet]",
        rho, highlights
    )
}

const WAVES: &str = "[0:a]showwaves=s=1280x360:mode=cline:rate=30:colors=0x20140C,pad=1280:720:0:360:color=black,colorkey=0x000000:0.04:0.25,format=rgba,colorchannelmixer=aa=0.16[wv]";

/// The graph with subtitles (`maqam-filter.txt`).
pub fn with_subtitles(g: &str, ass_path: &str) -> String {
    format!("{};{};[carpet][wv]overlay=format=auto[base];[base]subtitles={}[v]", g, WAVES, ass_path)
}

/// The plain fallback graph.
pub fn plain(g: &str) -> String {
    format!("{};{};[carpet][wv]overlay=format=auto[v]", g, WAVES)
}
