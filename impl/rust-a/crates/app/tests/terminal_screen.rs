//! `terminal.md` §7 conformance tests on the screen, keys, history and completion, with the App
//! in process and every frame drawn into a cell buffer (tests 1-20, 25-27).

use std::path::Path;
use std::sync::Arc;

use maqam_core::channel::AudioSender;
use maqam_core::eventlog::EventLog;
use maqam_core::sequencer::{PlaybackShared, Position};
use maqam_core::timeline::{Row, RowKind};
use maqam_dsp::shared::EngineShared;
use maqam_live::app::App;
use maqam_live::keys::Key;
use maqam_live::screen::*;
use maqam_live::text::pad_right;
use maqam_services::services::{Config, Services};
use maqam_services::testkit::TempDir;
use maqam_services::util::MapEnv;

fn app_in(dir: &Path) -> App {
    let env = MapEnv::new()
        .with("MAQAM_GLOBALS_PATH", dir.join(".globals.ml").to_str().unwrap())
        .with("MAQAM_NAM_CACHE_DIR", dir.join(".nam").to_str().unwrap());
    let services = Services::new(Config::offline(Arc::new(env), dir.to_path_buf()));
    let mut a = App::new(services, AudioSender::disconnected(), PlaybackShared::new(), EngineShared::new(), Arc::new(EventLog::disabled()));
    a.cwd = dir.to_path_buf();
    a
}

fn typ(a: &mut App, s: &str) {
    for c in s.chars() {
        a.key(Key::Char(c));
    }
}

fn submit(a: &mut App, s: &str) {
    typ(a, s);
    a.key(Key::Enter);
}

fn frame(a: &App, w: usize, h: usize) -> Frame {
    draw(&a.view(), w, h)
}

fn pos(cur: usize, sub: u32, passes: u32) -> Position {
    Position { cur, cur_id: None, sub, passes, next: None, exit: None, rows: 0 }
}

fn trimmed(f: &Frame, y: usize) -> String {
    f.row_text(y).trim_end().to_string()
}

/// The text between a box's side borders, trailing spaces removed.
fn inner(f: &Frame, y: usize) -> String {
    let t: String = (1..f.w.saturating_sub(1)).map(|x| f.cell(x, y).text.as_str()).collect();
    t.trim_end().to_string()
}

fn fg_at(f: &Frame, y: usize, needle: &str) -> Rgb {
    let x = f.find(y, needle).unwrap_or_else(|| panic!("{:?} not in {:?}", needle, f.row_text(y)));
    f.cell(x, y).style.fg
}

#[test]
fn terminal_t1_layout_80x24() {
    let d = TempDir::new("t1");
    let a = app_in(d.path());
    assert_eq!(layout(24), [16, 3, 4, 1]);
    let f = frame(&a, 80, 24);
    assert!(f.row_text(0).starts_with('┌'));
    assert!(f.row_text(15).starts_with('└'));
    assert!(f.row_text(16).starts_with("┌ cmd ─"));
    assert!(f.row_text(17).starts_with("│> "));
    assert!(f.row_text(18).starts_with('└'));
    assert!(f.row_text(19).starts_with("┌ response PgUp/PgDn ─"));
    assert!(f.row_text(22).starts_with('└'));
    assert_eq!(trimmed(&f, 23), "  m → record cycle to ./maqam-<ts>.mp4");
    assert_eq!(f.cell(2, 23).style.fg, HINT);
    // The hardware cursor is on the inverted cell after "> ".
    assert_eq!(f.cursor, Some((3, 17)));
    let c = f.cell(3, 17);
    assert_eq!((c.text.as_str(), c.style.fg, c.style.bg, c.style.bold), (" ", BG, CMD, true));
}

