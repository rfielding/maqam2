//! LLM editing and questions (`services.md` 3): the system prompt, the edit prompt, automatic NAM
//! research, the OpenAI and Anthropic requests (byte-exact bodies), response parsing with the
//! one round of `find_nam_captures` tool calls, command extraction and splitting (3.11), the
//! id-consuming minimizer (3.13), the allowlist check and the apply-all-or-roll-back step
//! (3.12), and the bounded history (3.6). API keys come only from the environment and appear
//! only in the request header.

use std::time::Duration;

use maqam_core::app::{AppCore, Host, Msg};
use maqam_core::audio::AudioCmd;
use maqam_core::command::{Command, LlmClass, Provider};
use maqam_core::reference::LANGUAGE_REFERENCE;

use crate::net::{fetch, HttpFailure, HttpRequest, Net, BODY_LIMIT};
use crate::util::{clean, Env, J};

/// The six behavior lines (`services.md` 3.4).
pub const BEHAVIOR: &str = "- The request includes the current score plus prior user prompts and prior assistant answers/tool-command results; use that continuity.
- For questions, answer concisely and prefer exact commands.
- When the user asks to find, browse, or download a NAM capture or amp model, use the find_nam_captures tool; never claim you cannot browse, and never invent URLs or fake local paths.
- For direct .nam URLs found by the tool, suggest `nam import URL as name` or `nam URL`; for result pages, tell the user to open the page and copy the .nam download URL.
- For edit requests, use the apply_maqam_commands tool with valid commands only.
- Never return save, load, m/record, q/quit, z/playback, pause, start, clock, help, ls, audition, clear, vol, tuneto, or nam commands.";

/// The paragraph of the edit prompt (`services.md` 3.7).
pub const EDIT_PARAGRAPH: &str = "This is an action request: make the change with the apply_maqam_commands tool instead of explaining how the user could do it. Use the current score from the system prompt as context. Return only new maqam-live commands to apply the edit, separated by newlines or semicolons. Never concatenate two commands without a separator; use `sym on; sym decay 0.999 drive 2`, not `sym on sym decay 0.999 drive 2`. Do not include existing score lines, ids, markdown, bullets, explanations, or comments. Never return save, load, m/record, q/quit, z/playback, pause, start, clock, help, ls, audition, or clear commands. NAM edits must be portable: use only `nam tone3000 ID as name` or `nam pin DIRECT_URL as name`, never a bare local alias.";

pub const APPLY_SCHEMA: &str = r#"{"type":"object","additionalProperties":false,"properties":{"commands":{"type":"array","description":"maqam-live commands to apply. Commands may also contain semicolon-separated maqam-live commands. If returning multiple commands, separate them with array items, semicolons, or newlines; never concatenate commands like `sym on sym decay 0.999 drive 2`.","items":{"type":"string"},"minItems":1}},"required":["commands"]}"#;
pub const APPLY_DESC: &str = "Apply only valid maqam-live score-edit commands from the command language in the system prompt. Use bpm 180, never set tempo 180. Do not include save, load, record, playback, clock, help, audition, or clear commands.";
pub const FIND_SCHEMA: &str = r#"{"type":"object","additionalProperties":false,"properties":{"query":{"type":"string","description":"Amp, artist, tone, or capture search terms, for example `Metallica Mesa Mark IIC+ NAM`."}},"required":["query"]}"#;
pub const FIND_DESC: &str = "Search the web for real Neural Amp Modeler (.nam) capture pages or direct .nam download links. Use this when the user asks for an amp model, NAM capture, or a style such as Metallica. Return only real links from the tool result; never invent local paths or URLs.";

const OPENAI_URL: &str = "https://api.openai.com/v1/chat/completions";
const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1/messages";
const LLM_TIMEOUT: Duration = Duration::from_secs(30);
/// At most 16 exchanges of history (`services.md` 3.6).
pub const HISTORY_EXCHANGES: usize = 16;

/// The system prompt (`services.md` 3.4).
pub fn system_prompt(score: &str) -> String {
    format!(
        "You help with maqam-live, a terminal live-coding sequencer.\n\n{}\nCurrent score context:\n{}\n\nLLM behavior:\n{}",
        LANGUAGE_REFERENCE, score, BEHAVIOR
    )
}

/// The edit prompt (`services.md` 3.7).
pub fn edit_prompt(prompt: &str) -> String {
    format!("User wants this edit:\n{}\n\n{}", prompt, EDIT_PARAGRAPH)
}

/// Whether the prompt to send is researched first (`services.md` 3.10 A and B).
pub fn needs_research(prompt: &str) -> bool {
    let l = prompt.to_ascii_lowercase();
    let a = [".nam", " nam ", "neural amp", "amp model", "amp capture"].iter().any(|k| l.contains(k))
        || l.starts_with("nam ")
        || (l.contains("tone")
            && ["distort", "overdrive", "fuzz", "crunch", "high gain", "clean", "bass", "guitar"].iter().any(|k| l.contains(k)));
    let b = [
        "find", "search", "browse", "download", "add", "use", "common", "get me", "look up", "lookup", "where can i get",
        "where do i get", "metallica", "mesa", "marshall", "5150", "soldano", "rectifier",
    ]
    .iter()
    .any(|k| l.contains(k));
    a && b
}

