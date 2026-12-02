//! The recording's HUD, `maqam-live.ass` (`services.md` 1.8), built exactly as the reference
//! describes it from the timeline rows and the recorder's entries.

use maqam_core::num::fixed;
use maqam_core::timeline::{Control, Id, Row, RowKind};
use maqam_dsp::recorder::RecordEntry;

use super::geometry::Score;

const SR: f64 = 44100.0;

/// `fmt(s)` = `{h}:{m:02}:{sec:02}.{cs:02}`.
pub fn fmt_time(s: f64) -> String {
    let h = (s / 3600.0).trunc();
    let m = ((s % 3600.0) / 60.0).trunc();
    let sec = (s % 60.0).trunc();
    let cs = ((s % 1.0) * 100.0).trunc();
    format!("{}:{:02}:{:02}.{:02}", h as u64, m as u64, sec as u64, cs as u64)
}

/// Pad on the right to `w` characters (never truncates).
pub fn pad(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n >= w {
        s.to_string()
    } else {
        format!("{}{}", s, " ".repeat(w - n))
    }
}

const HEADER: &str = "[Script Info]
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720
WrapStyle: 2
[V4+ Styles]
Format: Name,Fontname,Fontsize,PrimaryColour,SecondaryColour,OutlineColour,BackColour,Bold,Italic,Underline,Strikeout,ScaleX,ScaleY,Spacing,Angle,BorderStyle,Outline,Shadow,Alignment,MarginL,MarginR,MarginV,Encoding
Style: Line,DejaVu Sans Mono,24,&H00000000,&H00000000,&H00102004,&H00102004,-1,0,0,0,100,100,0,0,1,0,0,7,20,20,10,1
Style: URL,Arial,20,&H0078DD78,&H0078DD78,&H00102004,&H00102004,-1,0,0,0,110,102,0,0,1,3,1,1,20,20,38,1
Style: JumpCounter,DejaVu Sans Mono,18,&H00909090,&H00909090,&H00102004,&H00102004,-1,0,0,0,100,100,0,0,1,3,1,5,0,0,0,1
[Events]
Format: Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text
";

const ACTIVE: &str = "{\\1c&H0000FF00&}";
const NEXT: &str = "{\\1c&H00FF8080&}";
const OTHER: &str = "{\\1c&H00909090&}";

fn hspace(s: &str) -> String {
    s.replace(' ', "\\h")
}

fn is_stop(r: &Row) -> bool {
    matches!(r.kind, RowKind::Control(Control::Stop))
}

/// The ratio strings of a phrase row joined with ` | `.
pub fn ratios(r: &Row) -> String {
    match &r.kind {
        RowKind::Phrase(p) => p.specs.iter().map(|s| s.ratio_text()).collect::<Vec<_>>().join(" | "),
        _ => String::new(),
    }
}

/// (pass, total) of jump row `id` in a snapshot, or (0, times).
fn snap(entry: &RecordEntry, id: Id, times: u64) -> (u64, u64) {
    entry.jumps.iter().find(|j| j.0 == id).map(|j| (j.1 as u64, j.2)).unwrap_or((0, times))
}

fn counter_text(pass: u64, total: u64) -> String {
    format!("[{}/{}]", (pass + 1).min(total.max(1)), total)
}

/// The text routes: (target position, source position, jump id, times).
fn text_routes(rows: &[Row]) -> Vec<(usize, usize, Id, u64)> {
    let mut v = Vec::new();
    for (pos, r) in rows.iter().enumerate() {
        if let RowKind::Jump { target, times, .. } = &r.kind {
            if let Some(t) = rows.iter().position(|x| x.id == *target) {
                if t != pos {
                    v.push((t, pos, r.id, *times));
                }
            }
        }
    }
    v
}