#[test]
fn terminal_t2_layout_small_and_tiny() {
    assert_eq!(layout(8), [3, 2, 2, 1]);
    assert_eq!(layout(4), [3, 0, 1, 0]);
    assert_eq!(layout(3), [3, 0, 0, 0]);
    assert_eq!(layout(11), [3, 3, 4, 1]);
    let table = [[0, 0, 0, 0], [1, 0, 0, 0], [2, 0, 0, 0], [3, 0, 0, 0], [3, 0, 1, 0], [3, 1, 0, 1], [3, 1, 1, 1], [3, 2, 1, 1], [3, 2, 2, 1], [3, 3, 2, 1], [3, 3, 3, 1]];
    for (h, row) in table.iter().enumerate() {
        assert_eq!(layout(h), *row, "H = {}", h);
    }
    let d = TempDir::new("t2");
    let mut a = app_in(d.path());
    submit(&mut a, "d bayati 4444; j 0 3; bpm 100");
    let f = frame(&a, 80, 8);
    assert!(f.row_text(0).starts_with('┌') && f.row_text(2).starts_with('└'));
    assert!(f.row_text(3).starts_with("┌ cmd ") && f.row_text(4).starts_with('└'));
    assert!(f.row_text(5).starts_with("┌ response") && f.row_text(6).starts_with('└'));
    assert_eq!(f.cursor, None, "the input row is not visible with C = 2");
    let f = frame(&a, 80, 4);
    assert!(f.row_text(3).starts_with("┌ response"));
    let f = frame(&a, 80, 3);
    assert!(f.row_text(2).starts_with('└'));
    // 3.9: every size is drawn without error, overlays too.
    for w in 0..14 {
        for h in 0..14 {
            let _ = frame(&a, w, h);
        }
    }
    a.ui.help = true;
    for w in 0..6 {
        for h in 0..6 {
            let _ = frame(&a, w, h);
        }
    }
    a.ui.help = false;
    a.core.message = Some("日本語 wide text that wraps across lines and a verylongwordthatexceedseverything".into());
    for w in 0..30 {
        let _ = frame(&a, w, 24);
    }
}

#[test]
fn terminal_t3_header_at_80() {
    let d = TempDir::new("t3");
    let a = app_in(d.path());
    let f = frame(&a, 80, 24);
    assert_eq!(f.row_text(0), "┌ maqam-live .globals.ml      lat L:-- R:--  in L:-∞ R:-∞dB post:-∞dB NAM:none ┐");
    for x in 1..25 {
        assert_eq!(f.cell(x, 0).style, Style::fg(ACCENT).bold(), "title cell {}", x);
    }
    let m = f.find(0, " lat").unwrap();
    for x in m..79 {
        assert_eq!(f.cell(x, 0).style, Style::fg(DIM), "meter cell {}", x);
    }
}

#[test]
fn terminal_t4_header_with_underruns() {
    let d = TempDir::new("t4");
    let a = app_in(d.path());
    let mut v = a.view();
    v.underruns = 3;
    let f = draw(&v, 80, 24);
    assert_eq!(f.row_text(0), "┌ maqam-live .globals xrun:3  lat L:-- R:--  in L:-∞ R:-∞dB post:-∞dB NAM:none ┐");
    // The meter alone longer than the line: its first L cells.
    let f = draw(&v, 30, 24);
    assert_eq!(f.row_text(0), "┌ xrun:3  lat L:-- R:--  in L┐");
}

#[test]
fn terminal_t5_levels() {
    assert_eq!(level_text(500000), "-6");
    assert_eq!(level_text(1000000), "0");
    assert_eq!(level_text(990000), "-0");
    assert_eq!(level_text(0), "-∞");
    assert_eq!(level_text(4000000), "12");
    assert_eq!(latency_text(2500), "2.5ms");
    assert_eq!(latency_text(0), "--");
    let d = TempDir::new("t5");
    let a = app_in(d.path());
    let mut v = a.view();
    v.meters.input = [500000, 990000];
    v.meters.nam = 1000000;
    v.meters.latency_us = [2500, 2500];
    v.nam = "bypass";
    assert_eq!(meter_text(&v), " lat L:2.5ms R:2.5ms  in L:-6 R:-0dB post:0dB NAM:bypass ");
}

