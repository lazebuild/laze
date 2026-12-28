"""A reference model of spec/cbor.md, from the text of the specs alone and no runtime.

    t = Schemas(document, imports).type("item")
    encode(t, value, "map"), encode(t, value, "array"), decode(t, data)
    from_json(t, text), to_json(t, value)

A value of each kind in Python:

    bool, integer kinds, char, string    bool, int, str, str
    f32, f64                             int, the bits of the float
    list                                 list, or bytes for a list of u8
    record, tuple                        tuple of the fields
    variant, result                      Case(index, payload)
    enum, flags                          int, the index or the bits
    option                               None or Some(value)
    map                                  Map of the (key, value) pairs, in key order
    box                                  the value that it holds

The model has no arena, so only a string fails `too_large`. from_json takes only valid JSON of the type.
"""
import base64, json, math, struct
from collections import namedtuple
from decimal import Decimal
from fractions import Fraction
from functools import cached_property

Case = namedtuple("Case", "case payload")
Some = namedtuple("Some", "value")
Map = namedtuple("Map", "entries")

INTS = {f"{s}{n}": (-(1 << n - 1), (1 << n - 1) - 1) if s == "s" else (0, (1 << n) - 1)
        for s in "su" for n in (8, 16, 32, 64)}
KINDS = {*INTS, "bool", "f32", "f64", "char", "string", "list", "record", "tuple", "variant", "enum", "option",
         "result", "map", "flags", "box", "trusted"}
MAX_LEVEL = 64
MAX_SIZE = (1 << 28) - 1

class Error(Exception):
    """A code, an offset, which is None from encode, and a pointer."""
    code, offset, pointer = (property(lambda e, i=i: e.args[i]) for i in range(3))

# Schemas

class Schemas:
    """A schema document, and the documents of the packages that it and its imports use, by name."""

    def __init__(self, document, imports={}):
        self.documents, self.types = {**imports, None: document}, {}

    def type(self, e, package=None):
        """The type of a type expression, with its references followed."""
        e = {"$type": e} if isinstance(e, str) else e
        while e["$type"] not in KINDS:
            alias, _, name = e["$type"].rpartition(".")
            if alias:
                package = self.documents[package]["$use"][alias]
            e = self.documents[package][name]
            e = {"$type": e} if isinstance(e, str) else e
        key = e["$type"] if len(e) == 1 else id(e)
        if key not in self.types:
            self.types[key] = Type(e, lambda x: x and self.type(x, package))
        return self.types[key]

class Type:
    """A data type. `parts` has the (JSON name, type) of each field, item, case or flag."""

    def __init__(self, e, resolve=None):
        self.e, self.resolve = e, resolve
        self.kind, self.len, self.json = e["$type"], e.get("len"), e.get("$json") or {}

    of = cached_property(lambda t: t.resolve(t.e["of"]))
    is_bytes = cached_property(lambda t: t.kind == "list" and t.of.kind == "u8")
    is_entries = cached_property(lambda t: t.kind == "list" and bool(t.json.get("entries")))
    # The (key type, value type) of a map, or of the elements of an `entries` list.
    entry = cached_property(lambda t: (t.resolve(t.e["key"]), t.resolve(t.e["value"])) if t.kind == "map"
                            else tuple(p for _, p in unboxed(t.of).parts))
    names = cached_property(lambda t: [k for k in t.e if k[0] != "$"])
    fallback = cached_property(lambda t: t.names.index(t.json["fallback"]) if t.json.get("fallback") else None)
    rest = cached_property(lambda t: next((i for i, (name, _) in enumerate(t.parts) if name == "..."), None))
    # JSON name to index, without the `...` field and the fallback case.
    index = cached_property(lambda t: {p[0]: i for i, p in enumerate(t.parts) if i not in (t.rest, t.fallback)})

    @cached_property
    def parts(self):
        e = self.e
        if self.kind in ("enum", "flags"):
            return [(name, None) for name in e["cases" if self.kind == "enum" else "flags"]]
        if self.kind == "tuple":
            return [(None, self.resolve(x)) for x in e["items"]]
        if self.kind == "result":
            return [(name, self.resolve(e.get(name))) for name in ("ok", "error")]
        json = lambda x: isinstance(x, dict) and x.get("$json") or {}
        return [(json(e[name]).get("name", name), self.resolve(e[name])) for name in self.names]

    @cached_property
    def height(self):
        """The most levels that a value spans without following a pointer or a payload."""
        if self.kind in ("record", "tuple"):
            return 1 + max((p.height for _, p in self.parts), default=0)
        if self.kind == "list" and self.len:
            return 1 + self.of.height
        return int(self.kind in ("list", "map", "variant", "result", "flags"))

    @cached_property
    def classes(self):
        """The case that each JSON class selects in an untagged variant."""
        def of(t):
            t = t and unboxed(t)
            if t and t.kind == "list":
                return "text" if t.json.get("base64") else "map" if t.is_entries else "array"
            return {"bool": "bool", "char": "text", "string": "text", "enum": "text", "record": "map",
                    "map": "map"}.get(t.kind, "number") if t else "null"
        return {of(p): i for i, (_, p) in enumerate(self.parts)}

