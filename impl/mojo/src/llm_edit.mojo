# LLM edits after the answer (services.md 3.6, 3.11-3.13): extracting and splitting the tool's
# commands, minimizing repeated phrases, the allowlist check and the messages of checking and
# applying, and the bounded history.
#
# Properties "LLM commands are checked before any is applied" and "The LLM never saves, loads,
# records or plays": the App parses every command with its parser and calls `llm_refusal` for
# each, in order, before applying any; the first refusal ends the edit with nothing applied.
# Positive invariant: an applied edit consists only of allowlisted commands. Negative: save,
# load, m, q, z, pause, start, help, ls, audition, clear, vol, dry, tuneto, an LLM prompt and
# every NAM form other than tone3000/pin are never applied (tests/test_llm.mojo, 3.12 cases).

from num import nbytes, trim, lower, tokens, substr
from timeline import (
    command_head, H_LLM, H_KEYWORD, H_RECORD, H_SYM, H_Z, H_J, H_EDIT, H_UPDOWN, H_I, H_BPM,
    H_TUNETO, H_SUS, H_VCF, H_FX, H_NAM, H_VOL, H_DRY, H_X, H_LS, H_AUDITION, H_CREATE, H_DELETE,
    H_SAVELOAD, H_PHRASE, H_CLEAR, H_STOP,
)
from tuning import Registry, parse_phrase
from json_out import jptr
from nam_json import JsonDoc

comptime HISTORY_EXCHANGES = 16


# ---------------------------------------------------------------- 3.11 extracting commands

def _is_sym_word(t: String) -> Bool:
    var l = lower(t)
    return l == "sym" or l == "sympathetics" or l == "tanbura" or l == "tambura"


def split_command_text(s: String) -> List[String]:
    """One string element: split on `;`, trim, drop empties, then cut a `sym …` piece of 3+
    tokens before every later sym word."""
    var out = List[String]()
    for piece in s.split(";"):
        var p = trim(String(piece))
        if nbytes(p) == 0:
            continue
        var t = tokens(p)
        if len(t) >= 3 and _is_sym_word(t[0]):
            var cur = t[0]
            for i in range(1, len(t)):
                if _is_sym_word(t[i]):
                    out.append(cur)
                    cur = t[i]
                else:
                    cur += " " + t[i]
            out.append(cur)
        else:
            out.append(p)
    return out^


def extract_commands(doc: JsonDoc, input_node: Int, mut err: String) -> List[String]:
    """3.11 from the tool input object."""
    var out = List[String]()
    var arr = jptr(doc, input_node, "/commands")
    if arr < 0 or not doc.is_arr(arr):
        err = String("the edit tool needs a commands array; ask again with the edit request")
        return out^
    for el in doc.items(arr):
        if doc.is_str(el):
            for c in split_command_text(doc.str(el)):
                out.append(c)
    if len(out) == 0:
        err = String("the edit tool returned no commands; ask it to return maqam-live commands")
    return out^


# ---------------------------------------------------------------- 3.12 allowlist

def _nam_keyword(cmd: String) -> String:
    var t = tokens(cmd)
    if len(t) < 2:
        return String()
    return lower(t[1])


def consumes_id(cmd: String) -> Bool:
    """3.13 step 2: commands that append (or insert) a timeline row."""
    var h = command_head(trim(cmd))
    if h == H_PHRASE or h == H_J or h == H_I or h == H_STOP or h == H_SYM or h == H_BPM or h == H_SUS or h == H_VCF or h == H_FX:
        return True
    if h == H_NAM:
        var k = _nam_keyword(cmd)
        if k == "login" or k == "logout" or k == "ls" or k == "list" or k == "search" or k == "find" or k == "import" or k == "pull" or k == "latency" or k == "":
            return False
        return True
    return False


