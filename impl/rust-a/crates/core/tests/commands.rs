//! `commands.md` §18 conformance tests at the core level (completion tests are in
//! `completion.rs`).

mod common;
use common::App;
use maqam_core::app::{Branch, Request};
use maqam_core::settings::{Bus, USAGE_FX, USAGE_SYM, USAGE_VCF};

fn app() -> App {
    App::new()
}

#[test]
fn commands_t1_to_t11_bpm_and_sustain() {
    let mut a = app();
    a.run("bpm 140");
    assert_eq!(a.rows(), vec!["0:bpm 140"]);
    assert_eq!(a.core.bpm, 140.0);
    assert_eq!(a.audio(), vec!["AddPhrase(0)", "SetBpm(140)"]);
    assert_eq!(a.msg().as_deref(), Some("BPM line → 140.00"));
    a.run("bpm +10");
    assert_eq!(a.rows(), vec!["0:bpm 140", "1:bpm 150"]);
    assert_eq!(a.msg().as_deref(), Some("BPM line → 150.00"));
    let mut a = app();
    a.run("bpm *1.5");
    assert_eq!(a.rows(), vec!["0:bpm 180"]);
    assert_eq!(a.msg().as_deref(), Some("BPM line → 180.00"));
    let mut a = app();
    a.run("bpm /7");
    a.rejected("bpm 17.142857142857142 out of range");
    a.run("bpm /0");
    a.rejected("division by zero");
    a.run("bpm 401");
    a.rejected("bpm 401 out of range");
    a.run("bpm 1e2");
    a.rejected("usage: bpm <tempo|*k|/k|+n|-n>");
    a.run("bpm120");
    a.rejected("usage: bpm <tempo|*k|/k|+n|-n>");
    assert!(a.rows().is_empty());
    a.run("bpm +2t");
    assert_eq!(a.rows(), vec!["0:bpm 120"]);
    assert_eq!(a.msg().as_deref(), Some("BPM line → 120.00"));
    let mut a = app();
    a.run("s 2");
    assert_eq!(a.rows(), vec!["0:s 2"]);
    assert_eq!(a.msg().as_deref(), Some("s line → 2.00s"));
    assert_eq!(a.audio(), vec!["AddPhrase(0)", "SetSustain(2)"]);
    a.run("sus 0.01");
    a.rejected("sustain 0.01s out of range");
}

#[test]
fn commands_t12_to_t22_vol_dry() {
    let mut a = app();
    a.run("vol 0.7");
    assert!(a.rows().is_empty());
    assert_eq!(a.core.vol, 0.7);
    assert_eq!(a.audio(), vec!["SetVol(0.7)"]);
    assert_eq!(std::fs::read_to_string(&a.core.globals_path).unwrap(), "vol 0.7\ntuneto d\n");
    assert_eq!(a.msg().as_deref(), Some("vol → 0.70"));
    a.run("vol 3");
    a.rejected("vol 3 out of range 0–2");
    a.run("vol mic 0.25");
    assert_eq!(a.msg().as_deref(), Some("vol mic → 0.25"));
    assert_eq!(a.audio(), vec!["SetBusVol(mic, 0.25)"]);
    a.run("vol kick 2");
    assert_eq!(a.msg().as_deref(), Some("vol drums → 2.00"));
    a.run("vol foo 1");
    a.rejected("unknown volume target 'foo'; use all, mic, bass, kanun, drums, or sym");
    a.run("vol 1 2 3");
    a.rejected("usage: vol <0..2> | vol <all|mic|bass|kanun|drums|sym> <0..2>");
    a.runs(&["vol 0.5", "vol"]);
    assert_eq!(a.core.vol, 1.0);
    assert_eq!(a.msg().as_deref(), Some("vol → 1.00"));
    a.run("vol nan");
    a.rejected("vol NaN out of range 0–2");
    a.run("dry 25%");
    assert_eq!(a.msg().as_deref(), Some("dry → 25%  processed → 75%"));
    assert_eq!(a.audio(), vec!["SetDry(25)"]);
    assert!(a.rows().is_empty());
    a.run("dry 101");
    a.rejected("dry 101 out of range 0–100");
    a.run("dry abc%");
    a.rejected("bad dry percentage 'abc%'");
}