#[test]
fn terminal_t6_status_line_at_80() {
    let d = TempDir::new("t6");
    let mut a = app_in(d.path());
    a.key(Key::Esc);
    let f = frame(&a, 80, 24);
    assert_eq!(f.row_text(19), "  BPM:120 sus:1.2s vcf:off fx:off vol:1.00 phrases:0  [?] help  [z] sound  [z id");
    for x in 0..80 {
        assert_eq!(f.cell(x, 19).style.fg, DIM);
    }
    submit(&mut a, "z");
    assert!(a.core.paused, "{:?}", a.core.message);
    a.key(Key::Esc);
    let row = frame(&a, 80, 24).row_text(19);
    assert!(row.starts_with("  ⏸ PAUSED  BPM:120"), "{}", row);
    // vcf and fx statuses.
    submit(&mut a, "vcf bass cut 800 res 0.5; vcf kanun cut 1200; reverb on; cab modern");
    a.key(Key::Esc);
    let s = status_line(&a.core);
    assert!(s.contains("vcf:bass:800/0.50/1.5/sin kanun:1200/0.35/1.5/sin fx:rev:0.18/0.65 cab:modern/1.00 "), "{}", s);
    submit(&mut a, "vcf all cut 500");
    assert!(status_line(&a.core).contains("vcf:all:500/0.35/1.5/sin fx:"), "{}", status_line(&a.core));
}

#[test]
fn terminal_t7_initial_message() {
    let d = TempDir::new("t7");
    let mut a = app_in(d.path());
    let f = frame(&a, 80, 24);
    assert!(f.row_text(19).starts_with("┌ response PgUp/PgDn ┐") || f.row_text(19).starts_with("┌ response PgUp/PgDn ─"));
    assert_eq!(f.cell(2, 19).style.fg, DIM);
    assert!(f.row_text(20).starts_with("│? for help "));
    assert_eq!(f.cell(1, 20).style.fg, DIM);
    assert!(f.row_text(22).starts_with('└'));
    a.core.message = Some("✗ bad".into());
    let f = frame(&a, 80, 24);
    assert!(f.row_text(20).starts_with("│✗ bad"));
    assert_eq!(f.cell(1, 20).style.fg, ERR);
    // Wrapping and scrolling (3.6).
    a.core.message = Some(format!("first line\n  {}", "word ".repeat(30)));
    let f = frame(&a, 40, 24);
    assert_eq!(inner(&f, 20), "first line");
    assert!(f.row_text(21).starts_with("│  word word"));
    a.key(Key::PageDown);
    assert!(frame(&a, 40, 24).row_text(20).starts_with("│  word"));
    a.key(Key::PageUp);
    a.key(Key::PageUp);
    assert_eq!(a.ui.msg_scroll, 0);
}

#[test]
fn terminal_t8_editing() {
    let d = TempDir::new("t8");
    let mut a = app_in(d.path());
    typ(&mut a, "abc");
    a.key(Key::Left);
    a.key(Key::Left);
    typ(&mut a, "X");
    assert_eq!((a.ui.input_text(), a.ui.cursor), ("aXbc".to_string(), 2));
    a.key(Key::Home);
    a.key(Key::Delete);
    assert_eq!((a.ui.input_text(), a.ui.cursor), ("Xbc".to_string(), 0));
    a.key(Key::Backspace);
    assert_eq!((a.ui.input_text(), a.ui.cursor), ("Xbc".to_string(), 0));
    a.key(Key::End);
    a.key(Key::Delete);
    assert_eq!((a.ui.input_text(), a.ui.cursor), ("Xbc".to_string(), 3));
    // The inverted cursor cell and the hardware cursor by display width.
    a.key(Key::Home);
    a.key(Key::Right);
    let f = frame(&a, 80, 24);
    assert_eq!(f.cell(4, 17).text, "b");
    assert_eq!(f.cell(4, 17).style.bg, CMD);
    assert_eq!(f.cursor, Some((4, 17)));
    a.key(Key::Esc);
    typ(&mut a, "日x");
    a.key(Key::Left);
    assert_eq!(frame(&a, 80, 24).cursor, Some((5, 17)));
    // Unbound keys change nothing.
    a.key(Key::Unbound);
    a.key(Key::ShiftTab);
    assert_eq!(a.ui.input_text(), "日x");
}

