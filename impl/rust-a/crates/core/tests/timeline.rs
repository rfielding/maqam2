//! `timeline.md` conformance tests that need the App (the session, playback and cycle tests
//! that need only the library are unit tests in `session.rs`, `sequencer.rs`, `cycle.rs`).

mod common;
use common::App;
use maqam_core::app::{AppCore, Branch, SessionEnd};
use maqam_core::eventlog::EventLog;
use maqam_core::sequencer::PlaybackShared;

#[test]
fn timeline_t1_t2_rows_and_jump_checks() {
    let mut a = App::new();
    let mut msgs = Vec::new();
    for l in ["bpm 180", "s 1.5", "d bayati 4444", "j 2 3"] {
        a.run(l);
        msgs.push(a.msg());
    }
    assert_eq!(a.rows(), vec!["0:bpm 180", "1:s 1.5", "2:d bayati 4444", "3:j 2 3"]);
    let letters: Vec<char> = a.core.timeline.rows.iter().map(|r| r.letter()).collect();
    assert_eq!(letters, vec!['B', 'S', 'P', 'J']);
    assert_eq!(a.core.timeline.next_id, 4);
    assert_eq!(msgs, vec![Some("BPM line → 180.00".into()), Some("s line → 1.50s".into()), None, None]);
    for (l, m) in [
        ("j 2 1", "jump ×1 is a no-op; use j <id> 2 or omit the jump"),
        ("j 9 3", "no phrase id 9"),
        ("j 2 else 9 4", "no failure phrase id 9"),
        ("j x 2", "usage: j <pos> [times]"),
        ("j 2 x", "jump times must be a number or `always`"),
        ("j 2 20000", "jump times 20000 is too many; use at most 10000, or always"),
    ] {
        a.run(l);
        a.rejected(m);
    }
    a.run("stop");
    assert_eq!(a.core.timeline.rows.last().unwrap().id, 4);
}

#[test]
fn timeline_t3_t4_start_and_negative_refs() {
    let mut a = App::new();
    a.runs(&["d bayati 22", "j start 2"]);
    assert_eq!(a.rows()[1], "1:j 0 2");
    a.run("j -1 2");
    assert_eq!(a.rows()[2], "2:j 1 2");
    let mut b = App::new();
    b.run("j start 2");
    b.rejected("no phrase id start");
}

#[test]
fn timeline_t5_to_t8_structure() {
    let mut a = App::new();
    a.runs(&["d bayati 22", "g hijaz 22", "i 1 c rast 332"]);
    assert_eq!(a.msg().as_deref(), Some("inserted at 1"));
    let ids: Vec<u64> = a.core.timeline.rows.iter().map(|r| r.id).collect();
    assert_eq!(ids, vec![0, 2, 1]);
    a.run("i 99 d rast 22");
    assert_eq!(a.msg().as_deref(), Some("inserted at 3"));
    a.run("i 1 bpm 90");
    assert_eq!(a.msg().as_deref(), Some("inserted bpm at 2"));
    a.run("i 1 j 0 1");
    a.rejected("jump ×1 is a no-op; insert a phrase/control line or use j <id> 2");
    a.run("i -9 bpm 90");
    a.rejected("no phrase id -9");
    a.run("i start bpm 90");
    a.rejected("usage: i <pos> <phrase|j target times|bpm n|s n>");
    let mut a = App::new();
    a.runs(&["d bayati 22", "g hijaz 22", "x 1 99"]);
    a.rejected("no id 99");
    assert_eq!(a.rows().len(), 2);
    a.run("x 1");
    assert_eq!(a.msg(), None);
    assert_eq!(a.rows(), vec!["0:d bayati 22"]);
    let mut a = App::new();
    a.runs(&["d bayati 22", "g hijaz 22", "up 0"]);
    assert_eq!(a.msg().as_deref(), Some("id 0 is already at top"));
    a.run("down 1");
    assert_eq!(a.msg().as_deref(), Some("id 1 is already at bottom"));
    a.run("up 1");
    assert_eq!(a.msg().as_deref(), Some("moved 1 up"));
    assert_eq!(a.core.timeline.rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![1, 0]);
    a.run("rot");
    assert_eq!(a.core.timeline.rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![0, 1]);
    a.run("x 1");
    a.run("rot");
    assert_eq!(a.msg().as_deref(), Some("nothing to rotate"));
    let mut a = App::new();
    a.runs(&["create Qq 1/1 9/8", "stop"]);
    assert_eq!(a.msg().as_deref(), Some("stop line added"));
    assert_eq!(a.core.timeline.rows[0].letter(), 'T');
    a.run("clear");
    assert_eq!(a.msg().as_deref(), Some("cleared"));
    assert!(a.rows().is_empty());
    a.run("d bayati 22");
    assert_eq!(a.rows(), vec!["0:d bayati 22"]);
    assert!(a.core.registry.get("Qq").is_some());
    // x with the same id twice deletes it once
    a.runs(&["g hijaz 22", "x 1 1"]);
    assert_eq!(a.rows(), vec!["0:d bayati 22"]);
    assert_eq!(a.audio(), vec!["RemovePhrase(1)"]);
}

