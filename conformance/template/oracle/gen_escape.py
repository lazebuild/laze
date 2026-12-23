"""Writes conformance/template/escape.json, the escaper coverage suite, with each expected output
from oracle.py. It writes no steps or bytes: the Rust template_suite test with LAZE_UPDATE=1
adds them."""
import json, os
from oracle import *

P = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "escape.json")
SOURCE = "main.tmpl"
SHOP = "conformance:shop"

def dumps(v):
    return json.dumps(v, ensure_ascii=False, separators=(", ", ": "))

def write(path, doc):
    """Writes a suite file in its line layout: a set per line, a case per line."""
    out = ['{"schemas": %s,' % dumps(doc["schemas"]), '"sets": {']
    sets = list(doc["sets"].items())
    for i, (k, v) in enumerate(sets):
        out.append("%s: %s%s" % (dumps(k), dumps(v), "," if i < len(sets) - 1 else ""))
    out.append("},")
    out.append('"cases": [')
    cs = doc["cases"]
    for i, c in enumerate(cs):
        out.append(dumps(c) + ("," if i < len(cs) - 1 else ""))
    out.append("]}")
    open(path, "w", encoding="utf-8").write("\n".join(out) + "\n")

def B(s): return s.encode()
def dec(i): return str(i).encode()

E = {
    "text": lambda b: (text(b), False),
    "verbatim": lambda b: (b, False),
    "url": url,
    "normalise": lambda b: (normalise(b), False),
    "component": lambda b: (component(b), False),
    "resourceComponent": resource_component,
}
REPORT = {"url": URL_REPORT, "resourceComponent": COMPONENT_REPORT}

KIND = {"ss": "string", "is": "int", "ns": "uint", "hs": "html", "us": "url", "rs": "resource_url"}
TYPE = {"ss": "shop.names", "is": "shop.counts", "ns": "shop.unsigneds", "hs": "list(html)", "us": "list(url)", "rs": "list(resource_url)"}

sets, cases = {}, []

def add_set(name, globals_, body, result="html"):
    """A set of one source, whose export `main` has `body` from its second line on and reads `globals_`,
    each with the type a case gives it."""
    assert name not in sets, name
    interface = {"schemas": {"shop": SHOP}}
    if globals_:
        interface["globals"] = globals_
    interface["exports"] = {"main": {"params": [], "result": result}}
    sets[name] = {"interface": interface, "sources": {SOURCE: "{% define main %}\n" + body + "{% end %}"}}

def loop_set(name, groups, before="", after="", result="html"):
    """A set of loops, each `(global, pre, post, escaper)`, writing `pre`, the hole, `post` per value."""
    src = before
    holes = []
    for g, pre, post, esc in groups:
        head = "{%% for x in %s %%}%s" % (g, pre)
        col = len(src) + len(head) + 4
        src += head + "{{ x }}" + post + "{% end %}"
        holes.append((g, pre, post, esc, col))
    src += after
    add_set(name, {g: TYPE[g] for g, *_ in groups}, src, result)
    return (name, before, holes, after)

def value(g, x, made="known"):
    if g in ("hs", "us", "rs"):
        return {made: x}
    return x

def render(s, vals, made="known"):
    """The output and filtered values of loop set `s` over `vals`, a list per global."""
    name, before, holes, after = s
    out, filtered = B(before), []
    for g, pre, post, esc, col in holes:
        for x in vals[g]:
            b = dec(x) if g in ("is", "ns") else B(x)
            if made == "escape":
                b = text(b)
            if made == "sanitize":
                b = sanitize(b)
            w, rep = E[esc](b)
            out += B(pre) + w + B(post)
            if rep:
                filtered.append("%s:2:%d: %s" % (SOURCE, col, REPORT[esc]))
    return out + B(after), filtered

def case(name, s, vals, made="known", **extra):
    out, filtered = render(s, vals, made)
    globals_ = [{"name": g, "type": TYPE[g], "value": [value(g, x, made) for x in vals[g]]} for g in [h[0] for h in s[2]] if g in vals]
    seen, gs = set(), []
    for g in globals_:
        if g["name"] not in seen:
            seen.add(g["name"]); gs.append(g)
    c = {"name": name, "set": s[0], "globals": gs, "entry": "main", "output": out.decode()}
    if filtered:
        c["filtered"] = filtered
    c.update(extra)
    cases.append(c)

