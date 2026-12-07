# LLM prompts (services.md 3.1-3.7, 3.10 research test): recognizing a prompt, edit request or
# question, the system prompt, the score context, the edit prompt and automatic NAM research.
#
# Secrets: none of these texts ever contains an API key or a TONE3000 token (property "Secrets
# stay out of files, scores and prompts"); keys live only in LlmEnv and the request header.

from num import nbytes, trim, lower, substr, tokens, find_byte
from timeline import Row, K_PHRASE, K_JUMP
from llm_reference import language_reference

comptime PROVIDER_CHATGPT = 0
comptime PROVIDER_CLAUDE = 1


def provider_name(p: Int) -> String:
    return String("chatgpt") if p == PROVIDER_CHATGPT else String("claude")


def provider_log_name(p: Int) -> String:
    """The event log's `provider` field (services.md 3.3)."""
    return String("openai") if p == PROVIDER_CHATGPT else String("anthropic")


struct LlmPrompt(Copyable, Movable):
    var is_prompt: Bool
    var provider: Int
    var prompt: String

    def __init__(out self):
        self.is_prompt = False
        self.provider = PROVIDER_CHATGPT
        self.prompt = String()


def recognize_prompt(part: String) -> LlmPrompt:
    """3.1 for one trimmed part: `chatgpt|gpt|openai|claude|anthropic:` then the prompt."""
    var r = LlmPrompt()
    var c = find_byte(part, 58)
    if c < 0:
        return r^
    var head = lower(trim(substr(part, 0, c)))
    if head == "chatgpt" or head == "gpt" or head == "openai":
        r.provider = PROVIDER_CHATGPT
    elif head == "claude" or head == "anthropic":
        r.provider = PROVIDER_CLAUDE
    else:
        return r^
    r.is_prompt = True
    r.prompt = trim(substr(part, c + 1, nbytes(part)))
    return r^


def empty_prompt_message() -> String:
    return String("✗ type a question after the colon, like chatgpt: how do i set a vcf filter?")


def _lstrip(s: String) -> String:
    var b = s.as_bytes()
    var i = 0
    while i < len(b) and (b[i] == 32 or (b[i] >= 9 and b[i] <= 13)):
        i += 1
    return substr(s, i, nbytes(s))


def _starts_any(p: String, xs: List[String]) -> Bool:
    for x in xs:
        if p.startswith(x):
            return True
    return False


def _contains_any(p: String, xs: List[String]) -> Bool:
    for x in xs:
        if p.find(x) >= 0:
            return True
    return False


def is_edit_request(prompt: String) -> Bool:
    """3.2."""
    var p = lower(_lstrip(prompt))
    var finds: List[String] = ["find ", "search ", "look up ", "lookup ", "browse "]
    var heres: List[String] = ["set it here", "use it here", "load it here", "apply it here", "set that here", "use that here", "load that here", "apply that here"]
    if _starts_any(p, finds) and _contains_any(p, heres):
        return True
    var verbs: List[String] = [
        "let's ", "lets ", "i need ", "we need ", "i want ", "we want ", "please ", "can you ", "make ", "add ",
        "do ", "put ", "use ", "enable ", "turn on ", "set ", "create ", "change ", "replace ", "insert ", "delete ",
    ]
    if _starts_any(p, verbs):
        return True
    if p.startswith("what ") or p.startswith("why ") or p.find("valid value") >= 0 or p.find("explain") >= 0:
        return False
    var howtos: List[String] = [
        "how do i get ", "how do i add ", "how do i use ", "how do i enable ", "how do i turn on ",
        "how can i get ", "how can i add ", "how can i use ", "how can i enable ", "how can i turn on ",
    ]
    return _starts_any(p, howtos)


# ---------------------------------------------------------------- 3.5 score context

def display_src(r: Row) -> String:
    """commands.md 9.5 DISPLAYSRC."""
    if r.kind != K_PHRASE or r.repeat <= 1:
        return r.src
    var s = r.src
    var b = s.as_bytes()
    var e = len(b)
    while e > 0 and (b[e - 1] == 32 or (b[e - 1] >= 9 and b[e - 1] <= 13)):
        e -= 1
    var st = substr(s, 0, e)
    var t = tokens(st)
    if len(t) == 0:
        return s + " r" + String(r.repeat)
    var last = lower(t[len(t) - 1])
    if last == "r":
        var cut = nbytes(st) - 1
        var sb = st.as_bytes()
        while cut > 0 and (sb[cut - 1] == 32 or (sb[cut - 1] >= 9 and sb[cut - 1] <= 13)):
            cut -= 1
        return substr(st, 0, cut) + " r" + String(r.repeat)
    if nbytes(last) >= 2 and last.startswith("r"):
        var all_d = True
        for c in substr(last, 1, nbytes(last)).as_bytes():
            if c < 48 or c > 57:
                all_d = False
        if all_d:
            return s
    return s + " r" + String(r.repeat)