#[test]
fn timeline_t9_t10_edits_and_values() {
    let mut a = App::new();
    a.runs(&["bpm 180", "s 1.5", "d bayati 4444", "j 2 3"]);
    a.run("edit 2 d hijaz 4444 r2");
    assert_eq!(a.msg().as_deref(), Some("edited 2"));
    assert_eq!(a.core.timeline.rows[2].phrase().unwrap().repeat, 2);
    a.run("edit 0 bpm 100");
    assert_eq!(a.msg().as_deref(), Some("edited 0 → bpm 100.00"));
    a.run("edit 3 j 2 5");
    assert_eq!(a.msg().as_deref(), Some("edited 3 → jump to 2 ×5"));
    a.run("edit 9 bpm 100");
    a.rejected("no phrase id 9");
    a.run("edit 2 xyz");
    a.rejected("unknown pitch 'xyz'");
    let n = a.rows().len();
    a.run("bpm *2");
    assert_eq!(a.msg().as_deref(), Some("BPM line → 360.00"));
    a.run("bpm +500");
    a.rejected("bpm 860 out of range");
    a.run("bpm /0");
    a.rejected("division by zero");
    a.run("s 0.01");
    a.rejected("sustain 0.01s out of range");
    assert_eq!(a.rows().len(), n + 1);
}

