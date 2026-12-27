use laze::value::{HostError, ListRef, Out, Value, ValueRef};
use laze::cel::infer::TypeId;
use laze::cel::{Env, EvalError, FnId, Program};
use laze::{Limits, Spent};
use crate::common;

use laze::{Package, Type};
use laze::view::{Arena, View};

const SCHEMA: &str = r#"{"$schema":"laze:schema","$package":"example:case",
"doc":{"$type":"record","title":"string","tags":{"$type":"list","of":"string"},"n":"u32"},
"color":{"$type":"enum","cases":["red","green"]}
}"#;

#[derive(Clone, Copy)]
struct S(Package<'static>);

impl S {
    fn get(self, name: &str) -> Type<'static> {
        self.0.get(name).unwrap()
    }
}

fn schema() -> S {
    S(common::loader::link(SCHEMA.as_bytes()))
}

fn env_of(s: S) -> Env<'static> {
    Env::new(s.0)
}

fn ty(env: &mut Env, source: &str) -> TypeId {
    env.ty(source).unwrap()
}

fn str_value(s: &str) -> Value<'static> {
    Value::String(s.to_string().into())
}

fn show(v: ValueRef) -> String {
    match v {
        ValueRef::Bool(b) => b.to_string(),
        ValueRef::Int(i) => i.to_string(),
        ValueRef::Uint(u) => format!("{u}u"),
        ValueRef::String(s) => format!("{:?}", s.as_str()),
        ValueRef::List(l) => format!("[{}]", l.iter().map(show).collect::<Vec<_>>().join(", ")),
        ValueRef::Error => "error".into(),
        v => format!("{v:?}"),
    }
}

fn give(out: &mut Out, v: &Value) {
    match v {
        &Value::Bool(b) => out.value(b),
        &Value::Int(i) => out.value(i),
        Value::String(s) => out.value(&**s),
        Value::Optional(None) => out.none(),
        _ => unreachable!("a test gives no other value"),
    }
}

fn no_calls(f: FnId, _: ListRef, _: &mut Out) -> Result<(), HostError> {
    panic!("unexpected call of {f:?}")
}

#[test]
fn host_variables() {
    let s = schema();
    let mut env = env_of(s);
    let doc = ty(&mut env, "doc");
    let names = ty(&mut env, "list<string>");
    let vars = [("pkg", TypeId::STRING), ("n", TypeId::S64), ("d", doc), ("names", names)];
    let cases = [
        ("pkg + '.go'", Some("string")),
        ("n * 2", Some("s64")),
        ("d.title", Some("string")),
        ("d.tags", Some("list<string>")),
        ("d.n", Some("u32")),
        ("d.n + 1u", Some("u64")),
        ("names.map(n, n + pkg)", Some("list<string>")),
        ("[1].map(pkg, pkg + n)", Some("list<s64>")),
        ("this", None),
        ("pkg + 1", None),
        ("d.nope", None),
        ("undeclared", None),
    ];
    for (src, want) in cases {
        let got = env.compile_with(src, &vars).map(|p| env.type_name(p.ty()));
        assert_eq!(got.as_deref().ok(), want, "{src:?}: {got:?}");
    }
    let p = env.compile_with("x", &[("x", TypeId::S64), ("x", TypeId::STRING)]).unwrap();
    assert_eq!(p.ty(), TypeId::STRING);
    let v = env.eval_with(&mut Arena::new(), &p, &[], &[Value::Int(1), str_value("b")], unlimited(), &mut no_calls).map(|(v, _)| show(v));
    assert_eq!(v.unwrap(), "\"b\"");
    for name in ["a.b", "", "1x", " x", "x\0", "true", ".x"] {
        let e = env.compile_with("1", &[(name, TypeId::S64)]).unwrap_err();
        assert_eq!(e.message, format!("the variable {name:?} is not an identifier"));
    }
}