BYTES = [chr(b) for b in range(128)]
BETWEEN = ["a" + chr(b) + "b" for b in range(128)]
MULTI = ["é", " ", "Ā", "\U0001d11e", "�", " ", " ", "aéĀ\U0001d11eb"]
PERCENT = ["%", "%4", "%41", "%4a", "%4A", "%4g", "%g4", "a%", "a%2", "a%2fb", "a%2Fb", "%%41", "%25", "%e9"]
SCHEMES = ["http://a.example/", "HTTP://a.example/", "https://a.example/", "HtTpS://a.example/", "mailto:a@b.example",
           "MAILTO:a@b.example", "tel:+15550100", "TEL:+15550100", "javascript:alert(1)", "JavaScript:alert(1)",
           "data:text/html,x", "vbscript:x", "ftp://a.example/", "/a:b", "?a:b", "#a:b", "a/b:c", "//a.example:80/",
           ":x", "https :x", "https: x", " https://a.example/", " javascript:x", "java\tscript:x", "x", "http", "tel"]
LOOKALIKES = ["httpſ:x", "HTTPſ:x", "ｍａｉｌｔｏ:x", "ｔｅｌ:x",
              "https：x", "tel：+15550100", "javascript：x", "ｊavascript:x", "mailto​:x"]
ALL = "".join(chr(b) for b in range(0x7f)) + "\x7f\u00a0\u0100\u2028\u2029\ufeff\U0001d11e"
VECTORS = ["", "http://example.com:80/foo/bar?q=foo%20&bar=x+y#frag", " ", "%7c", "%7C", "%2", "%", "%z", "/foo|bar/%5c\u1234", ALL, ALL[32:], ALL[48:]]
for x, want in [("", ""), ("http://example.com:80/foo/bar?q=foo%20&bar=x+y#frag", "http://example.com:80/foo/bar?q=foo%20&amp;bar=x+y#frag"),
                (" ", "%20"), ("%7c", "%7c"), ("%7C", "%7C"), ("%2", "%252"), ("%", "%25"), ("%z", "%25z"),
                ("/foo|bar/%5c\u1234", "/foo%7cbar/%5c%e1%88%b4")]:
    assert normalise(B(x)) == B(want), x
assert component(B(ALL)) == B("%00%01%02%03%04%05%06%07%08%09%0a%0b%0c%0d%0e%0f%10%11%12%13%14%15%16%17%18%19%1a%1b%1c%1d%1e%1f"
    "%20%21%22%23%24%25%26%27%28%29%2a%2b%2c-.%2f0123456789%3a%3b%3c%3d%3e%3f%40ABCDEFGHIJKLMNOPQRSTUVWXYZ%5b%5c%5d%5e_"
    "%60abcdefghijklmnopqrstuvwxyz%7b%7c%7d~%7f%c2%a0%c4%80%e2%80%a8%e2%80%a9%ef%bb%bf%f0%9d%84%9e")
NORMALISED = ("%00%01%02%03%04%05%06%07%08%09%0a%0b%0c%0d%0e%0f%10%11%12%13%14%15%16%17%18%19%1a%1b%1c%1d%1e%1f"
    "%20!%22#$%25&amp;%27%28%29*+,-./0123456789:;%3c=%3e?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[%5c]%5e_"
    "%60abcdefghijklmnopqrstuvwxyz%7b%7c%7d~%7f%c2%a0%c4%80%e2%80%a8%e2%80%a9%ef%bb%bf%f0%9d%84%9e")
assert normalise(B(ALL)) == B(NORMALISED) and url(B(ALL)) == (B(NORMALISED), False)
assert url(B(ALL[48:])) == (INVALID_URL, True) and url(B(ALL[32:])) == (B(NORMALISED[96:]), False)
assert json_string(B("a\"\\\n\x01<>&\u2028\u2029\u00e9")) == B(r'"a\"\\\n\u0001\u003c\u003e\u0026\u2028\u2029\u00e9"'.replace("\\u00e9", "\u00e9")), json_string(B("a\"\\\n\x01<>&\u2028\u2029\u00e9"))
CLASSES = [("html/template's url_test.go vectors", VECTORS), ("each byte from 0x00 to 0x7F alone", BYTES), ("each byte from 0x00 to 0x7F between letters", BETWEEN),
           ("characters of 2, 3 and 4 bytes, U+FFFD, U+2028 and U+2029", MULTI), ("the empty string", [""]),
           ("% with 0, 1 and 2 hex digits, in both cases", PERCENT), ("schemes", SCHEMES),
           ("non-ASCII lookalikes of schemes and colons", LOOKALIKES)]