fn save_text(a: &mut App) -> String {
    let p = a.dir.file("s.mq");
    a.run(&format!("save {}", p.display()));
    assert_eq!(a.msg(), Some(format!("saved session → {}", p.display())));
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn timeline_t11_t12_exact_v3_and_score_view() {
    let mut a = App::new();
    a.runs(&[
        "create Hijaz2 1/1 15/14 6/5 4/3 3/2",
        "bpm 180",
        "s 1.5",
        "d bayati 4444 r2",
        "a hijaz2, d hijaz 332",
        "j 2 3",
        "f saba 62332 r",
        "stop",
        "i 3 bpm 90",
        "j 3 else 5 always",
        "edit 6 j 2 else 3 2",
        "up 7",
        "rot",
    ]);
    let text = save_text(&mut a);
    assert_eq!(
        text,
        "MAQAM_SESSION_V3\ncreate Hijaz2 1/1 15/14 6/5 4/3 3/2\nS|1|1.5\nB|7|90\nP|2|2|d bayati 4444 r2\nP|3|1|a hijaz2, d hijaz 332\nJ|4|2|3\nP|5|1|f saba 62332 r\nJ|6|2|3|2\nJ|8|3|5|0\nB|0|180\n"
    );
    assert_eq!(a.core.timeline.get(8).unwrap().source, "j 3 always");
    let view = a.core.score_view();
    let lines: Vec<&str> = view.lines().collect();
    assert_eq!(lines[0], "1: s 1.5  [control row; consumes no sounding time step]");
    assert_eq!(
        lines[2],
        "2: d bayati 4444 r2  [time steps 0..1; 2 repeat pass(es); rhythm groups 4444; 16 subdivisions per pass]"
    );
    assert_eq!(lines[7], "8: j 3 always  [jump row; restarts at id 3 for 0 passes; consumes no sounding time step]");
    let empty = App::new();
    assert_eq!(empty.core.score_view(), "score is empty; time steps are sounding phrase repeat passes, not timeline rows");
}

#[test]
fn timeline_t13_t39_number_formatting() {
    let mut a = App::new();
    a.runs(&["bpm 120", "bpm *1.1", "s *3", "s /4"]);
    let text = save_text(&mut a);
    assert_eq!(text, "MAQAM_SESSION_V3\nB|0|120\nB|1|132\nS|2|3.75\nS|3|0.9375\n");
    let mut a = App::new();
    a.run("bpm 100");
    a.run("bpm *1.1");
    assert_eq!(a.msg().as_deref(), Some("BPM line → 110.00"));
    a.runs(&["i 0 vol 0.1", "i 0 sym decay 0.9999", "vcf cut 1000.0000001 res *1.1", "i 0 nam gain 0.3"]);
    assert_eq!(a.audio(), vec!["InsertPhrase(2, 5)", "SetNamGain(0.3)"]);
    let text = save_text(&mut a);
    assert_eq!(
        text,
        "MAQAM_SESSION_V3\nL|2|vol 0.1\nY|3|sym decay 0.9999\nN|5|nam gain 0.3\nB|0|100\nB|1|110.00000000000001\nV|4|vcf cut 1000.0000001 res *1.1\n"
    );
}

#[test]
fn timeline_t14_escaping_roundtrip() {
    let mut a = App::new();
    a.runs(&["d bayati 4444 |x", "d rast 332 back\\slash"]);
    let text = save_text(&mut a);
    assert_eq!(text, "MAQAM_SESSION_V3\nP|0|1|d bayati 4444 \\|x\nP|1|1|d rast 332 back\\\\slash\n");
    let p = a.dir.file("s.mq");
    let mut b = App::new();
    b.run(&format!("load {}", p.display()));
    assert_eq!(b.rows(), vec!["0:d bayati 4444 |x", "1:d rast 332 back\\slash"]);
}

#[test]
fn timeline_t15_save_uses_session_path() {
    let mut a = App::new();
    a.run("save");
    a.rejected("usage: save <path>");
    let p = a.dir.file("a.mq");
    std::fs::write(&p, "MAQAM_SESSION_V3\nP|0|1|d bayati 44\n").unwrap();
    a.run(&format!("load {}", p.display()));
    a.run("bpm 100");
    a.run("save");
    assert_eq!(a.msg(), Some(format!("saved session → {}", p.display())));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "MAQAM_SESSION_V3\nP|0|1|d bayati 44\nB|1|100\n");
}

#[test]
fn timeline_t16_load_failed_messages() {
    let mut a = App::new();
    let p = a.dir.file("bad.mq");
    std::fs::write(&p, "MAQAM_SESSION_V3\nP|0|1|d bayati 4444\nP|0|1|d rast 332\n").unwrap();
    a.run(&format!("load {}", p.display()));
    assert_eq!(a.msg().as_deref(), Some("✗ load failed: line 3: duplicate id 0"));
    assert_eq!(a.last[0].branch, Branch::Session(SessionEnd::ParseFailed));
    a.run(&format!("load {}", a.dir.file("missing.mq").display()));
    assert_eq!(a.msg().as_deref(), Some("✗ load failed: No such file or directory"));
    assert_eq!(a.last[0].branch, Branch::Session(SessionEnd::DiskFailed));
    // timeline.md 7.3: read, but not valid UTF-8 (`Done`, `LoadFailed`); nothing changes
    let p = a.dir.file("latin1.mq");
    std::fs::write(&p, b"MAQAM_SESSION_V3\nP|0|1|d bayati 4 caf\xe9\n").unwrap();
    a.run(&format!("load {}", p.display()));
    assert_eq!(a.msg().as_deref(), Some("✗ load failed: stream did not contain valid UTF-8"));
    assert_eq!(a.last[0].branch, Branch::Session(SessionEnd::ParseFailed));
    assert!(a.audio().is_empty());
}