/// The research query of a prompt to send.
pub fn research_query(prompt: &str) -> String {
    match prompt.strip_prefix("User wants this edit:\n") {
        Some(rest) => rest.split("\n\n").next().unwrap_or("").to_string(),
        None => prompt.to_string(),
    }
}

/// The prompt extended by research results.
pub fn researched_prompt(prompt: &str, results: &str) -> String {
    format!(
        "{}\n\nmaqam-live already performed NAM capture research for this request:\n{}\n\nUse a researched result directly. Prefer an exact `nam tone3000 ID as name` command when one is listed. Otherwise, if there is a direct .nam URL, use `nam pin URL as name`. Do not tell the user to browse or research amp models.",
        prompt, results
    )
}

/// One history message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub role: &'static str,
    pub content: String,
}

/// The LLM history: at most 16 exchanges (32 messages), oldest dropped first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    messages: Vec<Message>,
}

impl History {
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// Append one exchange (dropping the oldest when 16 are held).
    pub fn push(&mut self, user: String, assistant: String) {
        if self.messages.len() >= HISTORY_EXCHANGES * 2 {
            self.messages.drain(..2);
        }
        self.messages.push(Message { role: "user", content: user });
        self.messages.push(Message { role: "assistant", content: assistant });
    }
}

fn tool(provider: Provider, name: &str, desc: &str, schema: &str) -> J {
    match provider {
        Provider::ChatGpt => J::obj(vec![
            ("type", J::s("function")),
            ("function", J::obj(vec![("name", J::s(name)), ("description", J::s(desc)), ("parameters", J::raw(schema))])),
        ]),
        Provider::Claude => J::obj(vec![("name", J::s(name)), ("description", J::s(desc)), ("input_schema", J::raw(schema))]),
    }
}

fn find_tool(p: Provider) -> J {
    tool(p, "find_nam_captures", FIND_DESC, FIND_SCHEMA)
}

fn apply_tool(p: Provider) -> J {
    tool(p, "apply_maqam_commands", APPLY_DESC, APPLY_SCHEMA)
}

fn msg(role: &str, content: J) -> J {
    J::obj(vec![("role", J::s(role)), ("content", content)])
}

/// The messages of a first request (`services.md` 3.8).
pub fn messages(provider: Provider, system: &str, history: &[Message], prompt: &str) -> Vec<J> {
    let mut v = Vec::new();
    if provider == Provider::ChatGpt {
        v.push(msg("system", J::s(system)));
    }
    for m in history {
        v.push(msg(m.role, J::s(&m.content)));
    }
    v.push(msg("user", J::s(prompt)));
    v
}

/// The body of a first request (`services.md` 3.8).
pub fn request_body(provider: Provider, model: &str, system: &str, msgs: Vec<J>, edit: bool) -> String {
    let j = match (provider, edit) {
        (Provider::ChatGpt, false) => J::obj(vec![
            ("model", J::s(model)),
            ("messages", J::Arr(msgs)),
            ("temperature", J::raw("0.2")),
            ("tools", J::Arr(vec![find_tool(provider)])),
            ("tool_choice", J::s("auto")),
        ]),
        (Provider::ChatGpt, true) => J::obj(vec![
            ("model", J::s(model)),
            ("messages", J::Arr(msgs)),
            ("temperature", J::raw("0.2")),
            ("tools", J::Arr(vec![apply_tool(provider)])),
            (
                "tool_choice",
                J::obj(vec![("type", J::s("function")), ("function", J::obj(vec![("name", J::s("apply_maqam_commands"))]))]),
            ),
        ]),
        (Provider::Claude, false) => J::obj(vec![
            ("model", J::s(model)),
            ("max_tokens", J::raw("500")),
            ("system", J::s(system)),
            ("messages", J::Arr(msgs)),
            ("tools", J::Arr(vec![find_tool(provider)])),
        ]),
        (Provider::Claude, true) => J::obj(vec![
            ("model", J::s(model)),
            ("max_tokens", J::raw("500")),
            ("system", J::s(system)),
            ("messages", J::Arr(msgs)),
            ("tools", J::Arr(vec![apply_tool(provider)])),
            ("tool_choice", J::obj(vec![("type", J::s("tool")), ("name", J::s("apply_maqam_commands"))])),
        ]),
    };
    j.to_json()
}

/// The HTTP request of a body (`services.md` 3.8). The key goes only into the header.
pub fn http_request(provider: Provider, key: &str, body: String) -> HttpRequest {
    match provider {
        Provider::ChatGpt => HttpRequest::post(OPENAI_URL, "application/json", body.into_bytes(), LLM_TIMEOUT)
            .header("Authorization", &format!("Bearer {}", key)),
        Provider::Claude => HttpRequest::post(ANTHROPIC_URL, "application/json", body.into_bytes(), LLM_TIMEOUT)
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01"),
    }
}

/// The API key of a provider from the environment (unset or empty does not count).
pub fn api_key(env: &dyn Env, provider: Provider) -> Option<String> {
    let get = |k: &str| env.var(k).filter(|v| !v.is_empty());
    match provider {
        Provider::ChatGpt => get("OPENAI_API_KEY"),
        Provider::Claude => get("ANTHROPIC_API_KEY").or_else(|| get("CLAUDE_API_KEY")),
    }
}