IS = [0, 7, -1, -7, 2**53 - 1, 2**53, -2**53, -2**53 - 1, 2**63 - 1, -2**63]
NS = [0, 7, 2**53 - 1, 2**53, 2**64 - 1]
MIXED = ["<a href=\"x\">&'</a>", "javascript:alert(1)", "/a b?c=d&e#f", "%41%zz", "\u0000\u001b", "é ", ".hidden", ""]
TRUSTED = ["<b>&amp;</b>", "javascript:x", "/a b?c=\"d\"&e"]

primary = [
    ("text", loop_set("text", [("ss", "<p>", "</p>", "text")]), "ss", "known"),
    ("verbatim, html in element content", loop_set("verbatim-html", [("hs", "<div>", "</div>", "verbatim")]), "hs", "known"),
    ("verbatim, a string in text mode", loop_set("verbatim-text-mode", [("ss", "[", "]", "verbatim")], result="string"), "ss", "known"),
    ("url", loop_set("url", [("ss", "<a href=\"", "\">.</a>", "url")]), "ss", "known"),
    ("normalise, a url at a URL's start", loop_set("normalise-url", [("us", "<a href=\"", "\">.</a>", "normalise")]), "us", "known"),
    ("normalise, a resource_url at a resource URL's start", loop_set("normalise-resource-url", [("rs", "<script src=\"", "\"></script>", "normalise")]), "rs", "known"),
    ("component", loop_set("component", [("ss", "<a href=\"/p/", "\">.</a>", "component")]), "ss", "known"),
    ("resource component", loop_set("resource-component", [("ss", "<script src=\"/static/", "\"></script>", "resourceComponent")]), "ss", "known"),
]
for label, s, g, made in primary:
    for cl, xs in CLASSES:
        case("%s: %s" % (label, cl), s, {g: xs}, made)
for cl, xs in CLASSES:
    case("Html.escape into element content: %s" % cl, primary[1][1], {"hs": xs}, "escape")
for cl, xs in CLASSES:
    case("Url.sanitize at a URL's start: %s" % cl, primary[4][1], {"us": xs}, "sanitize")

for label, src in [("text", ("<p>", "</p>", "text", "html")), ("verbatim, text mode", ("[", "]", "verbatim", "string")),
                   ("url", ("<a href=\"", "\">.</a>", "url", "html")), ("component", ("<a href=\"/p/", "\">.</a>", "component", "html")),
                   ("resource component", ("<script src=\"/static/", "\"></script>", "resourceComponent", "html"))]:
    pre, post, esc, result = src
    s = loop_set(label.split(",")[0].replace(" ", "-") + "-integers" + ("-text-mode" if result == "string" else ""),
                 [("is", pre, post, esc), ("ns", pre, post, esc)], result=result)
    case("%s: int and uint extremes, negative" % label, s, {"is": IS, "ns": NS})

def text_groups(pre, post, html=False):
    gs = [("ss", pre, post, "text"), ("is", pre, post, "text"), ("ns", pre, post, "text"), ("us", pre, post, "text"), ("rs", pre, post, "text")]
    if html:
        gs.append(("hs", "<div>", "</div>", "verbatim"))
    return gs
VALS = {"ss": MIXED, "is": [-1, 2**53], "ns": [2**64 - 1], "hs": TRUSTED, "us": TRUSTED, "rs": TRUSTED}
def state(label, name, groups, before="", after=""):
    s = loop_set(name, groups, before, after)
    case(label, s, {g: VALS[g] for g in dict.fromkeys(h[0] for h in groups)})