#[test]
fn types_of_other_schemas() {
    let s = schema();
    let mut env = env_of(s);
    let other = common::loader::link(br#"{"$schema":"laze:schema","$package":"example:case","doc":{"$type":"record","n":"u32","title":"string"}}"#);
    let doc = other.get("doc").unwrap();
    assert_eq!(env.schema_type(doc), None);
    let e = env.compile(doc, "this.n").unwrap_err();
    assert_eq!(e.message, "this is of a type of a schema the Env does not hold, or that nests too deeply");
}

#[test]
fn programs_evaluate_where_they_compiled() {
    let s = schema();
    let (mut env, other) = (env_of(s), env_of(s));
    let p = env.compile_with("1", &[]).unwrap();
    let this = env.compile(s.get("doc"), "this.n").unwrap();
    let mut work = Arena::new();
    let panics = |f: &mut dyn FnMut()| std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err();
    assert!(panics(&mut || drop(other.eval_with(&mut work, &p, &[], &[], unlimited(), &mut no_calls))));
    assert!(panics(&mut || drop(other.eval_at(&mut work, &this, &[], 0, unlimited()))));
    assert!(panics(&mut || drop(env.eval_with(&mut work, &this, &[], &[Value::Int(1)], unlimited(), &mut no_calls))));
    assert!(panics(&mut || drop(env.eval_at(&mut work, &p, &[], 0, unlimited()))));
    assert!(matches!(env.eval_with(&mut work, &p, &[], &[], unlimited(), &mut no_calls), Ok((ValueRef::Int(1), _))));
}

#[test]
fn values_no_evaluation_takes() {
    let mut env = env_of(schema());
    assert_eq!(env.compile_with("x", &[("x", TypeId::ANY)]).unwrap_err().message, "the variable x is of type any, which a variable can't be");
    let stop = |env: &mut Env<'_>, t: &str, mem: &[u8], x: Value| {
        let t = ty(env, t);
        let p = env.compile_with("x", &[("x", t)]).unwrap();
        let mut work = Arena::new();
        env.eval_with(&mut work, &p, mem, &[x], unlimited(), &mut no_calls).map(|(v, _)| show(v)).unwrap_err().to_string()
    };
    let twice = vec![(Value::Int(1), Value::Int(2)), (Value::Int(1), Value::Int(3))];
    assert_eq!(stop(&mut env, "map<s64, s64>", &[], Value::Map(twice)), "x holds a map with a key given twice");
    let other = common::loader::link(br#"{"$schema":"laze:schema","$package":"example:case","r":{"$type":"record","b":"bool"}}"#);
    let mem = [0; 9];
    let object = Value::Memory(other.get("r").unwrap(), 8);
    assert_eq!(stop(&mut env, "doc", &mem, object), "x holds a value of a schema that is not linked");
    let typed = [
        ("has(x.title)", ty(&mut env, "doc"), Value::Int(1), "x is not of type doc"),
        ("x + 1", TypeId::S64, str_value("a"), "x is not of type s64"),
        ("x", ty(&mut env, "list<s64>"), Value::List(vec![Value::Int(1), str_value("a")]), "x is not of type list<s64>"),
    ];
    for (src, t, v, want) in typed {
        let p = env.compile_with(src, &[("x", t)]).unwrap();
        let mut work = Arena::new();
        assert_eq!(env.eval_with(&mut work, &p, &[], &[v], unlimited(), &mut no_calls).map(|(v, _)| show(v)).unwrap_err().to_string(), want, "{src}");
    }
}

#[test]
fn values_in_memory() {
    let s = schema();
    let mut env = env_of(s);
    let t = s.get("doc");
    let node = super::node(s.0, "doc");
    let off_of = |name: &str| node.field(name).offset;

    let mut a = Arena::new();
    let off = a.alloc_raw(node.size, node.align).unwrap();
    let put_u32 = |a: &mut Arena, at: u32, v: u32| {
        a.as_bytes_mut()[at as usize..at as usize + 4].copy_from_slice(&v.to_le_bytes())
    };
    let put_str = |a: &mut Arena, at: u32, s: &str| {
        let p = a.push_raw(s.as_bytes(), 1).unwrap();
        put_u32(a, at, p);
        put_u32(a, at + 4, s.len() as u32);
    };
    put_str(&mut a, off + off_of("title"), "hi");
    let tags = a.alloc_raw(16, 4).unwrap();
    put_str(&mut a, tags, "a");
    put_str(&mut a, tags + 8, "bc");
    put_u32(&mut a, off + off_of("tags"), tags);
    put_u32(&mut a, off + off_of("tags") + 4, 2);
    put_u32(&mut a, off + off_of("n"), 7);
    common::loader::link(SCHEMA.as_bytes()).get("doc").unwrap().validate(&mut Arena::new(), View { mem: a.as_bytes(), off }).unwrap();
    let mem = a.as_bytes();

    let d = Value::Memory(t, off);
    let vars = [("d", ty(&mut env, "doc"))];
    let mut eval = |src: &str| {
        let p = env.compile_with(src, &vars).unwrap();
        env.eval_with(&mut Arena::new(), &p, mem, std::slice::from_ref(&d), unlimited(), &mut no_calls).map(|(v, _)| show(v)).unwrap()
    };
    assert_eq!(eval("d.title + '!'"), "\"hi!\"");
    assert_eq!(eval("d.n + 1u"), "8u");
    assert_eq!(eval("d.tags"), "[\"a\", \"bc\"]");
    assert_eq!(eval("d.tags.map(t, t + t)"), "[\"aa\", \"bcbc\"]");
    assert_eq!(eval("d.tags[2]"), "error");

    let run = |result: &str, src: &str, r: &dyn Fn(&mut Out)| {
        let mut env = env_of(s);
        let (v, spent) = call_f(&mut env, (&[], result), src, &[("d", "doc", d.clone())], mem, unlimited(), &mut |_, out| {
            r(out);
            Ok(())
        });
        v.map(|v| (v, spent.bytes))
    };
    let n = node.size as u64 + 2 + 16 + 1 + 2;
    assert_eq!(run("doc", "f().title", &|out| out.laze(t, mem, off).unwrap()), Ok(("\"hi\"".into(), 8 + 8 + n)));
    let mut work = Arena::new();
    let p = env.compile_with("d.tags", &vars).unwrap();
    let tags = env.eval_with(&mut work, &p, mem, std::slice::from_ref(&d), unlimited(), &mut no_calls).unwrap().0;
    assert!(matches!(tags, ValueRef::List(_)));
    assert_eq!(run("list<string>", "f()", &|out| out.value(tags)), Ok(("[\"a\", \"bc\"]".into(), 8 + 8 + 16 + 3)));
    let message = |v: Result<(String, u64), String>| v.unwrap_err().strip_prefix("host_error: f at 0: ").unwrap().to_string();
    let past = mem.len() as u32 - 4;
    assert!(message(run("doc", "f()", &|out| assert!(out.laze(t, mem, past).is_err()))).starts_with("its value at"));
    let n = t.node().fields().get(t.names().position(|x| x == "n").unwrap() as u32);
    let uint = s.0.at(n.type_());
    assert_eq!(message(run("doc", "f()", &|out| out.laze(uint, mem, off + n.offset()).unwrap())), "its result is not of type doc");
}

#[test]
fn laze_costs_the_bytes_a_view_does() {
    let l = common::loader::link(br#"{"$schema":"laze:schema","$package":"example:case",
        "doc":{"$type":"record","title":"string","n":"u64"},
        "r":{"$type":"record","o":{"$type":"option","of":{"$type":"box","of":{"$type":"option","of":"doc"}}},
        "l":{"$type":"option","of":{"$type":"list","of":"string"}},"f":{"$type":"box","of":{"$type":"list","of":"u16","len":3}},
        "m":{"$type":"box","of":{"$type":"map","key":"string","value":"doc"}},"s":{"$type":"option","of":"string"}}}"#);
    let ty = l.get("r").unwrap();
    let json = br#"{"o":{"title":"abc","n":1},"l":["a","bc"],"f":[1,2,3],"m":{"k":{"title":"d","n":2}},"s":"text"}"#;
    let mut a = Arena::new();
    let off = laze::json::decode(ty, json, &mut a).unwrap();
    let mem = a.as_bytes();
    let mut env = Env::new(l);
    let d = Value::Memory(ty, off);
    let vars = [("d", env.schema_type(ty).unwrap())];
    for (i, name) in ["o", "l", "f", "m", "s"].iter().enumerate() {
        let mut work = Arena::new();
        let p = env.compile_with(&format!("d.{name}"), &vars).unwrap();
        let view = env.eval_with(&mut work, &p, mem, std::slice::from_ref(&d), unlimited(), &mut no_calls).unwrap().0;
        let f = ty.node().fields().get(i as u32);
        let field = l.at(f.type_());
        let spent = |give: &dyn Fn(&mut Out)| {
            let mut env = Env::new(l);
            let result = env.schema_type(field).unwrap();
            let name = env.type_name(result);
            let (v, spent) = call_f(&mut env, (&[], &name), "f()", &[], mem, unlimited(), &mut |_, out| {
                give(out);
                Ok(())
            });
            (v.unwrap(), spent)
        };
        let (laze, view) = (spent(&|out| out.laze(field, mem, off + f.offset()).unwrap()), spent(&|out| out.value(view)));
        assert_eq!((&laze.0, laze.1.bytes), (&view.0, view.1.bytes), "{name}");
        assert!(laze.1.steps >= view.1.steps, "{name}");
    }
}

#[test]
fn host_function_types() {
    let s = schema();
    let mut env = env_of(s);
    let (doc, names) = (ty(&mut env, "doc"), ty(&mut env, "list<string>"));
    env.declare("greet", &[("s", TypeId::STRING), ("n", TypeId::S64)], TypeId::STRING).unwrap();
    env.declare("title", &[("d", doc)], TypeId::STRING).unwrap();
    env.declare("names", &[], names).unwrap();
    env.declare("i18n.t", &[("k", TypeId::STRING)], TypeId::STRING).unwrap();
    env.declare("a.b.c", &[], TypeId::S64).unwrap();
    let vars = [("d", doc), ("s", TypeId::STRING)];
    let cases = [
        ("greet(s, 1)", Some("string")),
        ("greet(title(d), size(s))", Some("string")),
        ("names().map(n, greet(n, 0))", Some("list<string>")),
        ("i18n.t(s) + i18n.t('x')", Some("string")),
        ("a.b.c() + 1", Some("s64")),
        ("[s, 1][0] == 1 ? greet([s, 1][0], 1) : ''", None),
        ("greet(s, 1u)", None),
        ("greet(s)", None),
        ("greet(s, 1, 2)", None),
        ("s.greet(1)", None),
        ("title(s)", None),
        ("nope(s)", None),
        ("i18n.t(1)", None),
        ("i18n", None),
        ("a.b.c", None),
        ("i18n.u('x')", None),
    ];
    for (src, want) in cases {
        let got = env.compile_with(src, &vars).map(|p| env.type_name(p.ty()));
        assert_eq!(got.as_deref().ok(), want, "{src:?}: {got:?}");
    }
    let e = env.compile_with("1 + greet(s, s)", &vars).unwrap_err();
    assert_eq!((e.offset, e.message.as_str()), (4, "type error: greet's argument n is of type string, which greet can't take"));
    let e = env.compile_with("greet([s, 1][0], 1)", &vars).unwrap_err();
    assert_eq!(e.message, "type error: greet's argument s is of type any, which greet can't take");
    assert!(env.compile(s.get("doc"), "names()").is_err());
}

#[test]
fn host_function_declarations() {
    let s = schema();
    let bad = [
        "size", "trim", "has", "map", "_&&_", "optional.of", "strings.quote", "int", "", "a..b", ".a", "a.b()", "in", "a.in",
        " f", "dyn", "type", "timestamp", "optMap", "cel.bind", "math.greatest", "optional.foo",
    ];
    for name in bad {
        let mut env = env_of(s);
        assert!(env.declare(name, &[], TypeId::BOOL).is_err(), "{name:?}");
    }
    let mut env = env_of(s);
    let (doc, uints, map) = (ty(&mut env, "doc"), ty(&mut env, "option<list<u64>>"), ty(&mut env, "map<string, f64>"));
    let ok = [
        ("f", vec![("d", doc), ("o", uints)], map),
        ("i18n.t", vec![("k", TypeId::STRING), ("n", TypeId::S64)], TypeId::STRING),
        ("i18n", vec![], TypeId::BOOL),
        ("_x.y2", vec![], TypeId::BOOL),
    ];
    for (i, (name, params, result)) in ok.iter().enumerate() {
        assert_eq!(env.declare(name, params, *result).map(|id| env.function(id).name.clone()), Ok(name.to_string()));
        assert!(i == 0 || env.declare(name, params, *result).is_err(), "{name} twice");
    }
    for v in ["f", "i18n", "_x"] {
        let err = env.compile_with("1", &[(v, TypeId::S64)]).unwrap_err().message;
        assert!(err.starts_with(&format!("the variable {v} shadows the function")), "{err}");
    }
    assert!(env.compile_with("1", &[("t", TypeId::S64), ("deep2", TypeId::S64)]).is_ok());
    for (src, v) in [("[1].map(f, f)", "f"), ("[{'t': 1}].map(i18n, i18n.t)", "i18n")] {
        let err = env.compile_with(src, &[]).unwrap_err().message;
        assert!(err.contains(&format!("the variable {v} shadows the function")), "{err}");
    }
    let mut env = env_of(s);
    env.declare("t", &[("s", TypeId::STRING)], TypeId::S64).unwrap();
    assert!(env.compile_with("t('a')", &[]).is_ok());
    let e = env.compile_with("'a'.t()", &[]).unwrap_err().message;
    assert_eq!(e, "type error: undeclared reference to 't'");
    let (mut a, mut b) = (env_of(s), env_of(s));
    let (x, y) = (a.declare("t", &[], TypeId::S64).unwrap(), b.declare("t", &[], TypeId::S64).unwrap());
    assert_ne!(x, y);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| a.function(y).name.len())).is_err());
}

