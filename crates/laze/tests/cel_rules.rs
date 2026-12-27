#[allow(dead_code)]
mod common;


use laze::Budget;
use laze::values::Rules;
use laze::formats::meta::TypeCase;
use laze::view::{Arena, View};
use laze::Package;

#[derive(Clone, Copy)]
struct S(Package<'static>);

impl S {
    fn get(self, name: &str) -> Option<u32> {
        self.0.get(name).map(|t| t.deref().index())
    }

    fn node(self, t: u32) -> laze::formats::layout::Node<'static> {
        self.0.at(t).node()
    }
}

fn model(doc: &[u8]) -> S {
    S(common::loader::link(doc))
}

fn compile(s: S, t: u32) -> Rules<'static> {
    Rules::new(s.0.at(t)).unwrap()
}

fn schema(decls: &str) -> S {
    model(format!(r#"{{"$schema":"laze:schema","$package":"example:case",{decls}}}"#).as_bytes())
}

struct Mem(Arena);

impl Mem {
    fn new() -> Mem {
        Mem(Arena::new())
    }
    fn alloc(&mut self, s: S, t: u32, n: u32) -> u32 {
        let ty = s.node(t);
        self.0.alloc_raw(n * ty.size(), ty.align() as u32).unwrap()
    }
    fn put(&mut self, off: u32, bytes: &[u8]) {
        self.0.as_bytes_mut()[off as usize..off as usize + bytes.len()].copy_from_slice(bytes);
    }
    fn u8(&mut self, off: u32, v: u8) {
        self.put(off, &[v]);
    }
    fn u32(&mut self, off: u32, v: u32) {
        self.put(off, &v.to_le_bytes());
    }
    fn str(&mut self, off: u32, s: &str) {
        let p = self.0.alloc_raw(s.len() as u32, 1).unwrap();
        self.put(p, s.as_bytes());
        self.u32(off, p);
        self.u32(off + 4, s.len() as u32);
    }
}

fn field(s: S, t: u32, name: &str) -> u32 {
    let Some(TypeCase::Record(r)) = s.0.at(t).expr().map(|x| x.case()) else {
        panic!("not a record")
    };
    let i = r.fields().iter().position(|f| f.name() == name).unwrap_or_else(|| panic!("no field {name:?}"));
    s.node(t).fields().get(i as u32).offset()
}

fn check(s: S, t: u32, m: &Mem, off: u32) -> Vec<String> {
    let mut vs = Vec::new();
    compile(s, t).check(&mut Arena::new(), View { mem: m.0.as_bytes(), off }, &mut |v| {
        let (path, message) = (v.path().to_string(), if v.eval_error { "eval_error" } else { v.message() });
        vs.push(if path.is_empty() { format!("{}: {message}", v.rule()) } else { format!("{path}: {}: {message}", v.rule()) });
        Ok(())
    }, Budget::Untrusted)
    .unwrap();
    vs
}

const USER_TYPES: &str = r#""user":{"$type":"record",
	"name":{"$type":"string","$rules":[
		{"id":"string.min_len","expression":"size(this) >= 1"},
		{"id":"string.max_len","message":"at most 5 characters","expression":"size(this) <= 5"}
	]},
	"password":"string",
	"confirmPassword":"string",
	"$rules":[{
		"id":"password.confirmation",
		"message":"password and confirmation must match",
		"expression":"this.password == this.confirmPassword"
	}]
}"#;

#[test]
fn compile_errors() {
    for (name, decls, message) in [
        ("unknown field", r#""a":{"$type":"record","x":"u8","$rules":[{"id":"r","expression":"this.y == 1u"}]}"#, "0: type error: undefined field 'y'"),
        ("not bool", r#""a":{"$type":"u8","$rules":[{"id":"r","expression":"this + 1u"}]}"#, "0: expression is u64, not bool"),
        ("string literal for uint", r#""a":{"$type":"u8","$rules":[{"id":"r","expression":"this > \"1\""}]}"#, "0: type error: found no matching overload for '_>_' applied to [u8, string]"),
        ("syntax", r#""a":{"$type":"u8","$rules":[{"id":"r","expression":"this >"}]}"#, "6: syntax error: unexpected end of input"),
        (
            "case payload type",
            r#""a":{"$type":"variant","n":"u32","$rules":[{"id":"r","expression":"this.n == \"x\""}]}"#,
            "0: type error: found no matching overload for '_==_' applied to [u32, string]",
        ),
    ] {
        let doc = format!(r#"{{"$schema":"laze:schema","$package":"example:case",{decls}}}"#);
        let e = common::loader::leak(doc.as_bytes(), &[]).map(|_| ()).unwrap_err();
        assert_eq!((e.code, e.pointer.as_str(), &*e.message), (laze::schemas::Code::BadExpression, "/a/$rules/0/expression", message), "{name}");
    }
}

#[test]
fn unset_case_is_violation() {
    let s = schema(r#""v":{"$type":"variant","a":null,"b":"u8","$rules":[{"id":"b","expression":"this.b > 1u"}]}"#);
    let v = s.get("v").unwrap();
    let mut m = Mem::new();
    let off = m.alloc(s, v, 1);
    let got = check(s, v, &m, off);
    assert_eq!(got, ["b: eval_error"]);
}

#[test]
fn invalid_bytes() {
    let s = schema(USER_TYPES);
    let user = s.get("user").unwrap();
    let mut m = Mem::new();
    let v = m.alloc(s, user, 1);
    m.u32(v + field(s, user, "password"), 1 << 20);
    m.u32(v + field(s, user, "password") + 4, 1);
    assert!(compile(s, user).check(&mut Arena::new(), View { mem: m.0.as_bytes(), off: v }, &mut |_| Ok(()), Budget::Untrusted).is_err());
}

#[test]
fn calls() {
    let s = schema(
        r#""t":{"$type":"record",
        "s":{"$type":"string","$rules":["required","maxLength(3)"]},
        "n":{"$type":"s32","$rules":["minimum(-1)"]},
        "o":{"$type":"option","of":"u8","$rules":["required"]}}"#,
    );
    let t = s.get("t").unwrap();
    let (fs, fn_, fo) = (field(s, t, "s"), field(s, t, "n"), field(s, t, "o"));
    for (text, n, some, want) in [
        ("abc", -1i32, true, vec![]),
        (
            "",
            -2,
            false,
            vec!["/s: required: value is required", "/n: minimum: too small", "/o: required: value is required"],
        ),
        ("abcd", 0, true, vec!["/s: maxLength: too long"]),
    ] {
        let mut m = Mem::new();
        let off = m.alloc(s, t, 1);
        m.str(off + fs, text);
        m.put(off + fn_, &n.to_le_bytes());
        m.u8(off + fo, some as u8);
        assert_eq!(check(s, t, &m, off), want, "{text:?} {n} {some}");
    }

    let s = schema(r#""t":{"$type":"string","$rules":["pattern('^a+$')"]}"#);
    let t = s.get("t").unwrap();
    for (text, want) in [("aa", vec![]), ("ab", vec!["pattern: does not match the pattern"])] {
        let mut m = Mem::new();
        let off = m.alloc(s, t, 1);
        m.str(off, text);
        assert_eq!(check(s, t, &m, off), want, "{text:?}");
    }

    let s = schema(
        r#""is":{"$type":"rule","params":{"s":"string","b":"bool","i":"s8"},"of":["string"],"expression":"b && this == s && i < 0"},
        "t":{"$type":"string","$rules":["is('x', true, -1)"]}"#,
    );
    let t = s.get("t").unwrap();
    for (text, want) in [("x", vec![]), ("y", vec!["is: is"])] {
        let mut m = Mem::new();
        let off = m.alloc(s, t, 1);
        m.str(off, text);
        assert_eq!(check(s, t, &m, off), want, "{text:?}");
    }
}

#[test]
fn core_rules() {
    let numbers = ["s8", "s16", "s32", "s64", "u8", "u16", "u32", "u64", "f32", "f64"];
    for kind in numbers {
        let s = schema(&format!(r#""t":{{"$type":"{kind}","$rules":["required","minimum(1)","maximum(2.5)"]}}"#));
        let t = s.get("t").unwrap();
        for (v, want) in [
            (0i64, vec!["required: value is required", "minimum: too small"]),
            (2, vec![]),
            (3, vec!["maximum: too large"]),
        ] {
            let bytes = match kind {
                "f32" => (v as f32).to_le_bytes().to_vec(),
                "f64" => (v as f64).to_le_bytes().to_vec(),
                _ => v.to_le_bytes()[..s.node(t).size() as usize].to_vec(),
            };
            let mut m = Mem::new();
            let off = m.alloc(s, t, 1);
            m.put(off, &bytes);
            assert_eq!(check(s, t, &m, off), want, "{kind} {v}");
        }
    }
    for kind in [r#""string""#, r#""list","of":"u8""#] {
        let s = schema(&format!(r#""t":{{"$type":{kind},"$rules":["required","minLength(2)","maxLength(3)"]}}"#));
        let t = s.get("t").unwrap();
        for (v, want) in [
            ("", vec!["required: value is required", "minLength: too short"]),
            ("ab", vec![]),
            ("abcd", vec!["maxLength: too long"]),
        ] {
            let mut m = Mem::new();
            let off = m.alloc(s, t, 1);
            m.str(off, v);
            assert_eq!(check(s, t, &m, off), want, "{kind} {v:?}");
        }
    }
}
