# LLM requests and answers (services.md 3.3, 3.8-3.10): credentials and models, the exact HTTP
# requests to OpenAI and Anthropic, the answers, the one round of find_nam_captures tool calls,
# and the job a worker runs. Checking and applying an edit's commands is the App's (llm_edit).
#
# Secrets: the API key appears only in the request header built here; no message, history entry
# or log text returned by this module contains it.

from std.os import getenv
from worker import Job
from num import nbytes, trim
from http import Seam, post_body, body_error_detail, BODY_LIMIT
from http_text import clean
from json_out import json_str, json_parse_bytes, json_parse_text, jptr, jstr
from nam_json import JsonDoc
from llm_prompt import (
    PROVIDER_CHATGPT, PROVIDER_CLAUDE, provider_name, research_query, needs_research, with_research,
)
from llm_edit import ChatMessage, extract_commands
from http_nam_search import find_nam_captures
from tone3000 import TokenEnv

comptime OPENAI_URL = "https://api.openai.com/v1/chat/completions"
comptime ANTHROPIC_URL = "https://api.anthropic.com/v1/messages"
comptime LLM_TIMEOUT_S = 30


# ---------------------------------------------------------------- 3.3 credentials and models

struct LlmEnv(Copyable, Movable):
    """The environment the App reads once at startup; an empty variable counts as unset."""
    var openai_key: String
    var anthropic_key: String
    var openai_model: String
    var anthropic_model: String

    def __init__(out self):
        self.openai_key = String()
        self.anthropic_key = String()
        self.openai_model = String()
        self.anthropic_model = String()

    @staticmethod
    def from_env() -> LlmEnv:
        var e = LlmEnv()
        e.openai_key = getenv("OPENAI_API_KEY")
        e.anthropic_key = getenv("ANTHROPIC_API_KEY")
        if nbytes(e.anthropic_key) == 0:
            e.anthropic_key = getenv("CLAUDE_API_KEY")
        e.openai_model = getenv("OPENAI_MODEL")
        e.anthropic_model = getenv("ANTHROPIC_MODEL")
        return e^

    def key(self, provider: Int) -> String:
        return self.openai_key if provider == PROVIDER_CHATGPT else self.anthropic_key

    def model(self, provider: Int) -> String:
        if provider == PROVIDER_CHATGPT:
            return self.openai_model if nbytes(self.openai_model) > 0 else String("gpt-4o-mini")
        return self.anthropic_model if nbytes(self.anthropic_model) > 0 else String("claude-haiku-5-5")


def llm_start_refusal(provider: Int, is_edit: Bool, in_flight: Bool, env: LlmEnv) -> String:
    """3.3 steps 1 and 2: the rejection message, or empty when the request may start."""
    if in_flight:
        return String("✗ already asking LLM; wait for the current answer, then try again") if is_edit else String("✗ already asking LLM")
    if nbytes(env.key(provider)) == 0:
        var who = String("OPENAI_API_KEY") if provider == PROVIDER_CHATGPT else String("ANTHROPIC_API_KEY or CLAUDE_API_KEY")
        var what = ("ask " + provider_name(provider) + " to edit") if is_edit else ("talk to " + provider_name(provider))
        return "✗ environment variable " + who + " needs to be set to " + what
    return String()


def asking_message(provider: Int, is_edit: Bool) -> String:
    return "asking " + provider_name(provider) + (" for edits..." if is_edit else "...")


# ---------------------------------------------------------------- 3.8 tools and bodies

def apply_schema() -> String:
    return String("{\"type\":\"object\",\"additionalProperties\":false,\"properties\":{\"commands\":{\"type\":\"array\",\"description\":\"maqam-live commands to apply. Commands may also contain semicolon-separated maqam-live commands. If returning multiple commands, separate them with array items, semicolons, or newlines; never concatenate commands like `sym on sym decay 0.999 drive 2`.\",\"items\":{\"type\":\"string\"},\"minItems\":1}},\"required\":[\"commands\"]}")