#[test]
fn commands_t23_to_t37_vcf() {
    let mut a = app();
    a.run("vcf");
    assert_eq!(a.rows(), vec!["0:vcf"]);
    assert_eq!(a.msg().as_deref(), Some("VCF line → vcf all cut 1200.0 Hz  res 0.35  drive 1.50  sin"));
    let mut a = app();
    a.run("vcf bass 900 0.65 3.5");
    assert_eq!(a.rows(), vec!["0:vcf bass cut 900 res 0.65 drive 3.5"]);
    assert_eq!(a.msg().as_deref(), Some("VCF line → vcf bass cut 900.0 Hz  res 0.65  drive 3.50  sin"));
    assert_eq!(a.core.vcf.focus, Bus::Bass);
    assert!(!a.core.vcf.part(Bus::All).enabled);
    assert_eq!(a.audio(), vec!["AddPhrase(0)", "SetVcf"]);
    a.run("vcf bass");
    a.rejected(USAGE_VCF);
    let mut a = app();
    a.run("vcf off");
    assert_eq!(a.rows(), vec!["0:vcf off"]);
    assert_eq!(a.msg().as_deref(), Some("VCF line → vcf off"));
    let mut a = app();
    a.run("vcf mic off");
    assert_eq!(a.rows(), vec!["0:vcf mic off"]);
    assert_eq!(a.msg().as_deref(), Some("VCF line → vcf mic off"));
    let mut a = app();
    a.run("vcf cut 25000");
    a.rejected("vcf cutoff 25000 Hz out of range 10..22000");
    a.runs(&["vcf kanun cut 800 wave saw", "vcf kanun cut=+100"]);
    assert_eq!(a.rows(), vec!["0:vcf kanun cut 800 wave saw", "1:vcf kanun cut +100"]);
    assert_eq!(a.msg().as_deref(), Some("VCF line → vcf kanun cut 900.0 Hz  res 0.35  drive 1.50  saw"));
    let mut a = app();
    a.run("vcf mic cut 800 wave saw");
    assert_eq!(a.rows(), vec!["0:vcf mic cut 800"]);
    assert_eq!(a.msg().as_deref(), Some("VCF line → vcf mic cut 800.0 Hz  res 0.35  drive 1.50  mic"));
    a.run("vcf kanun foo=3");
    a.rejected("unknown vcf parameter 'foo'");
    a.run("vcf kanun cut 800 res");
    a.rejected(USAGE_VCF);
    let mut a = app();
    a.run("vcf kanun cut 800 drive");
    assert_eq!(a.rows(), vec!["0:vcf kanun cut 800"]);
    a.run("Q");
    a.rejected(USAGE_VCF);
    a.run("q");
    assert!(a.core.quit);
    let mut a = app();
    a.run("res 0.5");
    assert_eq!(a.rows(), vec!["0:vcf res 0.5"]);
    assert_eq!(a.msg().as_deref(), Some("VCF line → vcf all cut 1200.0 Hz  res 0.50  drive 1.50  sin"));
    let mut a = app();
    a.run("vcf cut +2t");
    assert_eq!(a.rows(), vec!["0:vcf cut +2t"]);
    assert_eq!(a.core.vcf.part(Bus::All).cutoff, 1200.0);
    assert_eq!(a.core.vcf.part(Bus::All).cutoff_step, 2.0);
    let mut a = app();
    a.run("vcf cut -0");
    assert_eq!(a.rows(), vec!["0:vcf cut +0"]);
}

#[test]
fn commands_t38_to_t49_effects() {
    let mut a = app();
    a.run("reverb mix 0.3");
    assert_eq!(a.rows(), vec!["0:reverb mix 0.3"]);
    assert_eq!(a.msg().as_deref(), Some("FX line → flanger off chorus off rev 0.30/0.65 delay off cab off"));
    let mut a = app();
    a.run("rev on");
    assert_eq!(a.rows(), vec!["0:reverb"]);
    a.run("reverb decay 0.99");
    a.rejected("reverb decay 0.99 out of range 0..0.98");
    let mut a = app();
    a.run("fx off");
    assert_eq!(a.rows(), vec!["0:fx off"]);
    assert_eq!(a.msg().as_deref(), Some("FX line → flanger off chorus off rev off delay off cab off"));
    a.run("fx on");
    a.rejected(USAGE_FX);
    let mut a = app();
    a.run("cab 4x12 mix 0.5");
    assert_eq!(a.rows(), vec!["0:cab vintage mix 0.5"]);
    assert_eq!(a.msg().as_deref(), Some("FX line → flanger off chorus off rev off delay off cab vintage 0.50"));
    a.run("cab bogus");
    a.rejected("unknown cabinet 'bogus'; use vintage, modern, or open");
    a.run("cab MIX 0.5");
    a.rejected("unknown cabinet 'MIX'; use vintage, modern, or open");
    a.run("flanger speed 9");
    a.rejected("flanger rate 9Hz out of range 0.01..8");
    let mut a = app();
    a.run("pingpong t=0.5");
    assert_eq!(a.rows(), vec!["0:delay time 0.5"]);
    assert_eq!(a.msg().as_deref(), Some("FX line → flanger off chorus off rev off delay 0.50s/0.42/0.22 cab off"));
    a.run("chorus wobble 1");
    a.rejected("unknown fx parameter 'wobble'");
    a.run("chorus wobble x");
    a.rejected(USAGE_FX);
}