#[test]
fn host_function_calls() {
    let s = schema();
    let mut env = env_of(s);
    let f = env.declare("f", &[("a", TypeId::S64), ("b", TypeId::S64)], TypeId::S64).unwrap();
    let g = env.declare("m.g", &[("a", TypeId::S64)], TypeId::S64).unwrap();
    let mut log = Vec::new();
    let mut eval = |src: &str| {
        let p = env.compile_with(src, &[("x", TypeId::S64)]).unwrap();
        let mut host = |id: FnId, args: ListRef, out: &mut Out| {
            let args: Vec<i64> = args.iter().map(|a| if let ValueRef::Int(i) = a { i } else { panic!("{a:?}") }).collect();
            log.push(format!("{}{args:?}", env.function(id).name));
            match (id, &args[..]) {
                (id, [a, b]) if id == f => out.value(a * 10 + b),
                (id, [a]) if id == g => out.value(a + 1),
                _ => panic!("{id:?}"),
            }
            Ok(())
        };
        let v = env.eval_with(&mut Arena::new(), &p, &[], &[Value::Int(5)], unlimited(), &mut host).map(|(v, _)| show(v)).unwrap();
        (v, std::mem::take(&mut log).join(" "))
    };
    assert_eq!(eval("f(m.g(1), m.g(x))"), ("26".into(), "m.g[1] m.g[5] f[2, 6]".into()));
    assert_eq!(eval("f(m.g(1), 1 / 0)"), ("error".into(), "m.g[1]".into()));
    assert_eq!(eval("f(1 / 0, m.g(1))"), ("error".into(), "".into()));
    assert_eq!(eval("m.g(1) > 0 || m.g(1 / 0) > 0"), ("true".into(), "m.g[1]".into()));
    assert_eq!(eval("[1, 2].map(i, m.g(i))"), ("[2, 3]".into(), "m.g[1] m.g[2]".into()));
    assert_eq!(eval("m.g(1) + m.g(1)"), ("4".into(), "m.g[1] m.g[1]".into()));
}

