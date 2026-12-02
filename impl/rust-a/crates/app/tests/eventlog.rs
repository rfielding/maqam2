//! `eventlog.md` §5 conformance tests 1-7: command-mode runs of the built binary in temporary
//! directories, offline, checking line formats, sessions, labels, causes and order; plus the
//! Record and Prompt branches' worker lines.

mod common;
use common::*;

fn lab(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(s, l)| (s.to_string(), l.to_string())).collect()
}

fn listing(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

#[test]
fn eventlog_t1_unset_creates_no_file() {
    let s = Sandbox::new("el1");
    let before = listing(s.path());
    let r = s.run(&["d", "bayati", "44", "--", "q"]);
    assert_eq!(r.code, 0);
    assert_eq!(listing(s.path()), before, "no file is created");
}

#[test]
fn eventlog_t2_command_sessions() {
    let s = Sandbox::new("el2");
    // `maqam-live d bayati 44 -- bpm 999 -- q` (terminal.md 1.3)
    let r = s.run_logged(&["d", "bayati", "44", "--", "bpm", "999", "--", "q"]);
    assert_eq!(r.code, 0);
    let l = s.log();
    check_format(&l);
    assert_eq!(
        labels(&l),
        lab(&[("1", "Command"), ("1.1", "Phrase"), ("1", "Shown"), ("2", "Command"), ("2", "Rejected"), ("3", "Quit"), ("3.1", "Stop")])
    );
    assert_eq!(l[0].field("line"), Some("d bayati 44"));
    assert!(l[1].raw.ends_with("\"label\":\"Phrase\",\"fields\":{\"kind\":\"AddPhrase\",\"entry_id\":\"0\"}}"), "{}", l[1].raw);
    assert_eq!(l[2].cause(), Some(l[0].ts()));
    assert_eq!(l[3].field("line"), Some("bpm 999"));
    assert_eq!(l[4].cause(), Some(l[3].ts()));
    // stderr: each command, then the message after it.
    assert_eq!(r.stderr_cmd(), vec!["> d bayati 44", "> bpm 999", "✗ bpm 999 out of range", "> q", "✗ bpm 999 out of range"]);
    assert_eq!(r.stdout, "✗ bpm 999 out of range\n");
}

#[test]
fn eventlog_t3_save_failure() {
    let s = Sandbox::new("el3");
    s.run_logged(&["save", "/nonexistent-dir/x.mq"]);
    let l = s.log();
    check_format(&l);
    assert_eq!(
        labels(&l),
        lab(&[("1", "Session"), ("1", "ReadOrWrite"), ("1", "Failed"), ("1", "LoadFailed"), ("2", "Quit"), ("2.1", "Stop")])
    );
    assert_eq!(l[1].cause(), Some(l[0].ts()));
    assert_eq!(l[2].cause(), Some(l[1].ts()));
    assert_eq!(l[3].cause(), Some(l[0].ts()));
}

#[test]
fn eventlog_t4_load_resync() {
    let s = Sandbox::new("el4");
    std::fs::create_dir_all(s.file("patches")).unwrap();
    std::fs::copy(patches().join("default.mq"), s.file("patches/default.mq")).unwrap();
    let r = s.run_logged(&["load", "patches/default.mq"]);
    assert_eq!(r.stderr_cmd(), vec!["> load patches/default.mq", "loaded session ← patches/default.mq"]);
    let l = s.log();
    check_format(&l);
    let one: Vec<&Line> = l.iter().filter(|x| x.interaction() == 1).collect();
    assert_eq!(one[0].label(), "Session");
    assert_eq!(one[1].label(), "ReadOrWrite");
    assert_eq!(one[2].label(), "Done");
    let resync = one.iter().filter(|x| x.label() == "Resync").count();
    // timeline.md test 42: 38 Resync lines for default.mq (22 rows, no NAM row).
    assert_eq!(resync, 38);
    assert!(one[3..3 + resync].iter().all(|x| x.label() == "Resync" && x.json.get("fields").is_none()));
    // each Resync its own session 1.1 … 1.38, the other lines session 1
    for (k, x) in one[3..3 + resync].iter().enumerate() {
        assert_eq!(x.session(), format!("1.{}", k + 1));
    }
    assert!(one.iter().filter(|x| x.label() != "Resync").all(|x| x.session() == "1"));
    assert_eq!(one.last().unwrap().label(), "Loaded");
    assert_eq!(one.len(), 3 + resync + 1);
    assert_eq!(one[1].cause(), Some(one[0].ts()));
    assert_eq!(one[2].cause(), Some(one[1].ts()));
    assert_eq!(one.last().unwrap().cause(), Some(one[0].ts()));
}

#[test]
fn eventlog_t5_ts_and_sessions() {
    let s = Sandbox::new("el5");
    let r = s.run_logged(&["d bayati 44; e rast 332; j 0 3; bpm 999; x 1", "--", "save s.mq", "--", "load s.mq", "--", "edit 0 g hijaz 4444", "--", "z"]);
    assert_eq!(r.code, 0);
    let l = s.log();
    check_format(&l);
    let sessions: Vec<u64> = l.iter().map(|x| x.interaction()).collect();
    assert!(sessions.windows(2).all(|w| w[0] <= w[1]), "commands run one after another: {:?}", sessions);
    assert_eq!(*sessions.last().unwrap(), 10);
    // Every interaction is answered.
    for n in 1..=10u64 {
        let ls: Vec<&Line> = l.iter().filter(|x| x.interaction() == n).collect();
        assert!(!ls.is_empty(), "session {}", n);
    }
}

#[test]
fn eventlog_t6_prompt_without_key_is_rejected() {
    let s = Sandbox::new("el6");
    let r = s.run_logged(&["chatgpt: add sym", "--", "claude: what is a jins?"]);
    let l = s.log();
    check_format(&l);
    assert_eq!(
        labels(&l),
        lab(&[("1", "Command"), ("1", "Rejected"), ("2", "Command"), ("2", "Rejected"), ("3", "Quit"), ("3.1", "Stop")])
    );
    assert!(!l.iter().any(|x| x.label() == "Prompt" || x.label() == "Ask"));
    assert_eq!(
        r.stderr_cmd()[1],
        "✗ environment variable OPENAI_API_KEY needs to be set to ask chatgpt to edit"
    );
}

const SECRETS: [(&str, &str); 4] = [
    ("OPENAI_API_KEY", "sk-test-openai-7f3a9c"),
    ("ANTHROPIC_API_KEY", "sk-ant-test-41be02"),
    ("CLAUDE_API_KEY", "claude-test-key-99d1"),
    ("TONE3000_ACCESS_TOKEN", "t3-token-test-5e6f"),
];

#[test]
fn eventlog_t7_declared_fields_only_and_no_secrets() {
    let s = Sandbox::new("el7");
    let mut c = s.cmd();
    c.env("MAQAM_EVENT_LOG", s.file("events.log"));
    for (k, v) in SECRETS {
        c.env(k, v);
    }
    let out = c
        .args([
            "nam import https://example.com/amp.nam?sig=abc#frag as amp",
            "--",
            "d bayati 44; vcf bass cut 800; sym on; i 0 bpm 140",
            "--",
            "chatgpt: what is sym",
            "--",
            "claude: make it faster",
            "--",
            "save s.mq",
            "--",
            "load s.mq",
            "--",
            "m",
            "--",
            "nam tone3000 12345 as tone",
            "--",
            "edit 0 d rast 4",
            "--",
            "x 0; clear",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let raw = std::fs::read_to_string(s.file("events.log")).unwrap();
    for (k, v) in SECRETS {
        assert!(!raw.contains(v), "{} leaked into the event log", k);
        assert!(!String::from_utf8_lossy(&out.stdout).contains(v));
        assert!(!String::from_utf8_lossy(&out.stderr).contains(v));
    }
    assert!(!raw.contains("sig=abc") && !raw.contains("#frag"), "URLs are logged without query and fragment");
    let l = s.log();
    check_format(&l);
    let fetch = l.iter().find(|x| x.label() == "Fetch").expect("a Fetch line");
    assert_eq!(fetch.field("url"), Some("https://example.com/amp.nam"));
    assert_eq!(fetch.field("name"), Some("amp"));
    // The LLM requests fail offline: Prompt, Ask, LlmFailed, AskFailed, with their causes.
    for provider in ["openai", "anthropic"] {
        let p = l.iter().find(|x| x.label() == "Prompt" && x.field("provider") == Some(provider)).expect("Prompt");
        let ses: Vec<&Line> = l.iter().filter(|x| x.session() == p.session()).collect();
        let names: Vec<&str> = ses.iter().map(|x| x.label()).collect();
        assert_eq!(names, vec!["Prompt", "Ask", "LlmFailed", "AskFailed"]);
        assert_eq!(ses[1].cause(), Some(ses[0].ts()));
        assert_eq!(ses[2].cause(), Some(ses[1].ts()));
        assert_eq!(ses[3].cause(), Some(ses[0].ts()));
    }
    assert_eq!(l.iter().find(|x| x.field("provider") == Some("openai")).unwrap().field("text"), Some("what is sym"));
}

#[test]
fn record_branch_success_and_failure() {
    for ok in [true, false] {
        let s = Sandbox::new(if ok { "rec-ok" } else { "rec-fail" });
        let path = maqam_services::testkit::fake_ffmpeg(s.path(), ok);
        let r = Run::from(
            s.cmd().env("PATH", &path).env("MAQAM_EVENT_LOG", s.file("events.log")).args(["d rast 4", "--", "m"]).output().unwrap(),
        );
        assert_eq!(r.code, 0);
        let l = s.log();
        check_format(&l);
        let ses: Vec<&Line> = l.iter().filter(|x| x.session() == "2").collect();
        let names: Vec<&str> = ses.iter().map(|x| x.label()).collect();
        if ok {
            assert_eq!(names, vec!["Record", "Render", "Encode", "Encoded", "WriteMp4", "Written", "Saved", "RecordDone"]);
            let (m, rr, e, mp) = (ses[0].ts(), ses[1].ts(), ses[2].ts(), ses[4].ts());
            assert_eq!(ses[1].cause(), Some(m));
            assert_eq!(ses[2].cause(), Some(rr));
            assert_eq!(ses[3].cause(), Some(e));
            assert_eq!(ses[4].cause(), Some(rr));
            assert_eq!(ses[5].cause(), Some(mp));
            assert_eq!(ses[6].cause(), Some(rr));
            assert_eq!(ses[7].cause(), Some(m));
            let p = ses[6].field("path").unwrap();
            assert!(p.starts_with("./maqam-") && p.ends_with(".mp4"), "{}", p);
            assert_eq!(r.stdout.trim_end(), p);
        } else {
            assert_eq!(names, vec!["Record", "Render", "Encode", "EncodeFailed", "RenderFailed", "RecordFailed"]);
            assert_eq!(ses[3].cause(), Some(ses[2].ts()));
            assert_eq!(ses[4].cause(), Some(ses[1].ts()));
            assert_eq!(ses[5].cause(), Some(ses[0].ts()));
            assert!(r.stdout.starts_with("✗ ffmpeg failed to create MP4; read "), "{}", r.stdout);
        }
        assert_eq!(labels(&l).last().unwrap().1, "Stop");
    }
}

#[test]
fn quit_from_q_is_logged_once() {
    let s = Sandbox::new("quit");
    s.run_logged(&["q", "--", "bpm 100"]);
    let l = s.log();
    check_format(&l);
    assert_eq!(l.iter().filter(|x| x.label() == "Quit").count(), 1);
    assert_eq!(
        labels(&l),
        lab(&[("1", "Quit"), ("1.1", "Stop"), ("2", "Command"), ("2.1", "Phrase"), ("2.2", "Phrase"), ("2", "Shown")])
    );
}

#[test]
fn eventlog_failure_is_shown_once_with_the_os_text() {
    let s = Sandbox::new("elfail");
    let r = Run::from(s.cmd().env("MAQAM_EVENT_LOG", "/nonexistent-dir/events.log").args(["?", "--", "bpm 100", "--", "?"]).output().unwrap());
    assert_eq!(r.code, 0);
    assert_eq!(
        r.stderr_cmd(),
        vec!["> ?", "✗ event log: No such file or directory", "> bpm 100", "BPM line → 100.00", "> ?", "BPM line → 100.00"]
    );
}
