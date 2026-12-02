//! NAM commands, cache, downloads and TONE3000 through the App (`nam.md` 11: C13, C16-C19, C21,
//! C24, C26, and the host side of C22, C23, C27).

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use maqam_core::audio::AudioCmd;
use maqam_core::nam_cmd::sanitize;

use super::World;
use crate::nam::{run_fetch, FetchEnd, FetchJob, NamPaths};
use crate::net::{open, HttpRequest, Net, OfflineNet};
use crate::testkit::{FakeNet, FakeReply, FakeResponse, Gate, TempDir, BAD_NAM, C1_NAM};
use crate::util::MapEnv;
use crate::{FetchLog, ServiceEvent};

fn fetch_event(ev: &[ServiceEvent]) -> (FetchLog, String, bool) {
    for e in ev {
        if let ServiceEvent::Fetch { log, message, model, .. } = e {
            return (*log, message.clone(), model.is_some());
        }
    }
    panic!("no fetch event");
}

fn files_under(p: &std::path::Path) -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let path = e.path();
            if path.is_dir() {
                v.extend(files_under(&path));
            } else {
                v.push(path.display().to_string());
            }
        }
    }
    v.sort();
    v
}

#[test]
fn nam_c13_bad_capture_in_the_app() {
    let mut w = World::new("c13", None, &[]);
    std::fs::create_dir_all(w.cache()).unwrap();
    std::fs::write(w.cache().join("bad.nam"), BAD_NAM).unwrap();
    let o = w.line("nam bad");
    assert_eq!(
        o[0].message.text().unwrap(),
        format!(
            "✗ NAM could not load {}/bad.nam: weight count mismatch: config implies 8 weights, file has 7; use a supported A1/A2 .nam file",
            w.cache_display()
        )
    );
    assert!(w.rows().is_empty());
}