fn post(net: &dyn Net, req: HttpRequest) -> Result<String, String> {
    match fetch(net, req, BODY_LIMIT) {
        Ok(b) => Ok(String::from_utf8_lossy(&b).into_owned()),
        Err(HttpFailure::Status { code, body }) => Err(format!(
            "LLM HTTP {}: {}; check the API key, model name, and account access, then try again",
            code,
            crate::net::http_detail(&body, false)
        )),
        Err(HttpFailure::Transport(r)) => Err(format!("LLM request failed: {}; check your network connection and try again", r)),
        Err(HttpFailure::TooLarge) => Err("LLM response exceeded 4 MiB; try again".to_string()),
    }
}

/// A started request, captured at start (`services.md` 3.3 step 4).
#[derive(Clone, Debug)]
pub struct LlmJob {
    pub provider: Provider,
    /// The prompt of 3.1.
    pub prompt: String,
    pub edit: bool,
    pub model: String,
    /// The score context (3.5).
    pub score: String,
    pub history: Vec<Message>,
}

/// What the worker found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LlmResult {
    /// A question's cleaned answer; `sent` = the prompt as typed.
    Answer { sent: String, answer: String },
    /// An edit's commands as returned (after splitting); `sent` = the edit prompt.
    Commands { sent: String, commands: Vec<String> },
    /// A failure `{e}` (shown as `✗ {e}`).
    Failed(String),
}

fn parse(text: &str, what: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(text).map_err(|e| format!("{}: {}", what, e))
}

/// Execute one `find_nam_captures` call (3.10 tool execution).
fn run_tool(name: &str, input: &serde_json::Value, search: &mut dyn FnMut(&str) -> Result<String, String>) -> Result<String, String> {
    if name != "find_nam_captures" {
        return Err(format!("unknown LLM tool `{}`; ask again using maqam-live tools only", name));
    }
    let q = input.get("query").and_then(|q| q.as_str()).map(str::trim).unwrap_or("");
    if q.is_empty() {
        return Err("find_nam_captures needs a non-empty query; ask for a specific amp, artist, or tone".to_string());
    }
    search(q)
}

/// Run a request on the worker (`services.md` 3.8-3.11). `search` is `find_nam_captures`.
pub fn run(net: &dyn Net, env: &dyn Env, job: &LlmJob, search: &mut dyn FnMut(&str) -> Result<String, String>) -> LlmResult {
    match run_inner(net, env, job, search) {
        Ok(r) => r,
        Err(e) => LlmResult::Failed(e),
    }
}

