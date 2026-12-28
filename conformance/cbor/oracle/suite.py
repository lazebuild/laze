"""Writes the suite of conformance/cbor with the model of cbor.py. Run it after a change of a case here,
of the model, or of conformance/json.
"""
import json, pathlib
from cbor import *

HERE = pathlib.Path(__file__).resolve().parent.parent
JSON = HERE.parent / "json"

def load(directory, suite):
    read = lambda name: json.loads((directory / name).read_text())
    return Schemas(read(suite["schema"]), {k: read(p) for k, p in suite.get("imports", {}).items()})

def write(name, suite, cases):
    head = "".join(f"  {json.dumps(k)}: {json.dumps(suite[k])},\n" for k in ("schema", "imports") if k in suite)
    rows = ",\n".join("    " + json.dumps(c, ensure_ascii=False) for c in cases)
    (HERE / name).write_text(f'{{\n{head}  "cases": [\n{rows}\n  ]\n}}\n')
    print(name, len(cases))

def outcome(f, *args):
    """The hex or the text that f gives, or the error."""
    try:
        x = f(*args)
        return x.hex() if isinstance(x, bytes) else x
    except Error as e:
        offset = {} if e.offset is None else {"offset": e.offset}
        return {"code": e.code, **offset, "pointer": e.pointer}

def value(t, v):
    """The JSON of a value and both of its forms."""
    return {"json": outcome(to_json, t, v), "map": outcome(encode, t, v, "map"), "array": outcome(encode, t, v, "array")}

# The values of the JSON suite.

for path in sorted(JSON.glob("*.json")):
    suite = json.loads(path.read_text())
    if "cases" not in suite:
        continue
    schemas, cases = load(JSON, suite), {}
    for c in suite["cases"]:
        if "output" in c:
            name = c.get("encodeAs", c["type"])
            t = schemas.type(name)
            cases[name, c["output"]] = {"type": name, **value(t, from_json(t, c["output"]))}
    here = lambda name: f"../json/{name}"
    write(path.name, {k: here(v) if isinstance(v, str) else {p: here(f) for p, f in v.items()}
                      for k, v in suite.items() if k in ("schema", "imports")}, cases.values())

# Values that show the forms, from JSON, and from the array form if JSON does not hold them.