def unboxed(t):
    while t.kind == "box":
        t = t.of
    return t

def is_option(t):
    return unboxed(t).kind == "option"

def key_text(key):
    return str(key).lower() if isinstance(key, bool) else str(key)

def member(pointer, key):
    return f"{pointer}/{key_text(key).replace('~', '~0').replace('/', '~1')}"

# Floats

class Float(namedtuple("Float", "kind bits")):
    """A float of a width: f16, f32 or f64."""

    def number(self):
        size, code = {"f16": (2, ">e"), "f32": (4, ">f"), "f64": (8, ">d")}[self.kind]
        return struct.unpack(code, self.bits.to_bytes(size))[0]

def float_bits(kind, x):
    """The bits of the float of `kind` that is nearest to x, the even one of two. None if a finite x
    rounds to an infinity."""
    pack = lambda f: int.from_bytes(struct.pack(">f" if kind == "f32" else ">d", f))
    if isinstance(x, float) and not math.isfinite(x):
        return pack(x) if math.isinf(x) else 0x7FC00000 if kind == "f32" else 0x7FF8000000000000
    digits, least = (24, -149) if kind == "f32" else (53, -1074)
    m = abs(Fraction(x))
    e = max(least, m.numerator.bit_length() - m.denominator.bit_length() - digits)
    e += m >= Fraction(2) ** (digits + e)
    try:
        f = math.ldexp(round(m / Fraction(2) ** e), e)  # round takes the even one, and ldexp is exact.
        return pack(-f if str(x)[0] == "-" else f)
    except OverflowError:
        return None