#[test]
fn terminal_t9_history() {
    let d = TempDir::new("t9");
    let mut a = app_in(d.path());
    submit(&mut a, "bpm 100");
    submit(&mut a, "bpm 100");
    submit(&mut a, " s 1 ");
    assert_eq!(a.ui.history, vec!["bpm 100".to_string(), "s 1".to_string()]);
    typ(&mut a, "x");
    a.key(Key::Up);
    assert_eq!(a.ui.input_text(), "s 1");
    a.key(Key::Up);
    assert_eq!(a.ui.input_text(), "bpm 100");
    a.key(Key::Up);
    assert_eq!(a.ui.input_text(), "bpm 100");
    a.key(Key::Down);
    assert_eq!(a.ui.input_text(), "s 1");
    a.key(Key::Down);
    assert_eq!((a.ui.input_text(), a.ui.cursor), ("x".to_string(), 1));
    a.key(Key::Down);
    assert_eq!(a.ui.input_text(), "x");
}

#[test]
fn terminal_t10_enter_repeats() {
    let d = TempDir::new("t10");
    let mut a = app_in(d.path());
    submit(&mut a, "bpm 100");
    a.key(Key::Enter);
    assert_eq!(a.core.timeline.len(), 2);
    assert_eq!(a.ui.history, vec!["bpm 100".to_string()]);
    typ(&mut a, "   ");
    a.key(Key::Enter);
    assert_eq!(a.core.timeline.len(), 3);
    // The message is not cleared by Enter.
    assert_eq!(a.core.message.as_deref(), Some("BPM line → 100.00"));
}

#[test]
fn terminal_t11_esc() {
    let d = TempDir::new("t11");
    let mut a = app_in(d.path());
    typ(&mut a, "abc");
    a.key(Key::Esc);
    assert_eq!((a.ui.input_text(), a.ui.cursor, a.core.message.clone()), (String::new(), 0, None));
    assert!(frame(&a, 80, 24).row_text(19).starts_with("  BPM:120"));
}

fn tab(a: &mut App, s: &str) {
    a.key(Key::Esc);
    typ(a, s);
    a.key(Key::Tab);
}

#[test]
fn terminal_t12_metadata_completion() {
    let d = TempDir::new("t12");
    let mut a = app_in(d.path());
    tab(&mut a, "vcf");
    assert_eq!(a.ui.input_text(), "vcf cut ");
    assert_eq!(a.ui.cursor, 8);
    a.key(Key::Tab);
    assert_eq!(a.ui.input_text(), "vcf cut ");
    assert_eq!(a.core.message.as_deref(), Some("vcf cut <10..22000 Hz|+n|-n|+nt>"));
    tab(&mut a, "vcf k");
    assert_eq!(a.ui.input_text(), "vcf kanun cut ");
    tab(&mut a, "filter mic");
    assert_eq!(a.ui.input_text(), "vcf mic cut ");
    tab(&mut a, "vcf wave s");
    assert_eq!(a.ui.input_text(), "vcf wave sin ");
    tab(&mut a, "nam ");
    assert_eq!(a.ui.input_text(), "nam load ");
    a.key(Key::Tab);
    assert_eq!(a.core.message.as_deref(), Some("nam load <value name/path/url|+n|-n|+nt>"));
    tab(&mut a, "q");
    assert_eq!(a.ui.input_text(), "q");
    assert_eq!(a.core.message.as_deref(), Some("vcf res <0..0.98|+n|-n|+nt>"));
    tab(&mut a, "sym de");
    assert_eq!(a.ui.input_text(), "sym decay ");
    tab(&mut a, "sym d");
    assert_eq!(a.ui.input_text(), "sym drums decay ");
    tab(&mut a, "vcf cut=800 res 0.5 ");
    assert_eq!(a.ui.input_text(), "vcf cut=800 res 0.5 drive ");
    tab(&mut a, "nam gain ");
    assert_eq!(a.ui.input_text(), "nam gain ");
    assert_eq!(a.core.message.as_deref(), Some("nam gain <0..100|+n|-n|+nt>"));
    // Tab does not end history browsing.
    submit(&mut a, "bpm 90");
    a.key(Key::Up);
    a.key(Key::Tab);
    assert_eq!(a.ui.browse, Some(0));
}