#[test]
fn commands_t50_to_t62_sym() {
    let mut a = app();
    a.run("sym");
    assert_eq!(a.rows(), vec!["0:sym on"]);
    assert_eq!(a.audio(), vec!["AddPhrase(0)", "SetSympathetics(true)"]);
    assert_eq!(a.msg().as_deref(), Some("sympathetic strings on"));
    let mut a = app();
    a.run("SYM off");
    assert_eq!(a.rows(), vec!["0:sym off"]);
    assert_eq!(a.msg().as_deref(), Some("sympathetic strings off"));
    let mut a = app();
    a.run("sym decay 0.999");
    assert_eq!(a.rows(), vec!["0:sym decay 0.999"]);
    assert_eq!(a.msg().as_deref(), Some("sym decay 0.99900"));
    let mut a = app();
    a.run("sym drive 4");
    assert_eq!(a.rows(), vec!["0:sym gain 4"]);
    assert_eq!(a.msg().as_deref(), Some("sym gain 4.00"));
    a.run("sym decay 0.5");
    a.rejected("sym decay out of range 0.9..0.99999");
    let mut a = app();
    a.run("sym mic decay 0.9999 gain 8 amt 1.5");
    assert_eq!(a.rows(), vec!["0:sym mic decay 0.9999 drive 8 amount 1.5"]);
    assert_eq!(a.msg().as_deref(), Some("sym mic decay 0.9999 drive 8 amount 1.5"));
    let cases = [
        ("sym mic 0.5", "sym mic 0.5"),
        ("sym interval 7/4", "sym up 1.75000"),
        ("sym down fifth", "sym down fifth"),
        ("sym harmony root third fourth octave", "sym harmony root 1.00 third 1.00 fourth 1.00 octave 1.00"),
        ("sym on up fifth", "sym on"),
    ];
    for (line, src) in cases {
        let mut a = app();
        a.run(line);
        assert_eq!(a.rows(), vec![format!("0:{}", src)], "{}", line);
    }
    let mut a = app();
    a.run("sym interval 5");
    a.rejected("sym interval ratio out of range 1/4..4/1");
    a.run("sym harmony root root root root root root root root root");
    a.rejected("sym harmony can contain at most 8 intervals");
    a.run("sym bogus");
    a.rejected(USAGE_SYM);
}

#[test]
fn commands_t63_to_t73_phrases() {
    let mut a = app();
    a.run("d bayati 332");
    assert_eq!(a.rows(), vec!["0:d bayati 332"]);
    assert_eq!(a.msg(), None);
    assert_eq!(a.core.last_rhythm, vec![3, 3, 2]);
    let mut a = app();
    a.run("d bayati 4");
    assert_eq!(a.rows(), vec!["0:d bayati 4"]);
    let p = a.core.timeline.rows[0].phrase().unwrap().clone();
    assert_eq!(p.repeat, 4);
    assert_eq!(p.bar.groups, vec![3, 3, 2]);
    let mut a = app();
    a.run("d nah 332,   a hij 44 r3");
    assert_eq!(a.rows(), vec!["0:d nah 332,   a hij 44 r3"]);
    assert_eq!(a.core.timeline.rows[0].phrase().unwrap().repeat, 3);
    assert_eq!(a.core.last_rhythm, vec![4, 4]);
    let mut a = app();
    a.run("d mi 44");
    assert_eq!(a.core.timeline.rows[0].phrase().unwrap().specs[0].jins, "Minor");
    let mut a = app();
    a.run("d foo");
    a.rejected("unknown maqam 'foo'  (nah bay hij rast kurd saba ajam major minor modes)");
    a.run("h bayati");
    a.rejected("unknown pitch 'h'");
    a.run("d");
    a.rejected("missing maqam");
    a.run("d bayati,");
    a.rejected("missing pitch");
    a.run("d bayati abc");
    a.rejected("rhythm 'abc' must be non-zero digits");
    a.run("r3");
    a.rejected("empty phrase");
    a.run("stop");
    assert_eq!(a.rows(), vec!["0:stop"]);
    assert_eq!(a.msg().as_deref(), Some("stop line added"));
}

