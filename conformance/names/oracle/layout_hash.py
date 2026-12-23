"""Writes the hashes of layout-hash.json, from spec/layout.md Layout hash alone and no runtime."""
import hashlib, json, pathlib

SUITE = pathlib.Path(__file__).parent.parent / "layout-hash.json"
PRIMITIVE = "bool s8 u8 s16 u16 s32 u32 s64 u64 f32 f64 char string".split()
KINDS = PRIMITIVE + "list record tuple variant enum option result map flags box rule".split()


def sha256(text):
    return hashlib.sha256(text.encode()).hexdigest()


class Schemas:
    """Documents by package name. A type is its schema's package name and the path of its
    expression there."""

    def __init__(self, docs):
        self.docs = docs
        self.hashes = {}

    def expression(self, t):
        package, path = t
        e = self.docs[package]
        for key in path:
            e = e[key]
        return {"$type": e} if isinstance(e, str) else e

    def end(self, t):
        """The data type that t's references end at."""
        while (kind := self.expression(t)["$type"]) not in KINDS:
            package, name = t[0], kind
            if "." in name:
                alias, name = name.split(".")
                package = self.docs[package]["$use"][alias]
            t = (package, (name,))
        return t

    def line(self, t):
        """The words of data type t's line after its kind: each a name and a type, or None for
        either."""
        (package, path), e = t, self.expression(t)
        part = lambda *keys: self.end((package, path + keys))
        members = [k for k in e if not k.startswith("$")]
        match e["$type"]:
            case "list":
                length = [] if e.get("len") is None else [(str(e["len"]), None)]
                return length + [(None, part("of"))]
            case "option" | "box":
                return [(None, part("of"))]
            case "map":
                return [(None, part("key")), (None, part("value"))]
            case "tuple":
                return [(None, part("items", i)) for i in range(len(e["items"]))]
            case "record" | "variant":
                return [(k, None if e[k] is None else part(k)) for k in members]
            case "result":
                return [(k, None if e.get(k) is None else part(k)) for k in ("ok", "error")]
            case "enum":
                return [(k, None) for k in e["cases"]]
            case "flags":
                return [(k, None) for k in e["flags"]]
        return []

    def reach(self, t):
        """Every type t's line leads to, t only if it leads back to itself."""
        seen, todo = set(), [t]
        while todo:
            for _, u in self.line(todo.pop()):
                if u and u not in seen:
                    seen.add(u)
                    todo.append(u)
        return seen

    def hash(self, t):
        """The layout hash of data type t."""
        if t in self.hashes:
            return self.hashes[t]
        reached = self.reach(t)
        cycle = {u for u in reached if t in self.reach(u)}
        numbers = [t]
        if cycle:
            numbers = [min((u for u in cycle if len(u[1]) == 1), key=lambda u: u[1][0].encode())]
        text = "layout 1\n"
        for u in numbers:
            words = [self.expression(u)["$type"]]
            for name, v in self.line(u):
                if v is None:
                    words.append(name)
                    continue
                kind = self.expression(v)["$type"]
                if kind in PRIMITIVE:
                    word = kind
                elif v in cycle:
                    if v not in numbers:
                        numbers.append(v)
                    word = f"@{numbers.index(v)}"
                else:
                    word = self.hash(v)
                words.append(f"{name}:{word}" if name else word)
            text += " ".join(words) + "\n"
        h = sha256(text)
        for n, u in enumerate(numbers):
            self.hashes[u] = sha256(f"{h} {n}\n") if cycle else h
        return self.hashes[t]


def hashes(case):
    """Each declaration's layout hash, by name in byte order."""
    docs = {package: json.loads(doc) for package, doc in case.get("imports", {}).items()}
    docs[""] = json.loads(case["schema"])
    s = Schemas(docs)
    out = {}
    for name in sorted((k for k in docs[""] if not k.startswith("$")), key=str.encode):
        t = ("", (name,))
        rule = s.expression(t)["$type"] == "rule"
        out[name] = "0" * 64 if rule else s.hash(s.end(t))
    return out


if __name__ == "__main__":
    cases = json.loads(SUITE.read_text())["cases"]
    lines = [json.dumps({**c, "hashes": hashes(c)}, separators=(",", ":"), ensure_ascii=False) for c in cases]
    SUITE.write_text('{"cases": [\n' + ",\n".join(lines) + "\n]}\n")