state("element content", "element-content", text_groups("<p>", "</p>", html=True))
state("element content inside svg", "svg-content", text_groups("<text>", "</text>"), "<svg>", "</svg>")
state("element content inside math", "math-content", text_groups("<mi>", "</mi>"), "<math>", "</math>")
state("element content inside select", "select-content", text_groups("<option>", "</option>"), "<select>", "</select>")
state("element content inside noscript", "noscript-content", text_groups("<p>", "</p>"), "<noscript>", "</noscript>")
state("element content inside template", "template-content", text_groups("<p>", "</p>", html=True), "<template>", "</template>")
state("title content", "title", text_groups("[", "]"), "<title>", "</title>")
state("textarea content", "textarea", text_groups("[", "]"), "<textarea>", "</textarea>")
for el in ["title", "textarea", "desc", "foreignObject"]:
    state("%s content inside svg, text only" % el, "svg-" + el.lower(), text_groups("[", "]"), "<svg><%s>" % el, "</%s></svg>" % el)
for el in ["mi", "mo", "mn", "ms", "mtext", "annotation-xml"]:
    state("%s content inside math, text only" % el, "math-" + el, text_groups("[", "]"), "<math><%s>" % el, "</%s></math>" % el)
state("a double-quoted attribute value", "attribute-double-quoted", text_groups("<p class=\"", "\">.</p>"))
state("a single-quoted attribute value", "attribute-single-quoted", text_groups("<p title='", "'>.</p>"))
for attr in ["data-note", "aria-label", "value", "alt", "xml:lang"]:
    state("a plain attribute value: %s" % attr, "attribute-" + attr.replace(":", "-"), text_groups("<p %s=\"" % attr, "\">.</p>"))
state("a plain attribute value inside svg", "attribute-in-svg", text_groups("<rect class=\"", "\"/>"), "<svg>", "</svg>")
state("a plain attribute value inside math", "attribute-in-math", text_groups("<mi class=\"", "\">.</mi>"), "<math>", "</math>")
state("a plain attribute value inside select", "attribute-in-select", text_groups("<option value=\"", "\">.</option>"), "<select>", "</select>")
state("a plain attribute value inside noscript", "attribute-in-noscript", text_groups("<p title=\"", "\">.</p>"), "<noscript>", "</noscript>")

def url_groups(el, attr, end, rel=""):
    pre = "<%s %s%s=\"" % (el, rel, attr)
    later = "<%s %s%s=\"/p/" % (el, rel, attr)
    return [("ss", pre, "\">" + end, "url"), ("is", pre, "\">" + end, "url"), ("ns", pre, "\">" + end, "url"),
            ("us", pre, "\">" + end, "normalise"), ("rs", pre, "\">" + end, "normalise"),
            ("ss", later, "\">" + end, "component"), ("is", later, "\">" + end, "component"), ("ns", later, "\">" + end, "component")]
for attr in ["href", "src", "action", "formaction", "cite", "poster", "background", "data", "manifest", "icon", "longdesc",
             "usemap", "profile", "classid", "lowsrc", "itemuri", "avatarurl", "data-href", "xlink:href"]:
    state("a URL attribute: %s" % attr, "url-attribute-" + attr.replace(":", "-"), url_groups("a", attr, ".</a>"))
inert = "alternate author bookmark canonical help license me next prev search"
state("link href with a rel that loads nothing", "url-attribute-link-inert-rel", url_groups("link", "href", "", "rel=\"%s\" " % inert))

def resource_groups(el, attr, end, origin="/static/"):
    pre = "<%s %s=\"" % (el, attr)
    return [("rs", pre, "\">" + end, "normalise"), ("ss", pre + origin, "\">" + end, "resourceComponent"),
            ("is", pre + origin, "\">" + end, "resourceComponent"), ("ns", pre + origin, "\">" + end, "resourceComponent")]
for label, name, el, attr, end, before, after in [
        ("script src", "script-src", "script", "src", "</script>", "", ""),
        ("script href", "script-href", "script", "href", "</script>", "", ""),
        ("link href", "link-href", "link", "href", "", "", ""),
        ("iframe src", "iframe-src", "iframe", "src", "</iframe>", "", ""),
        ("embed src", "embed-src", "embed", "src", "", "", ""),
        ("object data", "object-data", "object", "data", "</object>", "", ""),
        ("object codebase", "object-codebase", "object", "codebase", "</object>", "", ""),
        ("base href", "base-href", "base", "href", "", "", ""),
        ("an a href inside svg", "svg-a-href", "a", "href", "<text>.</text></a>", "<svg>", "</svg>"),
        ("an image xlink:href inside svg", "svg-image-xlink-href", "image", "xlink:href", "</image>", "<svg>", "</svg>"),
        ("a src inside svg", "svg-src", "rect", "src", "</rect>", "<svg>", "</svg>"),
        ("an href inside math", "math-href", "mi", "href", ".</mi>", "<math>", "</math>")]:
    state("a resource URL attribute: %s" % label, "resource-attribute-" + name, resource_groups(el, attr, end), before, after)