VALUES = {
    "item": ['{"id":7,"name":"pen","active":true}'],
    "items": ["[]", '[{"id":7,"name":"pen","active":true},{"id":4294967295,"name":"","active":false}]'],
    "order": ['{"$id":"18446744073709551615","item":{"id":1,"name":"é","active":true}}',
              '{"$id":1,"item":{"id":1,"name":"","active":true},"at":0.5}',
              '{"$id":1,"note":"","item":{"id":1,"name":"","active":true},"gift":{"id":2,"name":"","active":false}}'],
    "sparse": ["{}", '{"f0":1}', '{"f25":24}', '{"f22":0,"f23":1}', "{" + ",".join(f'"f{i}":{i}' for i in range(26)) + "}"],
    "boxOpt": ['{"a":1}', '{"a":1,"f":2}'],
    "tup": ['[1,"a"]'],
    "vU64": ["0", "23", "24", "255", "256", "65535", "65536", "4294967295", '4294967296', '"18446744073709551615"'],
    "vS64": ["-1", "-24", "-25", "-256", "-257", "-65536", "-65537", "-4294967296", "-4294967297", '"-9223372036854775808"'],
    "vF64": ["0", "-0", "1.5", "0.1", "1e+300", '"Infinity"', '"-Infinity"', '"NaN"'],
    "vF32": ["0", "-0", "1.5", "0.1", '"Infinity"', '"NaN"'],
    "vString": ['""', '"a"', '"é😀"', json.dumps("a" * 23), json.dumps("a" * 24), json.dumps("b" * 256)],
    "vChar": ['"a"', '"😀"', '"\\u0000"'],
    "bytes": ["[]", "[0,255]", json.dumps(list(range(24)), separators=(",", ":"))],
    "bytes4": ["[1,2,3,4]"],
    "bools": ["[true,false]"],
    "s16s": ["[-32768,-1,0,23,24,32767]", json.dumps([0] * 24, separators=(",", ":"))],
    "s16x3": ["[-1,0,300]"],
    "u64s": ['[0,"18446744073709551615"]'],
    "f32s": ['[1,"NaN",-0.5]'],
    "f64s": ['[1,"NaN",-0.5]'],
    "chars": ['["a","é"]'],
    "strs": ['["","a","bc"]'],
    "var": ['{"none":null}', '{"num":5}', '{"item":{"id":1,"name":"","active":true}}', '{"the name":"n"}'],
    "res": ['{"ok":1}', '{"error":"no"}'],
    "resNone": ['{"ok":null}', '{"error":null}'],
    "en": ['"a"', '"x"', '"y"'],
    "fl": ["[]", '["x","z"]'],
    "fls": ['[["x"],["y","z"]]'],
    "enFl": ['["c",["x","z"]]'],
    "fl32": ['["b31"]', '["b0","b4","b31"]'],
    "mStr": ["{}", '{"":0,"a":1,"b":2}'],
    "mS8": ['{"-128":true,"-1":false,"0":true,"127":false}'],
    "mU64": ['{"0":"a","18446744073709551615":"b"}'],
    "mBool": ['{"false":1,"true":2}'],
    "mChar": ['{"a":1,"é":2}'],
    "mItem": ['{"1":{"id":1,"name":"a","active":true},"300":{"id":2,"name":"b","active":false}}'],
    "opt": ["null", "7"],
    "optTup": ["null", "[1,2]"],
    "bx": ['{"id":7,"name":"pen","active":true}'],
    "b64": ['""', '"AAEC"'],
    "uv": ["null", "true", "1", '"s"', "[]", '[{"id":1,"name":"","active":true}]', '{"id":1,"name":"","active":true}'],
    "uvs": ['[null,false,2.5,"s",[{"id":1,"name":"","active":true}],{"id":1,"name":"","active":true}]'],
    "ubText": ['"AQI"', "[1,200]", "[]"],
    "ubArray": ['"a"', "[1,200]"],
    "ue": ['"c"', "-5"],
    "um": ['{"a":{"id":1,"name":"","active":true}}'],
    "uen": ['["c","a"]', '{"e":"c","f":["x","z"],"r":{"error":"no"}}'],
    "ufl": ['[["x"],["y","z"]]', '{"k":"c"}'],
    "es": ["{}", '{"b":1,"a":null}'],
    "rest": ['{"name":"n"}', '{"name":"n","a":1,"b":2}'],
    "restEs": ["{}", '{"z":null,"a":1}', '{"z":1,"name":"n"}'],
    "tv": ['{"kind":"a","x":1}', '"b"', '"zap"', '{"kind":"zap","y":1}'],
    "tn": ['{"t":"a","x":1}', '{"t":"b"}'],
    "tr": ['{"t":"a"}', '{"t":"a","x":1}'],
}
ARRAYS = {
    "vF64": ["fb7ff8000000000001", "fbfff0000000000001"],
    "vF32": ["fa7fc00001", "faff800001"],
    "f32s": ["82 fa7f800001 fa3f800000"],
    "es": ["82 82 'a' 01 82 'a' 02", "84 82 'b' 01 82 'b' 02 82 'a' 01 82 'a' 02"],
    "rest": ["82 'n' a1 'name' 01"],
    "restEs": ["81 82 82 'a' 01 81 'a'", "81 81 82 'name' 01"],
    # The last of these, and "tvs", have a second error in what the value at fault holds.
    "tv": ["82 02 82 'a' a0", "82 02 82 'zap' a1 'kind' 01", "82 02 82 'a' a1 'kind' 01"],
    "tvs": ["82 82 'b' 82 02 82 'a' a0 82 'b' 01"],
    "tr": ["82 00 81 a1 't' 01"],
    "optOpt": ["07", "f6"],
    "uv": ["fb 7ff8000000000000", "fb 7ff0000000000000"],
    "ue": ["1b 001fffffffffffff", "1b 0020000000000000"],
}

def message(text):
    """The bytes of a message: hex, and text strings in quotes."""
    parts = text.split("'")
    return b"".join(cbor_bytes(x) if i % 2 else bytes.fromhex(x) for i, x in enumerate(parts))

