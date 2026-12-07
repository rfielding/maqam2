# base64url without padding (RFC 4648 section 5), for the PKCE verifier, state and challenge
# (nam.md 4.2 step 3).


def base64url(data: List[UInt8]) -> String:
    var alpha = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_".as_bytes()
    var out = List[UInt8]()
    var i = 0
    var n = len(data)
    while i + 3 <= n:
        var v = (Int(data[i]) << 16) | (Int(data[i + 1]) << 8) | Int(data[i + 2])
        out.append(alpha[(v >> 18) & 63])
        out.append(alpha[(v >> 12) & 63])
        out.append(alpha[(v >> 6) & 63])
        out.append(alpha[v & 63])
        i += 3
    var rem = n - i
    if rem == 1:
        var v = Int(data[i]) << 16
        out.append(alpha[(v >> 18) & 63])
        out.append(alpha[(v >> 12) & 63])
    elif rem == 2:
        var v = (Int(data[i]) << 16) | (Int(data[i + 1]) << 8)
        out.append(alpha[(v >> 18) & 63])
        out.append(alpha[(v >> 12) & 63])
        out.append(alpha[(v >> 6) & 63])
    return String(unsafe_from_utf8=Span(out))