def apply_desc() -> String:
    return String("Apply only valid maqam-live score-edit commands from the command language in the system prompt. Use bpm 180, never set tempo 180. Do not include save, load, record, playback, clock, help, audition, or clear commands.")


def find_schema() -> String:
    return String("{\"type\":\"object\",\"additionalProperties\":false,\"properties\":{\"query\":{\"type\":\"string\",\"description\":\"Amp, artist, tone, or capture search terms, for example `Metallica Mesa Mark IIC+ NAM`.\"}},\"required\":[\"query\"]}")


def find_desc() -> String:
    return String("Search the web for real Neural Amp Modeler (.nam) capture pages or direct .nam download links. Use this when the user asks for an amp model, NAM capture, or a style such as Metallica. Return only real links from the tool result; never invent local paths or URLs.")


def openai_tool(name: String, desc: String, schema: String) -> String:
    return "{\"type\":\"function\",\"function\":{\"name\":" + json_str(name) + ",\"description\":" + json_str(desc) + ",\"parameters\":" + schema + "}}"


def anthropic_tool(name: String, desc: String, schema: String) -> String:
    return "{\"name\":" + json_str(name) + ",\"description\":" + json_str(desc) + ",\"input_schema\":" + schema + "}"


def message_json(role: String, content: String) -> String:
    return "{\"role\":" + json_str(role) + ",\"content\":" + json_str(content) + "}"


def openai_messages(system: String, history: List[ChatMessage], prompt: String) -> List[String]:
    var m = List[String]()
    m.append(message_json("system", system))
    for h in history:
        m.append(message_json(h.role, h.content))
    m.append(message_json("user", prompt))
    return m^


def anthropic_messages(history: List[ChatMessage], prompt: String) -> List[String]:
    var m = List[String]()
    for h in history:
        m.append(message_json(h.role, h.content))
    m.append(message_json("user", prompt))
    return m^


def _arr(xs: List[String]) -> String:
    var s = String("[")
    for i in range(len(xs)):
        if i > 0:
            s += ","
        s += xs[i]
    return s + "]"


def openai_body(model: String, messages: List[String], is_edit: Bool, with_tools: Bool) -> String:
    var s = "{\"model\":" + json_str(model) + ",\"messages\":" + _arr(messages) + ",\"temperature\":0.2"
    if with_tools:
        if is_edit:
            s += ",\"tools\":[" + openai_tool("apply_maqam_commands", apply_desc(), apply_schema()) + "],\"tool_choice\":{\"type\":\"function\",\"function\":{\"name\":\"apply_maqam_commands\"}}"
        else:
            s += ",\"tools\":[" + openai_tool("find_nam_captures", find_desc(), find_schema()) + "],\"tool_choice\":\"auto\""
    return s + "}"


def anthropic_body(model: String, system: String, messages: List[String], is_edit: Bool) -> String:
    var s = "{\"model\":" + json_str(model) + ",\"max_tokens\":500,\"system\":" + json_str(system) + ",\"messages\":" + _arr(messages)
    if is_edit:
        s += ",\"tools\":[" + anthropic_tool("apply_maqam_commands", apply_desc(), apply_schema()) + "],\"tool_choice\":{\"type\":\"tool\",\"name\":\"apply_maqam_commands\"}"
    else:
        s += ",\"tools\":[" + anthropic_tool("find_nam_captures", find_desc(), find_schema()) + "]"
    return s + "}"


def request_headers(provider: Int, key: String) -> List[String]:
    """The headers besides User-Agent (which http.post_body adds)."""
    var h = List[String]()
    if provider == PROVIDER_CHATGPT:
        h.append("Authorization: Bearer " + key)
    else:
        h.append("x-api-key: " + key)
        h.append("anthropic-version: 2023-06-01")
    h.append("Content-Type: application/json")
    return h^