fn run_inner(net: &dyn Net, env: &dyn Env, job: &LlmJob, search: &mut dyn FnMut(&str) -> Result<String, String>) -> Result<LlmResult, String> {
    let p = job.provider;
    let key = api_key(env, p).ok_or_else(|| match p {
        Provider::ChatGpt => "environment variable OPENAI_API_KEY needs to be set to talk to chatgpt".to_string(),
        Provider::Claude => "environment variable ANTHROPIC_API_KEY or CLAUDE_API_KEY needs to be set to talk to claude".to_string(),
    })?;
    let sent = if job.edit { edit_prompt(&job.prompt) } else { job.prompt.clone() };
    let mut to_send = sent.clone();
    // services.md 3.10, nam.md 3.5: judged on the research query (the performer's own words of an edit), never on the whole prompt to send.
    if needs_research(&research_query(&to_send)) {
        let results = search(&research_query(&to_send))?;
        to_send = researched_prompt(&to_send, &results);
    }
    let system = system_prompt(&job.score);
    let mut msgs = messages(p, &system, &job.history, &to_send);
    let body = request_body(p, &job.model, &system, msgs.clone(), job.edit);
    let text = post(net, http_request(p, &key, body))?;
    if job.edit {
        let input = match p {
            Provider::ChatGpt => {
                let v = parse(&text, "chatgpt tool-call response parse failed")?;
                let calls = v.pointer("/choices/0/message/tool_calls").and_then(|c| c.as_array()).ok_or_else(|| {
                    "chatgpt did not call apply_maqam_commands; ask again, or set OPENAI_MODEL to a model that supports tool calling".to_string()
                })?;
                // services.md 3.9: a tool_calls array without any apply_maqam_commands call is "did not call apply_maqam_commands".
                let call = calls
                    .iter()
                    .find(|c| c.pointer("/function/name").and_then(|n| n.as_str()) == Some("apply_maqam_commands"))
                    .ok_or_else(|| {
                        "chatgpt did not call apply_maqam_commands; ask again, or set OPENAI_MODEL to a model that supports tool calling".to_string()
                    })?;
                let args = call.pointer("/function/arguments").and_then(|a| a.as_str()).ok_or_else(|| {
                    "chatgpt called the edit tool without command arguments; ask again with the edit request".to_string()
                })?;
                serde_json::from_str::<serde_json::Value>(args)
                    .map_err(|e| format!("chatgpt edit tool arguments were not valid JSON: {}; ask again", e))?
            }
            Provider::Claude => {
                let v = parse(&text, "claude tool-call response parse failed")?;
                let content = v.get("content").and_then(|c| c.as_array()).ok_or_else(|| {
                    "claude returned no content; ask again, or set ANTHROPIC_MODEL to a model that supports tool calling".to_string()
                })?;
                content
                    .iter()
                    .find(|b| {
                        b.get("type").and_then(|t| t.as_str()) == Some("tool_use")
                            && b.get("name").and_then(|n| n.as_str()) == Some("apply_maqam_commands")
                    })
                    .and_then(|b| b.get("input"))
                    .cloned()
                    .ok_or_else(|| {
                        "claude did not call apply_maqam_commands; ask again, or set ANTHROPIC_MODEL to a model that supports tool calling".to_string()
                    })?
            }
        };
        let commands = extract_commands(&input)?;
        return Ok(LlmResult::Commands { sent, commands });
    }
    let answer = match p {
        Provider::ChatGpt => {
            let v = parse(&text, "chatgpt response parse failed")?;
            match v.pointer("/choices/0/message/tool_calls").and_then(|c| c.as_array()).filter(|a| !a.is_empty()) {
                Some(calls) => {
                    let assistant = v
                        .pointer("/choices/0/message")
                        .ok_or_else(|| "chatgpt tool response had no assistant message; ask again".to_string())?;
                    msgs.push(J::value(assistant));
                    for call in calls {
                        let id = call.get("id").and_then(|i| i.as_str()).ok_or_else(|| "chatgpt tool call had no id; ask again".to_string())?;
                        let name = call
                            .pointer("/function/name")
                            .and_then(|n| n.as_str())
                            .ok_or_else(|| "chatgpt tool call had no function name; ask again".to_string())?;
                        let args = call
                            .pointer("/function/arguments")
                            .and_then(|a| a.as_str())
                            .ok_or_else(|| "chatgpt tool call had no arguments; ask again".to_string())?;
                        let input: serde_json::Value = serde_json::from_str(args)
                            .map_err(|e| format!("chatgpt tool arguments were not valid JSON: {}; ask again", e))?;
                        let result = run_tool(name, &input, search)?;
                        msgs.push(J::obj(vec![("role", J::s("tool")), ("tool_call_id", J::s(id)), ("content", J::s(&result))]));
                    }
                    let body2 =
                        J::obj(vec![("model", J::s(&job.model)), ("messages", J::Arr(msgs)), ("temperature", J::raw("0.2"))]).to_json();
                    let text2 = post(net, http_request(p, &key, body2))?;
                    let v2 = parse(&text2, "chatgpt response parse failed after NAM search")?;
                    let a = clean(v2.pointer("/choices/0/message/content").and_then(|c| c.as_str()).unwrap_or(""));
                    if a.is_empty() {
                        return Err("chatgpt returned no message after NAM search; try again, or paste a direct .nam URL and run `nam import URL as name`".to_string());
                    }
                    a
                }
                None => {
                    let a = clean(v.pointer("/choices/0/message/content").and_then(|c| c.as_str()).unwrap_or(""));
                    if a.is_empty() {
                        return Err("chatgpt returned no message content; try asking again, or set OPENAI_MODEL to a chat-capable model".to_string());
                    }
                    a
                }
            }
        }
        Provider::Claude => {
            let v = parse(&text, "claude response parse failed")?;
            let content = v.get("content").and_then(|c| c.as_array()).ok_or_else(|| {
                "claude returned no content; try asking again, or set ANTHROPIC_MODEL to a messages-capable model".to_string()
            })?;
            let uses: Vec<&serde_json::Value> = content
                .iter()
                .filter(|b| {
                    b.get("type").and_then(|t| t.as_str()) == Some("tool_use")
                        && b.get("name").and_then(|n| n.as_str()) == Some("find_nam_captures")
                })
                .collect();
            if uses.is_empty() {
                let a = clean(&texts(content));
                if a.is_empty() {
                    return Err("claude returned no text content; try asking again, or set ANTHROPIC_MODEL to a messages-capable model".to_string());
                }
                a
            } else {
                msgs.push(msg("assistant", J::value(&serde_json::Value::Array(content.clone()))));
                let mut results = Vec::new();
                for b in uses {
                    let id = b.get("id").and_then(|i| i.as_str()).ok_or_else(|| "claude NAM search tool call had no id; ask again".to_string())?;
                    let name = b.get("name").and_then(|n| n.as_str()).ok_or_else(|| "claude tool call had no name; ask again".to_string())?;
                    let input = b.get("input").ok_or_else(|| "claude tool call had no input; ask again".to_string())?;
                    let result = run_tool(name, input, search)?;
                    results.push(J::obj(vec![("type", J::s("tool_result")), ("tool_use_id", J::s(id)), ("content", J::s(&result))]));
                }
                msgs.push(msg("user", J::Arr(results)));
                let body2 = J::obj(vec![
                    ("model", J::s(&job.model)),
                    ("max_tokens", J::raw("500")),
                    ("system", J::s(&system)),
                    ("messages", J::Arr(msgs)),
                    ("tools", J::Arr(vec![find_tool(p)])),
                ])
                .to_json();
                let text2 = post(net, http_request(p, &key, body2))?;
                let v2 = parse(&text2, "claude response parse failed after NAM search")?;
                let a = clean(&v2.get("content").and_then(|c| c.as_array()).map(|c| texts(c)).unwrap_or_default());
                if a.is_empty() {
                    return Err("claude returned no text after NAM search; try again, or paste a direct .nam URL and run `nam import URL as name`".to_string());
                }
                a
            }
        }
    };
    Ok(LlmResult::Answer { sent, answer })
}