/// The whole subtitle file.
pub fn build(rows: &[Row], entries: &[RecordEntry], cycles: u64, bar_frames: u64, total_frames: u64, score: &Score) -> String {
    let mut out = String::from(HEADER);
    let n = rows.len();
    let total_secs = total_frames as f64 / SR;
    let per_cycle = (entries.len() as u64 / cycles.max(1)).max(1) as usize;
    let w = rows
        .iter()
        .map(|r| {
            let t = match &r.kind {
                RowKind::Jump { times, .. } => *times,
                RowKind::Phrase(p) => p.repeat.max(1) as u64,
                _ => 1,
            };
            format!("[{}/{}]", t, t).chars().count()
        })
        .max()
        .unwrap_or(0)
        .max(10);
    let routes = text_routes(rows);
    let first_stop = rows.iter().position(is_stop);
    let last_entry_row = entries.last().map(|e| e.row);
    for (i, e) in entries.iter().enumerate() {
        let start_s = e.start_frame as f64 / SR;
        let end_s = (e.start_frame + e.frames) as f64 / SR;
        let t0 = fmt_time(start_s);
        let t1 = fmt_time(end_s);
        let sub_s = 60.0 / (e.bpm * 2.0);
        let cyc = if cycles > 1 { format!("  cycle {}/{}", i / per_cycle + 1, cycles) } else { String::new() };
        let hdr = format!("   bpm:{} sus:{}s{}", pad(&format!("{}", e.bpm.round() as i64), 4), fixed(e.sustain, 1), cyc);
        out.push_str(&format!("Dialogue: 2,{},{},Line,,0,0,0,,{{\\1c&H00A0FF70&}}{}\n", t0, t1, hdr));
        out.push_str(&format!("Dialogue: 2,{},{},URL,,0,0,0,,https://github.com/rfielding/maqam\n", t0, t1));
        for r in &score.routes {
            let times = match &rows[r.jump_row].kind {
                RowKind::Jump { times, .. } => *times,
                _ => 0,
            };
            let (pass, total) = snap(e, r.jump_id, times);
            let (x, y) = r.counter();
            out.push_str(&format!(
                "Dialogue: 1,{},{},JumpCounter,,0,0,0,,{{\\pos({},{})}}{}\n",
                t0,
                t1,
                fixed(x as f64, 0),
                fixed(y as f64, 0),
                counter_text(pass, total)
            ));
        }
        let p = e.row;
        let q = e.play;
        let rr = e.repeat.max(1);
        let leaving = q + 1 >= rr;
        let next_row = entries[i + 1..]
            .iter()
            .find(|x| x.row != p)
            .map(|x| x.row)
            .or_else(|| if i + 1 == entries.len() { first_stop } else { None });
        let upcoming = (0..n).map(|k| (p + 1 + k) % n.max(1)).find_map(|pos| match &rows[pos].kind {
            RowKind::Jump { .. } => Some(Some(pos)),
            RowKind::Phrase(_) => Some(None),
            _ => None,
        });
        let upcoming = upcoming.flatten();
        let lanes = |d: usize| -> String {
            let mut s = String::new();
            for &(tp, sp, jid, times) in &routes {
                let (lo, hi) = (tp.min(sp), tp.max(sp));
                let cell = if d < lo || d > hi {
                    "    "
                } else if d == tp && tp < sp {
                    "┌──>"
                } else if d == tp && tp > sp {
                    "└──>"
                } else {
                    let (pass, total) = snap(e, jid, times);
                    if d == sp && upcoming == Some(sp) && pass + 1 < total.max(1) && leaving {
                        "●   "
                    } else {
                        "│   "
                    }
                };
                s.push_str(cell);
            }
            s
        };
        let mut mv = 30u64;
        for (d, row) in rows.iter().enumerate() {
            let active = d == p && row.is_phrase();
            let is_next = next_row == Some(d) && !active;
            let colour = if active {
                ACTIVE
            } else if is_next {
                NEXT
            } else {
                OTHER
            };
            let marker = if active {
                "▶ "
            } else if is_next {
                if leaving {
                    "▸ "
                } else {
                    "▷ "
                }
            } else {
                "· "
            };
            let prefix = format!("•{}{:>3}: {}{}", colour, row.id, marker, lanes(d));
            let src = row.display_source();
            match &row.kind {
                RowKind::Jump { target, times, .. } => {
                    let (pass, total) = snap(e, row.id, *times);
                    let mut text = format!("{}{} {}", prefix, pad(&counter_text(pass, total), w), src);
                    if !rows.iter().any(|x| x.id == *target) {
                        text.push_str("  [missing target]");
                    }
                    out.push_str(&format!("Dialogue: 2,{},{},Line,,0,0,{},,{}\n", t0, t1, mv, hspace(&text)));
                }
                RowKind::Phrase(ph) => {
                    let rhythm = ph.bar.rhythm_display();
                    let rat = ratios(row);
                    let tail = if rat.is_empty() { String::new() } else { format!("  {}", rat) };
                    if active {
                        let ctr = format!("[{}/{}]", q + 1, rr);
                        let subs = ph.bar.subdivisions().max(1);
                        let chars: Vec<char> = rhythm.chars().collect();
                        for si in 0..subs {
                            let mut rh = String::new();
                            for (ci, ch) in chars.iter().enumerate() {
                                if ci == si {
                                    rh.push_str(&format!(
                                        "{{\\1c&H00000000&\\3c&H00FFFFFF&\\bord6\\shad0}}{}{{\\1c&H0000FF00&\\3c&H00000000&\\bord0\\shad0}}",
                                        ch
                                    ));
                                } else {
                                    rh.push(*ch);
                                }
                            }
                            let text = format!("{}{} {} {}{}", prefix, pad(&ctr, w), pad(&src, 28), rh, tail);
                            let a = start_s + si as f64 * sub_s;
                            let b = (start_s + (si + 1) as f64 * sub_s).min(end_s);
                            out.push_str(&format!(
                                "Dialogue: 2,{},{},Line,,0,0,{},,{}\n",
                                fmt_time(a),
                                fmt_time(b),
                                mv,
                                hspace(&text)
                            ));
                        }
                        let after = start_s + subs as f64 * sub_s;
                        if after < end_s {
                            let text = format!("{}{} {} {}{}", prefix, pad(&ctr, w), pad(&src, 28), rhythm, tail);
                            out.push_str(&format!("Dialogue: 2,{},{},Line,,0,0,{},,{}\n", fmt_time(after), t1, mv, hspace(&text)));
                        }
                    } else {
                        let ctr = format!("[1/{}]", ph.repeat.max(1));
                        let text = format!("{}{} {} {}{}", prefix, pad(&ctr, w), pad(&src, 28), rhythm, tail);
                        out.push_str(&format!("Dialogue: 2,{},{},Line,,0,0,{},,{}\n", t0, t1, mv, hspace(&text)));
                    }
                }
                _ => {
                    let status = if is_stop(row) { "[stop]" } else { "[settings]" };
                    let text = format!("{}{} {}", prefix, pad(status, w), src);
                    out.push_str(&format!("Dialogue: 2,{},{},Line,,0,0,{},,{}\n", t0, t1, mv, hspace(&text)));
                }
            }
            mv += 26;
            if first_stop.is_none() && last_entry_row == Some(d) {
                let last = i + 1 == entries.len();
                let (c, m) = if last { (NEXT, "▸ ") } else { (OTHER, "· ") };
                let text = format!("•{}---: {}{}{} stop", c, m, lanes(d + 1), pad("[stop]", w));
                out.push_str(&format!("Dialogue: 2,{},{},Line,,0,0,{},,{}\n", t0, t1, mv, hspace(&text)));
                mv += 26;
            }
        }
    }
    let bar_secs = bar_frames as f64 / SR;
    if bar_secs < total_secs {
        let (sid, ssrc, sl) = match first_stop {
            Some(sp) => {
                let mut sl = String::new();
                for &(tp, srcp, _, _) in &routes {
                    let (lo, hi) = (tp.min(srcp), tp.max(srcp));
                    sl.push_str(if sp == tp && tp < srcp {
                        "┌──>"
                    } else if sp == tp && tp > srcp {
                        "└──>"
                    } else if sp >= lo && sp <= hi {
                        "│   "
                    } else {
                        "    "
                    });
                }
                (format!("{:>3}: ", rows[sp].id), rows[sp].display_source(), sl)
            }
            None => ("---: ".to_string(), "stop".to_string(), "    ".repeat(routes.len())),
        };
        let text = format!("•{}{}▶ {}{} {}", ACTIVE, sid, sl, pad("[stop]", w), ssrc);
        out.push_str(&format!(
            "Dialogue: 2,{},{},Line,,0,0,{},,{}\n",
            fmt_time(bar_secs),
            fmt_time(total_secs),
            30 + (n as u64 / 2) * 26,
            hspace(&text)
        ));
    }
    out
}
