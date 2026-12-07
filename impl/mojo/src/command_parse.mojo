# Parsing one part of a line (commands.md 3, 4 and the parse-time rejections of 8): the steps in
# their order, producing a Cmd or the parse error that stops the line. Execution is app.mojo.

from num import (
    tokens, trim, lower, nbytes, byte_at, substr, alpha_prefix_len, parse_uint, parse_int,
    find_byte, is_ws_cp,
)
from tuning import Registry, ParsedPhrase, parse_phrase, parse_pitch, Pitch, parse_create, Jins, Spec
from settings import (
    Change, parse_change, VcfChange, parse_vcf, FxChange, parse_fx, SymChange, parse_sym, NamCmd,
    parse_nam,
)
from timeline import (
    command_head, parse_vol, parse_dry, parse_jump, JumpParse, VolValue,
    H_LLM, H_KEYWORD, H_RECORD, H_SYM, H_Z, H_J, H_EDIT, H_UPDOWN, H_I, H_BPM, H_TUNETO, H_SUS, H_VCF,
    H_FX, H_NAM, H_VOL, H_DRY, H_X, H_LS, H_AUDITION, H_CREATE, H_DELETE, H_SAVELOAD, H_PHRASE,
    H_CLEAR, H_STOP,
)

comptime C_LLM = 0
comptime C_QUIT = 1
comptime C_HELP = 2
comptime C_CLEAR = 3
comptime C_ROT = 4
comptime C_STOP = 5
comptime C_SYM = 6
comptime C_PAUSE = 7        # z / pause without a reference: toggle
comptime C_QUEUE = 8        # z <ref>, start
comptime C_RECORD = 9
comptime C_JUMP = 10
comptime C_EDIT = 11
comptime C_INSERT = 12
comptime C_UP = 13
comptime C_DOWN = 14
comptime C_BPM = 15
comptime C_SUS = 16
comptime C_TUNETO = 17
comptime C_VCF = 18
comptime C_FX = 19
comptime C_NAM = 20
comptime C_VOL = 21
comptime C_DRY = 22
comptime C_X = 23
comptime C_LS = 24
comptime C_AUDITION = 25
comptime C_CREATE = 26
comptime C_DELETE = 27
comptime C_SAVE = 28
comptime C_LOAD = 29
comptime C_PHRASE = 30

comptime PROVIDER_CHATGPT = 0
comptime PROVIDER_CLAUDE = 1

comptime MAX_NEST = 64

comptime USAGE_INSERT_DIGITS = "usage: i<pos> <phrase|j target times|bpm n|s n>"
comptime USAGE_INSERT = "usage: i <pos> <phrase|j target times|bpm n|s n>"
comptime USAGE_EDIT = "usage: edit <id> <phrase|j target [times]|bpm n|s n>"
comptime USAGE_AUDITION = "usage: audition <Name> | audition <root> <Name> [, <root> <Name> ...]"


struct Cmd(Copyable, Movable):
    """One parsed part. Which fields are meaningful depends on kind."""
    var kind: Int
    var text: String          # the part, trimmed
    var provider: Int         # LLM
    var prompt: String        # LLM
    var at_ref: String           # z, i, edit, up, down: the reference as typed (empty: none)
    var inner: String         # i, edit: the inner command text
    var count: Int            # record
    var jump: JumpParse
    var change: Change        # bpm, s
    var pitch: Pitch          # tuneto
    var vcf: VcfChange
    var fx: FxChange
    var sym: SymChange
    var nam: NamCmd
    var vol: VolValue
    var dry: Float32
    var refs: List[String]    # x
    var phrase: ParsedPhrase  # phrase, audition (its specs)
    var jins: Jins            # create
    var name: String          # delete; audition (the whole text when it names one jins)
    var path: String          # save, load
    var aud_named: Bool       # audition <Name>

    def __init__(out self, kind: Int, text: String):
        self.kind = kind
        self.text = text
        self.provider = 0
        self.prompt = String()
        self.at_ref = String()
        self.inner = String()
        self.count = 1
        self.jump = JumpParse()
        self.change = Change()
        self.pitch = Pitch(100, 0, 4)
        self.vcf = VcfChange()
        self.fx = FxChange()
        self.sym = SymChange()
        self.nam = NamCmd()
        self.vol = VolValue()
        self.dry = 0.0
        self.refs = List[String]()
        self.phrase = ParsedPhrase()
        self.jins = Jins(String())
        self.name = String()
        self.path = String()
        self.aud_named = False


# ---------------------------------------------------------------- text helpers

def after_first_ws(s: String) -> String:
    """The text after the first white-space character, trimmed (empty without one)."""
    var off = 0
    for cp in s.codepoints():
        var n = String(cp).byte_length()
        if is_ws_cp(cp.to_u32()):
            return trim(substr(s, off + n, nbytes(s)))
        off += n
    return String()


def split3_ws(s: String) -> List[String]:
    """Split at single white-space characters into at most three pieces (commands.md 8.10)."""
    var out = List[String]()
    var start = 0
    var off = 0
    for cp in s.codepoints():
        var n = String(cp).byte_length()
        if is_ws_cp(cp.to_u32()) and len(out) < 2:
            out.append(substr(s, start, off))
            start = off + n
        off += n
    out.append(substr(s, start, nbytes(s)))
    return out^