suite = {"schema": "schema.json"}
schemas = load(HERE, suite)
cases = [{"type": name, **value(schemas.type(name), from_json(schemas.type(name), text))}
         for name, texts in VALUES.items() for text in texts]
for name, texts in ARRAYS.items():
    t = schemas.type(name)
    for data in map(message, texts):
        v = decode(t, data)
        c = value(t, v)
        assert c["array"] == data.hex()
        if isinstance(c["json"], str) and from_json(t, c["json"]) != v:
            del c["json"]  # JSON does not hold the bits of a NaN.
        cases.append({"type": name, **c})
# Values that have no encoding, in an arena after its 8 reserved bytes: some(none), and a trusted string.
for name, arena, pointers in ("optOpt", "010000", ("", "")), ("nested", "05010000", ("/o", "/1")), ("html", "0000000000000000", ("", "")):
    errors = [{"code": "unrepresentable", "pointer": p} for p in (pointers[0], *pointers)]
    cases.append({"type": name, "arena": "00" * 8 + arena, "root": 8, **dict(zip(("json", "map", "array"), errors))})
write("forms.json", suite, cases)

# Messages that other encoders write.

ITEM = "'id' 07 'name' 'pen' 'active' f5"
DECODING = {
    "vU8": ["18 07", "19 0007", "1a 00000007", "1b 0000000000000007", "f9 4700", "fa 40e00000", "fb 401c000000000000", "f9 8000"],
    "vS8": ["38 00", "3b 0000000000000000", "f9 c700"],
    "vS64": ["fb c3e0000000000000", "fb 43dfffffffffffff"],
    "vU64": ["fb 43efffffffffffff", "fb 4278bcfe56800000"],
    "vF64": ["00", "01", "20", "1b 0020000000000001", "1b 0020000000000003", "3b 0020000000000001", "3b ffffffffffffffff",
             "1b ffffffffffffffff", "f9 3c00", "f9 8000", "f9 0001", "f9 7bff", "f9 7c00", "f9 fc00", "f9 7e00", "f9 7e01",
             "f9 fe00", "fa 3fc00000", "fa 00000001", "fa 7f800000", "fa 7fc00001", "fa ff800001"],
    "vF32": ["01", "1b 1000001000000001", "1b 1000001000000000", "f9 3e00", "f9 7e01", "fb 3ff8000000000000",
             "fb 3fb999999999999a", "fb 81a56e1fc2f8f359", "fb 36a0000000000000", "fb 36a0000000000001",
             "fb 47efffffefffffff", "fb 7ff0000000000000", "fb fff8000000000001", "3b ffffffffffffffff"],
    "vString": ["78 00", "79 0003 616263", "7a 00000001 61", "7b 0000000000000001 61", "7f ff", "7f 'a' ff", "7f '' ff",
                "7f 'a' 'bé' '' 78 01 63 ff"],
    "vChar": ["7f 'a' ff", "7f '' '😀' ff", "78 01 61"],
    "bytes": ["5f ff", "5f 41 01 41 02 ff", "5f 40 58 02 0102 ff", "80", "82 01 02", "9f ff", "9f 01 18 ff ff",
              "98 1e" + "05" * 30, "82 f9 3c00 19 0002"],
    "bytes4": ["84 01 02 03 04", "9f 01 02 03 04 ff", "5f 41 01 43 020304 ff"],
    "bools": ["9f f5 f4 ff"],
    "s16s": ["9f 01 39 3039 ff", "9b 0000000000000001 01", "81 f9 c000"],
    "s16x3": ["9f 01 02 03 ff"],
    "f64s": ["84 01 39 03e7 f9 3e00 fa 3fc00000"],
    "f32s": ["84 01 39 03e7 f9 3e00 fb 3ff8000000000000"],
    "strs": ["9f 'a' 7f 'a' 'b' ff 'c' ff"],
    "item": [f"bf {ITEM} ff", "a3 'active' f5 'id' 07 'name' 'pen'", f"b9 0003 {ITEM}", "9f 07 'pen' f5 ff", "98 03 07 'pen' f5",
             "a3 7f 'i' 'd' ff 07 'name' 'pen' 'active' f5"],
    "order": [f"a5 '$id' 01 'note' f6 'item' a3 {ITEM} 'at' f7 'gift' f7", "85 01 f6 83 01 '' f5 f6 f6", f"83 01 f7 a3 {ITEM}"],
    "sparse": ["9f ff", "b8 1a" + "".join(f"'f{i}' {i % 24:02x}" for i in reversed(range(26))), "98 1a" + "f6" * 26],
    "boxOpt": ["81 01", "82 01 f6", "a1 'a' 01", "a2 'a' 01 'f' f6"],
    "tup": ["9f 01 'a' ff"],
    "var": ["bf 'num' 05 ff", "a1 'none' f7", "9f 01 05 ff", "98 02 18 01 05", "18 00", f"82 02 a3 {ITEM}"],
    "en": ["18 18", "1a 00000001", "7f 'a' ff"],
    "fl": ["82 'y' 'x'", "00", "18 07", "9f 'z' ff"],
    "mStr": ["a2 'b' 02 'a' 01", "bf 'a' 01 ff", "a1 7f 'a' ff 01", "b9 0001 'a' 01"],
    "mS8": ["a2 01 f5 20 f4", "a1 38 00 f5"],
    "mU64": ["a2 1b 0000000000000001 'a' 00 'b'"],
    "mBool": ["a2 f5 01 f4 02"],
    "mItem": ["a2 01 83 01 '' f5 00 83 02 '' f4"],
    "opt": ["f7", "18 07"],
    "optOpt": ["f7"],
    "uv": ["f7", "18 ff", "20", "f9 3e00", "7f 'a' ff", "9f ff", f"81 a3 {ITEM}", f"bf {ITEM} ff"],
    "ubText": ["5f 41 01 41 02 ff", "9f 01 02 ff"],
    "ubArray": ["82 01 02", "5f 41 01 ff"],
    "ue": ["19 03e8", "f9 c000"],
    "uen": ["82 'c' 00", "a3 'r' 82 01 'no' 'e' 'c' 'f' 05"],
    "ufl": ["82 81 'x' 06", "a1 'k' 'c'"],
    "es": ["82 82 'b' 01 81 'a'", "bf 'b' 01 ff", "a1 'b' f7", "81 a2 'v' 01 'k' 'b'"],
    "rest": ["a3 'a' 01 'name' 'n' 'b' 02", "a1 'name' 'n'"],
    "restEs": ["a2 'z' 01 'name' 'n'", "81 80", "81 a1 'z' 01"],
    "tv": ["a2 'x' 01 'kind' 'a'", "a1 'kind' 'b'", "a1 'kind' 'zap'", "82 00 81 01", "01", "82 02 82 'zap' a0", "82 00 a1 'x' 01",
           "a3 'y' 01 'kind' 'zap' 'x' 02"],
    "tn": ["bf 't' 'b' ff", "bf 'x' 01 't' 'a' ff"],
    "tr": ["a4 'z' 01 'y' 02 't' 'a' 'x' 03"],
    "deepTv": ["bf 'v' bf 'v' bf 't' 'e' ff 't' 'k' ff 't' 'k' ff"],
}
cases = []
for name, texts in DECODING.items():
    t = schemas.type(name)
    for data in map(message, texts):
        cases.append({"type": name, "cbor": data.hex(), "array": encode(t, decode(t, data), "array").hex()})