#[test]
fn terminal_t13_edit_completion() {
    let d = TempDir::new("t13");
    let mut a = app_in(d.path());
    submit(&mut a, "bpm 100; bpm 110; s 1; d bayati 4444 r2");
    assert_eq!(a.core.timeline.rows[3].id, 3);
    tab(&mut a, "edit 3");
    assert_eq!(a.ui.input_text(), "edit 3 d bayati 4444 r2");
    assert_eq!(a.core.message, None);
    tab(&mut a, "edit 9");
    assert_eq!(a.core.message.as_deref(), Some("✗ no phrase id 9"));
    tab(&mut a, "edit -5");
    assert_eq!(a.core.message.as_deref(), Some("✗ no phrase id -5"));
}

#[test]
fn terminal_t14_phrase_completion() {
    let d = TempDir::new("t14");
    let mut a = app_in(d.path());
    submit(&mut a, "e minor 332");
    tab(&mut a, "g");
    assert_eq!(a.ui.input_text(), "g major 332");
    let mut b = app_in(d.path());
    submit(&mut b, "d bayati 4444 r2");
    tab(&mut b, "c");
    assert_eq!(b.ui.input_text(), "c rast 4444 r2");
    tab(&mut b, "f");
    assert_eq!(b.ui.input_text(), "f");
}

#[test]
fn terminal_t15_file_completion() {
    let d = TempDir::new("t15");
    let p = d.path();
    for f in ["a.mq", "ab.mq", "sub/abc.mq", ".hid/x.mq"] {
        let path = p.join(f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "MAQAM_SESSION_V3\n").unwrap();
    }
    let mut a = app_in(p);
    tab(&mut a, "load a");
    assert_eq!(a.ui.input_text(), "load a");
    assert_eq!(a.core.message.as_deref(), Some("load: a.mq  ab.mq  sub/abc.mq"));
    tab(&mut a, "load abc");
    assert_eq!(a.ui.input_text(), "load sub/abc.mq");
    assert_eq!(a.core.message, None);
    tab(&mut a, "save a");
    assert_eq!(a.core.message.as_deref(), Some("save: a.mq  ab.mq"));
    tab(&mut a, "load x");
    assert_eq!(a.core.message.as_deref(), Some("✗ no .mq matches"));
    tab(&mut a, "load zz");
    assert_eq!(a.core.message.as_deref(), Some("✗ no .mq matches"));
}

