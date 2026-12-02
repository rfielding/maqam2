//! LLM requests, responses, history and edits through the App (`services.md` 3, tests 26-31).

use std::sync::Arc;

use super::World;
use crate::llm::{edit_prompt, system_prompt, LlmLog, APPLY_DESC, APPLY_SCHEMA, EDIT_PARAGRAPH, FIND_DESC, FIND_SCHEMA};
use crate::testkit::{FakeNet, FakeReply, FakeResponse};
use crate::util::jstr;
use crate::ServiceEvent;

const OPENAI: &str = "https://api.openai.com/v1/chat/completions";
const ANTHROPIC: &str = "https://api.anthropic.com/v1/messages";

fn header<'a>(req: &'a crate::net::HttpRequest, name: &str) -> Option<&'a str> {
    req.get_header(name)
}

fn llm_event(ev: &[ServiceEvent]) -> (LlmLog, String, usize) {
    for e in ev {
        if let ServiceEvent::Llm { log, message, audio, .. } = e {
            return (log.clone(), message.clone(), audio.len());
        }
    }
    panic!("no LLM event");
}

#[test]
fn services_t26_chatgpt_question_request() {
    let net = Arc::new(FakeNet::new().ok(OPENAI, br#"{"choices":[{"message":{"content":"use  vcf mic\n\n cut 800"}}]}"#));
    let mut w = World::new("t26", Some(net.clone()), &[("OPENAI_API_KEY", "k")]);
    w.line("d bayati 4444");
    w.svc.history_mut().push("what is sym?".into(), "sym controls sympathetics".into());
    let o = w.line("chatgpt: how do i filter mic?");
    assert_eq!(o[0].message.text(), Some("asking chatgpt..."));
    let ev = w.events(1);
    let reqs = net.request_log();
    assert_eq!(reqs.len(), 1);
    let r = &reqs[0];
    assert_eq!(r.url, OPENAI);
    assert_eq!(r.method, crate::net::Method::Post);
    assert_eq!(header(r, "Authorization"), Some("Bearer k"));
    assert_eq!(header(r, "Content-Type"), Some("application/json"));
    assert_eq!(header(r, "User-Agent"), Some("maqam-live/1.1"));
    let ctx = "0: d bayati 4444  [time steps 0..0; 1 repeat pass(es); rhythm groups 4444; 16 subdivisions per pass]";
    let expect = format!(
        r#"{{"model":"gpt-4o-mini","messages":[{{"role":"system","content":{}}},{{"role":"user","content":"what is sym?"}},{{"role":"assistant","content":"sym controls sympathetics"}},{{"role":"user","content":"how do i filter mic?"}}],"temperature":0.2,"tools":[{{"type":"function","function":{{"name":"find_nam_captures","description":{},"parameters":{}}}}}],"tool_choice":"auto"}}"#,
        jstr(&system_prompt(ctx)),
        jstr(FIND_DESC),
        FIND_SCHEMA
    );
    assert_eq!(String::from_utf8(r.body.clone()).unwrap(), expect);
    // The spec's pretty schema is the same JSON.
    let spec_schema: serde_json::Value = serde_json::from_str(r#"{"type": "object", "additionalProperties": false,
 "properties": {"query": {"type": "string",
   "description": "Amp, artist, tone, or capture search terms, for example `Metallica Mesa Mark IIC+ NAM`."}},
 "required": ["query"]}"#).unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(FIND_SCHEMA).unwrap(), spec_schema);
    assert_eq!(llm_event(&ev), (LlmLog::Explained, "use vcf mic\ncut 800".to_string(), 0));
    assert_eq!(w.app.message.as_deref(), Some("use vcf mic\ncut 800"));
    assert!(!w.app.llm_in_flight);
    let h = w.svc.history().messages();
    assert_eq!(h.len(), 4);
    assert_eq!((h[2].role, h[2].content.as_str()), ("user", "how do i filter mic?"));
    assert_eq!((h[3].role, h[3].content.as_str()), ("assistant", "use vcf mic\ncut 800"));
}

#[test]
fn services_t27_claude_edit_request() {
    let net = Arc::new(FakeNet::new().ok(
        ANTHROPIC,
        br#"{"content":[{"type":"text","text":"ok"},{"type":"tool_use","id":"t1","name":"apply_maqam_commands","input":{"commands":["bpm 150"]}}]}"#,
    ));
    let mut w = World::new("t27", Some(net.clone()), &[("ANTHROPIC_API_KEY", "k"), ("ANTHROPIC_MODEL", "m1")]);
    let o = w.line("claude: make it faster");
    assert_eq!(o[0].message.text(), Some("asking claude for edits..."));
    let ev = w.events(1);
    let r = &net.request_log()[0];
    assert_eq!(r.url, ANTHROPIC);
    assert_eq!(header(r, "x-api-key"), Some("k"));
    assert_eq!(header(r, "anthropic-version"), Some("2023-06-01"));
    assert_eq!(header(r, "Authorization"), None);
    let ep = format!("User wants this edit:\nmake it faster\n\n{}", EDIT_PARAGRAPH);
    assert_eq!(ep, edit_prompt("make it faster"));
    let expect = format!(
        r#"{{"model":"m1","max_tokens":500,"system":{},"messages":[{{"role":"user","content":{}}}],"tools":[{{"name":"apply_maqam_commands","description":{},"input_schema":{}}}],"tool_choice":{{"type":"tool","name":"apply_maqam_commands"}}}}"#,
        jstr(&system_prompt("score is empty; time steps are sounding phrase repeat passes, not timeline rows")),
        jstr(&ep),
        jstr(APPLY_DESC),
        APPLY_SCHEMA
    );
    assert_eq!(String::from_utf8(r.body.clone()).unwrap(), expect);
    let (log, msg, n_audio) = llm_event(&ev);
    assert_eq!(log, LlmLog::Applied { count: 1 });
    assert_eq!(msg, "LLM applied 1 edit command(s)");
    assert!(n_audio >= 1);
    assert_eq!(w.rows(), ["0: bpm 150"]);
}

#[test]
fn services_t28_t29_rejections_send_nothing() {
    let net = Arc::new(FakeNet::new());
    let mut w = World::new("t28", Some(net.clone()), &[("ANTHROPIC_API_KEY", "")]);
    let o = w.line("claude: what is a jins?");
    assert_eq!(o[0].message.text(), Some("✗ environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to talk to claude"));
    let o = w.line("chatgpt: add sym");
    assert_eq!(o[0].message.text(), Some("✗ environment variable OPENAI_API_KEY needs to be set to ask chatgpt to edit"));
    let o = w.line("claude:");
    assert_eq!(o[0].message.text(), Some("✗ type a question after the colon, like chatgpt: how do i set a vcf filter?"));
    assert_eq!(net.operations(), 0);
}

#[test]
fn services_t30_http_error_message() {
    let net = Arc::new(FakeNet::new().route(
        ANTHROPIC,
        FakeReply::Response(FakeResponse::status(401, r#"{"error":{"message":"invalid  x-api-key"}}"#)),
    ));
    let mut w = World::new("t30", Some(net), &[("CLAUDE_API_KEY", "k")]);
    w.line("claude: what is a jins?");
    let ev = w.events(1);
    assert_eq!(
        llm_event(&ev),
        (LlmLog::Failed, "✗ LLM HTTP 401: invalid x-api-key; check the API key, model name, and account access, then try again".to_string(), 0)
    );
    assert!(w.svc.history().messages().is_empty());
}

#[test]
fn llm_transport_and_size_failures() {
    let mut w = World::new("llmoff", None, &[("OPENAI_API_KEY", "secret-key-123")]);
    w.line("chatgpt: hello there");
    let ev = w.events(1);
    let (log, msg, _) = llm_event(&ev);
    assert_eq!(log, LlmLog::Failed);
    assert_eq!(msg, "✗ LLM request failed: network disabled (MAQAM_OFFLINE); check your network connection and try again");
    assert!(!msg.contains("secret-key-123"));
    let net = Arc::new(FakeNet::new().route(OPENAI, FakeReply::Big { len: 4 * 1024 * 1024 + 1, byte: b' ' }));
    let mut w = World::new("llmbig", Some(net), &[("OPENAI_API_KEY", "k")]);
    w.line("chatgpt: hello there");
    assert_eq!(llm_event(&w.events(1)).1, "✗ LLM response exceeded 4 MiB; try again");
}

#[test]
fn services_t31_history_after_edit() {
    let net = Arc::new(FakeNet::new().ok(
        OPENAI,
        br#"{"choices":[{"message":{"tool_calls":[{"id":"c","type":"function","function":{"name":"apply_maqam_commands","arguments":"{\"commands\":[\"d major 332\",\"g major 332\"]}"}}]}}]}"#,
    ));
    let mut w = World::new("t31", Some(net.clone()), &[("OPENAI_API_KEY", "k")]);
    w.line("chatgpt: make a d major turnaround");
    let ev = w.events(1);
    assert_eq!(llm_event(&ev).0, LlmLog::Applied { count: 2 });
    let body: serde_json::Value = serde_json::from_slice(&net.request_log()[0].body).unwrap();
    assert_eq!(body["tool_choice"], serde_json::json!({"type": "function", "function": {"name": "apply_maqam_commands"}}));
    assert_eq!(body["tools"][0]["function"]["name"], "apply_maqam_commands");
    let h = w.svc.history().messages();
    assert_eq!(h[0].content, edit_prompt("make a d major turnaround"));
    assert!(h[0].content.starts_with("User wants this edit:\nmake a d major turnaround\n\n"));
    assert_eq!(h[1].content, "Tool returned commands:\nd major 332\ng major 332\n\nApplication result:\nLLM applied 2 edit command(s)");
    assert_eq!(w.rows(), ["0: d major 332", "1: g major 332"]);
}

#[test]
fn edit_rollback_is_remembered_and_sends_nothing() {
    let net = Arc::new(FakeNet::new().ok(
        ANTHROPIC,
        br#"{"content":[{"type":"tool_use","id":"t","name":"apply_maqam_commands","input":{"commands":["e minor 332; edit 999 d major 332"]}}]}"#,
    ));
    let mut w = World::new("rb", Some(net), &[("ANTHROPIC_API_KEY", "k")]);
    w.line("d bayati 4444");
    w.line("claude: add a phrase");
    let ev = w.events(1);
    let (log, msg, audio) = llm_event(&ev);
    assert_eq!(log, LlmLog::RolledBack { count: 2 });
    assert_eq!(audio, 0);
    assert!(msg.starts_with("✗ ") && msg.ends_with("; restored the previous phrases, so ask for a simpler edit or try again"), "{}", msg);
    assert_eq!(w.rows(), ["0: d bayati 4444"]);
    assert_eq!(w.app.timeline.next_id, 1);
    let h = w.svc.history().messages();
    assert_eq!(h[1].content, format!("Tool returned commands:\ne minor 332\nedit 999 d major 332\n\nApplication result:\n{}", msg));
}

#[test]
fn question_with_research_and_tool_round_chatgpt() {
    let ddg_html = r#"<a class="r" href="https://a.test/5150.nam">5150 capture</a>"#;
    let net = Arc::new(
        FakeNet::new()
            .ok("https://duckduckgo.com/html/?q=", ddg_html.as_bytes())
            .ok(OPENAI, br#"{"choices":[{"message":{"content":"try `nam pin https://a.test/5150.nam as e`"}}]}"#),
    );
    let mut w = World::new("research", Some(net.clone()), &[("OPENAI_API_KEY", "k")]);
    w.line("chatgpt: find a metallica amp model");
    let ev = w.events(1);
    assert_eq!(llm_event(&ev).0, LlmLog::Explained);
    let reqs = net.request_log();
    assert_eq!(reqs.len(), 2);
    assert_eq!(
        reqs[0].url,
        "https://duckduckgo.com/html/?q=find+a+metallica+amp+model+Neural+Amp+Modeler+NAM+capture+download"
    );
    let body: serde_json::Value = serde_json::from_slice(&reqs[1].body).unwrap();
    let user = body["messages"][1]["content"].as_str().unwrap();
    assert_eq!(
        user,
        "find a metallica amp model\n\nmaqam-live already performed NAM capture research for this request:\nReal search results for `find a metallica amp model`:\nUse a direct .nam URL with `nam import URL as name`; if a result is a page, open it and copy the .nam download URL.\n1. 5150 capture — https://a.test/5150.nam\n\nUse a researched result directly. Prefer an exact `nam tone3000 ID as name` command when one is listed. Otherwise, if there is a direct .nam URL, use `nam pin URL as name`. Do not tell the user to browse or research amp models."
    );
    // The history keeps the prompt as typed, without the research.
    assert_eq!(w.svc.history().messages()[0].content, "find a metallica amp model");
}

#[test]
fn chatgpt_tool_call_round() {
    let first = r#"{"choices":[{"message":{"role":"assistant","content":null,"tool_calls":[{"id":"c1","type":"function","function":{"name":"find_nam_captures","arguments":"{\"query\":\" Mesa \"}"}}]}}]}"#;
    let ddg = r#"<a href="https://x.test/mesa.nam">Mesa</a>"#;
    let net = Arc::new(FakeNet::new().ok("https://duckduckgo.com/html/?q=Mesa+", ddg.as_bytes()));
    // Two answers from the same URL: script them in order with a counter-free trick (prefix routes).
    let net = Arc::new(SeqNet::new(net, OPENAI, vec![first.to_string(), r#"{"choices":[{"message":{"content":"Mesa is here"}}]}"#.to_string()]));
    let mut w = World::new("toolround", Some(net.clone()), &[("OPENAI_API_KEY", "k")]);
    w.line("chatgpt: what amp suits doom?");
    let ev = w.events(1);
    assert_eq!(llm_event(&ev), (LlmLog::Explained, "Mesa is here".to_string(), 0));
    let reqs = net.log();
    assert_eq!(reqs.len(), 3);
    let second: serde_json::Value = serde_json::from_slice(&reqs[2].body).unwrap();
    assert_eq!(second.as_object().unwrap().keys().cloned().collect::<Vec<_>>(), ["messages", "model", "temperature"]);
    let msgs = second["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 4);
    assert_eq!(msgs[2]["tool_calls"][0]["id"], "c1");
    assert_eq!(msgs[3]["role"], "tool");
    assert_eq!(msgs[3]["tool_call_id"], "c1");
    assert!(msgs[3]["content"].as_str().unwrap().starts_with("Real search results for `Mesa`:"));
}

#[test]
fn claude_tool_call_round_carries_tools() {
    let first = r#"{"content":[{"type":"tool_use","id":"u1","name":"find_nam_captures","input":{"query":"Mesa"}}]}"#;
    let ddg = r#"<a href="https://x.test/mesa.nam">Mesa</a>"#;
    let base = Arc::new(FakeNet::new().ok("https://duckduckgo.com/html/?q=Mesa+", ddg.as_bytes()));
    let net = Arc::new(SeqNet::new(base, ANTHROPIC, vec![first.to_string(), r#"{"content":[{"type":"text","text":" use\n\nnam pin "}]}"#.to_string()]));
    let mut w = World::new("ctool", Some(net.clone()), &[("ANTHROPIC_API_KEY", "k")]);
    w.line("claude: what amp suits doom?");
    let ev = w.events(1);
    assert_eq!(llm_event(&ev), (LlmLog::Explained, "use\nnam pin".to_string(), 0));
    let reqs = net.log();
    let second: serde_json::Value = serde_json::from_slice(&reqs[2].body).unwrap();
    assert_eq!(second["tools"][0]["name"], "find_nam_captures");
    assert_eq!(second["max_tokens"], 500);
    let msgs = second["messages"].as_array().unwrap();
    assert_eq!(msgs[1]["role"], "assistant");
    assert_eq!(msgs[1]["content"][0]["id"], "u1");
    assert_eq!(msgs[2]["content"][0]["type"], "tool_result");
    assert_eq!(msgs[2]["content"][0]["tool_use_id"], "u1");
}

#[test]
fn response_parse_failures() {
    let cases: [(&str, &str, &str, bool); 6] = [
        ("chatgpt", OPENAI, "not json", false),
        ("chatgpt", OPENAI, r#"{"choices":[{"message":{"content":""}}]}"#, false),
        ("claude", ANTHROPIC, r#"{"content":"x"}"#, false),
        ("chatgpt", OPENAI, r#"{"choices":[{"message":{}}]}"#, true),
        ("claude", ANTHROPIC, r#"{"content":[{"type":"text","text":"no tool"}]}"#, true),
        ("chatgpt", OPENAI, r#"{"choices":[{"message":{"tool_calls":[{"function":{"name":"apply_maqam_commands","arguments":"{"}}]}}]}"#, true),
    ];
    let expect = [
        "✗ chatgpt response parse failed: ",
        "✗ chatgpt returned no message content; try asking again, or set OPENAI_MODEL to a chat-capable model",
        "✗ claude returned no content; try asking again, or set ANTHROPIC_MODEL to a messages-capable model",
        "✗ chatgpt did not call apply_maqam_commands; ask again, or set OPENAI_MODEL to a model that supports tool calling",
        "✗ claude did not call apply_maqam_commands; ask again, or set ANTHROPIC_MODEL to a model that supports tool calling",
        "✗ chatgpt edit tool arguments were not valid JSON: ",
    ];
    for ((p, url, body, edit), e) in cases.iter().zip(expect) {
        let net = Arc::new(FakeNet::new().ok(url, body.as_bytes()));
        let mut w = World::new("parse", Some(net), &[("OPENAI_API_KEY", "k"), ("ANTHROPIC_API_KEY", "k")]);
        let prompt = if *edit { "add a phrase" } else { "what is a jins" };
        w.line(&format!("{}: {}", p, prompt));
        let (log, msg, _) = llm_event(&w.events(1));
        assert_eq!(log, LlmLog::Failed);
        assert!(msg.starts_with(e), "{} | {}", msg, e);
    }
}

/// A seam that serves a sequence of bodies for one URL and delegates the rest.
struct SeqNet {
    inner: Arc<FakeNet>,
    url: &'static str,
    bodies: std::sync::Mutex<Vec<String>>,
    log: std::sync::Mutex<Vec<crate::net::HttpRequest>>,
}

impl SeqNet {
    fn new(inner: Arc<FakeNet>, url: &'static str, bodies: Vec<String>) -> SeqNet {
        SeqNet { inner, url, bodies: std::sync::Mutex::new(bodies), log: std::sync::Mutex::new(Vec::new()) }
    }

    fn log(&self) -> Vec<crate::net::HttpRequest> {
        self.log.lock().unwrap().clone()
    }
}

impl crate::net::Net for SeqNet {
    fn send(&self, req: &crate::net::HttpRequest) -> Result<crate::net::HttpResponse, String> {
        self.log.lock().unwrap().push(req.clone());
        if req.url == self.url {
            let mut b = self.bodies.lock().unwrap();
            if b.is_empty() {
                return Err("no more answers".into());
            }
            let body = b.remove(0);
            return Ok(crate::net::HttpResponse { status: 200, headers: vec![], body: Box::new(std::io::Cursor::new(body.into_bytes())) });
        }
        self.inner.send(req)
    }

    fn bind_loopback(&self) -> Result<Box<dyn crate::net::Loopback>, String> {
        Err("no loopback".into())
    }

    fn open_browser(&self, _url: &str) -> Result<(), String> {
        Err("no browser".into())
    }
}