def digits_of(t0: String) -> String:
    return substr(t0, alpha_prefix_len(t0), nbytes(t0))


def is_int(s: String) -> Bool:
    var ok = False
    _ = parse_int(s, ok)
    return ok


def llm_provider(part: String, mut provider: Int) -> Bool:
    """commands.md 3 step 1: whether the part is an LLM prompt, and its provider."""
    var colon = find_byte(part, 58)
    if colon < 0:
        return False
    var head = lower(trim(substr(part, 0, colon)))
    if head == "chatgpt" or head == "gpt" or head == "openai":
        provider = PROVIDER_CHATGPT
        return True
    if head == "claude" or head == "anthropic":
        provider = PROVIDER_CLAUDE
        return True
    return False


# ---------------------------------------------------------------- the parser

def parse_part(part: String, reg: Registry, mut err: String) -> Cmd:
    """commands.md 3 for a trimmed, non-empty part; err non-empty is a parse error."""
    return _parse(part, reg, err, 0)


def inner_allowed(k: Int) -> Bool:
    """The inner commands `i` and `edit` accept (commands.md 8.10)."""
    return (k == C_PHRASE or k == C_JUMP or k == C_BPM or k == C_SUS or k == C_VCF or k == C_FX
        or k == C_VOL or k == C_DRY or k == C_SYM or k == C_NAM)