#[test]
fn terminal_t16_rows() {
    let d = TempDir::new("t16");
    let mut a = app_in(d.path());
    submit(&mut a, "bpm 180");
    submit(&mut a, "g hijaz 4444");
    submit(&mut a, "j 1 4");
    assert_eq!(status_width(&a.core), 10);
    let mut v = a.view();
    v.pos = pos(1, 2, 0);
    v.counters = vec![(2, 0)];
    let f = draw(&v, 120, 24);
    assert_eq!(inner(&f, 1), "•  0: ·     [settings] bpm 180");
    assert!(f.row_text(2).starts_with("│•  1: ▶ ┌──>[1/1]      g hijaz 4444"), "{}", f.row_text(2));
    assert_eq!(fg_at(&f, 2, "┌──>"), NEXT_DIFFERENT_BLUE);
    let x = f.find(2, "X...X...X...X...").unwrap();
    assert_eq!(f.cell(x + 2, 2).style, Style::fg(CURRENT_GREEN).bold().underline());
    assert_eq!(f.cell(x + 1, 2).style, Style::fg(CURRENT_GREEN));
    // The body: source padded to 28, a space, the rhythm, then the ratios in DIM.
    assert!(f.row_text(2).contains(&format!("{} X...X...X...X...  ", pad_right("g hijaz 4444", 28))));
    let r = f.find(2, "  1/1").unwrap();
    assert_eq!(f.cell(r + 2, 2).style.fg, DIM);
    assert_eq!(inner(&f, 3), "•  2: · ●   [1/4]      j 1 4");
    assert_eq!(fg_at(&f, 3, "●"), NEXT_BLUE);
    // Guard, id, marker and status styles.
    assert_eq!(f.cell(1, 2).style.fg, ROW_GUARD);
    assert_eq!(fg_at(&f, 2, "1: "), CURRENT_GREEN);
    assert_eq!(f.cell(f.find(2, "▶").unwrap(), 2).style, Style::fg(CURRENT_GREEN).bold());
    assert_eq!(f.cell(f.find(2, "[1/1]").unwrap(), 2).style, Style::fg(CURRENT_GREEN).bold());
    assert_eq!(f.cell(f.find(3, "[1/4]").unwrap(), 3).style, Style::fg(INACTIVE_GRAY).bold());
    assert_eq!(f.cell(f.find(1, "[settings]").unwrap(), 1).style, Style::fg(INACTIVE_GRAY));
    assert_eq!(f.cell(f.find(1, "bpm 180").unwrap(), 1).style, Style::fg(INACTIVE_GRAY).bold());
    // A phrase with groups of 1: `X...`.
    let mut b = app_in(d.path());
    submit(&mut b, "d rast 211");
    let f = frame(&b, 120, 24);
    assert!(f.row_text(1).contains(&format!("{} X...  ", pad_right("d rast 211", 28))), "{}", f.row_text(1));
    // Next and exit rows (3.10): not on the last repeat the exit row is `◇ ` in NEXT_DIFFERENT_BLUE.
    let mut c = app_in(d.path());
    submit(&mut c, "d bayati 44 r2; g hijaz 44");
    let mut v = c.view();
    v.pos = Position { cur: 0, cur_id: Some(0), sub: 0, passes: 0, next: Some(0), exit: Some(1), rows: 2 };
    let f = draw(&v, 100, 24);
    assert!(f.row_text(1).starts_with("│•  0: ▶ [1/2]"), "{}", f.row_text(1));
    assert!(f.row_text(2).starts_with("│•  1: ◇ [1/1]"), "{}", f.row_text(2));
    assert_eq!(fg_at(&f, 2, "1: "), NEXT_DIFFERENT_BLUE);
    v.pos = Position { cur: 0, cur_id: Some(0), sub: 0, passes: 1, next: Some(1), exit: Some(1), rows: 2 };
    let f = draw(&v, 100, 24);
    assert!(f.row_text(1).starts_with("│•  0: ▶ [2/2]"), "{}", f.row_text(1));
    assert!(f.row_text(2).starts_with("│•  1: ▸ [1/1]"), "{}", f.row_text(2));
    assert_eq!(fg_at(&f, 2, "1: "), NEXT_BLUE);
}

#[test]
fn terminal_t17_missing_target() {
    let d = TempDir::new("t17");
    let mut a = app_in(d.path());
    a.core.timeline.rows.push(Row { id: 0, source: "j 7 2".into(), kind: RowKind::Jump { target: 7, fail: None, times: 2 } });
    a.core.timeline.next_id = 1;
    let f = frame(&a, 80, 24);
    assert_eq!(inner(&f, 1), "•  0: ▶ [1/2]      j 7 2  [missing target]");
    assert_eq!(fg_at(&f, 1, "j 7 2"), MISSING_BODY);
    assert_eq!(fg_at(&f, 1, "[1/2]"), MISSING_STATUS);
    assert_eq!(f.cell(f.find(1, "[missing").unwrap(), 1).style, Style::fg(MISSING_NOTE).bold());
}

#[test]
fn terminal_t18_progress_bar() {
    let d = TempDir::new("t18");
    let a = app_in(d.path());
    let mut v = a.view();
    v.progress = Progress::Rendering { done: 50, total: 100 };
    let f = draw(&v, 40, 24);
    assert_eq!(trimmed(&f, 23), "  ◉ rendering [=========>        ]  50%");
    assert_eq!(fg_at(&f, 23, "◉"), REC_RED);
    assert_eq!(fg_at(&f, 23, "====="), BAR_GREEN);
    assert_eq!(fg_at(&f, 23, "]  50%"), PROGRESS_TEXT);
    v.progress = Progress::Rendering { done: 100, total: 100 };
    let f = draw(&v, 40, 24);
    assert_eq!(trimmed(&f, 23), format!("  ◉ rendering [{}] 100%", "=".repeat(18)));
    v.progress = Progress::Finished("./maqam-1764201600.mp4".into());
    let f = draw(&v, 40, 24);
    assert_eq!(trimmed(&f, 23), "  ◉ ./maqam-1764201600.mp4");
    assert_eq!(fg_at(&f, 23, "./maqam"), PROGRESS_TEXT);
}