#[test]
fn timeline_t17_failed_load_changes_nothing() {
    let mut a = App::new();
    a.runs(&["create Qq 1/1 9/8", "d bayati 22", "d qq 22", "bpm 90"]);
    let rows = a.rows();
    let reg = a.core.registry.clone();
    let p = a.dir.file("bad.mq");
    std::fs::write(&p, "MAQAM_SESSION_V3\ncreate Zz 1/1 3/2\nP|5|1|d nope 22\n").unwrap();
    a.run(&format!("load {}", p.display()));
    assert!(a.msg().unwrap().starts_with("✗ load failed: line 3: unknown maqam 'nope'"));
    assert_eq!(a.rows(), rows);
    assert_eq!(a.core.registry, reg);
    assert_eq!(a.core.timeline.next_id, 3);
    assert_eq!(a.core.bpm, 90.0);
    assert!(a.audio().is_empty());
    assert_eq!(a.core.session_path, None);
}

#[test]
fn timeline_t31_pause_restarts() {
    let mut a = App::new();
    a.run("d bayati 22");
    a.run("z");
    assert_eq!(a.msg().as_deref(), Some("⏸ paused"));
    a.run("z");
    assert_eq!(a.msg().as_deref(), Some("▶ playing"));
    assert_eq!(a.audio(), vec!["SetCurPhrase(0)", "SetPaused(false)"]);
}

#[test]
fn timeline_t37_t38_globals() {
    let mut a = App::new();
    a.runs(&["vol 0.5", "vol kanun 1.5", "vol mic 1", "dry 25%", "tuneto c+5"]);
    let g = std::fs::read_to_string(&a.core.globals_path).unwrap();
    assert_eq!(g, "vol 0.5\nvol kanun 1.5\ndry 25\ntuneto c+5\n");
    a.runs(&["tuneto d", "dry 0", "vol 1", "vol kanun 1"]);
    let g = std::fs::read_to_string(&a.core.globals_path).unwrap();
    assert_eq!(g, "vol 1\ntuneto d\n");
    // a globals file holding bpm 120
    let dir = common::TempDir::new("glob");
    let p = dir.file("g.ml");
    std::fs::write(&p, "bpm 120\n").unwrap();
    let mut core = AppCore::new(p.clone(), PlaybackShared::new());
    let cmds = core.load_globals();
    assert_eq!(core.message, Some(format!("✗ {} line 1: globals only support vol, dry, and tuneto", p.display())));
    assert_eq!(cmds.iter().map(|c| format!("{:?}", c)).collect::<Vec<_>>(), vec!["SetVol(1)", "SetDry(0)"]);
    // tuneto a at startup
    std::fs::write(&p, "# comment\n\nvol 0.5\nvol mic 0.25\ntuneto a\n").unwrap();
    let mut core = AppCore::new(p.clone(), PlaybackShared::new());
    let cmds = core.load_globals();
    assert_eq!(core.message.as_deref(), Some("? for help"));
    assert_eq!(
        format!("{:.4}", core.tuning.hz(&maqam_core::tuning::Pitch::parse("d4").unwrap())),
        "293.3333"
    );
    assert_eq!(
        cmds.iter().map(|c| format!("{:?}", c)).collect::<Vec<_>>(),
        vec!["SetVol(0.5)", "SetBusVol(mic, 0.25)", "SetDry(0)"]
    );
    // absence is not an error
    let mut core = AppCore::new(dir.file("none.ml"), PlaybackShared::new());
    core.load_globals();
    assert_eq!(core.message.as_deref(), Some("? for help"));
    // parse errors carry the path and line, earlier lines stay applied
    std::fs::write(&p, "vol 0.5\nvol 3\ntuneto a\n").unwrap();
    let mut core = AppCore::new(p.clone(), PlaybackShared::new());
    core.load_globals();
    assert_eq!(core.message, Some(format!("✗ {} line 2: vol 3 out of range 0–2", p.display())));
    assert_eq!(core.vol, 0.5);
    assert_eq!(core.tuning.tuneto, "d");
}