state("a resource URL attribute: link href with a rel that loads", "resource-attribute-link-stylesheet",
      [("rs", "<link rel=\"canonical stylesheet\" href=\"", "\">", "normalise"), ("ss", "<link rel=\"canonical stylesheet\" href=\"/static/", "\">", "resourceComponent")])
state("a resource URL attribute: script src after an https origin", "resource-attribute-script-https",
      [("ss", "<script src=\"https://cdn.example:443/", "\"></script>", "resourceComponent")])

def json_set(name, expr, globals_, type_="application/json"):
    before = "<script type=\"%s\">" % type_
    add_set(name, globals_, before + "{{ %s }}</script>" % expr)
    return name, before, len(before) + 4
def json_case(label, name, globals_, value_bytes, error=None):
    n, before, col = name
    c = {"name": label, "set": n, "globals": globals_, "entry": "main"}
    if error:
        c["error"] = "%s:2:%d: %s" % (SOURCE, col, error)
    else:
        c["output"] = (B(before) + value_bytes + b"</script>").decode()
    cases.append(c)
def jlist(items): return b"[" + b",".join(items) + b"]"
js = json_set("json", "ss", {"ss": "shop.names"})
for cl, xs in CLASSES:
    json_case("json: strings, %s" % cl, js, [{"name": "ss", "type": "shop.names", "value": xs}], jlist([json_string(B(x)) for x in xs]))
for label, type_ in [("application/ld+json", "application/ld+json"), ("its type in another ASCII case, with whitespace around it", " Application/JSON\t")]:
    n = json_set("json-type-" + label.split()[0].replace("/", "-").replace("+", "-"), "ss", {"ss": "shop.names"}, type_)
    json_case("json: a script of type %s" % label, n, [{"name": "ss", "type": "shop.names", "value": MIXED}], jlist([json_string(B(x)) for x in MIXED]))
json_case("json: int extremes", json_set("json-counts", "is", {"is": "shop.counts"}), [{"name": "is", "type": "shop.counts", "value": IS}], jlist([json_int(i) for i in IS]))
json_case("json: uint extremes", json_set("json-unsigneds", "ns", {"ns": "shop.unsigneds"}), [{"name": "ns", "type": "shop.unsigneds", "value": NS}], jlist([json_int(i) for i in NS]))
FS = [0.0, -0.0, 1.0, -2.5, 1.5e-7, 1e-7, 1e21, 1e20, 5e-324, 2.2250738585072014e-308, 1.7976931348623157e308,
      9007199254740991.0, 9007199254740992.0, 9007199254740994.0, 0.1, 894558287779710.25, 123456789012345680000.0]
jf = json_set("json-floats", "fs", {"fs": "shop.floats"})
json_case("json: doubles, subnormal, at 2^53 and -0", jf, [{"name": "fs", "type": "shop.floats", "value": FS}], jlist([json_float(x) for x in FS]))
json_case("json: a double that is NaN", jf, [{"name": "fs", "type": "shop.floats", "value": [1.0, "NaN"]}], b"", error="JSON has no NaN or infinity")
GS = [0.1, 32558.3125, 16777217.0, -0.0, 1e-45, 3.4028234663852886e38]
json_case("json: doubles from f32", json_set("json-singles", "w.samples", {"w": "shop.wave"}), [{"name": "w", "type": "shop.wave", "value": {"samples": GS}}], jlist([json_float(f32(x)) for x in GS]))
RANKS = {"10": "b", "-1": "<a>", "2": " "}
json_case("json: a map with int keys", json_set("json-ranks", "m", {"m": "shop.ranks"}), [{"name": "m", "type": "shop.ranks", "value": RANKS}],
          b"{" + b",".join(b'"%d":%s' % (k, json_string(B(RANKS[str(k)]))) for k in sorted(int(k) for k in RANKS)) + b"}")
