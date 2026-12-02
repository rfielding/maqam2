//! `eventlog.md` §5 conformance tests at the core level (the App's interactions logged through
//! `EventLog::log_part`; command mode itself is the app crate's).

mod common;
use common::{App, TempDir};
use maqam_core::eventlog::EventLog;

fn run_logged(a: &mut App, log: &EventLog, line: &str) {
    for o in a.core.execute_line(line, &mut a.host) {
        let s = log.next_session();
        log.log_part(s, &o);
    }
}

fn read(p: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(p).unwrap().lines().map(|l| l.to_string()).collect()
}

fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let k = format!("\"{}\":\"", name);
    let a = line.find(&k)? + k.len();
    Some(&line[a..a + line[a..].find('"')?])
}

#[test]
fn eventlog_t2_command_sessions() {
    let mut a = App::new();
    let lp = a.dir.file("events.log");
    let log = EventLog::open(&lp);
    run_logged(&mut a, &log, "d bayati 44");
    run_logged(&mut a, &log, "bpm 999");
    run_logged(&mut a, &log, "q");
    let l = read(&lp);
    assert_eq!(l.len(), 7);
    let lab: Vec<(&str, &str)> = l.iter().map(|x| (field(x, "session").unwrap(), field(x, "label").unwrap())).collect();
    assert_eq!(
        lab,
        vec![("1", "Command"), ("1.1", "Phrase"), ("1", "Shown"), ("2", "Command"), ("2", "Rejected"), ("3", "Quit"), ("3.1", "Stop")]
    );
    assert!(l[0].contains("\"fields\":{\"line\":\"d bayati 44\"}"));
    assert!(l[1].ends_with("\"fields\":{\"kind\":\"AddPhrase\",\"entry_id\":\"0\"}}"));
    assert!(l[2].contains(&format!("\"cause\":\"{}\"", field(&l[0], "ts").unwrap())));
    assert!(l[3].contains("\"fields\":{\"line\":\"bpm 999\"}"));
    assert!(l[5].contains("\"from\":\"Performer\",\"to\":\"App\""));
    assert!(l[6].contains("\"from\":\"App\",\"to\":\"Audio\""));
}

#[test]
fn eventlog_t3_save_failure() {
    let mut a = App::new();
    let lp = a.dir.file("events.log");
    let log = EventLog::open(&lp);
    run_logged(&mut a, &log, "save /nonexistent-dir/x.mq");
    let lab: Vec<String> = read(&lp).iter().map(|x| field(x, "label").unwrap().to_string()).collect();
    assert_eq!(lab, vec!["Session", "ReadOrWrite", "Failed", "LoadFailed"]);
    assert!(a.msg().unwrap().starts_with("✗ save failed: "));
}

#[test]
fn eventlog_t4_t5_load_and_ts() {
    let mut a = App::new();
    let lp = a.dir.file("events.log");
    let log = EventLog::open(&lp);
    let patch = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../patches/default.mq");
    run_logged(&mut a, &log, &format!("load {}", patch.display()));
    run_logged(&mut a, &log, "d bayati 44; bpm 140");
    let l = read(&lp);
    let lab: Vec<&str> = l.iter().map(|x| field(x, "label").unwrap()).collect();
    assert_eq!(&lab[..3], &["Session", "ReadOrWrite", "Done"]);
    assert!(lab[3..41].iter().all(|x| *x == "Resync"));
    assert_eq!(lab[41], "Loaded");
    let ts: Vec<u64> = l.iter().map(|x| field(x, "ts").unwrap().parse().unwrap()).collect();
    assert!(ts.windows(2).all(|w| w[0] < w[1]));
    // every message to Audio is its own session `<interaction>.<k>`, k from 1 in send order;
    // every other line carries the plain interaction number (eventlog.md 1, test 5)
    let mut k = 0;
    for x in &l[..42] {
        let s = field(x, "session").unwrap();
        if x.contains("\"to\":\"Audio\"") {
            k += 1;
            assert_eq!(s, format!("1.{}", k), "{}", x);
        } else {
            assert_eq!(s, "1", "{}", x);
        }
    }
    assert_eq!(k, 38);
    let rest: Vec<&str> = l[42..].iter().map(|x| field(x, "session").unwrap()).collect();
    assert_eq!(rest, vec!["2", "2.1", "2", "3", "3.1", "3.2", "3"]);
    // Resync lines carry no fields (the protocol's Resync has no structure)
    assert!(!l[3].contains("fields"));
}

#[test]
fn eventlog_t6_prompt_without_key() {
    let mut a = App::new();
    let lp = a.dir.file("events.log");
    let log = EventLog::open(&lp);
    run_logged(&mut a, &log, "claude: add d rast 44");
    let lab: Vec<String> = read(&lp).iter().map(|x| field(x, "label").unwrap().to_string()).collect();
    assert_eq!(lab, vec!["Command", "Rejected"]);
}

#[test]
fn eventlog_t7_declared_fields_only() {
    let mut a = App::new();
    a.host.vars.insert("ANTHROPIC_API_KEY".into(), "sk-secret-value".into());
    let lp = a.dir.file("events.log");
    let log = EventLog::open(&lp);
    for line in [
        "d bayati 44",
        "claude: add d rast 44",
        "nam pin https://example.com/amp.nam?sig=SECRET#frag as amp",
        "bpm 120; vcf cut 800; x 0",
        "q",
    ] {
        run_logged(&mut a, &log, line);
    }
    let allowed = ["line", "kind", "entry_id", "path", "provider", "text", "count", "url", "name"];
    for l in read(&lp) {
        assert!(!l.contains("sk-secret-value"));
        assert!(!l.contains("SECRET"), "{}", l);
        if let Some(i) = l.find("\"fields\":{") {
            let body = &l[i + 10..l.len() - 2];
            for kv in body.split(",\"") {
                let k = kv.trim_start_matches('"').split('"').next().unwrap();
                assert!(allowed.contains(&k), "{} in {}", k, l);
            }
        }
    }
    let l = read(&lp);
    assert!(l.iter().any(|x| x.contains("\"label\":\"Prompt\"") && x.contains("\"provider\":\"anthropic\"")));
    assert!(l.iter().any(|x| x.contains("\"label\":\"Fetch\"") && x.contains("\"url\":\"https://example.com/amp.nam\"")));
}

#[test]
fn eventlog_t1_unset_creates_nothing() {
    let dir = TempDir::new("el-unset");
    let log = EventLog::from_env_value(None);
    let mut a = App::new();
    run_logged(&mut a, &log, "d bayati 44");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