#[test]
fn terminal_t19_download_line() {
    let d = TempDir::new("t19");
    let a = app_in(d.path());
    let mut v = a.view();
    v.progress = Progress::Download { downloaded: 1572864, total: None, load_after: true, name: "amp".into() };
    let f = draw(&v, 40, 24);
    assert_eq!(trimmed(&f, 23), "  ↓ NAM [>   ] 1.5 MiB load amp");
    assert_eq!(fg_at(&f, 23, "↓"), NAM_BLUE);
    v.progress = Progress::Download { downloaded: 512, total: Some(1024), load_after: false, name: "x".into() };
    let f = draw(&v, 46, 24);
    assert_eq!(trimmed(&f, 23), "  ↓ NAM [=====>    ]  50% cache x");
    assert_eq!(size_text(2048), "2 KiB");
    assert_eq!(size_text(1000), "1000 B");
}

#[test]
fn terminal_t20_overlay_keys() {
    let d = TempDir::new("t20");
    let mut a = app_in(d.path());
    submit(&mut a, "?");
    assert!(a.ui.help);
    let f = frame(&a, 80, 24);
    assert_eq!(f.cursor, None);
    assert!(f.row_text(0).starts_with("┌──"));
    assert_eq!(inner(&f, 1), "  maqam-live — README");
    assert_eq!(f.cell(3, 1).style, Style::fg(ACCENT).bold().underline());
    assert_eq!(fg_at(&f, 2, "Esc closes"), DIM);
    // docs/help.md: `# maqam-live` is a heading without its `#`.
    assert!(f.row_text(4).starts_with("│  maqam-live "));
    assert_eq!(f.cell(3, 4).style, Style::fg(ACCENT).bold().underline());
    a.key(Key::Down);
    a.key(Key::Down);
    assert_eq!(a.ui.help_scroll, 2);
    assert!(frame(&a, 80, 24).row_text(2).starts_with("│  maqam-live "));
    a.key(Key::Home);
    assert_eq!(a.ui.help_scroll, 0);
    a.key(Key::CtrlC);
    assert!(!a.ui.help);
    assert!(!a.core.quit);
    assert_eq!(a.ui.help_scroll, 0);
    submit(&mut a, "ls");
    assert!(a.ui.jins);
    let f = frame(&a, 100, 40);
    assert_eq!(inner(&f, 1), "  maqam-live — jins registry");
    assert!(f.row_text(4).starts_with("│  audition <Name>|<root> <Name>[, ...]   create <Name> <p/q> …   delete <Name>   ls"));
    assert_eq!(f.cell(3, 4).style.fg, JINS_HELP);
    a.key(Key::Char('x'));
    assert!(!a.ui.jins);
    assert_eq!(a.ui.input_text(), "");
}