def llm_refusal(cmd: String, parse_error: String) -> String:
    """3.12 step 3 for one command: empty when it may be applied, else the message (with ✗).
    parse_error is the App's parser error for the command (empty when it parsed)."""
    if nbytes(parse_error) > 0:
        return "✗ LLM returned `" + cmd + "`, which is not valid: " + parse_error + "; ask it to return maqam-live commands only"
    var c = trim(cmd)
    var h = command_head(c)
    var allowed = False
    if h == H_PHRASE or h == H_CREATE or h == H_DELETE or h == H_J or h == H_I or h == H_EDIT or h == H_X or h == H_UPDOWN or h == H_STOP:
        allowed = True
    elif h == H_KEYWORD and c == "rot":
        allowed = True
    elif h == H_BPM or h == H_SUS or h == H_VCF or h == H_FX or h == H_SYM:
        allowed = True
    elif h == H_NAM:
        var k = _nam_keyword(c)
        if k == "tone3000" or k == "t3k" or k == "pin" or k == "require":
            allowed = True
        else:
            return "✗ LLM returned `" + cmd + "`, but NAM is live input state, not a score edit; import a real .nam file with `nam import FILENAME.nam as name`, then run `nam name` yourself"
    if allowed:
        return String()
    return "✗ LLM returned `" + cmd + "`, but LLM edits cannot run save/load/playback/system commands; ask it for score-edit commands only"


def no_commands_message() -> String:
    return String("✗ the LLM did not return any commands; ask it to return maqam-live commands separated by semicolons or newlines")


def rollback_message(error: String) -> String:
    return error + "; restored the previous phrases, so ask for a simpler edit or try again"


def applied_message(k: Int) -> String:
    return "LLM applied " + String(k) + " edit command(s)"


# ---------------------------------------------------------------- 3.13 minimizing

def _strip_repeat_token(src: String) -> String:
    var t = tokens(src)
    if len(t) <= 1:
        return src
    var last = lower(t[len(t) - 1])
    var is_r = nbytes(last) >= 2 and last.startswith("r")
    if is_r:
        for c in substr(last, 1, nbytes(last)).as_bytes():
            if c < 48 or c > 57:
                is_r = False
    if not is_r:
        return src
    var out = t[0]
    for i in range(1, len(t) - 1):
        out += " " + t[i]
    return out


def minimize_commands(cmds: List[String], next_id: Int, reg: Registry, parse_ok: List[Bool]) -> List[String]:
    """3.13. parse_ok[i]: the App's parser accepted cmds[i]."""
    var n = len(cmds)
    if n < 4:
        return cmds.copy()
    for ok in parse_ok:
        if not ok:
            return cmds.copy()
    var is_phrase = List[Bool]()
    for c in cmds:
        is_phrase.append(command_head(trim(c)) == H_PHRASE)
    var k = -1
    for i in range(n):
        if not is_phrase[i]:
            k = i
    var start = k + 1
    var first_id = next_id
    for i in range(start):
        if consumes_id(cmds[i]):
            first_id += 1
    var ln = n - start
    if ln < 4:
        return cmds.copy()
    var srcs = List[String]()
    var reps = List[Int]()
    for i in range(start, n):
        var src = trim(cmds[i])
        var err = String()
        var pp = parse_phrase(src, reg, err)
        if nbytes(err) > 0:
            return cmds.copy()
        srcs.append(src)
        reps.append(pp.repeat)
    for b in range(1, ln // 2 + 1):
        if ln % b != 0 or ln // b < 2:
            continue
        var same = True
        for i in range(b, ln):
            if srcs[i] != srcs[i % b] or reps[i] != reps[i % b]:
                same = False
                break
        if not same:
            continue
        var out = List[String]()
        for i in range(start):
            out.append(cmds[i])
        if b == 1:
            var total = reps[0] * ln
            if total > 20:
                return cmds.copy()
            out.append(_strip_repeat_token(srcs[0]) + " r" + String(total))
        else:
            for i in range(b):
                out.append(srcs[i])
            out.append("j " + String(first_id) + " " + String(ln // b))
        return out^
    return cmds.copy()


# ---------------------------------------------------------------- 3.6 history

struct ChatMessage(Copyable, Movable):
    var role: String
    var content: String

    def __init__(out self, role: String, content: String):
        self.role = role
        self.content = content


def history_append(mut hist: List[ChatMessage], user: String, assistant: String):
    """Append one exchange; at most 16 exchanges (the oldest dropped first)."""
    while len(hist) >= 2 * HISTORY_EXCHANGES:
        _ = hist.pop(0)
        _ = hist.pop(0)
    hist.append(ChatMessage("user", user))
    hist.append(ChatMessage("assistant", assistant))


def edit_history_result(cmds: List[String], result_message: String) -> String:
    var s = String("Tool returned commands:\n")
    for i in range(len(cmds)):
        if i > 0:
            s += "\n"
        s += cmds[i]
    var r = result_message if nbytes(result_message) > 0 else String("LLM edit produced no visible result")
    return s + "\n\nApplication result:\n" + r
