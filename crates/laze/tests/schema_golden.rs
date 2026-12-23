#[allow(dead_code)]
mod common;

use laze::view::View;
use laze::formats::meta::TypeCase;
use common::tree::{self, Value};
use laze::Type;

fn read(path: &str) -> Value {
    let path = format!("{}/../../{path}", env!("CARGO_MANIFEST_DIR"));
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    tree::parse(&data).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex")).collect()
}

fn num(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or_else(|| panic!("missing number {key:?}"))
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_else(|| panic!("missing string {key:?}"))
}

fn parse_one(expr: &Value) -> Type<'static> {
    common::loader::link(format!(r#"{{"$schema":"laze:schema","$package":"example:case","t":{expr}}}"#).as_bytes()).get("t").unwrap()
}

fn cases(v: &Value) -> &[Value] {
    v.get("cases").and_then(Value::as_array).expect("cases")
}

#[test]
fn layout_golden() {
    let golden = read("testdata/golden/layout_golden.json");
    let cases = cases(&golden);
    assert!(cases.len() >= 500, "only {} golden cases", cases.len());
    let mut errs = Vec::new();
    for c in cases {
        let expr = c.get("type").unwrap();
        let ty = parse_one(expr).deref().node();
        let (size, align) = (num(c, "size") as u32, num(c, "align") as u32);
        if ty.size() != size || ty.align() as u32 != align {
            errs.push(format!("{expr}: got size {} align {}, want size {size} align {align}", ty.size(), ty.align()));
        }
    }
    assert!(errs.is_empty(), "{} layout mismatches:\n{}", errs.len(), errs.join("\n"));
}

fn u32_at(b: &[u8], off: u32) -> u32 {
    u32::from_le_bytes(b[off as usize..off as usize + 4].try_into().unwrap())
}

fn field(t: Type<'static>, name: &str) -> (u32, Type<'static>) {
    let t = t.deref();
    let Some(TypeCase::Record(r)) = t.expr().map(|x| x.case()) else { panic!("not a record") };
    let i = r.fields().iter().position(|f| f.name() == name).unwrap_or_else(|| panic!("no field {name}"));
    let f = t.node().fields().get(i as u32);
    (f.offset(), t.child(f.type_()))
}

fn pointer(b: &[u8], off: u32) -> (u32, u32) {
    (u32_at(b, off), u32_at(b, off + 4))
}

fn string(b: &[u8], off: u32) -> &str {
    let (p, n) = pointer(b, off);
    std::str::from_utf8(&b[p as usize..(p + n) as usize]).unwrap()
}

#[test]
fn profile_store() {
    let doc = std::fs::read(format!("{}/../../conformance/gen/basecase/schema.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let l = common::loader::link(&doc);
    let golden = read("conformance/gen/basecase/profile_store.json");
    let buf = hex(text(&golden, "bytes"));
    let off = num(&golden, "offset") as u32;
    let p = l.get("profile").unwrap();
    p.validate(&mut laze::view::Arena::new(), View { mem: &buf, off }).unwrap();

    let id = u64::from_le_bytes(buf[(off + field(p, "id").0) as usize..][..8].try_into().unwrap());
    let age = buf[(off + field(p, "age").0) as usize];
    assert_eq!((id, string(&buf, off + field(p, "name").0), age), (7, "Ada 🧮", 36));

    let (tp, tn) = pointer(&buf, off + field(p, "tags").0);
    assert_eq!(tn, 2);
    assert_eq!((string(&buf, tp), string(&buf, tp + 8)), ("x", "yy"));

    let (status, t) = field(p, "status");
    let t = t.deref();
    let at = off + status;
    let Some(TypeCase::Variant(v)) = t.expr().map(|x| x.case()) else { panic!("not a variant") };
    assert_eq!(v.cases().get(buf[at as usize] as u32).name(), "suspended");
    assert_eq!(string(&buf, at + t.node().payload_offset()), "on leave");
}