def float_text(f):
    """The JSON of a float: the shortest digits that read back, as Number::toString writes them."""
    x = f.number()
    if not math.isfinite(x):
        return '"NaN"' if math.isnan(x) else '"Infinity"' if x > 0 else '"-Infinity"'
    sign, m = "-" if math.copysign(1, x) < 0 else "", abs(Fraction(x))
    if m == 0:
        return sign + "0"
    point = math.floor(math.log10(m)) + 1  # Where the decimal point is, after the first digit or later.
    for k in range(1, 19):
        unit = Fraction(10) ** (point - k)
        near = [d for d in (m // unit, m // unit + 1) if float_bits(f.kind, d * unit) == float_bits(f.kind, m)]
        if near:
            break
    d = str(min(near, key=lambda d: (abs(d * unit - m), d % 2)))
    n, d = point + len(d) - k, d.rstrip("0")
    if len(d) <= n <= 21:
        return sign + d + "0" * (n - len(d))
    if -6 < n <= 21:
        return sign + (d[:n] + "." + d[n:] if n > 0 else "0." + "0" * -n + d)
    return sign + d[0] + ("." + d[1:] if len(d) > 1 else "") + f"e{n - 1:+d}"

# Encoding. A value becomes a tree of None, bool, int, Float, str, bytes, list and Members, in the form
# "map", "array" or "json", which is the map form with other scalars. The tree is then written.

Members = namedtuple("Members", "pairs")

def tree(t, v, form, pointer="", payload=False):
    """The tree of v. The `payload` of an untagged variant has the map form in every form."""
    kind, named = t.kind, form != "array" or payload
    if kind == "trusted":
        raise Error("unrepresentable", None, pointer)
    if kind in ("f32", "f64"):
        return Float(kind, v)
    if kind in ("s64", "u64") and form == "json" and abs(v) >= 1 << 53:
        return str(v)
    if kind == "box":
        return tree(t.of, v, form, pointer, payload)
    if kind == "option":
        x = v and tree(t.of, v.value, form, pointer)
        if v and x is None:
            raise Error("unrepresentable", None, pointer)
        return x
    if t.is_bytes:
        return v if form != "json" else base64_text(v, t.json["base64"]) if t.json.get("base64") else list(v)
    if kind == "map" or t.is_entries and named:
        return Members(entry_members(t, v, form, pointer))
    if kind == "list":
        return [tree(t.of, x, form, f"{pointer}/{i}") for i, x in enumerate(v)]
    if kind == "record" and named:
        return Members(record_members(t, v, form, pointer))
    if kind in ("tuple", "record"):
        if kind == "record":
            while v and v[-1] is None and is_option(t.parts[len(v) - 1][1]):
                v = v[:-1]
        return [tree(p, x, form, f"{pointer}/{i}") for i, ((_, p), x) in enumerate(zip(t.parts, v))]
    if kind == "enum":
        return t.parts[v][0] if named else v
    if kind == "flags":
        return [name for i, (name, _) in enumerate(t.parts) if v >> i & 1] if named else v
    if kind in ("variant", "result"):
        return variant_tree(t, v, form, pointer)
    return v

def entry_members(t, v, form, pointer, names=()):
    """The members of a map or an `entries` list. Those of a `...` field have the `names` of the record beside
    them."""
    entries, keys, pairs = v.entries if t.kind == "map" else v, set(), []
    for key, _ in entries:
        if key in keys:
            raise Error("duplicate_key", None, member(pointer, key))
        keys.add(key)
    for key, x in entries:
        if key in names:
            raise Error("duplicate_key", None, member(pointer, key))
        pairs.append((key_text(key) if form == "json" else key, tree(t.entry[1], x, form, member(pointer, key))))
    return pairs

def record_members(t, v, form, pointer, tag=None):
    """The members of a record, which may be in the map of a variant that has a `tag`."""
    pairs = []
    for i, ((name, p), x) in enumerate(zip(t.parts, v)):
        if i == t.rest:
            pairs += entry_members(unboxed(p), x, form, pointer, {*t.index, tag})
        elif x is not None or not is_option(p):
            pairs.append((name, tree(p, x, form, member(pointer, name))))
    return pairs

def variant_tree(t, v, form, pointer):
    (name, p), tag = t.parts[v.case], t.json.get("tag")
    if t.json.get("untagged"):
        if form != "json" and p and unboxed(p).is_bytes and v.case != bytes_case(t):
            return list(v.payload)
        x = p and tree(p, v.payload, form, pointer, payload=True)
        # JSON would write these as strings, which the payload's kind does not read back.
        if form == "json" and (isinstance(x, Float) and not math.isfinite(x.number())
                               or isinstance(x, str) and unboxed(p).kind in ("s64", "u64") and "text" in t.classes):
            raise Error("unrepresentable", None, pointer)
        return x
    if form == "array":
        return [v.case, tree(p, v.payload, form, pointer + "/1")] if p else v.case
    if not tag:
        return Members([(name, p and tree(p, v.payload, form, member(pointer, name)))])
    if v.case == t.fallback:
        name = v.payload[unboxed(p).index[tag]]
        if name in t.index:
            raise Error("unrepresentable", None, pointer)
    pairs = record_members(unboxed(p), v.payload, form, pointer, tag) if p else []
    pairs = [(key, x) for key, x in pairs if key != tag]  # The field of a fallback case that holds the name.
    return name if t.json.get("shorthand") and not pairs else Members([(tag, name)] + pairs)

def bytes_case(t):
    """The case of an untagged variant that a byte string selects."""
    text = t.classes.get("text")
    return text if text is not None and unboxed(t.parts[text][1]).is_bytes else t.classes.get("array")

def cbor_bytes(x):
    def head(major, n):
        if n < 24:
            return bytes([major << 5 | n])
        size = next(i for i in range(4) if n < 1 << (8 << i))
        return bytes([major << 5 | 24 + size]) + n.to_bytes(1 << size)
    if x is None or isinstance(x, bool):
        return b"\xf6" if x is None else b"\xf5" if x else b"\xf4"
    if isinstance(x, int):
        return head(0, x) if x >= 0 else head(1, -1 - x)
    if isinstance(x, Float):
        return b"\xfa" + x.bits.to_bytes(4) if x.kind == "f32" else b"\xfb" + x.bits.to_bytes(8)
    if isinstance(x, bytes):
        return head(2, len(x)) + x
    if isinstance(x, str):
        return head(3, len(x.encode())) + x.encode()
    if isinstance(x, Members):
        return head(5, len(x.pairs)) + b"".join(cbor_bytes(key) + cbor_bytes(y) for key, y in x.pairs)
    return head(4, len(x)) + b"".join(map(cbor_bytes, x))

def json_text(x):
    if isinstance(x, Float):
        return float_text(x)
    if isinstance(x, Members):
        return "{" + ",".join(f"{json_text(key)}:{json_text(y)}" for key, y in x.pairs) + "}"
    return "[" + ",".join(map(json_text, x)) + "]" if isinstance(x, list) else json.dumps(x, ensure_ascii=False)

def base64_text(v, option):
    text = (base64.b64encode if "td" in option else base64.urlsafe_b64encode)(v).decode()
    return text.rstrip("=") if option.startswith("raw") else text

# Decoding. A reader gives items in input order, and `read` takes all of one before it asks for the
# next. So the error reported is the first in the input.

class Item:
    """An item whose head has been read. `kind` is null, bool, int, float, text, bytes, array, map, tag
    or other. `value` is a scalar, or the count of the contents, None for an indefinite length."""

    def __init__(self, offset, pointer, kind, value=None):
        self.offset, self.pointer, self.kind, self.value = offset, pointer, kind, value
        self.contents = None  # Of a string that has been read.
        self.passed = set()  # The options, boxes and untagged variants that it has gone through.

    def read(self):
        return self

    def error(self, code):
        return Error(code, self.offset, self.pointer)

class Due(namedtuple("Due", "reader offset pointer")):
    """An item that is due and has not been read."""

    def error(self, code):
        return Error(code, self.offset, self.pointer)

    def read(self):
        return self.reader.item(self.pointer)

class CborReader:
    def __init__(self, data):
        self.data, self.at = data, 0

    def due(self, pointer):
        return Due(self, self.at, pointer)

    def item(self, pointer, string=None):
        """The item that is due. An error in a chunk is one of its `string`."""
        offset = self.at
        syntax = string.error("syntax") if string else Error("syntax", offset, pointer)
        head = self.take(1, syntax)[0]
        major, info = head >> 5, head & 31
        if 28 <= info <= 30 or info == 31 and major in (0, 1, 6, 7):  # Reserved, or a break.
            raise syntax
        n = info if info < 24 else None if info == 31 else int.from_bytes(self.take(1 << info - 24, syntax))
        if major < 7:
            kind = ("int", "int", "bytes", "text", "array", "map", "tag")[major]
            return Item(offset, pointer, kind, -1 - n if major == 1 else n)
        if info == 24 and n < 32:
            raise syntax
        if info > 24:
            return Item(offset, pointer, "float", Float(("f16", "f32", "f64")[info - 25], n))
        return Item(offset, pointer, {20: "bool", 21: "bool", 22: "null", 23: "null"}.get(info, "other"), info == 21)

    def take(self, n, error):
        if len(self.data) - self.at < n:
            raise error
        self.at += n
        return self.data[self.at - n:self.at]

    def string(self, it):
        """The contents of a text or byte string."""
        if it.contents is None:
            it.contents = "" if it.kind == "text" else b""
            size = 0
            for chunk in [it] if it.value is not None else self.contents(it, lambda i: self.item(it.pointer, it)):
                if chunk.kind != it.kind or chunk.value is None:
                    raise it.error("syntax")
                size += chunk.value
                if size > MAX_SIZE:
                    raise it.error("too_large")
                part = self.take(chunk.value, it.error("syntax"))
                try:
                    it.contents += part.decode() if it.kind == "text" else part
                except UnicodeDecodeError:
                    raise it.error("bad_utf8")
        return it.contents

    def contents(self, it, take, pointer=None):
        """take(i) for each i up to the count of `it`, or to its break. `pointer` is of item i if it is due."""
        i = 0
        while i != it.value:
            if it.value is None:
                if self.at == len(self.data):
                    raise Error("syntax", it.offset if it.kind in ("text", "bytes") else self.at,
                                pointer(i) if pointer else it.pointer)
                if self.data[self.at] == 0xFF:
                    self.at += 1
                    return
            yield take(i)
            i += 1

    def items(self, it):
        pointer = lambda i: f"{it.pointer}/{i}"
        return self.contents(it, lambda i: self.due(pointer(i)), pointer)

    def members(self, it, kind, level=0):
        """Each key of a map, and its value, which is due. A key is of `kind`, or any item at `level` if
        kind is None. A key that a pointer cannot hold is then None."""
        def take(_):
            item = self.item(it.pointer)
            if kind and item.kind != {"string": "text", "char": "text", "bool": "bool"}.get(kind, "int"):
                raise item.error("bad_key")
            if item.kind not in ("text", "int", "bool"):
                self.skip(item, level)
                return None, self.due(it.pointer)
            key = self.string(item) if item.kind == "text" else item.value
            if kind == "char" and len(key) != 1:
                raise item.error("bad_key")
            if kind in INTS and not INTS[kind][0] <= key <= INTS[kind][1]:
                raise item.error("out_of_range")
            return key, self.due(member(it.pointer, key))
        return self.contents(it, take)

    def skip(self, it, level):
        """Reads past an item as CBOR only. An array or a map is at `level`."""
        while it.kind == "tag":
            it = self.item(it.pointer)
        if it.kind in ("text", "bytes"):
            self.string(it)
        elif it.kind in ("array", "map"):
            if level > MAX_LEVEL:
                raise it.error("depth_limit")
            for x in self.items(it) if it.kind == "array" else (x for _, x in self.members(it, None, level + 1)):
                self.skip(x.read(), level + 1)

class JsonReader:
    """Parsed JSON, as the items that a CborReader gives. A number is an "int" with a Decimal."""
    at = 0

    def item(self, pointer, x):
        kinds = {type(None): "null", bool: "bool", Decimal: "int", str: "text", list: "array", Members: "map"}
        return Item(0, pointer, kinds[type(x)], x)

    def string(self, it):
        return it.value

    def items(self, it):
        return (self.item(f"{it.pointer}/{i}", x) for i, x in enumerate(it.value))

    def members(self, it, kind, level=0):
        parse = int if kind in INTS else "true".__eq__ if kind == "bool" else str
        return ((parse(key), self.item(member(it.pointer, key), x)) for key, x in it.value.pairs)

    def skip(self, it, level):
        pass

def read_root(r, t, it, level):
    """Reads a value at a region root (layout.md Validation), where the depth is checked."""
    if level + t.height > MAX_LEVEL:
        raise it.error("depth_limit")
    return read(r, t, it, level)

def read(r, t, it, level):
    """The value of type t at an item. `level` counts the levels that the value is in."""
    kind, form, js = t.kind, it.kind, isinstance(r, JsonReader)
    if kind in ("option", "box") or t.json.get("untagged"):
        if t in it.passed:
            raise it.error("wrong_type")
        it.passed.add(t)
    if kind == "option":
        return None if form == "null" else Some(read_root(r, t.of, it, level))
    if kind == "box":
        return read_root(r, t.of, it, level)
    if kind in ("variant", "result"):
        return (read_untagged if t.json.get("untagged") else read_variant)(r, t, it, level)
    if kind == "bool" and form == "bool":
        return it.value
    if kind in INTS and (form == "int" or js or form == "float" and it.value.number().is_integer()):
        x = int(it.value.number() if form == "float" else it.value)
        if not INTS[kind][0] <= x <= INTS[kind][1]:
            raise it.error("out_of_range")
        return x
    if kind in ("f32", "f64") and (form in ("int", "float") or js):
        if form == "float" and it.value.kind == kind:
            return it.value.bits
        x = it.value.number() if form == "float" else float(it.value) if form == "text" else it.value
        bits = float_bits(kind, x)
        if bits is None:
            raise it.error("out_of_range")
        return bits
    if kind in ("string", "char") and form == "text":
        if kind == "char" and len(r.string(it)) != 1:
            raise it.error("wrong_length")
        return r.string(it)
    if t.is_bytes and (form == "bytes" or js and form == "text"):
        v = r.string(it)
        if js:
            v = base64.b64decode(v + "=" * (-len(v) % 4), None if "td" in t.json["base64"] else b"-_")
        if t.len and len(v) != t.len:
            raise it.error("wrong_length")
        return v
    if (kind == "map" or t.is_entries) and form == "map":
        return read_members(r, r.members(it, unboxed(t.entry[0]).kind), level, None, t)[1]
    if kind in ("list", "tuple", "record") and form == "array":
        count, v = t.len if kind == "list" else len(t.parts), []
        for x in r.items(it):
            if len(v) == count:
                raise x.error("wrong_length")
            of = t.of if kind == "list" else t.parts[len(v)][1]
            v.append((read_root if kind == "list" else read)(r, of, x.read(), level + 1))
        if kind == "record":
            return fill(t, dict(enumerate(v)), it)
        if count and len(v) != count:
            raise it.error("wrong_length")
        return bytes(v) if t.is_bytes else v if kind == "list" else tuple(v)
    if kind == "record" and form == "map":
        return read_record(r, t, r.members(it, "string"), it, level)
    if form == "int" and kind in ("enum", "flags") and it.value < 0:
        raise it.error("wrong_type")
    if kind == "enum" and form in ("text", "int"):
        return find(t, r.string(it) if form == "text" else it.value, it)
    if kind == "flags" and form == "int":
        if it.value >= 1 << len(t.parts):
            raise it.error("unknown_case")
        return it.value
    if kind == "flags" and form == "array":
        bits = 0
        for x in map(lambda x: x.read(), r.items(it)):
            if x.kind != "text":
                raise x.error("wrong_type")
            bit = 1 << find(t, r.string(x), x)
            if bits & bit:
                raise x.error("duplicate_flag")
            bits |= bit
        return bits
    raise it.error("wrong_type")

def find(t, case, it):
    """The index of a case or a flag, from its JSON name or its index."""
    i = t.index.get(case) if isinstance(case, str) else case if case < len(t.parts) else None
    if i is None:
        raise it.error("unknown_case")
    return i

def read_members(r, members, level, t, rest, tag=None):
    """The fields of record t, by index, and the entries of `rest`, a map or an `entries` list, that the
    members hold. Both are in `level` levels. The key `tag` holds the case of a variant, and is no field."""
    fields, entries, keys, repeat = {}, [], set(), None
    for key, x in members:
        if key in keys and not repeat:
            repeat = x
        keys.add(key)
        if key == tag:
            r.skip(x.read(), level + 1)
        elif t and key in t.index:
            fields[t.index[key]] = read(r, t.parts[t.index[key]][1], x.read(), level)
        elif not rest:
            raise x.error("unknown_key")
        elif rest.kind == "map":
            entries.append((key, read_root(r, rest.entry[1], x.read(), level + 1)))
        else:
            x = x.read()
            if level + 1 + unboxed(rest.of).height > MAX_LEVEL:
                raise x.error("depth_limit")
            entries.append((key, read(r, rest.entry[1], x, level + 2)))
    if repeat:
        raise repeat.error("duplicate_key")
    order = lambda entry: entry[0].encode() if isinstance(entry[0], str) else entry[0]
    return fields, Map(sorted(entries, key=order)) if rest and rest.kind == "map" else entries

def read_record(r, t, members, it, level, tag=None):
    """A record in the map form."""
    rest = None if t.rest is None else unboxed(t.parts[t.rest][1])
    fields, entries = read_members(r, members, level + 1, t, rest, tag)
    return fill(t, fields if rest is None else {**fields, t.rest: entries}, it)

def fill(t, fields, it):
    """The record of the fields read, by index. Any other field is a none."""
    if any(i not in fields and not is_option(p) for i, (_, p) in enumerate(t.parts)):
        raise it.error("missing_field")
    return tuple(fields.get(i) for i in range(len(t.parts)))

def read_untagged(r, t, it, level):
    i = t.classes.get("number" if it.kind in ("int", "float") else it.kind)
    if it.kind == "bytes":
        i = bytes_case(t)
    if it.kind == "text" and i is None and isinstance(r, JsonReader):
        i = t.classes.get("number")
    if i is None:
        raise it.error("wrong_type")
    p = t.parts[i][1]
    return Case(i, p and read_root(r, p, it, level + 1))

def read_variant(r, t, it, level):
    tag = t.json.get("tag")
    if it.kind == "int" and it.value >= 0:
        i = find(t, it.value, it)
        if t.parts[i][1]:
            raise it.error("wrong_type")
        return Case(i, None)
    if it.kind == "array":
        items = r.items(it)
        index = first(items, it).read()
        if index.kind != "int" or index.value < 0:
            raise index.error("wrong_type")
        i = find(t, index.value, index)
        if not t.parts[i][1]:
            raise it.error("wrong_type")
        v = Case(i, read_root(r, t.parts[i][1], first(items, it).read(), level + 1))
        for x in items:
            raise x.error("wrong_length")
        return v
    if it.kind == "map" and not tag:
        members = r.members(it, "string")
        key, x = first(members, it)
        i = find(t, key, x)
        p, x = t.parts[i][1], x.read()
        if not p and x.kind != "null":
            raise x.error("wrong_type")
        v = Case(i, p and read_root(r, p, x, level + 1))
        for again, x in members:
            raise x.error("duplicate_key" if again == key else "wrong_length")
        return v
    if it.kind == "map":
        name, at = find_tag(r, it, tag, level + 3)
        members = r.members(it, "string")
    elif it.kind == "text" and t.json.get("shorthand"):
        name, at, members = r.string(it), it, [(tag, it)]
    else:
        raise it.error("wrong_type")
    i = t.index.get(name, t.fallback)
    if i is None:
        raise at.error("unknown_case")
    p = t.parts[i][1]
    record = unboxed(p) if p else Type({"$type": "record"})
    if p and level + 1 + record.height > MAX_LEVEL:
        raise it.error("depth_limit")
    fields = read_record(r, record, members, it, level + 1, None if i == t.fallback else tag)
    return Case(i, fields if p else None)

def first(items, it):
    x = next(items, None)
    if x is None:
        raise it.error("wrong_length")
    return x

def find_tag(r, it, tag, level):
    """The text of a map's tag, and its item. The members before it are read past."""
    start = r.at
    for key, x in r.members(it, None, level):
        x = x.read()
        if key == tag:
            if x.kind != "text":
                raise x.error("wrong_type")
            name, r.at = r.string(x), start
            return name, x
        r.skip(x, level)
    raise it.error("missing_field")

# The codec

def encode(t, v, form):
    return cbor_bytes(tree(t, v, form))

def decode(t, data):
    r = CborReader(data)
    v = read_root(r, t, r.item(""), 0)
    if r.at < len(data):
        raise Error("syntax", r.at, "")
    return v

def to_json(t, v):
    return json_text(tree(t, v, "json"))

def from_json(t, text):
    r = JsonReader()
    x = json.loads(text, parse_int=Decimal, parse_float=Decimal, object_pairs_hook=Members)
    return read_root(r, t, r.item("", x), 0)
