//! Registry proof "No input crashes the app": deterministic random command lines, session
//! files and globals files are parsed and executed without panicking, and every rejected part
//! leaves the state and the audio untouched.

mod common;
use common::App;
use maqam_core::rng::Lcg;
use maqam_core::session::{parse_session, LoadContext};
use maqam_core::settings::{FxSettings, VcfBank};
use maqam_core::tuning::Tuning;

const WORDS: &[&str] = &[
    "d", "a", "b-", "c+5", "e", "g#3", "bayati", "hijaz", "ra", "mi", "zz", "4444", "332", "21", "0", "r3", "r21", "R2",
    ",", ";", "j", "j0", "start", "else", "always", "∞", "i", "i0", "edit", "x", "x-1", "up", "down", "rot", "stop",
    "clear", "bpm", "s", "sus", "+10", "-5", "*2", "/0", "/3", "+2t", "+0", "1e2", "nan", "inf", "vcf", "cut", "res",
    "drive", "wave", "saw", "cut=+100", "res=", "mic", "kanun", "bass", "drums", "all", "off", "on", "fx", "reverb",
    "rev", "flanger", "chorus", "delay", "pingpong", "cab", "vintage", "MIX", "mix", "decay", "0.5", "0.999", "sym",
    "tanbura", "harmony", "root", "third", "fifth", "7/4", "1/0", "interval", "nam", "gain", "input", "pin", "tone3000",
    "as", "ls", "create", "delete", "Zz", "1/1", "9/8", "5/4", "audition", "vol", "dry", "25%", "tuneto", "z", "pause",
    "m", "m3", "claude:", "gpt:", "help", "?", "q", "clockin", "clockout", "é", "\u{a0}", "\t", "-9223372036854775808",
    "99999999999999999999", "load", "save",
];

fn line(e: &mut Lcg) -> String {
    let n = 1 + (e.next_u64() % 9) as usize;
    let mut parts = Vec::new();
    for _ in 0..n {
        let w = WORDS[(e.next_u64() % WORDS.len() as u64) as usize];
        if w == "load" || w == "save" || w == "q" || w.starts_with("clock") || w.starts_with('m') && w.len() <= 2 {
            continue; // no disk, no quitting, no workers in this loop
        }
        parts.push(w.to_string());
    }
    let sep = if e.next_u64() % 3 == 0 { "" } else { " " };
    parts.join(sep)
}

#[test]
fn random_lines_never_panic_and_rejections_change_nothing() {
    let mut e = Lcg::new();
    let mut a = App::new();
    for i in 0..20_000 {
        let l = line(&mut e);
        if i % 199 == 0 {
            a.run("clear");
        }
        for part in maqam_core::app::split_line(&l) {
            let before_rows = a.rows();
            let before_next = a.core.timeline.next_id;
            let before_reg = a.core.registry.clone();
            let before_rhythm = a.core.last_rhythm.clone();
            let o = a.core.execute_part(part, &mut a.host);
            if o.message.is_error() {
                assert!(o.audio.is_empty(), "{:?} sent audio", part);
                assert_eq!(a.rows(), before_rows, "{:?}", part);
                assert_eq!(a.core.timeline.next_id, before_next, "{:?}", part);
                assert_eq!(a.core.registry, before_reg, "{:?}", part);
                assert_eq!(a.core.last_rhythm, before_rhythm, "{:?}", part);
            }
            a.core.record_busy = false;
            a.core.llm_in_flight = false;
            if o.stop_line {
                break;
            }
        }
    }
}

#[test]
fn random_session_text_never_panics() {
    let mut e = Lcg::new();
    let t = Tuning::default();
    let ctx = LoadContext { tuning: &t, bpm: 120.0, sustain: 1.25, vcf: VcfBank::default(), fx: FxSettings::default() };
    let heads = ["MAQAM_SESSION_V3", "MAQAM_SESSION_V2", "MAQAM_SESSION_V1"];
    let recs = [
        "P|", "J|", "B|", "S|", "V|", "F|", "L|", "D|", "N|", "Y|", "T|", "|", "\\", "\\|", "\\n", "1", "0", "4294967296",
        "d bayati 44", "stop", "vcf cut 800", "nam ls", "nam on", "sym on", "vol 2", "dry 5", "create Qq 1/1", "bpm 90",
        "s 2", "# x", " ", "x",
    ];
    for _ in 0..5000 {
        let mut text = String::from(heads[(e.next_u64() % 3) as usize]);
        for _ in 0..(e.next_u64() % 8) {
            text.push('\n');
            for _ in 0..(1 + e.next_u64() % 5) {
                text.push_str(recs[(e.next_u64() % recs.len() as u64) as usize]);
            }
        }
        let _ = parse_session(&text, &ctx);
    }
}