fn texts(content: &[serde_json::Value]) -> String {
    content.iter().filter_map(|b| b.get("text").and_then(|t| t.as_str())).collect::<Vec<_>>().join("\n")
}

fn is_sym_word(t: &str) -> bool {
    matches!(t.to_ascii_lowercase().as_str(), "sym" | "sympathetics" | "tanbura" | "tambura")
}

/// Split one returned string (`services.md` 3.11).
pub fn split_command_string(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for piece in s.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let toks: Vec<&str> = piece.split_whitespace().collect();
        if toks.len() >= 3 && is_sym_word(toks[0]) {
            let mut cur: Vec<&str> = vec![toks[0]];
            for t in &toks[1..] {
                if is_sym_word(t) {
                    out.push(cur.join(" "));
                    cur = vec![t];
                } else {
                    cur.push(t);
                }
            }
            out.push(cur.join(" "));
        } else {
            out.push(piece.to_string());
        }
    }
    out
}

/// Extract the commands of a tool input (`services.md` 3.11).
pub fn extract_commands(input: &serde_json::Value) -> Result<Vec<String>, String> {
    let arr = input
        .get("commands")
        .and_then(|c| c.as_array())
        .ok_or_else(|| "the edit tool needs a commands array; ask again with the edit request".to_string())?;
    let mut out = Vec::new();
    for el in arr {
        if let Some(s) = el.as_str() {
            out.extend(split_command_string(s));
        }
    }
    if out.is_empty() {
        return Err("the edit tool returned no commands; ask it to return maqam-live commands".to_string());
    }
    Ok(out)
}

fn trailing_r(tok: &str) -> bool {
    tok.len() > 1 && (tok.starts_with('r') || tok.starts_with('R')) && tok[1..].bytes().all(|b| b.is_ascii_digit())
}

/// The minimizer (`services.md` 3.13). `x` = the App's next row id; `parse` parses a command.
pub fn minimize(cmds: &[String], x: u64, parse: &dyn Fn(&str) -> Result<Command, String>) -> Vec<String> {
    let n = cmds.len();
    if n < 4 {
        return cmds.to_vec();
    }
    let mut parsed = Vec::with_capacity(n);
    for c in cmds {
        match parse(c) {
            Ok(p) => parsed.push(p),
            Err(_) => return cmds.to_vec(),
        }
    }
    let last_non_phrase = parsed.iter().rposition(|c| !matches!(c, Command::Phrase(_)));
    let (start, first_id) = match last_non_phrase {
        None => (0, x),
        Some(k) => {
            if n - (k + 1) < 4 {
                return cmds.to_vec();
            }
            let consumed = parsed[..=k].iter().filter(|c| c.consumes_id()).count() as u64;
            (k + 1, x + consumed)
        }
    };
    let run: Vec<(String, u32)> = (start..n)
        .map(|i| {
            let rep = match &parsed[i] {
                Command::Phrase(p) => p.repeat,
                _ => 1,
            };
            (cmds[i].trim().to_string(), rep)
        })
        .collect();
    let len = run.len();
    for b in 1..=len / 2 {
        if len % b != 0 || len / b < 2 {
            continue;
        }
        if (b..len).all(|i| run[i] == run[i % b]) {
            let mut out: Vec<String> = cmds[..start].to_vec();
            if b == 1 {
                let (src, rep) = &run[0];
                // only within the phrase repeat bound (`tuning.md` 4.2): otherwise the run stays
                // unminimized and no larger block is tried
                if *rep as u64 * len as u64 > maqam_core::phrase::MAX_REPEAT {
                    return cmds.to_vec();
                }
                let toks: Vec<&str> = src.split_whitespace().collect();
                let base = if toks.len() >= 2 && trailing_r(toks[toks.len() - 1]) {
                    let last = toks[toks.len() - 1];
                    src[..src.len() - last.len()].trim_end().to_string()
                } else {
                    src.clone()
                };
                out.push(format!("{} r{}", base, *rep as u64 * len as u64));
            } else {
                out.extend(run[..b].iter().map(|(s, _)| s.clone()));
                out.push(format!("j {} {}", first_id, len / b));
            }
            return out;
        }
    }
    cmds.to_vec()
}

/// How a finished LLM interaction ends in the event log (`eventlog.md` 4, Prompt branch).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LlmLog {
    /// `Answer`, `Explained`.
    Explained,
    /// `Commands{count}`, one `Apply` per audio command, `Applied`.
    Applied { count: usize },
    /// `Commands{count}`, `RolledBack`.
    RolledBack { count: usize },
    /// `LlmFailed`, `AskFailed`.
    Failed,
}

/// The result of checking and applying an edit (`services.md` 3.12).
pub struct EditOutcome {
    /// The message shown (also set on the App).
    pub message: String,
    /// The held audio commands, to send in order (empty unless applied).
    pub audio: Vec<AudioCmd>,
    pub applied: bool,
    /// Tempo updates for a running clock output (applied plain `bpm` commands).
    pub clock_bpm: Vec<f64>,
}