#[test]
fn commands_t74_to_t79_jumps() {
    let mut a = app();
    a.runs(&["d bayati 44", "d hijaz 44", "j 0 2"]);
    assert_eq!(a.rows()[2], "2:j 0 2");
    assert_eq!(a.msg(), None);
    let mut a = app();
    a.runs(&["d bayati 44", "j 0"]);
    a.rejected("jump ×1 is a no-op; use j <id> 2 or omit the jump");
    a.run("j 9 2");
    a.rejected("no phrase id 9");
    a.run("j 0 else 9 3");
    a.rejected("no failure phrase id 9");
    a.run("j -1 always");
    assert_eq!(a.rows()[1], "1:j 0 always");
    let mut a = app();
    a.runs(&["d bayati 44", "j 0 x"]);
    a.rejected("jump times must be a number or `always`");
    a.run("j 3 else 5");
    a.rejected("jump ×1 is a no-op; use j <id> 2 or omit the jump");
}

#[test]
fn commands_t80_to_t86_insert() {
    let mut a = app();
    a.runs(&["d bayati 44", "d hijaz 44", "i 1 bpm 100"]);
    assert_eq!(a.rows(), vec!["0:d bayati 44", "2:bpm 100", "1:d hijaz 44"]);
    assert_eq!(a.msg().as_deref(), Some("inserted bpm at 1"));
    assert_eq!(a.audio(), vec!["InsertPhrase(1, 2)"]);
    assert_eq!(a.core.bpm, 120.0);
    let mut a = app();
    a.runs(&["d bayati 44", "i 99 d hijaz 44"]);
    assert_eq!(a.rows(), vec!["0:d bayati 44", "1:d hijaz 44"]);
    assert_eq!(a.msg().as_deref(), Some("inserted at 1"));
    let mut a = app();
    a.runs(&["d bayati 44", "i -5 bpm 100"]);
    a.rejected("no phrase id -5");
    assert_eq!(a.core.timeline.next_id, 1);
    a.run("i 0 stop");
    a.rejected("unsupported command after insert");
    a.run("i  0 bpm 100");
    a.rejected("usage: i <pos> <phrase|j target times|bpm n|s n>");
    a.run("i0 vol mic 0.25");
    assert_eq!(a.rows(), vec!["1:vol mic 0.25", "0:d bayati 44"]);
    assert_eq!(a.msg().as_deref(), Some("inserted control at 0"));
    assert!(!a.audio_names().contains(&"SetBusVol"));
    let mut a = app();
    for _ in 0..5 {
        a.run("d bayati 4");
    }
    a.run("i 4 sym drive 64");
    assert_eq!(a.rows()[4], "5:sym drive 64");
}

#[test]
fn commands_t87_to_t93_edit() {
    let mut a = app();
    a.runs(&["d bayati 44", "edit 0 d hijaz 44"]);
    assert_eq!(a.rows(), vec!["0:d hijaz 44"]);
    assert_eq!(a.msg().as_deref(), Some("edited 0"));
    assert_eq!(a.audio(), vec!["ReplacePhrase(0)", "SetCurPhrase(0)"]);
    let pos = a.core.playback().position();
    assert_eq!((pos.cur, pos.cur_id, pos.sub, pos.passes, pos.next, pos.exit), (0, Some(0), 0, 0, None, None));
    let mut a = app();
    a.runs(&["d bayati 44", "edit 0 bpm 90"]);
    assert_eq!(a.rows(), vec!["0:bpm 90"]);
    assert_eq!(a.msg().as_deref(), Some("edited 0 → bpm 90.00"));
    let mut a = app();
    a.runs(&["d bayati 44", "edit 9 bpm 900"]);
    a.rejected("no phrase id 9");
    let mut a = app();
    a.runs(&["d bayati 44", "i 9 bpm 900"]);
    a.rejected("bpm 900 out of range");
    let mut a = app();
    a.runs(&["d bayati 44", "edit 0 sym gain 96"]);
    assert_eq!(a.rows(), vec!["0:sym gain 96"]);
    assert_eq!(a.msg().as_deref(), Some("edited 0 → control"));
    a.run("edit 0 tuneto a");
    a.rejected("unsupported command after edit");
    a.run("edit 0");
    a.rejected("usage: edit <id> <phrase|j target [times]|bpm n|s n>");
}