#[test]
fn terminal_help_and_jins_lines() {
    let lines = help_lines();
    let text = |l: &Line| l.iter().map(|(t, _)| t.as_str()).collect::<String>();
    assert_eq!(text(&lines[0]), "  maqam-live — README");
    assert_eq!(text(&lines[3]), "  maqam-live");
    assert!(lines.iter().all(|l| text(l) != "  ```"));
    let shot = lines.iter().find(|l| text(l).starts_with("  ![")).unwrap();
    assert_eq!(shot[1].1, Style::fg(DIM));
    let reference = lines.iter().position(|l| text(l) == "  maqam-live command language reference").unwrap();
    assert!(text(&lines[reference - 1]).is_empty());
    let patterns = lines.iter().find(|l| text(l) == "  Patterns:").unwrap();
    assert_eq!(patterns[1].1, Style::fg(ACCENT).bold().underline());
    let d = TempDir::new("jl");
    let mut a = app_in(d.path());
    submit(&mut a, "create Aaa 1/1 9/8 6/5 4/3");
    let j = jins_lines(&a.core.registry);
    let names: Vec<String> = j[5..].iter().map(|l| l[0].0.trim().to_string()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
    let aaa = j.iter().find(|l| l.first().map(|s| s.0.trim() == "Aaa").unwrap_or(false)).unwrap();
    assert_eq!(aaa[0].0, format!("  {}", pad_right("Aaa", 14)));
    assert_eq!(aaa[1].0, "1/1  9/8  6/5  4/3");
    assert!(aaa[0].1.bold && !aaa[1].1.bold);
}

/// Test 25: the jins color, computed here from the definition of 3.8 and compared with the
/// implementation's function for three keys.
#[test]
fn terminal_t25_jins_color() {
    fn by_hand(key: &str) -> (u8, u8, u8) {
        let mut h: u64 = 2166136261;
        for b in key.bytes() {
            h = (h * 16777619) % (1u64 << 32);
            h ^= b as u64;
        }
        let palette = [(188.0, 72.0, 84.0), (58.0, 136.0, 92.0), (72.0, 116.0, 184.0), (188.0, 136.0, 52.0), (120.0, 86.0, 188.0), (48.0, 154.0, 154.0), (196.0, 92.0, 44.0), (150.0, 124.0, 60.0)];
        let base: (f64, f64, f64) = palette[(h % 8) as usize];
        let bump = ((h >> 8) % 23) as f64 - 11.0;
        let c = |x: f64| x.round().clamp(0.0, 255.0) as u8;
        (c(base.0 + bump), c(base.1 - 0.4 * bump), c(base.2 + 0.2 * bump))
    }
    let first = (2166136261u64 * 16777619 % (1u64 << 32)) ^ 0x31;
    assert_eq!(first, {
        let mut h: u64 = 2166136261;
        h = (h * 16777619) % (1 << 32);
        h ^ 0x31
    });
    let d = TempDir::new("t25");
    let a = app_in(d.path());
    for name in ["Bayati", "Hijaz", "Rast"] {
        let ratios = a.core.registry.get(name).unwrap_or_else(|| a.core.registry.lookup(name).unwrap().1).to_vec();
        let key = maqam_core::tuning::ratios_text(&ratios, "|");
        assert_eq!(maqam_core::tuning::jins_color(&ratios), by_hand(&key), "{}", key);
    }
}

/// Test 26: carpet geometry (services' recorder draws the carpet; the app checks the numbers).
#[test]
fn terminal_t26_carpet_geometry() {
    use maqam_services::record::geometry::{point, Score};
    let (x, y) = point(214.0, 1.0 / 12.0);
    assert!((x - 747.0).abs() < 0.05 && (y - 174.7).abs() < 0.05, "{} {}", x, y);
    let d = TempDir::new("t26");
    let mut a = app_in(d.path());
    submit(&mut a, "d rast 2 r1; e rast 1111");
    let s = Score::new(&a.core.timeline.rows);
    assert_eq!(s.ticks.len(), 6);
    for (k, t) in s.ticks.iter().enumerate() {
        assert!((t.start_t - k as f32 / 6.0).abs() < 1e-6 && (t.end_t - (k + 1) as f32 / 6.0).abs() < 1e-6);
    }
    assert!((s.ticks[0].x - 747.0).abs() < 0.05 && (s.ticks[0].y - 174.7).abs() < 0.05);
}

/// Test 27: label titles and ratio lines.
#[test]
fn terminal_t27_label_title() {
    use maqam_services::record::carpet::{label_ratios, label_title};
    let d = TempDir::new("t27");
    let mut a = app_in(d.path());
    submit(&mut a, "d bayati, a hijaz 332; d rast 4444; d bayati 4444");
    let r = &a.core.timeline.rows;
    assert_eq!(label_title(&r[0]), "D BAYATI+A HIJAZ");
    assert_eq!(label_title(&r[1]), "D");
    assert_eq!(label_ratios(&r[2]), "12/11 32/27 4/3 3/2");
}