impl EditOutcome {
    fn refused(message: String) -> EditOutcome {
        EditOutcome { message, audio: Vec::new(), applied: false, clock_bpm: Vec::new() }
    }
}

/// Check and apply an edit's commands (`services.md` 3.12) on the App. The host starts any NAM
/// fetch a command needs at once (so the one-fetch rule holds within the edit); the requests in
/// the commands' outcomes are not started again here.
pub fn apply_edit(app: &mut AppCore, host: &mut dyn Host, returned: &[String]) -> EditOutcome {
    if returned.is_empty() {
        let m = "✗ the LLM did not return any commands; ask it to return maqam-live commands separated by semicolons or newlines".to_string();
        app.message = Some(m.clone());
        return EditOutcome::refused(m);
    }
    let x = app.timeline.next_id;
    let cmds = {
        let a: &AppCore = app;
        minimize(returned, x, &|c: &str| a.parse(c))
    };
    let mut parsed = Vec::with_capacity(cmds.len());
    for c in &cmds {
        match app.parse(c) {
            Err(e) => {
                let m = format!("✗ LLM returned `{}`, which is not valid: {}; ask it to return maqam-live commands only", c, e);
                app.message = Some(m.clone());
                return EditOutcome::refused(m);
            }
            Ok(cmd) => match cmd.llm_class() {
                LlmClass::Allowed => parsed.push(cmd),
                LlmClass::NamRefused => {
                    let m = format!("✗ LLM returned `{}`, but NAM is live input state, not a score edit; import a real .nam file with `nam import FILENAME.nam as name`, then run `nam name` yourself", c);
                    app.message = Some(m.clone());
                    return EditOutcome::refused(m);
                }
                LlmClass::Refused => {
                    let m = format!("✗ LLM returned `{}`, but LLM edits cannot run save/load/playback/system commands; ask it for score-edit commands only", c);
                    app.message = Some(m.clone());
                    return EditOutcome::refused(m);
                }
            },
        }
    }
    let snap = app.snapshot();
    let mut held: Vec<AudioCmd> = Vec::new();
    let mut clock = Vec::new();
    let k = cmds.len();
    for (c, cmd) in cmds.iter().zip(parsed) {
        let out = app.execute_parsed(c, cmd, host);
        // 3.12 step 5: the command's own outcome; a command that leaves the message unchanged has not failed
        let err = match &out.message {
            Msg::Set(s) if s.starts_with('✗') => Some(s.clone()),
            _ => None,
        };
        if let Some(e) = err {
            app.restore(snap);
            let m = format!("{}; restored the previous phrases, so ask for a simpler edit or try again", e);
            app.message = Some(m.clone());
            return EditOutcome::refused(m);
        }
        held.extend(out.audio);
        if let Some(b) = out.clock_bpm {
            clock.push(b);
        }
    }
    let m = format!("LLM applied {} edit command(s)", k);
    app.message = Some(m.clone());
    EditOutcome { message: m, audio: held, applied: true, clock_bpm: clock }
}