#[test]
fn commands_t94_to_t101_rows_and_playback() {
    let mut a = app();
    a.runs(&["d bayati 44", "d hijaz 44", "x 0 9"]);
    a.rejected("no id 9");
    assert_eq!(a.rows().len(), 2);
    let mut a = app();
    a.runs(&["d bayati 44", "d hijaz 44", "d rast 44", "x -1 -1"]);
    assert_eq!(a.rows(), vec!["0:d bayati 44"]);
    assert_eq!(a.msg(), None);
    assert_eq!(a.audio(), vec!["RemovePhrase(2)", "RemovePhrase(1)"]);
    // commands.md 8.12: a row named twice is deleted once (`x 3 3`, one RemovePhrase(3))
    let mut a = app();
    a.runs(&["d bayati 44", "d hijaz 44", "d rast 44", "d kurd 44", "x 3 3"]);
    assert_eq!(a.rows().len(), 3);
    assert_eq!(a.audio(), vec!["RemovePhrase(3)"]);
    let mut a = app();
    a.run("x bayati");
    a.rejected("bad id 'bayati'");
    let mut a = app();
    a.runs(&["d bayati 44", "up 0"]);
    assert_eq!(a.msg().as_deref(), Some("id 0 is already at top"));
    a.runs(&["d hijaz 44", "down 0"]);
    assert_eq!(a.rows(), vec!["1:d hijaz 44", "0:d bayati 44"]);
    assert_eq!(a.msg().as_deref(), Some("moved 0 down"));
    let mut a = app();
    a.run("rot");
    assert_eq!(a.msg().as_deref(), Some("nothing to rotate"));
    a.run("z");
    assert_eq!(a.msg().as_deref(), Some("⏸ paused"));
    assert_eq!(a.audio(), vec!["SetPaused(true)"]);
    a.run("z");
    assert_eq!(a.msg().as_deref(), Some("▶ playing"));
    assert_eq!(a.audio(), vec!["SetCurPhrase(0)", "SetPaused(false)"]);
    a.run("start");
    a.rejected("no phrase id start");
    let mut a = app();
    a.runs(&["d bayati 44", "d hijaz 44", "z 1"]);
    assert_eq!(a.msg().as_deref(), Some("next → phrase 1"));
    assert_eq!(a.audio(), vec!["QueueNextPhrase(1)"]);
}

#[test]
fn commands_t102_record() {
    // services.md 1.2 rejects an empty timeline; with a phrase the render starts
    let mut a = app();
    a.run("m3");
    a.rejected("nothing to record; add a phrase first, then run m again");
    a.run("d bayati 44");
    a.run("m3");
    assert_eq!(a.msg().as_deref(), Some("◉ rendering 3×…"));
    assert_eq!(a.last[0].branch, Branch::Record);
    assert!(matches!(a.last[0].request, Some(Request::Record { cycles: 3, .. })));
    a.run("m3");
    a.rejected("already rendering");
    let mut b = app();
    b.run("d bayati 44");
    b.run("mic");
    assert_eq!(b.msg().as_deref(), Some("◉ rendering 1×…"));
    let mut c = app();
    c.run("bpm 100");
    c.run("m");
    c.rejected("no musical phrases to render; add a non-control phrase first, then run m again");
}

#[test]
fn commands_t103_to_t111_live_and_jins() {
    let mut a = app();
    a.run("tuneto a4");
    assert_eq!(a.msg().as_deref(), Some("tuneto a → standard MIDI a"));
    assert!(a.rows().is_empty());
    a.run("tuneto h");
    a.rejected("unknown pitch 'h'; type a pitch like c, d, a, or b- after tuneto");
    let mut a = app();
    a.run("create Zz 1/1 9/8 5/4");
    assert_eq!(a.msg().as_deref(), Some("created jins Zz"));
    a.run("d zz 44");
    assert_eq!(a.core.timeline.rows[0].phrase().unwrap().specs[0].jins, "Zz");
    let mut a = app();
    a.run("create Zz 9/8 5/4");
    a.rejected("scale must include 1/1");
    a.run("create Zz 1/1 5/4 9/8");
    a.rejected("scale ratios must be strictly ascending");
    a.run("create Zz 1/0");
    a.rejected("bad ratio '1/0'");
    a.run("create Zz");
    a.rejected("need at least one ratio");
    let mut a = app();
    a.runs(&["create Zz 1/1", "d zz 4"]);
    assert_eq!(a.rows(), vec!["0:d zz 4"]);
    let ev = &a.core.timeline.rows[0].phrase().unwrap().bar.events;
    assert!(ev.iter().all(|e| format!("{:.4}", e.hz) == "293.6648"));
    a.run("d bayati r21");
    a.rejected("repeat 21 is too many; a phrase repeats at most r20 (use a jump for longer loops)");
    assert_eq!(a.core.timeline.next_id, 1);
    let mut a = app();
    a.run("delete Hijaz");
    assert_eq!(a.msg().as_deref(), Some("deleted jins Hijaz"));
    a.run("delete Hijaz");
    a.rejected("no jins 'Hijaz'");
    a.run("save");
    a.rejected("usage: save <path>");
    a.run("load");
    a.rejected("usage: load <path>");
}

