# The App's side of an LLM edit (services.md 3.12, 3.13): the allowlist of commands an edit may
# apply, and the minimizing of repeated phrase commands before they are checked.

from num import trim, lower, nbytes, byte_at, substr, all_digits, trim_end
from tuning import Registry, last_token_start
from settings import NAM_PIN, NAM_TONE3000
from command_parse import (
    Cmd, parse_part, C_PHRASE, C_CREATE, C_DELETE, C_JUMP, C_INSERT, C_EDIT, C_X, C_UP, C_DOWN,
    C_ROT, C_STOP, C_BPM, C_SUS, C_VCF, C_FX, C_SYM, C_NAM,
)


def llm_allowed(c: Cmd) -> Bool:
    """services.md 3.12 step 4."""
    var k = c.kind
    if k == C_NAM:
        return c.nam.kind == NAM_PIN or c.nam.kind == NAM_TONE3000
    return (k == C_PHRASE or k == C_CREATE or k == C_DELETE or k == C_JUMP or k == C_INSERT
        or k == C_EDIT or k == C_X or k == C_UP or k == C_DOWN or k == C_ROT or k == C_STOP
        or k == C_BPM or k == C_SUS or k == C_VCF or k == C_FX or k == C_SYM)


def llm_nam_refused(c: Cmd) -> Bool:
    """A NAM command not on the allowlist (its own refusal text)."""
    return c.kind == C_NAM and not llm_allowed(c)


def consumes_id(c: Cmd) -> Bool:
    """services.md 3.13 step 2."""
    var k = c.kind
    if k == C_NAM:
        return c.nam.schedulable()
    return (k == C_PHRASE or k == C_JUMP or k == C_INSERT or k == C_STOP or k == C_SYM
        or k == C_BPM or k == C_SUS or k == C_VCF or k == C_FX)


def _strip_repeat(src: String) -> String:
    """The source with a trailing `r<digits>` token removed."""
    var s = trim_end(src)
    var k = last_token_start(s)
    var last = lower(substr(s, k, nbytes(s)))
    if k > 0 and nbytes(last) >= 2 and byte_at(last, 0) == 114 and all_digits(substr(last, 1, nbytes(last))):
        return trim_end(substr(s, 0, k))
    return s^


def minimize_commands(commands: List[String], next_id: Int, reg: Registry) -> List[String]:
    """services.md 3.13."""
    var n = len(commands)
    if n < 4:
        return commands.copy()
    var cmds = List[Cmd]()
    for c in commands:
        var err = String()
        var pc = parse_part(trim(c), reg, err)
        if nbytes(err) > 0:
            return commands.copy()
        cmds.append(pc^)
    var k = -1
    for i in range(n):
        if cmds[i].kind != C_PHRASE:
            k = i
    var first_id = next_id
    for i in range(k + 1):
        if consumes_id(cmds[i]):
            first_id += 1
    var start = k + 1
    var ln = n - start
    if ln < 4:
        return commands.copy()
    for b in range(1, ln // 2 + 1):
        if ln % b != 0:
            continue
        var same = True
        for i in range(b, ln):
            var x = start + i
            var y = start + (i % b)
            if trim(commands[x]) != trim(commands[y]) or cmds[x].phrase.repeat != cmds[y].phrase.repeat:
                same = False
                break
        if not same:
            continue
        var out = List[String]()
        for i in range(start):
            out.append(commands[i])
        if b == 1:
            var rep = cmds[start].phrase.repeat * ln
            if rep > 20:
                return commands.copy()
            out.append(_strip_repeat(trim(commands[start])) + " r" + String(rep))
        else:
            for i in range(b):
                out.append(trim(commands[start + i]))
            out.append("j " + String(first_id) + " " + String(ln // b))
        return out^
    return commands.copy()