#[test]
fn timeline_t40_globals_failure() {
    let mut a = App::with_globals_path("/nonexistent-dir/g.ml".into());
    a.run("vol 0.5");
    assert_eq!(a.msg().unwrap(), "✗ could not write /nonexistent-dir/g.ml; check directory permissions, then try the command again: No such file or directory");
    assert_eq!(a.core.vol, 1.0);
    assert!(a.audio().is_empty());
    a.run("tuneto a");
    assert_eq!(a.core.tuning.base, 293.6648);
    a.run("dry 25");
    a.run("vol kanun 1.5");
    assert_eq!(a.core.dry, 0.0);
    assert_eq!(a.core.bus_vol, [1.0; 6]);
}

fn log_lines(path: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(path).unwrap().lines().map(|l| l.to_string()).collect()
}

fn labels(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            let a = l.find("\"label\":\"").unwrap() + 9;
            let b = l[a..].find('"').unwrap() + a;
            let label = &l[a..b];
            if label == "Phrase" || label == "Resync" {
                let k = l.find("\"kind\":\"").map(|k| {
                    let s = k + 8;
                    l[s..s + l[s..].find('"').unwrap()].to_string()
                });
                match k {
                    Some(k) => format!("{}:{}", label, k),
                    None => label.to_string(),
                }
            } else {
                label.to_string()
            }
        })
        .collect()
}

#[test]
fn timeline_t41_resync_and_audition_lines() {
    let mut a = App::new();
    let lp = a.dir.file("events.log");
    let log = EventLog::open(&lp);
    let run = |a: &mut App, l: &str| {
        for o in a.core.execute_line(l, &mut a.host) {
            let s = log.next_session();
            log.log_part(s, &o);
        }
    };
    run(&mut a, "d bayati 22");
    run(&mut a, "g hijaz 22");
    let start = log_lines(&lp).len();
    run(&mut a, "audition bayati");
    let l = labels(&log_lines(&lp)[start..]);
    assert_eq!(
        l,
        vec![
            "Command", "Phrase:Clear", "Phrase:SetBpm", "Phrase:SetSustain", "Phrase:SetVcfBank", "Phrase:SetFxSettings",
            "Phrase:SetVol", "Phrase:SetDry", "Phrase:SetPaused", "Phrase:AddPhrase", "Phrase:SetCurPhrase", "Shown"
        ]
    );
    let start = log_lines(&lp).len();
    run(&mut a, "bpm 999");
    let x = a.dir.file("x.mq");
    run(&mut a, &format!("save {}", x.display()));
    let l = labels(&log_lines(&lp)[start..]);
    assert_eq!(l, vec!["Command", "Rejected", "Session", "ReadOrWrite", "Done", "SessionSaved"]);
    let start = log_lines(&lp).len();
    run(&mut a, "bpm 100");
    let lines = log_lines(&lp)[start..].to_vec();
    let l = labels(&lines);
    assert_eq!(
        l,
        vec![
            "Command", "Phrase:Clear", "Phrase:SetBpm", "Phrase:SetSustain", "Phrase:SetVcfBank", "Phrase:SetFxSettings",
            "Phrase:SetVol", "Phrase:SetBusVol", "Phrase:SetBusVol", "Phrase:SetBusVol", "Phrase:SetBusVol", "Phrase:SetBusVol",
            "Phrase:SetBusVol", "Phrase:SetDry", "Phrase:SetPaused", "Phrase:AddPhrase", "Phrase:AddPhrase", "Phrase:SetCurPhrase",
            "Phrase:AddPhrase", "Phrase:SetBpm", "Shown"
        ]
    );
    assert!(lines[15].contains("\"entry_id\":\"0\""));
    assert!(lines[16].contains("\"entry_id\":\"1\""));
    assert!(lines[18].contains("\"entry_id\":\"2\""));
}