/// Declares `f` with the param and result types `f`, and evaluates `src` with `vars`, each a name,
/// a type and a value.
fn call_f(
    env: &mut Env<'static>,
    f: (&[&str], &str),
    src: &str,
    vars: &[(&str, &str, Value)],
    mem: &[u8],
    limits: Limits,
    host: &mut dyn FnMut(ListRef, &mut Out) -> Result<(), HostError>,
) -> (Result<String, String>, Spent) {
    let params: Vec<(&str, TypeId)> = f.0.iter().map(|t| ("p", ty(env, t))).collect();
    let result = ty(env, f.1);
    let id = env.declare("f", &params, result).unwrap();
    let types: Vec<(&str, TypeId)> = vars.iter().map(|(n, t, _)| (*n, ty(env, t))).collect();
    let values: Vec<Value> = vars.iter().map(|(_, _, v)| v.clone()).collect();
    let p = env.compile_with(src, &types).unwrap();
    let mut work = Arena::new();
    let v = env.eval_with(&mut work, &p, mem, &values, limits, &mut |got, args, out| {
        assert_eq!(got, id);
        host(args, out)
    });
    let spent = super::spent_of(&v);
    (v.map(|(v, _)| show(v)).map_err(|e| e.to_string()), spent)
}

#[test]
fn host_results() {
    let s = schema();
    let run = |sig: (&[&str], &str), src: &str, r: Result<Value<'static>, HostError>| {
        let mut env = env_of(s);
        call_f(&mut env, sig, src, &[], &[], unlimited(), &mut |_, out| r.clone().map(|v| give(out, &v))).0
    };
    let failure = |offset, message: &str| Err(format!("host_error: f at {offset}: {message}"));
    assert_eq!(run((&[], "string"), "f() + '!'", Ok(str_value("a"))), Ok("\"a!\"".into()));
    let wrong = "its result is not of type string";
    assert_eq!(run((&[], "string"), "1 + size(f())", Ok(Value::Int(1))), failure(9, wrong));
    for r in [Value::Int(1), Value::Optional(None)] {
        let mut env = env_of(s);
        let v = call_f(&mut env, (&[], "doc"), "f().title", &[], &[], unlimited(), &mut |_, out| {
            give(out, &r);
            Ok(())
        })
        .0;
        assert_eq!(v, failure(0, "its result is not of type doc"));
    }
    let boom = || Err(HostError("boom".into()));
    assert_eq!(run((&[], "bool"), "true || f()", boom()), Ok("true".into()));
    assert_eq!(run((&[], "bool"), "f() || true", boom()), failure(0, "boom"));
    assert_eq!(run((&[], "bool"), "[1, 2].exists(x, x == 1 || f())", boom()), Ok("true".into()));
    assert_eq!(run((&[], "bool"), "[1, 2].exists(x, x == 2 || f())", boom()), failure(27, "boom"));
    assert_eq!(run((&[], "bool"), "optional.of(true).or(optional.of(f())).hasValue()", boom()), Ok("true".into()));
    assert_eq!(run((&[], "s64"), "1 + f()", boom()).unwrap_err(), "host_error: f at 4: boom");
}