#[test]
fn commands_t112_to_t120() {
    let mut a = app();
    a.run("claude:");
    a.rejected("type a question after the colon, like chatgpt: how do i set a vcf filter?");
    a.run("clockin foo");
    assert_eq!(a.msg().as_deref(), Some("clock ← foo"));
    assert_eq!(a.last[0].request, Some(Request::ClockIn("foo".into())));
    a.run("clockout bar");
    assert_eq!(a.msg().as_deref(), Some("clock → bar"));
    let mut a = app();
    a.runs(&["d bayati 44", "bpm 100", "clear"]);
    assert!(a.rows().is_empty());
    assert_eq!(a.core.timeline.next_id, 0);
    assert_eq!(a.msg().as_deref(), Some("cleared"));
    assert_eq!(a.audio(), vec!["Clear"]);
    let mut a = app();
    a.run("bpm 100; bpm 999; bpm 110");
    assert_eq!(a.rows(), vec!["0:bpm 100", "1:bpm 110"]);
    assert_eq!(a.msg().as_deref(), Some("BPM line → 110.00"));
    let mut a = app();
    a.run("bpm 100; bpm; bpm 110");
    assert_eq!(a.rows(), vec!["0:bpm 100"]);
    assert_eq!(a.msg().as_deref(), Some("✗ usage: bpm <tempo|*k|/k|+n|-n>"));
    assert_eq!(a.last.len(), 2);
    let mut a = app();
    a.run("QUIT");
    a.rejected("unknown pitch 'QUIT'");
    a.run("nam gain x");
    a.rejected("bad NAM gain 'x'; type a number from 0 to 100");
    a.run("nam gain 150");
    a.rejected("NAM gain 150 out of range 0..100; use nam gain <0..100>");
    a.runs(&["d bayati 44", "i 0 nam ls"]);
    a.rejected("this NAM utility command cannot be scheduled");
    // an execution error does not stop the line
    a.run("i 0 nam ls; bpm 100");
    assert_eq!(a.msg().as_deref(), Some("BPM line → 100.00"));
}

#[test]
fn commands_t135_clock_usage() {
    let mut a = app();
    a.run("clockin");
    a.rejected("usage: clockin <device>");
    a.run("clockout   ");
    a.rejected("usage: clockout <device>");
    a.run("clockin; bpm 100");
    a.rejected("usage: clockin <device>");
    assert!(a.rows().is_empty());
    a.run("Clockin x");
    a.rejected("unknown pitch 'Clockin'");
    a.run("clockin\tx");
    a.rejected("unknown pitch 'clockin'");
}

#[test]
fn commands_t136_globals_write_first() {
    let mut a = App::with_globals_path("/nonexistent-dir/g.ml".into());
    let before = a.core.timeline.rows.len();
    for line in ["vol 0.7", "vol mic 0.5", "dry 25", "tuneto a"] {
        a.run(line);
        let m = a.msg().unwrap();
        // commands.md test 136: ends with the OS error text (commands.md 1.1)
        assert_eq!(m, "✗ could not write /nonexistent-dir/g.ml; check directory permissions, then try the command again: No such file or directory");
        assert!(a.audio().is_empty());
        assert!(a.last[0].rejected());
    }
    assert_eq!(a.core.vol, 1.0);
    assert_eq!(a.core.bus_vol[Bus::Mic.index()], 1.0);
    assert_eq!(a.core.dry, 0.0);
    assert_eq!(a.core.tuning.tuneto, "d");
    assert_eq!(a.core.timeline.rows.len(), before);
    a.run("d bayati 44");
    assert_eq!(format!("{:.4}", a.core.timeline.rows[0].phrase().unwrap().bar.scale[2]), "348.0472");
}