#[test]
fn timeline_t42_load_sequence() {
    let mut a = App::new();
    let lp = a.dir.file("events.log");
    let log = EventLog::open(&lp);
    let patch = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../patches/default.mq");
    let outs = a.core.execute_line(&format!("load {}", patch.display()), &mut a.host);
    for o in &outs {
        log.log_part(log.next_session(), o);
    }
    let l = labels(&log_lines(&lp));
    assert_eq!(&l[..3], &["Session", "ReadOrWrite", "Done"]);
    assert_eq!(l.last().unwrap(), "Loaded");
    let resync: Vec<&String> = l.iter().filter(|x| x.starts_with("Resync")).collect();
    assert_eq!(resync.len(), 38);
    assert_eq!(l.len(), 38 + 4);
    assert_eq!(a.msg(), Some(format!("loaded session ← {}", patch.display())));
    let names = &outs[0].audio;
    assert_eq!(names.len(), 38);
    assert_eq!(names[0].name(), "Clear");
    assert_eq!(names[1].name(), "ResetSessionState");
    assert_eq!(names[37].name(), "SetCurPhrase");
    // causes: ReadOrWrite and Done name their causes
    let lines = log_lines(&lp);
    let ts = |l: &str| {
        let a = l.find("\"ts\":\"").unwrap() + 6;
        l[a..a + l[a..].find('"').unwrap()].to_string()
    };
    assert!(lines[1].contains(&format!("\"cause\":\"{}\"", ts(&lines[0]))));
    assert!(lines[2].contains(&format!("\"cause\":\"{}\"", ts(&lines[1]))));
    assert!(lines.last().unwrap().contains(&format!("\"cause\":\"{}\"", ts(&lines[0]))));
}

#[test]
fn timeline_t43_load_nam_message() {
    let mut a = App::new();
    let s = a.dir.file("s.mq");
    std::fs::write(&s, "MAQAM_SESSION_V3\nN|0|nam bad\n").unwrap();
    std::fs::write(a.host.cache.join("bad.nam"), b"junk").unwrap();
    a.run(&format!("load {}", s.display()));
    let m = a.msg().unwrap();
    assert_eq!(
        m,
        format!(
            "✗ loaded session ← {}; NAM could not load {}/bad.nam: weight count mismatch; use a supported A1/A2 .nam file",
            s.display(),
            a.host.cache.display()
        )
    );
    assert_eq!(a.rows(), vec!["0:nam bad"]);
    assert_eq!(a.last[0].branch, Branch::Session(SessionEnd::Loaded));
    std::fs::write(&s, "MAQAM_SESSION_V3\nnam ls\n").unwrap();
    a.run(&format!("load {}", s.display()));
    assert_eq!(
        a.msg().as_deref(),
        Some("✗ load failed: line 2: NAM lines in .mq files can load, bypass, or set gain only; run import/search/list interactively")
    );
    assert_eq!(a.rows(), vec!["0:nam bad"]);
    // the NAM scan of a load: one command per NAM row, the last cached load installs
    std::fs::write(a.host.cache.join("good.nam"), b"x").unwrap();
    std::fs::write(&s, "MAQAM_SESSION_V3\nN|0|nam gain 2\nN|1|nam bad\nN|2|nam input left\nN|3|nam good\nN|4|nam off\n").unwrap();
    a.run(&format!("load {}", s.display()));
    assert_eq!(a.msg(), Some(format!("loaded session ← {}", s.display())));
    let names: Vec<String> = a.audio()[15..20].to_vec();
    assert_eq!(names, vec!["SetNamGain(2)", "SetNamEnabled(true)", "SetNamInput(left)", "SetNamModel", "SetNamEnabled(false)"]);
}

