"""Reference escapers from spec/template.md, written from its text alone, over UTF-8 bytes."""
import math, struct

SCHEMES = {b"http", b"https", b"mailto", b"tel"}
INVALID_URL = b"about:invalid#laze"
INVALID_COMPONENT = b"laze-invalid"
URL_REPORT = "a URL with a scheme other than http, https, mailto or tel, written as about:invalid#laze"
COMPONENT_REPORT = "a resource URL component other than [A-Za-z0-9._~-]* without a leading dot, written as laze-invalid"

def alnum(c):
    return 0x30 <= c <= 0x39 or 0x41 <= c <= 0x5a or 0x61 <= c <= 0x7a

def hexdigit(c):
    return 0x30 <= c <= 0x39 or 0x41 <= c <= 0x46 or 0x61 <= c <= 0x66

def text(s: bytes) -> bytes:
    out = bytearray()
    for c in s:
        out += {0x26: b"&amp;", 0x3c: b"&lt;", 0x3e: b"&gt;", 0x22: b"&#34;", 0x27: b"&#39;",
                0x00: "\ufffd".encode(), 0x1b: "\ufffd".encode()}.get(c, bytes([c]))
    return bytes(out)

def scheme_ok(s: bytes) -> bool:
    for i, c in enumerate(s):
        if c in b":/?#":
            if c != ord(":"):
                return True
            return s[:i].lower() in SCHEMES  # bytes.lower folds ASCII only
    return True

def normalise(s: bytes) -> bytes:
    out = bytearray()
    for i, c in enumerate(s):
        if alnum(c) or c in b"-._~!#$*+,/:;=?@[]":
            out.append(c)
        elif c == ord("%") and i + 2 < len(s) and hexdigit(s[i + 1]) and hexdigit(s[i + 2]):
            out.append(c)
        elif c == ord("&"):
            out += b"&amp;"
        else:
            out += b"%%%02x" % c
    return bytes(out)

def url(s: bytes):
    """The scheme filter, then normalised; and whether it reports."""
    if not scheme_ok(s):
        return INVALID_URL, True
    return normalise(s), False

def component(s: bytes) -> bytes:
    return b"".join(bytes([c]) if alnum(c) or c in b"-._~" else b"%%%02x" % c for c in s)

def resource_component(s: bytes):
    ok = not s.startswith(b".") and all(alnum(c) or c in b"._~-" for c in s)
    return (s, False) if ok else (INVALID_COMPONENT, True)

def sanitize(s: bytes) -> bytes:
    return s if scheme_ok(s) else INVALID_URL

def json_string(s: bytes) -> bytes:
    out = bytearray(b'"')
    i = 0
    while i < len(s):
        c = s[i]
        if s[i:i + 3] in (b"\xe2\x80\xa8", b"\xe2\x80\xa9"):
            out += b"\\u2028" if s[i + 2] == 0xa8 else b"\\u2029"
            i += 3
            continue
        out += {0x22: b'\\"', 0x5c: b"\\\\", 0x08: b"\\b", 0x0c: b"\\f", 0x0a: b"\\n", 0x0d: b"\\r", 0x09: b"\\t",
                0x3c: b"\\u003c", 0x3e: b"\\u003e", 0x26: b"\\u0026"}.get(c, b"\\u%04x" % c if c < 0x20 else bytes([c]))
        i += 1
    return bytes(out + b'"')

def script(j: bytes) -> bytes:
    """The five script escapes over JSON text whose strings hold them."""
    return (j.replace(b"<", b"\\u003c").replace(b">", b"\\u003e").replace(b"&", b"\\u0026")
            .replace("\u2028".encode(), b"\\u2028").replace("\u2029".encode(), b"\\u2029"))

def json_int(i: int) -> bytes:
    return str(i).encode() if abs(i) <= 2**53 - 1 else b'"%d"' % i

def json_float(x: float) -> bytes:
    """ECMAScript's Number::toString of the shortest digits, -0 as -0."""
    if math.isnan(x) or math.isinf(x):
        raise ValueError("JSON has no NaN or infinity")
    if x == 0:
        return b"-0" if math.copysign(1, x) < 0 else b"0"
    sign = "-" if x < 0 else ""
    r = repr(abs(x))
    mant, _, exp = r.partition("e")
    exp = int(exp) if exp else 0
    whole, _, frac = mant.partition(".")
    digits = (whole + frac).lstrip("0")
    n = len(whole) + exp - (len(whole + frac) - len((whole + frac).lstrip("0")))
    digits = digits.rstrip("0")
    k = len(digits)
    if k <= n <= 21:
        t = digits + "0" * (n - k)
    elif 0 < n <= 21:
        t = digits[:n] + "." + digits[n:]
    elif -6 < n <= 0:
        t = "0." + "0" * (-n) + digits
    else:
        e = n - 1
        t = digits[0] + ("." + digits[1:] if k > 1 else "") + "e" + ("+" if e > 0 else "-") + str(abs(e))
    return (sign + t).encode()

def f32(x: float) -> float:
    return struct.unpack("<f", struct.pack("<f", x))[0]

if __name__ == "__main__":
    for x, want in [(1.0, b"1"), (1.5e-7, b"1.5e-7"), (1e21, b"1e+21"), (1e20, b"100000000000000000000"),
                    (894558287779710.25, b"894558287779710.2"), (-0.0, b"-0"), (0.1, b"0.1"), (5e-324, b"5e-324"),
                    (123.456, b"123.456"), (0.000001, b"0.000001"), (1e-7, b"1e-7")]:
        assert json_float(x) == want, (x, json_float(x), want)
    print("ok")