json_case("json: an empty map", ("json-ranks", "<script type=\"application/json\">", 0), [{"name": "m", "type": "shop.ranks", "value": {}}], b"{}")
json_case("json: a map with bool keys and optional values", json_set("json-switches", "w", {"w": "shop.switches"}), [{"name": "w", "type": "shop.switches", "value": {"true": 1, "false": None}}], b'{"false":null,"true":1}')
NESTED = [["a", None], [], [None, "</script>"]]
json_case("json: nested lists and optionals", json_set("json-nested", "nn", {"nn": "shop.nested"}), [{"name": "nn", "type": "shop.nested", "value": NESTED}],
          jlist([jlist([b"null" if x is None else json_string(B(x)) for x in l]) for l in NESTED]))
json_case("json: an object with an f64 NaN, through the JSON codec", json_set("json-point", "pt", {"pt": "shop.point"}),
          [{"name": "pt", "type": "shop.point", "value": {"x": "NaN", "y": 0.1, "label": "</script> "}}],
          script(b'{"x":"NaN","y":0.1,"label":"</script>' + " ".encode() + b'"}'))
for label, name, expr, want in [
        ("a built map with bool keys, a list of numbers and an empty map", "json-built-bool-keys", "{true: [1, 2.5, -0.0], false: [{}, {'a': 1}][0]}", b'{"false":{},"true":[1,2.5,-0]}'),
        ("a built map with int keys", "json-built-int-keys", "{2: 'b', -1: 'a', 10: '<&>'}", b'{"-1":"a","2":"b","10":"\\u003c\\u0026\\u003e"}'),
        ("optionals with and without a value", "json-optionals", "[optional.of('a'), optional.none()]", b'["a",null]'),
        ("an optional of none", "json-optional-of-none", "optional.of([optional.none(), optional.of(1)][0])", b"null"),
        ("an empty list and map, nested", "json-empty", "[[1].filter(x, false), [{}, {'a': 1}][0], [[1].filter(x, false)]]", b"[[],{},[[]]]")]:
    json_case("json: %s" % label, json_set(name, expr, {}), [], want)
for g, t, kind in [("hs", "list(html)", "html"), ("us", "list(url)", "url"), ("rs", "list(resource_url)", "resource_url")]:
    json_case("json: %s values as strings" % kind, json_set("json-" + kind.replace("_", "-"), g, {g: t}),
              [{"name": g, "type": t, "value": [{"known": x} for x in TRUSTED]}], jlist([json_string(B(x)) for x in TRUSTED]))

NOHOLE = []
for attr in ["srcdoc", "srcset", "imagesrcset", "ping", "integrity", "sandbox", "allow", "csp", "http-equiv", "charset", "is",
             "attributename", "@click", ":href", "onload", "data-onclick", "xmlns", "xmlns:x", "x-data", "v-bind", "ng-click",
             "hx-on", "hx-on:click", "hx-vals", "hx-headers", "data-hx-vals", "data-xml:lang", "data-x:href",
             "hx-vars", "hx-request", "hx-trigger", "hx-sse", "hx-ws", "data-bind", "script", "data-script", "ng:show", "wire:click"]:
    NOHOLE.append((attr, "<p %s=\"{{ s }}\">.</p>" % attr))
for el, attr in [("script", "type"), ("link", "type"), ("object", "type"), ("embed", "type"), ("link", "rel"), ("link", "as")]:
    end = "</%s>" % el if el in ("script", "object") else ""
    NOHOLE.append(("%s %s" % (el, attr), "<%s %s=\"{{ s }}\">%s" % (el, attr, end)))
for el in ["set", "animatemotion", "animatetransform"]:
    NOHOLE.append(("any attribute of %s" % el, "<svg><%s class=\"{{ s }}\"/></svg>" % el))
import re
for label, src in NOHOLE:
    name = "no-hole-" + label.replace(" ", "-").replace(":", "-").replace("@", "at-")
    add_set(name, {"s": "shop.text"}, src)
    el, attr = re.search(r"<(\w+) (\S+)=\"\{\{", src).groups()
    error = "%s:2:%d: {{ }} can't be in attribute %s of <%s>" % (SOURCE, src.index("{{") + 4, attr, el)
    cases.append({"name": "rejected: a hole in attribute %s" % label, "set": name, "globals": [{"name": "s", "type": "shop.text", "value": "x"}], "entry": "main", "error": error})

doc = {"schemas": {"shop": "schemas/shop.json"}, "sets": sets, "cases": cases}
write(P, doc)
print(len(sets), "sets", len(cases), "cases")