def _parse(part: String, reg: Registry, mut err: String, depth: Int) -> Cmd:
    err = String()
    var h = command_head(part)
    var c = Cmd(C_PHRASE, part)
    if h == H_LLM:
        c.kind = C_LLM
        _ = llm_provider(part, c.provider)
        var colon = find_byte(part, 58)
        c.prompt = trim(substr(part, colon + 1, nbytes(part)))
        if nbytes(c.prompt) == 0:
            err = String("type a question after the colon, like chatgpt: how do i set a vcf filter?")
        return c^
    if h == H_CLEAR:
        c.kind = C_CLEAR
        return c^
    if h == H_STOP:
        c.kind = C_STOP
        return c^
    if h == H_KEYWORD:
        if part == "q" or part == "quit":
            c.kind = C_QUIT
        elif part == "?" or part == "help":
            c.kind = C_HELP
        elif part == "rot":
            c.kind = C_ROT
        elif part == "start":
            c.kind = C_QUEUE
            c.at_ref = String("start")
        elif part == "pause":
            c.kind = C_PAUSE
        else:
            c.kind = C_RECORD
            c.count = 1
        return c^
    var t = tokens(part)
    var digits = digits_of(t[0])
    if h == H_RECORD:
        c.kind = C_RECORD
        var l0 = lower(t[0])
        var ctext = substr(l0, 1, nbytes(l0))
        if nbytes(ctext) == 0 and len(t) >= 2:
            ctext = t[1]
        var ok = False
        var n = parse_uint(ctext, ok) if nbytes(ctext) > 0 else UInt64(1)
        if not ok:
            n = 1
        if n == 0:
            n = 1
        c.count = Int(n) if n <= UInt64(Int.MAX) else Int.MAX
        return c^
    if h == H_SYM:
        c.kind = C_SYM
        c.sym = parse_sym(t, err)
        return c^
    if h == H_Z:
        var rf = digits if nbytes(digits) > 0 else (t[1] if len(t) >= 2 else String())
        if nbytes(rf) == 0:
            c.kind = C_PAUSE
            return c^
        if not (lower(rf) == "start" or is_int(rf)):
            err = String("usage: z [phrase-id]")
            return c^
        c.kind = C_QUEUE
        c.at_ref = rf
        return c^
    if h == H_J:
        c.kind = C_JUMP
        c.jump = parse_jump(part, err)
        return c^
    if h == H_EDIT or h == H_I:
        var is_edit = h == H_EDIT
        c.kind = C_EDIT if is_edit else C_INSERT
        var usage = String(USAGE_EDIT) if is_edit else String(USAGE_INSERT)
        if not is_edit and nbytes(digits) > 0:
            if not is_int(digits):
                err = String(USAGE_INSERT_DIGITS)
                return c^
            c.at_ref = digits
            c.inner = after_first_ws(part)
        else:
            var p = split3_ws(part)
            if len(p) < 3 or not is_int(p[1]):
                err = usage
                return c^
            c.at_ref = p[1]
            c.inner = trim(p[2])
        if nbytes(c.inner) == 0:
            err = usage
            return c^
        var unsupported = String("unsupported command after edit") if is_edit else String("unsupported command after insert")
        if depth >= MAX_NEST:
            err = unsupported
            return c^
        var e2 = String()
        var ic = _parse(c.inner, reg, e2, depth + 1)
        if nbytes(e2) > 0:
            err = e2
            return c^
        if not inner_allowed(ic.kind):
            err = unsupported
        return c^
    if h == H_UPDOWN:
        var al = lower(substr(t[0], 0, alpha_prefix_len(t[0])))
        c.kind = C_UP if al == "up" else C_DOWN
        if len(t) < 2 or not is_int(t[1]):
            err = String("usage: up <id>") if c.kind == C_UP else String("usage: down <id>")
            return c^
        c.at_ref = t[1]
        return c^
    if h == H_BPM or h == H_SUS:
        c.kind = C_BPM if h == H_BPM else C_SUS
        var usage = String("usage: bpm <tempo|*k|/k|+n|-n>") if h == H_BPM else String("usage: s <secs|*k|/k|+n|-n>")
        if len(t) < 2:
            err = usage
            return c^
        var ok = False
        c.change = parse_change(t[1], ok)
        if not ok:
            err = usage
        return c^
    if h == H_TUNETO:
        c.kind = C_TUNETO
        if len(t) < 2:
            err = String("type a pitch after tuneto, like tuneto c or tuneto b-")
            return c^
        var ok = False
        c.pitch = parse_pitch(t[1], ok)
        if not ok:
            err = "unknown pitch '" + t[1] + "'; type a pitch like c, d, a, or b- after tuneto"
        return c^
    if h == H_VCF:
        c.kind = C_VCF
        c.vcf = parse_vcf(t, err)
        return c^
    if h == H_FX:
        c.kind = C_FX
        c.fx = parse_fx(t, err)
        return c^
    if h == H_NAM:
        c.kind = C_NAM
        c.nam = parse_nam(part, err)
        return c^
    if h == H_VOL:
        c.kind = C_VOL
        c.vol = parse_vol(part, err)
        return c^
    if h == H_DRY:
        c.kind = C_DRY
        c.dry = parse_dry(part, err)
        return c^
    if h == H_X:
        c.kind = C_X
        var start = 1
        if nbytes(digits) > 0:
            if not is_int(digits):
                err = String("usage: x<N> [N …]")
                return c^
            c.refs.append(digits)
        for i in range(start, len(t)):
            if not is_int(t[i]):
                err = "bad id '" + t[i] + "'"
                return c^
            c.refs.append(t[i])
        if len(c.refs) == 0:
            err = String("usage: x<N>")
        return c^
    if h == H_LS:
        c.kind = C_LS
        return c^
    if h == H_AUDITION:
        c.kind = C_AUDITION
        var rest = after_first_ws(part)
        if nbytes(rest) == 0:
            err = String(USAGE_AUDITION)
            return c^
        var rt = tokens(rest)
        var ok = False
        _ = parse_pitch(rt[0], ok)
        if ok:
            if len(rest.split(",")) > 8:
                err = String("a phrase stacks at most 8 ajnas")
                return c^
            # each piece is a spec (no repeat suffix): parse the pieces as one phrase body
            c.phrase = _audition_specs(rest, reg, err)
            return c^
        var ji = reg.lookup(rest)
        if ji < 0:
            err = "unknown maqam '" + rest + "'"
            return c^
        c.aud_named = True
        c.name = reg.entries[ji].name
        var sp = List[Spec]()
        sp.append(Spec(Pitch(100, 0, 4), reg.entries[ji].copy(), List[Int](), "d " + reg.entries[ji].name))
        c.phrase.specs = sp^
        c.phrase.source = "d " + reg.entries[ji].name
        return c^
    if h == H_CREATE:
        c.kind = C_CREATE
        c.jins = parse_create(part, err)
        return c^
    if h == H_DELETE:
        c.kind = C_DELETE
        if len(t) < 2:
            err = String("usage: delete <Name>")
            return c^
        c.name = t[1]
        return c^
    if h == H_SAVELOAD:
        var al = lower(substr(t[0], 0, alpha_prefix_len(t[0])))
        c.kind = C_SAVE if al == "save" else C_LOAD
        c.path = after_first_ws(part)
        if c.kind == C_LOAD and nbytes(c.path) == 0:
            err = String("usage: load <path>")
        return c^
    c.kind = C_PHRASE
    c.phrase = parse_phrase(part, reg, err)
    return c^


def _audition_specs(rest: String, reg: Registry, mut err: String) -> ParsedPhrase:
    """commands.md 8.24: each `,` piece parsed as a phrase spec (8.8), no repeat suffix."""
    var out = ParsedPhrase()
    var srcs = List[String]()
    for pc in rest.split(","):
        var piece = trim(String(pc))
        # a spec of its own: parse it as a one-spec phrase body (a trailing number would be a
        # repeat there, so the rhythm token is passed through by appending a no-op repeat r1)
        var e = String()
        var one = parse_phrase(piece + " r1", reg, e) if nbytes(piece) > 0 else ParsedPhrase()
        if nbytes(piece) == 0:
            e = String("missing pitch")
        if nbytes(e) > 0:
            err = e
            return out^
        var sp = one.specs[0].copy()
        sp.text = piece
        out.specs.append(sp^)
        srcs.append(piece)
    var s = String()
    for i in range(len(srcs)):
        if i > 0:
            s += ", "
        s += srcs[i]
    out.source = s
    err = String()
    return out^