#[test]
fn a_call_without_a_step_is_not_made() {
    let mut env = env_of(schema());
    let limits = Limits { steps: 0, ..unlimited() };
    let v = call_f(&mut env, (&[], "s64"), "f()", &[], &[], limits, &mut |_, _| panic!("called")).0;
    assert_eq!(v, Err("cost_limit".into()));
}

#[test]
fn host_call_arguments_are_charged() {
    let s = schema();
    let x = Value::List(vec![str_value("abcdefghi"), str_value("abcdefghi")]);
    let used = |steps: u64| {
        let mut env = env_of(s);
        let limits = Limits { steps, ..unlimited() };
        let mut called = false;
        let vars = [("x", "list<string>", x.clone())];
        let (v, spent) = call_f(&mut env, (&["list<string>"], "s64"), "f(x)", &vars, &[], limits, &mut |_, out| {
            called = true;
            out.value(1i64);
            Ok(())
        });
        (v, spent.steps, called)
    };
    assert_eq!(used(100), (Ok("1".into()), 14, true));
    assert_eq!(used(13), (Err("cost_limit".into()), 13, true));
    assert_eq!(used(12), (Err("cost_limit".into()), 12, true));
    assert_eq!(used(11), (Err("cost_limit".into()), 11, false));
}

#[test]
fn a_reference_given_back_pays_its_span() {
    let s = schema();
    let ty = super::node(s.0, "doc");
    let mut a = Arena::new();
    let off = a.alloc_raw(ty.size, ty.align).unwrap();
    a.alloc_raw(1000, 1).unwrap();
    let title = a.push_raw(b"ab", 1).unwrap();
    let at = (off + ty.field("title").offset) as usize;
    a.as_bytes_mut()[at..at + 8].copy_from_slice(&[title.to_le_bytes(), 2u32.to_le_bytes()].concat());
    let mem = a.as_bytes();
    let mut env = env_of(s);
    let vars = [("d", "doc", Value::Memory(s.get("doc"), off))];
    let (v, spent) = call_f(&mut env, (&["doc"], "doc"), "f(d).title", &vars, mem, unlimited(), &mut |args, out| {
        out.value(args.iter().next().unwrap());
        Ok(())
    });
    assert_eq!(v, Ok("\"ab\"".into()));
    let span = (title + 2 - off) as u64;
    assert_eq!(spent.steps, 7 + 2 * span.div_ceil(64), "it pays as an argument and as the result");
}