write("decoding.json", suite, cases)

# Messages that fail to decode. A `list` of `deep` is one level, and the count of a level is one byte.

DEEP = lambda n, end: "81" * n + end
ERRORS = {
    # Heads that are not well formed or are cut short.
    "vU8": ["", "18", "19 01", "1a 000000", "1b 00000000000000", "1c", "1d", "1e", "1f", "3c", "3f", "ff", "00 00", "00 ff",
            "18 ff 1c", "f8", "f8 14", "f8 1f", "f8 20", "f8 ff", "f9 00", "fa 000000", "fb 00000000000000", "fc", "fd", "fe",
            "19 0100", "20", "3b ffffffffffffffff", "1b ffffffffffffffff", "f9 3e00", "f9 7c00", "f9 7e00", "fa 43800000", "f9 bc00",
            "f4", "f6", "f7", "e0", "f3", "40", "41", "'7'", "80", "81 1c", "a0", "c0 00", "c0", "d8 40", "d9 d9f7 01", "dc", "df", "5c", "7d", "9e", "bc"],
    "vS8": ["18 80", "38 80", "f9 5800"],
    "vS64": ["1b 8000000000000000", "3b 8000000000000000", "fb 43e0000000000000", "fb c3e0000000000001"],
    "vU64": ["20", "fb 43f0000000000000", "fb bff0000000000000", "c2 41 01"],
    "vBool": ["00", "f6", "f8 15", "'true'"],
    "vF64": ["'NaN'", "f4", "f6"],
    "vF32": ["fb 47effffff0000000", "fb 7fefffffffffffff"],
    "vChar": ["''", "'ab'", "7f 'a' 'b' ff", "61 ff", "61", "00", "41 61"],
    "vString": ["61", "63 6162", "61 ff", "62 c328", "63 eda080", "64 f4908080", "62 c080", "63 ff", "7a 10000000 61",
                "7b ffffffffffffffff 61", "7f", "7f 'a'", "7f 61", "7f 61 c3 61 a9 ff", "7f 41 61 ff", "7f 7f ff ff", "7f 00 ff",
                "7f 61 ff 01", "7f 01 61 ff", "7f 'a' 1c", "7f 'a' 7a 0fffffff", "41 61", "00", "f6", "c0 'a'"],
    "html": ["'a'"],
    "bytes": ["41", "5b ffffffffffffffff 010203", "5f 'a' ff", "5f 41", "5f 41 01", "5f 5f ff ff", "81", "81 19 0100", "82 01", "82 01 'a'", "9f 01",
              "9f 01 20 ff", "'a'", "a0", "9b ffffffffffffffff 01", "9b 2000000000000000 01"],
    "bytes4": ["43 010203", "45 0102030405", "44 010203", "83 01 02 03", "85 01 02 03 04 05", "85 01 02 03 04", "9f 01 02 03 ff",
               "9f 01 02 03 04 05 ff", "9f 01 02 03 04", "5f 43 010203 ff", "80"],
    "bools": ["81 f6", "82 f5", "9f f5 00"],
    "s16s": ["81 1a 00010000", "82 01 f6", "98", "81", "9a 000f4240 19 01f4", "9a 000f4240 1a 00010000", "a0", "00"],
    "s16x3": ["82 01 02", "84 01 02 03 04", "83 01 02 'a'", "9f 01 02 ff"],
    "u64s": ["9b 2000000000000000 00", "81 f6"],
    "f32s": ["81 fb 7fefffffffffffff", "81 f6", "81 fa 0000"],
    "f64s": ["81 'a'", "82 fb 0000000000000000"],
    "strs": ["82 'a' 01", "81 f6", "82 'a'", "81 61 ff", "9f 'a'"],
    # Records.
    "item": ["a0", "80", "a2 'id' 07 'name' 'pen'", f"a4 {ITEM} 'x' 01", f"a4 {ITEM} 'x'", f"bf {ITEM} 'x' ff", f"a4 {ITEM} 'id' 08",
             f"a5 {ITEM} 'id' 08 'name' 'x'", "a3 'id' 07 'id' 07 'name' 'x'", "a3 'id' 07 'id' 07 'name' 01",
             "a1 01 02", "a1 00", "a1 f6 01", "a1 f7 01", "a1 80 01", "a1 41 69 01", "a1 c1 'id' 01", "a1 61 ff 01", "a1 62 69", "a1 1c",
             "a1", "a1 'id'", "bf 'id' ff", "bf", f"bf {ITEM}", "a1 'id' 'x'", "a1 'a/b~c' 01", "a1 'id' f6",
             "82 07 'pen'", "84 07 'pen' f5 00", "84 07 'pen' f5", "9f 07 'pen' f5 00 ff", "9f 07 'pen' f5", "9f 07 'pen' ff",
             "83 07 'pen' f6", "83 07 'pen'", "00", "'item'", "f6", "bb 8000000000000000 'id' 01"],
    "items": ["81 a3 'id' 07 'name' 'pen' 'active' 00", "82 83 07 'pen' f5 82 07 'pen'"],
    "order": ["82 01 'n'", "a2 '$id' 01 'at' 'x'", "85 01 f6 83 01 '' f5 f6 83 01 '' f6", "81 'a'"],
    "sparse": ["98 1b" + "f6" * 27, "a1 'f26' 01", "a1 'f' 01"],
    "tup": ["81 01", "83 01 'a' 02", "83 01 'a'", "82 'a' 'a'", "81 61 78", "a0", "9f 01 ff", "80"],
    # Variants, enums and flags.
    "var": ["a0", "80", "bf ff", "a1 'none' 00", "a1 'num' f6", "a1 'x' 01", "a1 'the_name' 'n'", "a2 'num' 01 'none' f6",
            "a2 'num' 01 'num' 02", "a2 'num' 01", "a2 'num' 01 01 02", "bf 'num' 01 'none' ff", "a1 00 05",
            "00 00", "01", "04", "18 80", "1b 0000000100000000", "20", "81 00", "81 01", "82 00 f6", "82 09 05", "82 20 05", "82 'num' 05",
            "82 01 'x'", "83 01 05 00", "83 00 f6 f6", "9f 01 ff", "9f 01 05 00 ff", "9f 01 05", "'none'", "'num'", "f6"],
    "res": ["a1 'okay' 01", "00", "82 02 00", "82 01 01"],
    "resNone": ["82 00 f6", "02", "a1 'ok' 00"],
    "en": ["'aa'", "18 1a", "1b 0000000100000000", "20", "f6", "80", "61 ff", "f9 3c00"],
    "fl": ["82 'x' 'x'", "81 'w'", "08", "1b 0000000100000001", "20", "81 00", "'x'", "a0", "82 'x'", "82 'x' 'x' 1c", "f9 3c00"],
    "fl32": ["1b 0000000100000000"],
    # Maps.
    "mStr": ["a2 'a' 01 'a' 02", "a3 'a' 01 'a' 02 'a' 'x'", "a4 'b' 01 'a' 02 'a' 03 'b' 04", "a1 01 01", "a1 f7 01", "a1 41 61 01", "a1 61 ff 01", "a1 61",
             "a1 7a 10000000 61", "a1 'a' 19 0100", "a2 'a' 01 7f 'a' ff 02", "80", "a1 'a/b' 'x'", "a1", "bf 'a' 01", "bf 'a' ff"],
    "mS8": ["a1 18 80 f5", "a1 3b ffffffffffffffff f5", "a2 01 f5 18 01 f5", "a1 '1' f5", "a1 f4 f5", "a1 f9 3c00 f5", "a1 20 00", "a1 18"],
    "mU64": ["a1 20 'a'", "a1 1b ffffffffffffffff 00"],
    "mBool": ["a1 00 01", "a1 'true' 01", "a2 f5 01 f5 02", "a1 f5 'x'", "a1 f6 01"],
    "mChar": ["a1 'ab' 01", "a1 '' 01", "a1 'é' 'x'", "a1 00 01"],
    "mItem": ["a1 05 82 01 'a'", "a1 05 a1 'z' 01"],
    # Options and untagged variants.
    "opt": ["'a'", "f8 16", "80"],
    "optTup": ["81 01", "00"],
    "uv": ["81 00", "41 00", "c0 00", "e0", "a0", "61 ff", "f8 17"],
    "ubText": ["'a'", "00", "a0", "81 'a'"],
    "ubArray": ["81 'a'", "f6"],
    "ue": ["f9 3e00", "'zz'", "f6", "1b ffffffffffffffff"],
    "um": ["80", "a1 'a' 80"],
    "uen": ["81 18 1a", "81 'aa'", "a1 'e' 02", "a3 'e' 02 'f' 08 'r' 00"],
    "ufl": ["82 01 'x'", "a1 'k' 18 1a"],
    # Entries, rest members and tags.
    "es": ["a2 'a' 01 'a' 02", "a1 00 01", "a1 'a' 'x'", "82 82 'a' 01 80", "00", "81 83 'a' 01 02"],
    "rest": ["a1 'a' 01", "81 'n'", "a3 'name' 'n' 'a' 01 'a' 02", "a3 'name' 'n' 'a' 01 'name' 'm'", "a2 'name' 'n' 'a' 'x'", "a1 01 01", "82 'n' 80"],
    "restEs": ["80", "a2 'a' 01 'a' 02", "81 f6"],
    "tv": ["a0", "a1 'x' 01", "a1 'kind' 01", "a2 'x' 'y' 'kind' 'a'", "a3 'kind' 'a' 'x' 01 'kind' 'a'", "a3 'kind' 'zap' 'x' 01 'kind' 05",
           "a3 'kind' 'a' 'kind' 05 'x' 'y'", "'a'", "61 ff", "00", "a2 'kind' 'a' 'y' 01", "a2 'kind' 'zap' 'y' 'x'", "f6"],
    "tn": ["'b'", "a1 't' 'z'", "a1 't' 'a'", "a3 'x' 's' 'y' 61 ff 't' 'a'", "a3 'x' 's' 'y' 1c 't' 'a'", "a2 01 02 't' 'z'", "a2 01 02 't' 'a'",
           "a2 'x' bb 8000000000000000 't' 'a'", "a2 'x' c1 81 1c 't' 'a'", "a2 80 1c 't' 'a'", "a2 80 01 't' 'a'", "a2 'x' f8 00 't' 'a'",
           "a2 'x' ff 't' 'a'", "a2 'x' 7a 10000000 61", "a1 'u' 01", "a2 81 1c 01 't' 'a'", "a2 f7 'a' 't' 'a'", "a2 61 ff 01 't' 'a'",
           "a3 'x' 01 't' 'a' 't' 1c", "a2 'x' " + "c0" * 300 + "01 't' 'a'", "a2 'x' " + "c0" * 300 + "1c", "a2 't' 'b' 'x' 01",
           "a2 'x' " + DEEP(61, "80") + "'t' 'a'", "a2 'x' " + DEEP(62, "80") + "'t' 'a'", "a2 'x' " + DEEP(63, "80") + "'t' 'a'",
           "a2 'x' " + "a100" * 63 + "80 't' 'a'",
           "bf 'x' bf 01 9f ff 02 9f 03 ff ff 't' 'b' ff", "bf 'x' 9f 7f 'a' '' ff 5f 41 ff ff ff 't' 'b' ff", "bf 'x' bf 01 ff 't' 'b' ff",
           "bf 'x' 7f 61 ff ff 't' 'b' ff", "bf 'x' 7f 41 61 ff 't' 'b' ff"],
    # Depth.
    "deep": [DEEP(64, "80"), DEEP(64, "01"), DEEP(63, "01"), DEEP(64, "1c"), DEEP(64, ""), "9f" * 65],
    "deepMap": ["a1 'k'" * 64 + "a0"],
    "deepVar": ["a1 'k'" * 64 + "a1 'e' f6", "82 00" * 64 + "01"],
    "deepRec": ["a1 'r'" * 64 + "a0", "81" * 64 + "80"],
    "deepTv": ["82 00 81" * 32 + "01"],
}
cases = []
for name, texts in ERRORS.items():
    for text in texts:
        data = message(text)
        error = outcome(decode, schemas.type(name), data)
        assert "code" in error, f"{name} {text} decodes"
        cases.append({"type": name, "cbor": data.hex(), "error": error})
# The model has no limit for a list or a map.
for name, data, offset, pointer in (
    ("big", "82 f6 f6", 2, "/1"), ("big", "9f f6 f6 ff", 2, "/1"), ("big", "82 f6", 2, "/1"),
    ("bigMap", "a2 'a' f6 'b' f6", 6, "/b"), ("bigRest", "a2 'a' f6 'b' f6", 6, "/b"),
):
    cases.append({"type": name, "cbor": message(data).hex(), "error": {"code": "too_large", "offset": offset, "pointer": pointer}})
write("errors.json", suite, cases)
