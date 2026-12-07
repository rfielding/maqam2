# JSON for the services (services.md 3.8, nam.md 3, 4): writing request bodies (string escaping,
# compact objects) and reading answers by JSON pointer over the strict reader of nam_json.
# Key order of written objects is not significant (services.md conventions); arrays are ordered.

from nam_json import JsonDoc, json_parse, J_INT, J_NUM, J_STR, J_ARR, J_OBJ
from num import nbytes, all_digits, parse_uint


def json_str(s: String) -> String:
    """A JSON string literal: `"` and `\\` escaped, control characters as \\n, \\r, \\t or \\u00XX."""
    var out = List[UInt8](capacity=nbytes(s) + 2)
    out.append(0x22)
    var hx = "0123456789abcdef".as_bytes()
    for b in s.as_bytes():
        var c = Int(b)
        if c == 0x22 or c == 0x5C:
            out.append(0x5C)
            out.append(b)
        elif c == 0x0A:
            out.append(0x5C)
            out.append(0x6E)
        elif c == 0x0D:
            out.append(0x5C)
            out.append(0x72)
        elif c == 0x09:
            out.append(0x5C)
            out.append(0x74)
        elif c < 0x20:
            for x in "\\u00".as_bytes():
                out.append(x)
            out.append(hx[c >> 4])
            out.append(hx[c & 15])
        else:
            out.append(b)
    out.append(0x22)
    return String(unsafe_from_utf8=Span(out))


def json_obj(keys: List[String], raw_values: List[String]) -> String:
    """`{"k":v,...}` with each value already JSON text."""
    var out = String("{")
    for i in range(len(keys)):
        if i > 0:
            out += ","
        out += json_str(keys[i]) + ":" + raw_values[i]
    return out + "}"


def json_arr(raw_values: List[String]) -> String:
    var out = String("[")
    for i in range(len(raw_values)):
        if i > 0:
            out += ","
        out += raw_values[i]
    return out + "]"


def json_parse_text(s: String) raises -> JsonDoc:
    var b = List[UInt8](capacity=nbytes(s))
    for c in s.as_bytes():
        b.append(c)
    return json_parse(b^)


def json_parse_bytes(b: List[UInt8]) raises -> JsonDoc:
    return json_parse(b.copy())


def jptr(doc: JsonDoc, root: Int, pointer: String) -> Int:
    """RFC 6901 JSON pointer from node root (no ~ escapes needed here); -1 when absent."""
    if root < 0 or root >= doc.count():
        return -1
    if nbytes(pointer) == 0:
        return root
    var node = root
    var parts = pointer.split("/")
    for pi in range(1, len(parts)):
        var key = String(parts[pi])
        if doc.is_obj(node):
            node = doc.get(node, key)
            if node < 0:
                return -1
        elif doc.is_arr(node):
            if not all_digits(key):
                return -1
            var ok = False
            var idx = Int(parse_uint(key, ok))
            if not ok:
                return -1
            var items = doc.items(node)
            if idx >= len(items):
                return -1
            node = items[idx]
        else:
            return -1
    return node


def jstr(doc: JsonDoc, root: Int, pointer: String, mut ok: Bool) -> String:
    """The string at pointer; ok False when absent or not a string."""
    var n = jptr(doc, root, pointer)
    ok = n >= 0 and doc.is_str(n)
    if ok:
        return doc.str(n)
    return String()


def juint(doc: JsonDoc, root: Int, pointer: String, mut ok: Bool) -> UInt64:
    """A non-negative integer literal at pointer."""
    var n = jptr(doc, root, pointer)
    ok = n >= 0 and doc.k(n) == J_INT and doc.num(n) >= 0.0
    if ok:
        return UInt64(doc.num(n))
    return 0