#[test]
fn host_arguments_of_any_type() {
    let s = schema();
    let mut env = env_of(s);
    let ints = ty(&mut env, "list<s64>");
    env.declare("f", &[("xs", ints)], TypeId::S64).unwrap();
    assert!(env.compile_with("f([1, 2])", &[]).is_ok());
    let e = env.compile_with("f([[1], [2, 'a']][0])", &[]).unwrap_err();
    assert_eq!(e.message, "type error: f's argument xs is of type list<any>, which f can't take");
}

#[test]
fn evaluations_nest() {
    let s = schema();
    let mut env = env_of(s);
    env.declare("f", &[], TypeId::S64).unwrap();
    let main = env.compile_with("f() + 1", &[]).unwrap();
    let inner = env.compile_with("2", &[]).unwrap();
    let one = |_: FnId, _: ListRef, out: &mut Out| {
        out.value(1i64);
        Ok(())
    };
    assert!(matches!(env.eval_with(&mut Arena::new(), &main, &[], &[], unlimited(), &mut one.clone()), Ok((ValueRef::Int(2), _))));
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        env.eval_with(&mut Arena::new(), &main, &[], &[], unlimited(), &mut |_, _, _| panic!("host")).map(|(v, _)| show(v))
    }));
    assert!(panicked.is_err());
    assert!(matches!(env.eval_with(&mut Arena::new(), &main, &[], &[], unlimited(), &mut one.clone()), Ok((ValueRef::Int(2), _))));
    let v = env.eval_with(&mut Arena::new(), &main, &[], &[], unlimited(), &mut |_, _, out| {
        let mut work = Arena::new();
        let (v, _) = env.eval_with(&mut work, &inner, &[], &[], unlimited(), &mut no_calls).map_err(|e| HostError(e.to_string()))?;
        out.value(v);
        Ok(())
    }).map(|(v, _)| show(v));
    assert_eq!(v, Ok("3".into()));
}