/// The assistant content of an edit's history entry (`services.md` 3.6).
pub fn edit_history_result(returned: &[String], shown: &str) -> String {
    let shown = if shown.is_empty() { "LLM edit produced no visible result" } else { shown };
    format!("Tool returned commands:\n{}\n\nApplication result:\n{}", returned.join("\n"), shown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use maqam_core::app::NullHost;
    use maqam_core::sequencer::PlaybackShared;

    fn app() -> AppCore {
        AppCore::new(std::path::PathBuf::from("/nonexistent-dir/.globals.ml"), PlaybackShared::new())
    }

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn check(a: &mut AppCore, cmds: &[&str]) -> (String, Vec<AudioCmd>, bool) {
        let o = apply_edit(a, &mut NullHost, &strs(cmds));
        (o.message, o.audio, o.applied)
    }

    #[test]
    fn services_t1_to_t11_allowed() {
        for c in [
            "d bayati 4444",
            "e minor 43 r16",
            "i 0 bpm 140",
            "sym decay 0.999 drive 2 kanun 0.5 bass 0.5",
            "vcf mic cut 1200",
            "cut 800",
            "pingpong on",
            "cab vintage",
            "fx off",
            "create Foo 1/1 9/8 6/5 4/3",
            "nam tone3000 12345 as foo",
            "nam pin https://example.com/a.nam as foo",
        ] {
            let a = app();
            assert_eq!(a.parse(c).unwrap().llm_class(), LlmClass::Allowed, "{}", c);
        }
        let mut a = app();
        check(&mut a, &["d bayati 4444"]);
        for c in ["j 0 else 3 2", "edit 0 d hijaz 332", "x 0 1", "delete Foo"] {
            assert_eq!(a.parse(c).map(|p| p.llm_class()), Ok(LlmClass::Allowed), "{}", c);
        }
    }

    #[test]
    fn services_t12_to_t14_refusals() {
        let mut a = app();
        assert_eq!(
            check(&mut a, &["nam foo"]).0,
            "✗ LLM returned `nam foo`, but NAM is live input state, not a score edit; import a real .nam file with `nam import FILENAME.nam as name`, then run `nam name` yourself"
        );
        for c in [
            "save", "save x.mq", "load x.mq", "m", "m2", "q", "z 0", "pause", "start", "help", "ls", "audition d rast", "clear", "vol 0.5",
            "vol mic 0.5", "dry 20", "tuneto a4", "chatgpt: hi",
        ] {
            assert_eq!(
                check(&mut a, &[c]).0,
                format!("✗ LLM returned `{}`, but LLM edits cannot run save/load/playback/system commands; ask it for score-edit commands only", c),
                "{}",
                c
            );
        }
        assert_eq!(
            check(&mut a, &["set tempo 180"]).0,
            "✗ LLM returned `set tempo 180`, which is not valid: unknown pitch 'set'; ask it to return maqam-live commands only"
        );
        assert_eq!(
            check(&mut a, &["clockin foo"]).0,
            "✗ LLM returned `clockin foo`, which is not valid: unknown pitch 'clockin'; ask it to return maqam-live commands only"
        );
        assert!(a.timeline.is_empty());
    }

    #[test]
    fn services_t15_check_all_before_apply() {
        let mut a = app();
        a.execute_line("d bayati 4444", &mut NullHost);
        let before = a.timeline.clone();
        let (m, audio, ok) = check(&mut a, &["e rast 4", "save"]);
        assert_eq!(m, "✗ LLM returned `save`, but LLM edits cannot run save/load/playback/system commands; ask it for score-edit commands only");
        assert!(!ok && audio.is_empty());
        assert_eq!(a.timeline, before);
        assert_eq!(a.timeline.next_id, 1);
    }

    #[test]
    fn services_t16_rollback() {
        let mut a = app();
        a.execute_line("d bayati 4444", &mut NullHost);
        let before = a.timeline.clone();
        let mut b = app();
        b.execute_line("d bayati 4444; e minor 332", &mut NullHost);
        let e = b.execute_part("edit 999 d major 332", &mut NullHost).message.text().unwrap().to_string();
        assert!(e.starts_with("✗ "));
        let (m, audio, ok) = check(&mut a, &["e minor 332", "edit 999 d major 332"]);
        assert_eq!(m, format!("{}; restored the previous phrases, so ask for a simpler edit or try again", e));
        assert!(!ok && audio.is_empty());
        assert_eq!(a.timeline, before);
        assert_eq!(a.timeline.next_id, 1);
        assert_eq!(a.message.as_deref(), Some(m.as_str()));
    }

    #[test]
    fn services_t17_success() {
        let mut a = app();
        let (m, audio, ok) = check(&mut a, &["bpm 140", "d rast 4"]);
        assert_eq!(m, "LLM applied 2 edit command(s)");
        assert!(ok);
        let rows: Vec<String> = a.timeline.rows.iter().map(|r| format!("{}: {}", r.id, r.source)).collect();
        assert_eq!(rows, ["0: bpm 140", "1: d rast 4"]);
        assert_eq!(audio.iter().map(|c| c.name()).collect::<Vec<_>>(), ["AddPhrase", "SetBpm", "AddPhrase"]);
    }

    #[test]
    fn services_t18_splitting() {
        assert_eq!(split_command_string("sym on sym decay 0.999 drive 2"), strs(&["sym on", "sym decay 0.999 drive 2"]));
        assert_eq!(split_command_string("bpm 120; d rast 4 ;; e rast 4"), strs(&["bpm 120", "d rast 4", "e rast 4"]));
        assert_eq!(split_command_string("sym decay 0.9 tanbura on"), strs(&["sym decay 0.9", "tanbura on"]));
        assert_eq!(split_command_string("vcf mic cut 1 vcf bass cut 2"), strs(&["vcf mic cut 1 vcf bass cut 2"]));
        let v: serde_json::Value = serde_json::from_str(r#"{"commands":["a; b", 3, "c"]}"#).unwrap();
        assert_eq!(extract_commands(&v).unwrap(), strs(&["a", "b", "c"]));
        assert_eq!(
            extract_commands(&serde_json::json!({"commands": "x"})).unwrap_err(),
            "the edit tool needs a commands array; ask again with the edit request"
        );
        assert_eq!(
            extract_commands(&serde_json::json!({"commands": [" ; "]})).unwrap_err(),
            "the edit tool returned no commands; ask it to return maqam-live commands"
        );
    }

    fn min(cmds: &[&str], x: u64) -> Vec<String> {
        let a = app();
        minimize(&strs(cmds), x, &|c: &str| a.parse(c))
    }

    #[test]
    fn services_t19_minimizer() {
        assert_eq!(min(&["e minor 43"; 4], 7), strs(&["e minor 43 r4"]));
        assert_eq!(
            min(&["e minor 332", "d major 332332", "e minor 332", "d major 332332", "e minor 332", "d major 332332"], 7),
            strs(&["e minor 332", "d major 332332", "j 7 3"])
        );
        assert_eq!(
            min(&["bpm 140", "e minor 332", "d major 332332", "e minor 332", "d major 332332"], 7),
            strs(&["bpm 140", "e minor 332", "d major 332332", "j 8 2"])
        );
        let same = ["e minor 332", "bpm 140", "e minor 332", "bpm 140"];
        assert_eq!(min(&same, 7), strs(&same));
    }

    #[test]
    fn services_t20_minimizer() {
        assert_eq!(min(&["e minor 43 r2"; 4], 5), strs(&["e minor 43 r8"]));
        assert_eq!(min(&["d rast 4"; 3], 5), strs(&["d rast 4"; 3]));
        assert_eq!(min(&["i 0 bpm 90", "d rast 4", "d rast 4", "d rast 4", "d rast 4"], 5), strs(&["i 0 bpm 90", "d rast 4 r16"]));
        assert_eq!(
            min(&["up 0", "a rast 4", "b rast 4", "a rast 4", "b rast 4"], 5),
            strs(&["up 0", "a rast 4", "b rast 4", "j 5 2"])
        );
        assert_eq!(
            min(&["nam pin https://x.test/a.nam as a", "a rast 4", "b rast 4", "a rast 4", "b rast 4"], 5),
            strs(&["nam pin https://x.test/a.nam as a", "a rast 4", "b rast 4", "j 6 2"])
        );
        assert_eq!(min(&["sym on", "d rast 4", "e rast 4", "d rast 4", "e rast 4"], 5), strs(&["sym on", "d rast 4", "e rast 4", "j 6 2"]));
        // 16 × 4 = 64 exceeds r20: unchanged, no larger block tried
        assert_eq!(min(&["e minor 43 r16"; 4], 5), strs(&["e minor 43 r16"; 4]));
        assert_eq!(min(&["e minor 43 r5"; 4], 5), strs(&["e minor 43 r20"]));
        assert_eq!(min(&["e minor 43 r7"; 4], 5), strs(&["e minor 43 r7"; 4]));
        // applying the unmerged lines adds four rows
        let mut a = app();
        let (m, _, ok) = check(&mut a, &["e minor 43 r16"; 4]);
        assert!(ok, "{}", m);
        assert_eq!(a.timeline.rows.len(), 4);
        assert_eq!(a.timeline.next_id, 4);
    }

    #[test]
    fn services_t21_edit_and_research_detection() {
        use maqam_core::app::is_edit_request;
        let cases: [(&str, bool, bool); 13] = [
            ("let's add a d rast", true, false),
            ("Please make it faster", true, false),
            ("how do i add sym?", true, false),
            ("how do i add sym? explain", false, false),
            ("what is sym", false, false),
            ("find a mesa tone and use it here", true, false),
            ("find a mesa tone", false, false),
            ("turn on sym", true, false),
            ("turn off sym", false, false),
            ("  add x", true, false),
            ("can i have nam", false, false),
            ("find a metallica amp model", false, true),
            ("use a 5150 nam capture", true, true),
        ];
        for (p, edit, research) in cases {
            assert_eq!(is_edit_request(p), edit, "edit {}", p);
            let sent = if edit { edit_prompt(p) } else { p.to_string() };
            // Research is judged on the research query of the prompt as sent (the performer's words of an edit).
            assert_eq!(needs_research(&research_query(&sent)), research, "research {}", p);
        }
    }

    #[test]
    fn services_t24_t25_score_context() {
        let mut a = app();
        assert_eq!(a.score_view(), "score is empty; time steps are sounding phrase repeat passes, not timeline rows");
        for l in ["bpm 140", "d bayati 43 r16", "e rast 332", "j 1 2", "vcf mic cut 1200 res 0.6", "c hijaz 4444 r2", "s 2", "stop"] {
            let o = a.execute_line(l, &mut NullHost);
            assert!(!o[0].message.is_error(), "{}: {:?}", l, o[0].message);
        }
        assert_eq!(
            a.score_view(),
            "0: bpm 140  [control row; consumes no sounding time step]
1: d bayati 43 r16  [time steps 0..15; 16 repeat pass(es); rhythm groups 43; 7 subdivisions per pass]
2: e rast 332  [time steps 16..16; 1 repeat pass(es); rhythm groups 332; 8 subdivisions per pass]
3: j 1 2  [jump row; restarts at id 1 for 2 passes; consumes no sounding time step]
4: vcf mic cut 1200 res 0.6  [control row; consumes no sounding time step]
5: c hijaz 4444 r2  [time steps 17..18; 2 repeat pass(es); rhythm groups 4444; 16 subdivisions per pass]
6: s 2  [control row; consumes no sounding time step]
7: stop  [control row; consumes no sounding time step]"
        );
    }

    #[test]
    fn system_prompt_shape() {
        let s = system_prompt("CTX");
        assert!(s.starts_with("You help with maqam-live, a terminal live-coding sequencer.\n\nmaqam-live command language reference\n"));
        assert!(s.contains("if the model sounds wrong\n\nCurrent score context:\nCTX\n\nLLM behavior:\n- The request includes"));
        assert!(s.ends_with("clear, vol, tuneto, or nam commands."));
        assert_eq!(BEHAVIOR.lines().count(), 6);
    }

    #[test]
    fn history_bound() {
        let mut h = History::default();
        for i in 1..=20 {
            h.push(format!("q{}", i), format!("a{}", i));
        }
        assert_eq!(h.messages().len(), 32);
        assert_eq!(h.messages()[0].content, "q5");
        assert_eq!(h.messages()[31].content, "a20");
    }
}