#[test]
fn commands_t137_to_t140_nam() {
    let mut a = app();
    a.run("nam on");
    assert_eq!(a.rows(), vec!["0:nam on"]);
    assert_eq!(a.audio(), vec!["AddPhrase(0)", "SetNamEnabled(true)"]);
    assert_eq!(a.msg().as_deref(), Some("NAM input amp on (no model loaded; run `nam <name>`)"));
    let mut a = app();
    let nf = "NAM model `nosuch` not found as a file or cached capture in ./.nam; run `nam search <amp or tone>` to find one, then `nam import URL as nosuch` to download into ./.nam, or `nam import FILENAME.nam as nosuch` for a downloaded file";
    a.run("nam nosuch");
    a.rejected(nf);
    assert!(a.rows().is_empty());
    assert_eq!(a.core.timeline.next_id, 0);
    a.run("nam3 nosuch");
    a.rejected(nf);
    a.runs(&["d bayati 44", "i 0 nam nosuch"]);
    a.rejected(nf);
    assert_eq!(a.rows().len(), 1);
    let mut a = app();
    a.run("nam pin https://example.com/amp.nam as My Amp!");
    assert_eq!(a.rows(), vec!["0:nam pin https://example.com/amp.nam as My-Amp"]);
    assert_eq!(
        a.last[0].branch,
        Branch::Fetch { url: "https://example.com/amp.nam".into(), name: "My-Amp".into() }
    );
    assert!(matches!(a.last[0].request, Some(Request::NamFetch { load_after: true, .. })));
    let mut a = app();
    a.run("nam gain inf");
    a.rejected("bad NAM gain 'inf'; type a number from 0 to 100");
    a.run("nam gain 1e1");
    assert_eq!(a.rows(), vec!["0:nam gain 10"]);
    assert_eq!(a.audio(), vec!["AddPhrase(0)", "SetNamGain(10)"]);
    assert_eq!(a.msg().as_deref(), Some("NAM input gain 10.00"));
    // a cached load installs a model after the row
    let mut a = app();
    std::fs::write(a.host.cache.join("good.nam"), b"x").unwrap();
    a.run("nam good");
    assert_eq!(a.rows(), vec!["0:nam good"]);
    assert_eq!(a.audio(), vec!["AddPhrase(0)", "SetNamModel"]);
    a.run("nam on");
    assert_eq!(a.msg().as_deref(), Some("NAM input amp on"));
    a.run("i 0 nam gain 0.3");
    assert_eq!(a.audio(), vec!["InsertPhrase(0, 2)", "SetNamGain(0.3)"]);
    assert_eq!(a.msg().as_deref(), Some("NAM input gain 0.30"));
    a.run("nam latency right");
    assert_eq!(a.audio(), vec!["NamLatencyProbe(right)"]);
    assert_eq!(a.msg().as_deref(), Some("measuring capture-to-playback device timestamps for right input…"));
}

#[test]
fn commands_t141_to_t144_bounds() {
    let mut a = app();
    a.run("create Zz 1/1 3/x");
    a.rejected("bad ratio '3/x'");
    a.run("create Zz 0/1 1/1");
    a.rejected("bad ratio '0/1'");
    a.run("create Zz 1/1 3/");
    a.rejected("bad ratio '3/'");
    a.run("create 9z 1/1");
    a.rejected("jins name '9z' must be 2 to 32 letters, digits, - or _, starting with a letter");
    let many: Vec<String> = (1..=65).map(|i| format!("{}/1", i)).collect();
    a.run(&format!("create Zz {}", many.join(" ")));
    a.rejected("a jins has at most 64 ratios");
    a.run("create Zz 1/1 3");
    assert_eq!(a.msg().as_deref(), Some("created jins Zz"));
    assert_eq!(a.core.registry.get("Zz").unwrap(), &[(1, 1), (3, 1)]);
    let mut a = app();
    a.run("create minor 1/1 9/8 6/5 4/3 3/2 8/5 9/5");
    assert_eq!(a.msg().as_deref(), Some("created jins minor"));
    a.runs(&["d minor 44", "d Minor 44", "d MINOR 44"]);
    let j: Vec<_> = a.core.timeline.rows.iter().map(|r| r.phrase().unwrap().specs[0].jins.clone()).collect();
    assert_eq!(j, vec!["minor", "Minor", "Minor"]);
    let mut a = app();
    a.run("d bayati r+3");
    assert_eq!(a.rows(), vec!["0:d bayati r+3"]);
    let p = a.core.timeline.rows[0].phrase().unwrap();
    assert_eq!((p.repeat, p.bar.groups.clone()), (1, vec![3]));
    a.run("d ba, d ba, d ba, d ba, d ba, d ba, d ba, d ba, d ba");
    a.rejected("a phrase stacks at most 8 ajnas");
    // the audition's stacked form has the same bound, checked before any piece is parsed
    a.run("audition d ba, d ba, d ba, d ba, d ba, d ba, d ba, d ba, h nope");
    a.rejected("a phrase stacks at most 8 ajnas");
    // commands.md 8.20: `off`/`on` are matched case-insensitively
    a.run("reverb ON");
    assert!(a.core.fx.is_on(maqam_core::settings::Effect::Reverb));
    a.run("reverb OFF");
    assert!(!a.core.fx.is_on(maqam_core::settings::Effect::Reverb));
    assert_eq!(a.rows().last().unwrap(), &format!("{}:reverb off", a.rows().len() - 1));
    let tok = "1".repeat(65);
    a.run(&format!("d bayati {}", tok));
    a.rejected(&format!("rhythm '{}' has more than 64 groups", tok));
}