def request_url(provider: Int) -> String:
    return String(OPENAI_URL) if provider == PROVIDER_CHATGPT else String(ANTHROPIC_URL)


# ---------------------------------------------------------------- 3.9 errors

def llm_http_error(status: Int, body: List[UInt8]) -> String:
    return "LLM HTTP " + String(status) + ": " + clean(body_error_detail(body)) + "; check the API key, model name, and account access, then try again"


def llm_transport_error(reason: String) -> String:
    return "LLM request failed: " + reason + "; check your network connection and try again"


def llm_crash_message() -> String:
    return "✗ " + llm_transport_error("the request stopped unexpectedly")


# ---------------------------------------------------------------- 3.10 tool execution

def run_tool(seam: Seam, te: TokenEnv, name: String, doc: JsonDoc, input_node: Int, mut err: String) -> String:
    if name != "find_nam_captures":
        err = "unknown LLM tool `" + name + "`; ask again using maqam-live tools only"
        return String()
    var ok = False
    var q = trim(jstr(doc, input_node, "/query", ok))
    if not ok or nbytes(q) == 0:
        err = String("find_nam_captures needs a non-empty query; ask for a specific amp, artist, or tone")
        return String()
    var sok = False
    var r = find_nam_captures(seam, te, q, sok)
    if not sok:
        err = r
        return String()
    return r


# ---------------------------------------------------------------- the job