#[test]
fn timeline_t50_llm_rollback() {
    let mut a = App::new();
    a.runs(&["d bayati 22", "g hijaz 22"]);
    let snap = a.core.snapshot();
    let before_rows = a.rows();
    // an edit's commands, executed as typed, audio held by the caller
    let o1 = a.core.execute_part("create Yy 1/1 9/8 5/4", &mut a.host);
    let o2 = a.core.execute_part("d yy 22", &mut a.host);
    let o3 = a.core.execute_part("bpm 999", &mut a.host);
    assert!(!o1.message.is_error() && !o2.message.is_error() && o3.message.is_error());
    a.core.restore(snap);
    assert_eq!(a.rows(), before_rows);
    assert_eq!(a.core.timeline.next_id, 2);
    assert!(a.core.registry.get("Yy").is_none());
}

#[test]
fn tuning_t4_t7_t40_tuneto_messages() {
    let mut a = App::new();
    a.run("tuneto a");
    assert_eq!(a.msg().as_deref(), Some("tuneto a → standard MIDI a"));
    a.run("tuneto C#");
    assert_eq!(a.msg().as_deref(), Some("tuneto c+ → standard MIDI c+"));
    a.run("tuneto c+5");
    assert_eq!(a.msg().as_deref(), Some("tuneto c+5 → standard MIDI c+5"));
    a.run("tuneto c#3");
    assert_eq!(a.msg().as_deref(), Some("tuneto c+3 → standard MIDI c+3"));
    a.run("tuneto h");
    a.rejected("unknown pitch 'h'; type a pitch like c, d, a, or b- after tuneto");
    a.run("tuneto");
    a.rejected("type a pitch after tuneto, like tuneto c or tuneto b-");
    let mut b = App::with_globals_path("/nonexistent-dir/g.ml".into());
    b.run("tuneto a");
    // tuning.md test 40
    assert_eq!(b.msg().unwrap(), "✗ could not write /nonexistent-dir/g.ml; check directory permissions, then try the command again: No such file or directory");
    b.run("d bayati 4444");
    assert_eq!(format!("{:.4}", b.core.timeline.rows[0].phrase().unwrap().bar.scale[1]), "320.3616");
}

#[test]
fn tuning_t31_t32_t39_create_delete_via_app() {
    let mut a = App::new();
    for (l, m) in [
        ("create Qq 9/8 4/3", "✗ scale must include 1/1"),
        ("create Qq 1/1 1/1", "✗ scale ratios must be strictly ascending"),
        ("create Qq 1/0", "✗ bad ratio '1/0'"),
        ("create Qq 0/1 1/1", "✗ bad ratio '0/1'"),
        ("create Qq", "✗ need at least one ratio"),
        ("create", "✗ usage: create <Name> <ratios…>"),
        ("create x 1/1", "✗ jins name 'x' must be 2 to 32 letters, digits, - or _, starting with a letter"),
        ("create wide 1/1 3/1", "created jins wide"),
        ("delete Nope", "✗ no jins 'Nope'"),
        ("delete Rast", "deleted jins Rast"),
        ("d rast 332", "✗ unknown maqam 'rast'  (nah bay hij rast kurd saba ajam major minor modes)"),
        ("create x 0/1", "✗ jins name 'x' must be 2 to 32 letters, digits, - or _, starting with a letter"),
        ("create Qq 9/8 x", "✗ bad ratio 'x'"),
    ] {
        a.run(l);
        assert_eq!(a.msg().as_deref(), Some(m), "{}", l);
    }
    let ones = vec!["1/1"; 65].join(" ");
    a.run(&format!("create Qq {}", ones));
    assert_eq!(a.msg().as_deref(), Some("✗ a jins has at most 64 ratios"));
    // fill the registry to 256 names
    let mut b = App::new();
    let mut i = 0;
    while b.core.registry.len() < 256 {
        b.run(&format!("create Fill{} 1/1", i));
        i += 1;
    }
    b.run("create Newname 9/8");
    assert_eq!(b.msg().as_deref(), Some("✗ scale must include 1/1"));
    b.run("create Newname 1/1");
    assert_eq!(b.msg().as_deref(), Some("✗ too many jins (256); delete one first"));
    b.run("create Rast 1/1 9/8");
    assert_eq!(b.msg().as_deref(), Some("created jins Rast"));
}