fn unlimited() -> Limits {
    Limits { steps: u64::MAX, bytes: Limits::MAX_BYTES, output: 0, depth: 0 }
}

fn fact(env: &Env, body: &Program, args: ListRef, out: &mut Out) -> Result<(), HostError> {
    let Some(ValueRef::Int(n)) = args.get(0) else { panic!("{args:?}") };
    let mut work = Arena::new();
    let v = env.eval_with(&mut work, body, &[], &[Value::Int(n)], unlimited(), &mut |id, args, out| {
        assert_eq!(env.function(id).name, "fact");
        fact(env, body, args, out)
    });
    out.value(v.map_err(|e| HostError(e.to_string()))?.0);
    Ok(())
}

#[test]
fn recursion_through_the_hook() {
    let s = schema();
    let mut env = env_of(s);
    env.declare("fact", &[("n", TypeId::S64)], TypeId::S64).unwrap();
    let body = env.compile_with("n <= 1 ? 1 : n * fact(n - 1)", &[("n", TypeId::S64)]).unwrap();
    let main = env.compile_with("fact(10) + fact(0)", &[]).unwrap();
    let v = env.eval_with(&mut Arena::new(), &main, &[], &[], unlimited(), &mut |_, args, out| fact(&env, &body, args, out)).map(|(v, _)| show(v));
    assert_eq!(v, Ok("3628801".into()));
    let main = env.compile_with("fact(21)", &[]).unwrap();
    let v = env.eval_with(&mut Arena::new(), &main, &[], &[], unlimited(), &mut |_, args, out| fact(&env, &body, args, out)).map(|(v, _)| show(v));
    let Err(EvalError::Host { message, .. }) = v else { panic!("{v:?}") };
    assert_eq!(message, "its result is not of type s64");
}