#[test]
fn nam_c16_session_escape_counterexample() {
    let mut w = World::new("c16", None, &[]);
    let token = "tok-SECRET-41179";
    let auth = w.dir.path().join("auth.json");
    std::fs::write(
        &auth,
        format!(r#"{{"access_token":"{}","refresh_token":null,"expires_at":99999999999,"client_id":"c"}}"#, token),
    )
    .unwrap();
    let before = files_under(w.dir.path());
    let text = "MAQAM_SESSION_V3\nN|0|nam tone3000 41179 as ../../evil\nN|1|nam gain 0.5\nN|2|nam input right\n";
    let o = w.load("s.mq", text);
    assert_eq!(o.message.text(), Some("loaded session ← s.mq; downloading TONE3000 tone 41179 → evil"));
    let names: Vec<&str> = o.audio.iter().map(|c| c.name()).collect();
    assert!(names.contains(&"SetNamGain") && names.contains(&"SetNamInput") && names.contains(&"SetNamEnabled"));
    assert!(o.audio.iter().any(|c| matches!(c, AudioCmd::SetNamGain(g) if *g == 0.5)));
    let msgs = w.messages(1);
    assert_eq!(msgs, vec!["✗ request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again".to_string()]);
    assert!(msgs.iter().all(|m| !m.contains(token)));
    assert_eq!(files_under(w.dir.path()), before, "no file may be created");
    assert_eq!(w.svc.paths().file(&sanitize("../../evil")), w.cache().join("evil.nam"));
    assert_eq!(w.rows(), ["0: nam tone3000 41179 as evil", "1: nam gain 0.5", "2: nam input right"]);
    assert_eq!(w.svc.nam_activity(), Some("error"));
}

#[test]
fn nam_c17_pin_and_cache_path() {
    let mut w = World::new("c17", None, &[]);
    let o = w.line("nam pin https://x.test/a.nam as ../up");
    assert_eq!(o[0].message.text(), Some("downloading NAM capture → up"));
    assert_eq!(w.rows(), ["0: nam pin https://x.test/a.nam as up"]);
    let (log, msg, model) = fetch_event(&w.events(1));
    assert_eq!(log, FetchLog::DownloadFailed);
    assert!(!model);
    assert!(msg.ends_with("request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again; check the URL, network connection, or download the .nam file manually and run `nam import FILENAME.nam as up`"), "{}", msg);
    assert_eq!(
        msg,
        "✗ NAM download failed from https://x.test/a.nam: request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again; check the URL, network connection, or download the .nam file manually and run `nam import FILENAME.nam as up`"
    );
    // The fetch targets {cache dir}/up.nam.part: the cache dir exists, nothing else was written.
    assert!(files_under(&w.cache()).is_empty());
    std::fs::write(w.cache().join("up.nam"), C1_NAM).unwrap();
    let mut w2 = World::new("c17b", None, &[]);
    std::fs::create_dir_all(w2.cache()).unwrap();
    std::fs::write(w2.cache().join("up.nam"), C1_NAM).unwrap();
    let o = w2.line("nam pin https://x.test/a.nam as ../up");
    assert_eq!(
        o[0].message.text().unwrap(),
        format!("NAM input amp loaded ← {}/up.nam (48000 Hz model; set your audio device to that rate if it sounds wrong)", w2.cache_display())
    );
    assert!(o[0].audio.iter().any(|c| matches!(c, AudioCmd::SetNamModel(_))));
    assert_eq!(w2.svc.net_attempts(), 0);
}

#[test]
fn nam_c18_tests_do_not_reach_out() {
    let mut w = World::new("c18", None, &[]);
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../patches/nama2.mq")).unwrap();
    let o = w.load("patches/nama2.mq", &text);
    assert_eq!(
        o.message.text(),
        Some("loaded session ← patches/nama2.mq; TONE3000 login opened in your browser; maqam-live is still running")
    );
    let ids: Vec<u64> = w.app.timeline.rows.iter().map(|r| r.id).collect();
    for id in [13, 14, 15] {
        assert!(ids.contains(&id));
    }
    assert_eq!(w.messages(1), vec!["✗ TONE3000 login failed: network disabled (MAQAM_OFFLINE)".to_string()]);
    assert_eq!(w.svc.nam_activity(), Some("error"));
    assert!(o.audio.iter().any(|c| matches!(c, AudioCmd::SetNamGain(g) if *g == 0.5)));
    assert!(o.audio.iter().any(|c| matches!(c, AudioCmd::SetNamInput(maqam_core::nam_cmd::NamRoute::Right))));
    assert_eq!(w.svc.net_attempts(), 1);
    let o = w.line("nam login");
    assert_eq!(o[0].message.text(), Some("TONE3000 login opened in your browser; maqam-live is still running"));
    assert_eq!(w.messages(1), vec!["✗ TONE3000 login failed: network disabled (MAQAM_OFFLINE)".to_string()]);
    let o = w.line("nam search Fender clean");
    assert_eq!(o[0].message.text(), Some("searching for NAM captures: Fender clean…"));
    let m = w.messages(1);
    assert!(m[0].starts_with("✗ NAM search failed for `Fender clean`: network disabled (MAQAM_OFFLINE)"), "{}", m[0]);
}

fn fake_world(name: &str, net: FakeNet, vars: &[(&str, &str)]) -> (World, Arc<FakeNet>) {
    let net = Arc::new(net);
    let w = World::new(name, Some(net.clone() as Arc<dyn Net>), vars);
    (w, net)
}

#[test]
fn nam_c19_fetch_with_a_fake_transport() {
    let b = C1_NAM.as_bytes();
    let (k1, k2) = (b.len() / 3, 2 * b.len() / 3);
    let c1 = FakeResponse {
        status: 200,
        headers: vec![("Content-Length".into(), b.len().to_string())],
        chunks: vec![b[..k1].to_vec(), b[k1..k2].to_vec(), b[k2..].to_vec()],
        hold: None,
    };
    let net = FakeNet::new()
        .route("https://x.test/c1.nam", FakeReply::Response(c1.clone()))
        .route("https://x.test/bad.nam", FakeReply::Response(FakeResponse::ok(b"<html>not found</html>")))
        .route("https://x.test/missing.nam", FakeReply::Response(FakeResponse::status(404, r#"{"error":{"message":"no such file"}}"#)))
        .route("https://x.test/big.nam", FakeReply::Big { len: 64 * 1024 * 1024 + 1, byte: b' ' });
    let (mut w, _net) = fake_world("c19", net, &[]);
    // Progress is reported after each of the three reads.
    let tmp = TempDir::new("c19p");
    let env = MapEnv::new().with("MAQAM_NAM_CACHE_DIR", &tmp.path().join("c").display().to_string());
    let paths = NamPaths::from_env(&env, tmp.path());
    let n2 = FakeNet::new().route("https://x.test/c1.nam", FakeReply::Response(c1));
    let mut reports = Vec::new();
    let job = FetchJob { url: "https://x.test/c1.nam".into(), name: "c1".into(), load_after: false, tone3000: None };
    let end = run_fetch(&n2, &paths, &job, &mut || Err(String::new()), &mut |d, t| reports.push((d, t)), &AtomicBool::new(false), Duration::from_secs(5));
    assert!(matches!(end, FetchEnd::Done { model: None, .. }));
    assert_eq!(reports.len(), 3);
    assert_eq!(reports[2], (b.len() as u64, Some(b.len() as u64)));
    // Through the App.
    let o = w.line("nam import https://x.test/c1.nam");
    assert_eq!(o[0].message.text(), Some("downloading NAM capture → c1"));
    assert!(w.rows().is_empty());
    assert_eq!(fetch_event(&w.events(1)), (FetchLog::Cached, "NAM capture downloaded: c1".to_string(), false));
    assert_eq!(files_under(&w.cache()), vec![w.cache().join("c1.nam").display().to_string()]);
    w.line("nam https://x.test/bad.nam");
    let (log, msg, _) = fetch_event(&w.events(1));
    assert_eq!(log, FetchLog::DownloadFailed);
    assert!(msg.starts_with("✗ NAM could not load https://x.test/bad.nam: failed to parse .nam JSON: "), "{}", msg);
    assert!(!w.cache().join("bad.nam").exists() && !w.cache().join("bad.nam.part").exists());
    w.line("nam https://x.test/missing.nam");
    let (_, msg, _) = fetch_event(&w.events(1));
    assert!(msg.contains("HTTP 404: no such file"), "{}", msg);
    w.line("nam import https://x.test/big.nam");
    let (_, msg, _) = fetch_event(&w.events(1));
    assert_eq!(
        msg,
        "✗ NAM download from https://x.test/big.nam exceeds 64 MiB; download the .nam file manually and run `nam import FILENAME.nam as big`"
    );
    assert!(!w.cache().join("big.nam.part").exists() && !w.cache().join("big.nam").exists());
    // A pin of a URL that downloads, then loads: the model comes with the event.
    w.line("nam pin https://x.test/c1.nam as again");
    let (log, msg, model) = fetch_event(&w.events(1));
    assert_eq!(log, FetchLog::Loaded);
    assert!(model);
    assert_eq!(msg, format!("NAM input amp loaded ← {}/again.nam (48000 Hz model; set your audio device to that rate if it sounds wrong)", w.cache_display()));
    assert!(w.app.nam_model_loaded);
}

#[test]
fn nam_c19_redirect_drops_authorization() {
    let net = FakeNet::new()
        .route("https://www.tone3000.com/x", FakeReply::Response(FakeResponse::redirect(302, "https://cdn.test/y")))
        .ok("https://cdn.test/y", b"ok");
    let req = HttpRequest::get("https://www.tone3000.com/x", Duration::from_secs(5)).header("Authorization", "Bearer T");
    let resp = open(&net, req).unwrap();
    assert_eq!(resp.status, 200);
    let log = net.request_log();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].get_header("Authorization"), Some("Bearer T"));
    assert_eq!(log[1].url, "https://cdn.test/y");
    assert_eq!(log[1].get_header("Authorization"), None);
    // Too many redirects.
    let looping = FakeNet::new().route("https://l.test/", FakeReply::Response(FakeResponse::redirect(301, "/")));
    let e = open(&looping, HttpRequest::get("https://l.test/", Duration::from_secs(5))).err().unwrap();
    assert_eq!(e, crate::net::HttpFailure::Transport("too many redirects".into()));
    assert_eq!(looping.request_log().len(), 6);
}

#[test]
fn nam_c21_one_fetch_at_a_time() {
    let gate = Gate::new();
    let held = FakeResponse { status: 200, headers: vec![], chunks: vec![C1_NAM.as_bytes().to_vec()], hold: Some(gate.clone()) };
    let net = FakeNet::new().route("https://x.test/a.nam", FakeReply::Response(held));
    let (mut w, _n) = fake_world("c21", net, &[("TONE3000_ACCESS_TOKEN", "t")]);
    let o = w.line("nam pin https://x.test/a.nam as a");
    assert_eq!(o[0].message.text(), Some("downloading NAM capture → a"));
    assert_eq!(w.svc.nam_activity(), Some("downloading"));
    for l in ["nam pin https://x.test/b.nam as b", "nam tone3000 5 as t", "nam import https://x.test/c.nam"] {
        let o = w.line(l);
        assert_eq!(o[0].message.text(), Some("✗ NAM download already running; wait for it to finish, then run the command again"), "{}", l);
    }
    assert_eq!(w.rows(), ["0: nam pin https://x.test/a.nam as a"]);
    let p = w.svc.fetch_progress().unwrap();
    assert_eq!((p.name.as_str(), p.load_after), ("a", true));
    gate.release();
    assert_eq!(fetch_event(&w.events(1)).0, FetchLog::Loaded);
    assert!(w.svc.fetch_progress().is_none());
    assert_eq!(w.svc.nam_activity(), None);
}

#[test]
fn nam_c24_tone3000_fetch_paths() {
    let net = FakeNet::new()
        .ok("https://www.tone3000.com/api/v1/models?tone_id=5&", br#"{"data":[]}"#)
        .ok("https://www.tone3000.com/api/v1/models?tone_id=7&", br#"{"data":[{"model_url":"https://cdn.test/m.nam?sig=SECRET"}]}"#)
        .ok("https://cdn.test/m.nam?sig=SECRET", C1_NAM.as_bytes());
    let (mut w, net) = fake_world("c24", net, &[("TONE3000_ACCESS_TOKEN", "tok")]);
    let o = w.line("nam tone3000 5 as five");
    assert_eq!(o[0].message.text(), Some("downloading TONE3000 tone 5 → five"));
    assert_eq!(fetch_event(&w.events(1)).1, "✗ TONE3000 tone 5 has no downloadable A2 NAM model");
    w.line("nam t3k 7 as seven");
    let (log, msg, _) = fetch_event(&w.events(1));
    assert_eq!(log, FetchLog::Loaded);
    assert!(!msg.contains("SECRET"));
    let reqs = net.request_log();
    let api = reqs.iter().find(|r| r.url.contains("tone_id=7")).unwrap();
    assert_eq!(api.url, "https://www.tone3000.com/api/v1/models?tone_id=7&page=1&page_size=1&architecture=2");
    assert_eq!(api.get_header("Authorization"), Some("Bearer tok"));
    assert_eq!(api.get_header("Content-Type"), Some("application/json"));
    let dl = reqs.iter().find(|r| r.url.starts_with("https://cdn.test/")).unwrap();
    assert_eq!(dl.get_header("Authorization"), None);
    assert_eq!(w.rows(), ["0: nam tone3000 5 as five", "1: nam tone3000 7 as seven"]);
}

#[test]
fn nam_c26_login_through_the_seam() {
    // A favicon request is answered 404, then a callback with a wrong state ends the login.
    let net = FakeNet::new().callbacks_from_url(|_url| {
        vec![b"GET /favicon.ico HTTP/1.1\r\n\r\n".to_vec(), b"GET /callback?state=wrong&code=c HTTP/1.1\r\n\r\n".to_vec()]
    });
    let (mut w, net) = fake_world("c26", net, &[]);
    w.line("nam login");
    assert_eq!(w.svc.nam_activity(), Some("login"));
    assert_eq!(w.messages(1), vec!["✗ TONE3000 login failed: OAuth state did not match".to_string()]);
    let resp = net.responses.lock().unwrap().clone();
    assert!(resp[0].starts_with(b"HTTP/1.1 404 Not Found"));
    assert!(String::from_utf8_lossy(&resp[1]).starts_with("HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain; charset=utf-8"));
    assert!(String::from_utf8_lossy(&resp[1]).ends_with("TONE3000 login failed. You can return to maqam-live."));
    let url = net.browsed.lock().unwrap()[0].clone();
    assert!(url.starts_with("https://www.tone3000.com/api/v1/oauth/authorize?client_id=t3k_pub__1tkc-W6fWSyBUgGJdHj-bqpnPtFesDA&redirect_uri=http%3A%2F%2Flocalhost%3A49152%2Fcallback&response_type=code&code_challenge="));
}

#[test]
fn login_success_saves_credentials_and_starts_the_waiting_fetch() {
    let net = FakeNet::new()
        .callbacks_from_url(|url| {
            let state = url.split("state=").nth(1).unwrap().to_string();
            vec![format!("GET /callback?code=the%2Bcode&state={} HTTP/1.1\r\n\r\n", state).into_bytes()]
        })
        .ok("https://www.tone3000.com/api/v1/oauth/token", br#"{"access_token":"AT-1","refresh_token":"RT-1","expires_in":100}"#)
        .ok("https://www.tone3000.com/api/v1/models?tone_id=9&", br#"{"data":[{"model_url":"https://www.tone3000.com/f/m.nam"}]}"#)
        .ok("https://www.tone3000.com/f/m.nam", C1_NAM.as_bytes());
    let (mut w, net) = fake_world("login", net, &[]);
    let o = w.line("nam tone3000 9 as nine");
    assert_eq!(o[0].message.text(), Some("TONE3000 login opened in your browser; maqam-live is still running"));
    assert!(matches!(o[0].branch, maqam_core::app::Branch::Fetch { ref url, ref name } if url == "tone3000:9" && name == "nine"));
    let ev = w.events(3);
    let msgs: Vec<String> = ev.iter().filter_map(|e| e.message().map(str::to_string)).collect();
    assert_eq!(msgs[0], "TONE3000 login complete");
    assert_eq!(msgs[1], "downloading TONE3000 tone 9 → nine");
    assert_eq!(fetch_event(&ev).0, FetchLog::Loaded);
    let c = crate::tone3000::read_credentials(&w.dir.path().join("auth.json")).unwrap();
    assert_eq!((c.access_token.as_str(), c.refresh_token.as_deref()), ("AT-1", Some("RT-1")));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(w.dir.path().join("auth.json")).unwrap().permissions().mode() & 0o777, 0o600);
    let reqs = net.request_log();
    let tok = reqs.iter().find(|r| r.url.ends_with("/oauth/token")).unwrap();
    let body = String::from_utf8(tok.body.clone()).unwrap();
    let keys: Vec<&str> = body.split('&').map(|p| p.split('=').next().unwrap()).collect();
    assert_eq!(keys, ["grant_type", "code", "redirect_uri", "client_id", "code_verifier"]);
    assert!(body.starts_with("grant_type=authorization_code&code=the%2Bcode&redirect_uri=http%3A%2F%2Flocalhost%3A49152%2Fcallback&client_id="));
    let verifier = body.rsplit("code_verifier=").next().unwrap();
    let url = net.browsed.lock().unwrap()[0].clone();
    assert!(url.contains(&format!("code_challenge={}&", crate::tone3000::challenge(verifier))));
    let dl = reqs.iter().find(|r| r.url == "https://www.tone3000.com/f/m.nam").unwrap();
    assert_eq!(dl.get_header("Authorization"), Some("Bearer AT-1"));
    // No token text in any message.
    assert!(msgs.iter().all(|m| !m.contains("AT-1") && !m.contains("RT-1")));
}

#[test]
fn logout_and_listing_messages() {
    let mut w = World::new("logout", None, &[]);
    assert_eq!(w.line("nam logout")[0].message.text(), Some("TONE3000 was not logged in"));
    std::fs::write(w.dir.path().join("auth.json"), "{}").unwrap();
    assert_eq!(w.line("nam logout")[0].message.text(), Some("TONE3000 logged out"));
    let m = w.line("nam ls")[0].message.text().unwrap().to_string();
    assert_eq!(
        m,
        format!("no NAM captures found; {} is ready. Run `nam import URL as name` to download into it, or `nam import FILENAME.nam as name` to cache a local file", w.cache_display())
    );
}

#[test]
fn nam_c22_host_side_messages() {
    let mut w = World::new("c22", None, &[]);
    let o = w.line("nam nothere");
    assert_eq!(
        o[0].message.text(),
        Some("✗ NAM model `nothere` not found as a file or cached capture in ./.nam; run `nam search <amp or tone>` to find one, then `nam import URL as nothere` to download into ./.nam, or `nam import FILENAME.nam as nothere` for a downloaded file")
    );
    let o = w.line("nam import missing.nam as m");
    assert_eq!(
        o[0].message.text(),
        Some("✗ NAM model file not found: missing.nam; run `nam import URL as name` to download into ./.nam, or `nam import FILENAME.nam as name` for a real local file")
    );
    assert_eq!(w.line("nam import http://h/a/.nam")[0].message.text(), Some("✗ cannot infer a NAM cache name from that URL; run `nam import URL as name`"));
    assert_eq!(w.line("nam pin https://h/a.nam as ...")[0].message.text(), Some("✗ NAM pin name is empty"));
    assert_eq!(w.line("nam tone3000 3 as ..")[0].message.text(), Some("✗ NAM tone3000 name is empty"));
    assert!(w.rows().is_empty());
    std::fs::write(w.dir.path().join("Amp One.nam"), C1_NAM).unwrap();
    assert_eq!(w.line("nam import Amp One.nam")[0].message.text(), Some("NAM capture imported: Amp-One"));
    let o = w.line("nam Amp-One");
    assert!(o[0].message.text().unwrap().starts_with("NAM input amp loaded ← "));
    assert_eq!(w.rows(), ["0: nam Amp-One"]);
}

#[test]
fn nam_c23_c27_session_resolution() {
    let mut w = World::new("c27", None, &[]);
    std::fs::create_dir_all(w.cache()).unwrap();
    std::fs::write(w.cache().join("a.nam"), C1_NAM).unwrap();
    std::fs::write(w.cache().join("bad.nam"), BAD_NAM).unwrap();
    let o = w.load("s.mq", "MAQAM_SESSION_V3\nN|0|nam a\nN|1|nam gain 0.5\n");
    assert_eq!(o.message.text(), Some("loaded session ← s.mq"));
    let nam: Vec<&str> = o.audio.iter().map(|c| c.name()).filter(|n| n.starts_with("SetNam")).collect();
    assert_eq!(nam, ["SetNamModel", "SetNamGain"]);
    let o = w.load("b.mq", "MAQAM_SESSION_V3\nN|0|nam bad\n");
    assert_eq!(
        o.message.text().unwrap(),
        format!("✗ loaded session ← b.mq; NAM could not load {}/bad.nam: weight count mismatch: config implies 8 weights, file has 7; use a supported A1/A2 .nam file", w.cache_display())
    );
    let o = w.load("n.mq", "MAQAM_SESSION_V3\nN|0|nam nothere\n");
    assert_eq!(o.message.text(), Some("loaded session ← n.mq; This score needs a NAM model for “nothere”. What amp or tone should it use?"));
    // C23: only the last load-type row supplies the model.
    std::fs::write(w.cache().join("b.nam"), C1_NAM).unwrap();
    let o = w.load("o.mq", "MAQAM_SESSION_V3\nN|0|nam a\nN|1|nam b\nN|2|nam off\n");
    let nam: Vec<&str> = o.audio.iter().map(|c| c.name()).filter(|n| n.starts_with("SetNam")).collect();
    assert_eq!(nam, ["SetNamEnabled", "SetNamModel", "SetNamEnabled"]);
}

#[test]
fn session_load_abandons_a_running_fetch() {
    let gate = Gate::new();
    let held = FakeResponse { status: 200, headers: vec![], chunks: vec![C1_NAM.as_bytes().to_vec()], hold: Some(gate.clone()) };
    let net = FakeNet::new().route("https://x.test/a.nam", FakeReply::Response(held)).ok("https://x.test/b.nam", C1_NAM.as_bytes());
    let (mut w, _n) = fake_world("abandon", net, &[]);
    w.line("nam pin https://x.test/a.nam as a");
    assert!(w.svc.fetching());
    w.load("s.mq", "MAQAM_SESSION_V3\nN|0|nam pin https://x.test/b.nam as b\n");
    gate.release();
    let ev = w.events(1);
    let (log, msg, _) = fetch_event(&ev);
    assert_eq!(log, FetchLog::Loaded);
    assert!(msg.contains("/b.nam "), "{}", msg);
    std::thread::sleep(Duration::from_millis(100));
    assert!(w.svc.poll(&mut w.app).is_empty(), "the abandoned fetch's result is never used");
    assert!(!w.cache().join("a.nam").exists());
}

#[test]
fn llm_edit_nam_pin_rollback_does_not_load() {
    let gate = Gate::new();
    let held = FakeResponse { status: 200, headers: vec![], chunks: vec![C1_NAM.as_bytes().to_vec()], hold: Some(gate.clone()) };
    let net = FakeNet::new()
        .ok(
            "https://api.anthropic.com/v1/messages",
            br#"{"content":[{"type":"tool_use","id":"t","name":"apply_maqam_commands","input":{"commands":["nam pin https://x.test/a.nam as a","edit 999 d major 332"]}}]}"#,
        )
        .route("https://x.test/a.nam", FakeReply::Response(held));
    let (mut w, _n) = fake_world("llmpin", net, &[("ANTHROPIC_API_KEY", "k")]);
    w.line("claude: add an amp");
    let ev = w.events(1);
    match &ev[0] {
        ServiceEvent::Llm { log, audio, .. } => {
            assert_eq!(*log, crate::llm::LlmLog::RolledBack { count: 2 });
            assert!(audio.is_empty());
        }
        _ => panic!(),
    }
    assert!(w.rows().is_empty());
    gate.release();
    let (log, msg, model) = fetch_event(&w.events(1));
    assert_eq!((log, msg.as_str(), model), (FetchLog::Cached, "NAM capture downloaded: a", false));
    assert!(!w.app.nam_model_loaded);
}

#[test]
fn offline_seam_counts_every_operation() {
    let n = OfflineNet::new();
    let tmp = TempDir::new("offcount");
    let env = MapEnv::new();
    let r = crate::tone3000::login(&n, &env, &tmp.path().join("a.json"), crate::tone3000::LoginTimes::default());
    assert_eq!(r.unwrap_err(), "network disabled (MAQAM_OFFLINE)");
    assert_eq!(n.attempts(), 1);
}

/// nam.md 4.5 step 2: a token refresh that fails on the worker turns the fetch into the one
/// waiting for login and starts a login; while a login is already waiting it fails instead.
#[test]
fn tone3000_refresh_failure_on_the_worker() {
    let expired = r#"{"access_token":"old","refresh_token":"RT","expires_at":1,"client_id":"c"}"#;
    // No login waiting: the fetch starts (refreshable token), the refresh fails, a login starts.
    let (mut w, _n) = fake_world("t3k-refresh", FakeNet::new(), &[]);
    std::fs::write(w.dir.path().join("auth.json"), expired).unwrap();
    let o = w.line("nam tone3000 9 as nine");
    assert_eq!(o[0].message.text(), Some("downloading TONE3000 tone 9 → nine"));
    assert_eq!(w.messages(1), vec!["TONE3000 login opened in your browser; maqam-live is still running".to_string()]);
    assert_eq!(w.svc.nam_activity(), Some("login"));
    assert!(w.svc.fetch_progress().is_none());
    // A login already waiting (`nam login` first): the refresh failure fails the fetch.
    let (mut w, _n) = fake_world("t3k-refresh2", FakeNet::new(), &[]);
    std::fs::write(w.dir.path().join("auth.json"), expired).unwrap();
    w.line("nam login");
    assert_eq!(w.svc.nam_activity(), Some("login"));
    w.line("nam tone3000 9 as nine");
    let (log, msg, model) = fetch_event(&w.events(1));
    assert_eq!((log, msg.as_str(), model), (FetchLog::DownloadFailed, "✗ TONE3000 login expired; run `nam login`", false));
    assert_eq!(w.svc.nam_activity(), Some("login"));
}

/// nam.md 2.4: a fetch worker that crashes fails like a transport failure, releases the
/// one-fetch rule and sets the NAM status to `error`.
#[test]
fn fetch_worker_crash_fails_like_a_transport_failure() {
    let net = FakeNet::new().route("https://x.test/crash.nam", FakeReply::Panic);
    let (mut w, _n) = fake_world("crash", net, &[]);
    w.line("nam import https://x.test/crash.nam");
    let (log, msg, _) = fetch_event(&w.events(1));
    assert_eq!(log, FetchLog::DownloadFailed);
    assert_eq!(
        msg,
        "✗ NAM download failed from https://x.test/crash.nam: the download stopped unexpectedly; check the URL, network connection, or download the .nam file manually and run `nam import FILENAME.nam as crash`"
    );
    assert!(!w.svc.fetching());
    assert_eq!(w.svc.nam_activity(), Some("error"));
}