#[test]
fn commands_t145_audition() {
    let mut a = app();
    a.run("audition bayati");
    assert_eq!(a.msg().as_deref(), Some("auditioning d Bayati"));
    assert_eq!(
        a.audio_names(),
        vec!["Clear", "SetBpm", "SetSustain", "SetVcfBank", "SetFxSettings", "SetVol", "SetDry", "SetPaused", "AddPhrase", "SetCurPhrase"]
    );
    match &a.last[0].audio[8] {
        maqam_core::audio::AudioCmd::AddPhrase(r) => assert_eq!(r.phrase().unwrap().subdivisions(), 18),
        _ => panic!(),
    }
    assert_eq!(a.last[0].audio[8].entry_id(), None);
    assert!(a.core.audition);
    a.run("bpm 999");
    a.rejected("bpm 999 out of range");
    assert!(a.core.audition);
    let p = a.dir.file("a.mq");
    a.run(&format!("save {}", p.display()));
    assert_eq!(a.msg(), Some(format!("saved session → {}", p.display())));
    assert!(a.audio().is_empty());
    assert!(a.core.audition);
    a.run("bpm 140");
    assert_eq!(
        a.audio(),
        vec![
            "Clear", "SetBpm(120)", "SetSustain(1.25)", "SetVcfBank", "SetFxSettings", "SetVol(1)", "SetBusVol(all, 1)",
            "SetBusVol(mic, 1)", "SetBusVol(bass, 1)", "SetBusVol(kanun, 1)", "SetBusVol(drums, 1)", "SetBusVol(sym, 1)",
            "SetDry(0)", "SetPaused(false)", "AddPhrase(0)", "SetBpm(140)"
        ]
    );
    assert_eq!(a.rows(), vec!["0:bpm 140"]);
    assert!(!a.core.audition);
    let mut b = app();
    b.run("audition xx");
    b.rejected("unknown maqam 'xx'");
    b.run("audition d saba, b- saba");
    assert_eq!(b.msg().as_deref(), Some("auditioning d saba, b- saba"));
}

#[test]
fn commands_t146_load_message() {
    let mut a = app();
    let s = a.dir.file("s.mq");
    std::fs::write(&s, "MAQAM_SESSION_V3\nP|0|1|d bayati 44\n").unwrap();
    a.run(&format!("load {}", s.display()));
    assert_eq!(a.msg(), Some(format!("loaded session ← {}", s.display())));
    std::fs::write(&s, "MAQAM_SESSION_V3\nP|0|1|d bayati 44\nN|1|nam bad\n").unwrap();
    std::fs::write(a.host.cache.join("bad.nam"), b"junk").unwrap();
    a.run(&format!("load {}", s.display()));
    let m = a.msg().unwrap();
    assert!(m.starts_with(&format!("✗ loaded session ← {}; NAM could not load ", s.display())), "{}", m);
    assert_eq!(a.rows(), vec!["0:d bayati 44", "1:nam bad"]);
    assert_eq!(a.last[0].branch, Branch::Session(maqam_core::app::SessionEnd::Loaded));
}

#[test]
fn commands_t147_llm_in_flight() {
    let mut a = app();
    a.run("claude: what is a jins?");
    a.rejected("environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to talk to claude");
    a.run("chatgpt: add d rast 44");
    a.rejected("environment variable OPENAI_API_KEY needs to be set to ask chatgpt to edit");
    a.host.vars.insert("CLAUDE_API_KEY".into(), "k".into());
    a.run("claude: add d rast 44");
    assert_eq!(a.msg().as_deref(), Some("asking claude for edits..."));
    assert_eq!(a.last[0].branch, Branch::Prompt { provider: "anthropic", text: "add d rast 44".into() });
    match &a.last[0].request {
        Some(Request::Llm { edit: true, model, .. }) => assert_eq!(model, "claude-haiku-5-5"),
        r => panic!("{:?}", r),
    }
    a.run("claude: what is a jins?");
    a.rejected("already asking LLM");
    a.run("claude: add d rast 44");
    a.rejected("already asking LLM; wait for the current answer, then try again");
}

#[test]
fn commands_t148_number_widths() {
    let mut a = app();
    a.run("res 0.123456789012");
    assert_eq!(a.rows(), vec!["0:vcf res 0.123456789012"]);
    let mut a = app();
    a.runs(&["d bayati 44", "i0 vol 0.123456789012"]);
    assert_eq!(a.rows()[0], "1:vol 0.12345679");
}