#[test]
fn bound_4096_rows() {
    let mut a = App::new();
    for _ in 0..4096 {
        a.core.execute_part("stop", &mut a.host);
    }
    a.run("d bayati 22");
    a.rejected("the timeline holds at most 4096 entries; delete some with x <id> first");
    a.run("i 0 bpm 100");
    a.rejected("the timeline holds at most 4096 entries; delete some with x <id> first");
    assert_eq!(a.core.timeline.next_id, 4096);
    // a 4097-row file fails to load at the row that would be the 4097th
    let mut text = String::from("MAQAM_SESSION_V3\n");
    for i in 0..4097 {
        text.push_str(&format!("T|{}|stop\n", i));
    }
    let p = a.dir.file("big.mq");
    std::fs::write(&p, text).unwrap();
    a.run(&format!("load {}", p.display()));
    assert_eq!(a.msg().as_deref(), Some("✗ load failed: line 4098: the timeline holds at most 4096 entries"));
}

#[test]
fn timeline_t44_t48_record_preconditions() {
    let mut a = App::new();
    let patch = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../patches/db.mq");
    a.run(&format!("load {}", patch.display()));
    a.run("m");
    let m = a.msg().unwrap();
    assert!(m.starts_with("✗ recording too long: "), "{}", m);
    assert!(m.ends_with(" s exceeds the 600 s limit; record fewer cycles or shorter phrases, then run m again"));
    assert!(!a.core.record_busy);
    let s = a.dir.file("j.mq");
    std::fs::write(&s, "MAQAM_SESSION_V3\nJ|1|2|0\nJ|2|1|0\n").unwrap();
    a.run(&format!("load {}", s.display()));
    a.run("m");
    a.rejected("no musical phrases to render; add a non-control phrase first, then run m again");
    // default.mq records: 96 passes of 21333.33 frames at 8000 Hz → at 44100 Hz 117600 each
    let patch = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../patches/default.mq");
    a.run(&format!("load {}", patch.display()));
    a.run("m2");
    assert_eq!(a.msg().as_deref(), Some("◉ rendering 2×…"));
    match &a.last[0].request {
        Some(maqam_core::app::Request::Record { cycles, rows, start }) => {
            assert_eq!(*cycles, 2);
            assert_eq!(rows.len(), a.core.timeline.rows.len());
            assert_eq!(start.bpm, 180.0);
        }
        r => panic!("{:?}", r),
    }
}

#[test]
fn timeline_6_2_live_playback_repeats_the_cycle_at_lc() {
    use maqam_core::app::NullHost;
    use maqam_core::channel::DropRetired;
    use maqam_core::cycle::cycle_frames;
    use maqam_core::sequencer::{SeqApply, Sequencer};
    let patch = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../patches/default.mq");
    let text = std::fs::read_to_string(&patch).unwrap();
    let mut core = AppCore::new(std::path::PathBuf::from("/nonexistent/unused.ml"), PlaybackShared::new());
    let o = core.load_session_text("default.mq", &text, &mut NullHost);
    assert_eq!(o.message.text(), Some("loaded session ← default.mq"));
    assert_eq!(o.audio.len(), 38);
    let (lc, _) = cycle_frames(&core.timeline.rows, 8000.0);
    let mut seq = Sequencer::new(8000.0, PlaybackShared::new());
    for c in o.audio {
        match seq.apply(c, &mut DropRetired) {
            SeqApply::NotMine(_) | SeqApply::Done | SeqApply::Cleared => {}
        }
    }
    let n = 300_000u64;
    let mut first = Vec::new();
    let mut second = Vec::new();
    for f in 0..(lc + n) {
        let fr = seq.tick();
        let sig = (fr.event.map(|e| (e.row_id, e.kick, e.sub, e.pass)), fr.milestone, fr.control.map(|c| c.row_id));
        if f < n {
            first.push(sig);
        } else if f >= lc {
            second.push(sig);
        }
    }
    assert_eq!(first, second);
}