def score_context(rows: List[Row]) -> String:
    if len(rows) == 0:
        return String("score is empty; time steps are sounding phrase repeat passes, not timeline rows")
    var out = String()
    var step = 0
    for i in range(len(rows)):
        ref r = rows[i]
        if i > 0:
            out += "\n"
        var src = display_src(r)
        if r.kind == K_JUMP:
            out += String(r.id) + ": " + src + "  [jump row; restarts at id " + String(r.target) + " for " + String(r.times) + " passes; consumes no sounding time step]"
        elif r.kind != K_PHRASE:
            out += String(r.id) + ": " + src + "  [control row; consumes no sounding time step]"
        else:
            var R = max(r.repeat, 1)
            var g = String()
            for x in r.bar.groups:
                g += String(x)
            out += (String(r.id) + ": " + src + "  [time steps " + String(step) + ".." + String(step + R - 1) + "; " + String(R)
                + " repeat pass(es); rhythm groups " + g + "; " + String(r.bar.total) + " subdivisions per pass]")
            step += R
    return out^


# ---------------------------------------------------------------- 3.4 system prompt

def behavior_lines() -> String:
    return String(
        "- The request includes the current score plus prior user prompts and prior assistant answers/tool-command results; use that continuity.\n"
        "- For questions, answer concisely and prefer exact commands.\n"
        "- When the user asks to find, browse, or download a NAM capture or amp model, use the find_nam_captures tool; never claim you cannot browse, and never invent URLs or fake local paths.\n"
        "- For direct .nam URLs found by the tool, suggest `nam import URL as name` or `nam URL`; for result pages, tell the user to open the page and copy the .nam download URL.\n"
        "- For edit requests, use the apply_maqam_commands tool with valid commands only.\n"
        "- Never return save, load, m/record, q/quit, z/playback, pause, start, clock, help, ls, audition, clear, vol, tuneto, or nam commands."
    )


def system_prompt(ctx: String) -> String:
    return ("You help with maqam-live, a terminal live-coding sequencer.\n\n" + language_reference()
        + "\nCurrent score context:\n" + ctx + "\n\nLLM behavior:\n" + behavior_lines())


# ---------------------------------------------------------------- 3.7 edit prompt

def edit_paragraph() -> String:
    return String("This is an action request: make the change with the apply_maqam_commands tool instead of explaining how the user could do it. Use the current score from the system prompt as context. Return only new maqam-live commands to apply the edit, separated by newlines or semicolons. Never concatenate two commands without a separator; use `sym on; sym decay 0.999 drive 2`, not `sym on sym decay 0.999 drive 2`. Do not include existing score lines, ids, markdown, bullets, explanations, or comments. Never return save, load, m/record, q/quit, z/playback, pause, start, clock, help, ls, audition, or clear commands. NAM edits must be portable: use only `nam tone3000 ID as name` or `nam pin DIRECT_URL as name`, never a bare local alias.")


def edit_prompt(prompt: String) -> String:
    return "User wants this edit:\n" + prompt + "\n\n" + edit_paragraph()


# ---------------------------------------------------------------- 3.10 research

def research_query(prompt_to_send: String) -> String:
    """The performer's own words of an edit prompt, else the whole prompt."""
    comptime P = "User wants this edit:\n"
    if prompt_to_send.startswith(P):
        var rest = substr(prompt_to_send, nbytes(P), nbytes(prompt_to_send))
        var e = rest.find("\n\n")
        if e >= 0:
            return substr(rest, 0, e)
        return rest
    return prompt_to_send


def needs_research(q: String) -> Bool:
    var l = lower(q)
    var m: List[String] = [".nam", " nam ", "neural amp", "amp model", "amp capture"]
    var mentions = _contains_any(l, m) or l.startswith("nam ")
    if not mentions and l.find("tone") >= 0:
        var t: List[String] = ["distort", "overdrive", "fuzz", "crunch", "high gain", "clean", "bass", "guitar"]
        mentions = _contains_any(l, t)
    if not mentions:
        return False
    var a: List[String] = [
        "find", "search", "browse", "download", "add", "use", "common", "get me", "look up", "lookup",
        "where can i get", "where do i get", "metallica", "mesa", "marshall", "5150", "soldano", "rectifier",
    ]
    return _contains_any(l, a)


def with_research(prompt: String, results: String) -> String:
    return (prompt + "\n\nmaqam-live already performed NAM capture research for this request:\n" + results
        + "\n\nUse a researched result directly. Prefer an exact `nam tone3000 ID as name` command when one is listed. Otherwise, if there is a direct .nam URL, use `nam pin URL as name`. Do not tell the user to browse or research amp models.")