#[test]
fn string_functions_are_switched() {
    let s = schema();
    let mut env = env_of(s);
    for src in ["'a'.upperAscii()", "strings.quote('a')", "['a'].join()"] {
        assert!(env.compile_with(src, &[]).is_err(), "{src:?}");
    }
    env.declare_strings();
    let mut eval = |src: &str| {
        let p = env.compile_with(src, &[("s", TypeId::STRING)]).unwrap();
        env.eval_with(&mut Arena::new(), &p, &[], &[str_value("a,b")], unlimited(), &mut no_calls).map(|(v, _)| show(v)).unwrap()
    };
    assert_eq!(eval("s.split(',').map(x, x.upperAscii()).join('-')"), "\"A-B\"");
    assert_eq!(eval("strings.quote(s)"), "\"\\\"a,b\\\"\"");
    assert_eq!(eval("s.substring(1, 2) + s.charAt(2)"), "\",b\"");
    assert!(env_of(s).compile(s.get("doc"), "this.title.trim() == ''").is_err());
}

#[test]
fn cost_budget() {
    let s = schema();
    let mut env = env_of(s);
    env.declare_strings();
    let mut run = |src: &str, steps: u64, bytes: u64| {
        let limits = Limits { steps, bytes, output: 0, depth: 0 };
        let p = env.compile_with(src, &[("s", TypeId::STRING)]).unwrap();
        let mut work = Arena::new();
        let v = env.eval_with(&mut work, &p, &[], &[str_value("xxxxxxxxxx")], limits, &mut no_calls);
        let spent = super::spent_of(&v);
        (v.map_or_else(|e| e.to_string(), |(v, _)| show(v)), spent.steps, spent.bytes)
    };
    let all = Limits::MAX_BYTES;
    let x20 = format!("{:?}", "x".repeat(20));
    assert_eq!(run("s + s", u64::MAX, all), (x20.clone(), 2 + 1 + 1 + 3 + 1, 18 + 28));
    assert_eq!(run("s + s", 8, all), (x20, 8, 46));
    assert_eq!(run("s + s", 7, all), ("cost_limit".into(), 7, 46));
    assert_eq!(run("size([s, s, s][0])", u64::MAX, all), ("10".into(), 2 + 7 + 4 + 1 + 1, 18 + 8 + 3 * 8));
    assert_eq!(run("s + s + s", u64::MAX, all).1, 2 + 1 + 1 + 3 + 1 + 1 + 3 + 1);
    assert_eq!(run("s + s + s", u64::MAX, 83), ("memory_limit".into(), 12, 18 + 28));
    assert_eq!(run("s.replace('x', s + s + s + s)", u64::MAX, all), ("\"".to_string() + &"x".repeat(400) + "\"", 29, 540));
    assert_eq!(run("s.replace('x', s + s + s + s)", u64::MAX, 539).0, "memory_limit");
    assert_eq!(run("[s, s, s, s, s].join(s)", u64::MAX, all).1, 2 + 11 + 1 + 1 + 1 + 5 + 2 + 2 + 1);
    assert_eq!(run("[s, s, s, s, s].join(s)", u64::MAX, all).2, 18 + 8 + 5 * 8 + 8 + 90);
    assert_eq!(run("s.split('').size()", u64::MAX, all), ("10".into(), 2 + 2 + 1 + 1 + 10 + 1 + 1 + 1, 18 + 8 + 16 * 10 + 10));
    assert_eq!(run("[1, 2].map(x, [x, x]).size()", u64::MAX, all), ("2".into(), 2 + 5 + 3 + 2 * 10 + 2 + 1 + 1, 18 + 24 + 8 + 2 * 32));
    assert_eq!(run("[1, 2].map(x, [x, x]).size()", 10, all).0, "cost_limit");
}