struct LlmJob(Job):
    # inputs (captured by the App when the request starts, 3.3 step 4)
    var seam: Seam
    var te: TokenEnv
    var provider: Int
    var key: String
    var model: String
    var system: String
    var history: List[ChatMessage]
    var prompt: String          # the sent prompt before research (question: as typed; edit: 3.7)
    var is_edit: Bool
    # outputs
    var ok: Bool
    var err: String             # shown as ✗ {err}
    var answer: String          # question
    var commands: List[String]  # edit, after 3.11
    var bodies: List[String]    # the request bodies sent (for tests; contain no key)

    def __init__(out self, seam: Seam, te: TokenEnv, provider: Int, env: LlmEnv, system: String, history: List[ChatMessage], prompt: String, is_edit: Bool):
        self.seam = seam.copy()
        self.te = te.copy()
        self.provider = provider
        self.key = env.key(provider)
        self.model = env.model(provider)
        self.system = system
        self.history = history.copy()
        self.prompt = prompt
        self.is_edit = is_edit
        self.ok = False
        self.err = String()
        self.answer = String()
        self.commands = List[String]()
        self.bodies = List[String]()

    def _post(mut self, body: String, mut doc: JsonDoc, parse_prefix: String) -> Bool:
        self.bodies.append(body)
        var resp = post_body(self.seam, request_url(self.provider), request_headers(self.provider, self.key), body, LLM_TIMEOUT_S)
        if nbytes(resp.transport_err) > 0:
            self.err = llm_transport_error(resp.transport_err)
            return False
        if resp.over:
            self.err = String("LLM response exceeded 4 MiB; try again")
            return False
        if not resp.ok():
            self.err = llm_http_error(resp.status, resp.body)
            return False
        try:
            doc = json_parse_bytes(resp.body)
        except e:
            self.err = parse_prefix + String(e)
            return False
        return True

    def run(mut self):
        var send = self.prompt
        var q = research_query(self.prompt)
        if needs_research(q):
            var ok = False
            var res = find_nam_captures(self.seam, self.te, q, ok)
            if not ok:
                self.err = res
                return
            send = with_research(self.prompt, res)
        if self.provider == PROVIDER_CHATGPT:
            if self.is_edit:
                self._chatgpt_edit(send)
            else:
                self._chatgpt_question(send)
        else:
            if self.is_edit:
                self._claude_edit(send)
            else:
                self._claude_question(send)

    def _chatgpt_question(mut self, send: String):
        var msgs = openai_messages(self.system, self.history, send)
        var doc = JsonDoc()
        if not self._post(openai_body(self.model, msgs, False, True), doc, "chatgpt response parse failed: "):
            return
        var calls = jptr(doc, 0, "/choices/0/message/tool_calls")
        if calls >= 0 and doc.is_arr(calls) and doc.arr_len(calls) > 0:
            var am = jptr(doc, 0, "/choices/0/message")
            if am < 0:
                self.err = String("chatgpt tool response had no assistant message; ask again")
                return
            msgs.append(doc.dump(am))
            for c in doc.items(calls):
                var ok = False
                var id = jstr(doc, c, "/id", ok)
                if not ok:
                    self.err = String("chatgpt tool call had no id; ask again")
                    return
                var name = jstr(doc, c, "/function/name", ok)
                if not ok:
                    self.err = String("chatgpt tool call had no function name; ask again")
                    return
                var args = jstr(doc, c, "/function/arguments", ok)
                if not ok:
                    self.err = String("chatgpt tool call had no arguments; ask again")
                    return
                var adoc: JsonDoc
                try:
                    adoc = json_parse_text(args)
                except e:
                    self.err = "chatgpt tool arguments were not valid JSON: " + String(e) + "; ask again"
                    return
                var terr = String()
                var result = run_tool(self.seam, self.te, name, adoc, 0, terr)
                if nbytes(terr) > 0:
                    self.err = terr
                    return
                msgs.append("{\"role\":\"tool\",\"tool_call_id\":" + json_str(id) + ",\"content\":" + json_str(result) + "}")
            var doc2 = JsonDoc()
            if not self._post(openai_body(self.model, msgs, False, False), doc2, "chatgpt response parse failed after NAM search: "):
                return
            var ok2 = False
            var a2 = clean(jstr(doc2, 0, "/choices/0/message/content", ok2))
            if not ok2 or nbytes(a2) == 0:
                self.err = String("chatgpt returned no message after NAM search; try again, or paste a direct .nam URL and run `nam import URL as name`")
                return
            self.answer = a2
            self.ok = True
            return
        var ok3 = False
        var a = clean(jstr(doc, 0, "/choices/0/message/content", ok3))
        if not ok3 or nbytes(a) == 0:
            self.err = String("chatgpt returned no message content; try asking again, or set OPENAI_MODEL to a chat-capable model")
            return
        self.answer = a
        self.ok = True

    def _claude_text(self, doc: JsonDoc, content: Int) -> String:
        var parts = String()
        var first = True
        for b in doc.items(content):
            if doc.is_obj(b):
                var t = doc.get(b, "text")
                if t >= 0 and doc.is_str(t):
                    if not first:
                        parts += "\n"
                    parts += doc.str(t)
                    first = False
        return clean(parts)

    def _claude_question(mut self, send: String):
        var msgs = anthropic_messages(self.history, send)
        var doc = JsonDoc()
        if not self._post(anthropic_body(self.model, self.system, msgs, False), doc, "claude response parse failed: "):
            return
        var content = jptr(doc, 0, "/content")
        if content < 0 or not doc.is_arr(content):
            self.err = String("claude returned no content; try asking again, or set ANTHROPIC_MODEL to a messages-capable model")
            return
        var uses = List[Int]()
        for b in doc.items(content):
            var ok = False
            var ty = jstr(doc, b, "/type", ok)
            var nm = jstr(doc, b, "/name", ok)
            if ty == "tool_use" and nm == "find_nam_captures":
                uses.append(b)
        if len(uses) > 0:
            msgs.append("{\"role\":\"assistant\",\"content\":" + doc.dump(content) + "}")
            var results = List[String]()
            for b in uses:
                var ok = False
                var id = jstr(doc, b, "/id", ok)
                if not ok:
                    self.err = String("claude NAM search tool call had no id; ask again")
                    return
                var name = jstr(doc, b, "/name", ok)
                if not ok:
                    self.err = String("claude tool call had no name; ask again")
                    return
                var inp = jptr(doc, b, "/input")
                if inp < 0:
                    self.err = String("claude tool call had no input; ask again")
                    return
                var terr = String()
                var result = run_tool(self.seam, self.te, name, doc, inp, terr)
                if nbytes(terr) > 0:
                    self.err = terr
                    return
                results.append("{\"type\":\"tool_result\",\"tool_use_id\":" + json_str(id) + ",\"content\":" + json_str(result) + "}")
            msgs.append("{\"role\":\"user\",\"content\":" + _arr(results) + "}")
            var doc2 = JsonDoc()
            if not self._post(anthropic_body(self.model, self.system, msgs, False), doc2, "claude response parse failed after NAM search: "):
                return
            var c2 = jptr(doc2, 0, "/content")
            var a2 = String()
            if c2 >= 0 and doc2.is_arr(c2):
                a2 = self._claude_text(doc2, c2)
            if nbytes(a2) == 0:
                self.err = String("claude returned no text after NAM search; try again, or paste a direct .nam URL and run `nam import URL as name`")
                return
            self.answer = a2
            self.ok = True
            return
        var a = self._claude_text(doc, content)
        if nbytes(a) == 0:
            self.err = String("claude returned no text content; try asking again, or set ANTHROPIC_MODEL to a messages-capable model")
            return
        self.answer = a
        self.ok = True

    def _chatgpt_edit(mut self, send: String):
        var msgs = openai_messages(self.system, self.history, send)
        var doc = JsonDoc()
        if not self._post(openai_body(self.model, msgs, True, True), doc, "chatgpt tool-call response parse failed: "):
            return
        var calls = jptr(doc, 0, "/choices/0/message/tool_calls")
        var notool = String("chatgpt did not call apply_maqam_commands; ask again, or set OPENAI_MODEL to a model that supports tool calling")
        if calls < 0 or not doc.is_arr(calls):
            self.err = notool
            return
        var found = -1
        for c in doc.items(calls):
            var ok = False
            if jstr(doc, c, "/function/name", ok) == "apply_maqam_commands" and ok:
                found = c
                break
        if found < 0:
            self.err = notool
            return
        var ok = False
        var args = jstr(doc, found, "/function/arguments", ok)
        if not ok:
            self.err = String("chatgpt called the edit tool without command arguments; ask again with the edit request")
            return
        var adoc: JsonDoc
        try:
            adoc = json_parse_text(args)
        except e:
            self.err = "chatgpt edit tool arguments were not valid JSON: " + String(e) + "; ask again"
            return
        var err = String()
        self.commands = extract_commands(adoc, 0, err)
        if nbytes(err) > 0:
            self.err = err
            return
        self.ok = True

    def _claude_edit(mut self, send: String):
        var msgs = anthropic_messages(self.history, send)
        var doc = JsonDoc()
        if not self._post(anthropic_body(self.model, self.system, msgs, True), doc, "claude tool-call response parse failed: "):
            return
        var content = jptr(doc, 0, "/content")
        if content < 0 or not doc.is_arr(content):
            self.err = String("claude returned no content; ask again, or set ANTHROPIC_MODEL to a model that supports tool calling")
            return
        var inp = -1
        var seen = False
        for b in doc.items(content):
            var ok = False
            var ty = jstr(doc, b, "/type", ok)
            var nm = jstr(doc, b, "/name", ok)
            if ty == "tool_use" and nm == "apply_maqam_commands":
                seen = True
                inp = jptr(doc, b, "/input")
                break
        if not seen or inp < 0:
            self.err = String("claude did not call apply_maqam_commands; ask again, or set ANTHROPIC_MODEL to a model that supports tool calling")
            return
        var err = String()
        self.commands = extract_commands(doc, inp, err)
        if nbytes(err) > 0:
            self.err = err
            return
        self.ok = True
