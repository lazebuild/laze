use crate::common;

use laze::view::{Arena, View};
use laze::value::{Value, ValueRef};
use laze::cel::infer::{Type, TypeId};
use laze::cel::{Env, EvalError};
use laze::link::Limit;
use laze::Limits;
use crate::common::tree;

const ERR: &str = r#"{"error":true}"#;
const TRUE: &str = r#"{"bool":true}"#;
const FALSE: &str = r#"{"bool":false}"#;

fn check(schema: &str, ty: &str, mem: &[u8], cases: &[(&str, &str)]) {
    let l = common::loader::link(format!(r#"{{"$schema":"laze:schema","$package":"example:case",{schema}}}"#).as_bytes());
    let mut env = Env::new(l);
    let t = l.get(ty).unwrap();
    t.validate(&mut laze::view::Arena::new(), View { mem, off: 8 }).unwrap();
    let mut bad = Vec::new();
    let mut work = Arena::new();
    for (src, want) in cases {
        let got = match env.compile(t, src) {
            Ok(p) => {
                let limits = Limits { steps: u64::MAX, ..Limits::untrusted(mem.len() as u64) };
                match env.eval_at(&mut work, &p, mem, 8, limits) {
                    Ok((v, _)) => super::encode(&env, v),
                    Err(_) => tree::parse(ERR.as_bytes()).unwrap(),
                }
            }
            Err(e) => panic!("{src}: {e}"),
        };
        if got != tree::parse(want.as_bytes()).unwrap() {
            bad.push(format!("{src}: got {got:?}, want {want}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

fn scalar(cases: &[(&str, &str)]) {
    check(r#""t":"s64""#, "t", &[0; 16], cases);
}

#[test]
fn arithmetic() {
    scalar(&[
        ("9223372036854775807 + 1", ERR),
        ("-9223372036854775808 / -1", ERR),
        ("-9223372036854775808 % -1", ERR),
        ("1 / 0", ERR),
        ("1u % 0u", ERR),
        ("1u - 2u", ERR),
        ("-(-9223372036854775808)", ERR),
        ("-7 % 2", r#"{"int":"-1"}"#),
        ("3037000500 * 3037000500", ERR),
        ("1.0 / 0.0", r#"{"double":"7ff0000000000000"}"#),
        ("'ab' + 'c'", r#"{"string":"abc"}"#),
        ("[1] + [['a', 1][0]]", r#"{"list":[{"int":"1"},{"string":"a"}]}"#),
        ("[1, ''][0] == 1u", TRUE),
        ("[1, ''][0] == 1.0", TRUE),
        ("-0.0 == 0.0", TRUE),
        ("0.0 / 0.0 == 0.0 / 0.0", FALSE),
        ("0.0 / 0.0 != 0.0 / 0.0", TRUE),
        ("1 < 0.0 / 0.0", FALSE),
        ("0.0 / 0.0 >= 0.0 / 0.0", FALSE),
        ("-1 < 0u", TRUE),
        ("9223372036854775807 < 9223372036854775808u", TRUE),
        ("[9223372036854775807, ''][0] == 9223372036854775808.0", TRUE),
        ("18446744073709551615u < 18446744073709551616.0", FALSE),
        ("-1.0 < 0u", TRUE),
        ("false < true", TRUE),
        ("'ab' < 'abc'", TRUE),
        ("'é' > 'z'", TRUE),
        ("[1, 2] == [[1u, ''][0], [2.0, ''][0]]", TRUE),
        ("[0.0 / 0.0] == [0.0 / 0.0]", FALSE),
        ("{'a': 1} == {'a': 1, 'b': 2}", FALSE),
        ("optional.of(1) == optional.of(1)", TRUE),
        ("optional.none() == optional.of(1)", FALSE),
    ]);
}

#[test]
fn conversions() {
    scalar(&[
        ("string(1.0)", r#"{"string":"1"}"#),
        ("string(1e100)", r#"{"string":"1e+100"}"#),
        ("string(1.5e-7)", r#"{"string":"1.5e-07"}"#),
        ("string(123456789.0)", r#"{"string":"1.23456789e+08"}"#),
        ("string(123456.0)", r#"{"string":"123456"}"#),
        ("string(0.0001)", r#"{"string":"0.0001"}"#),
        ("string(-0.0)", r#"{"string":"-0"}"#),
        ("string(1.0 / 0.0)", r#"{"string":"+Inf"}"#),
        ("string(0.0 / 0.0)", r#"{"string":"NaN"}"#),
        ("string(18446744073709551615u)", r#"{"string":"18446744073709551615"}"#),
        ("string(-116.158111572265625)", r#"{"string":"-116.15811157226562"}"#),
        ("string(-799781668740246.3)", r#"{"string":"-7.997816687402462e+14"}"#),
        ("int(1e19)", ERR),
        ("int(-9223372036854775808.0)", ERR),
        ("int(-1.5)", r#"{"int":"-1"}"#),
        ("int(18446744073709551615u)", ERR),
        ("uint(-1)", ERR),
        ("uint(-0.5)", ERR),
        ("double(18446744073709551615u)", r#"{"double":"43f0000000000000"}"#),
        ("int('+5')", r#"{"int":"5"}"#),
        ("int(' 1')", ERR),
        ("int('0x10')", ERR),
        ("int('1_0')", ERR),
        ("uint('+5')", ERR),
        ("uint('18446744073709551615')", r#"{"uint":"18446744073709551615"}"#),
        ("bool('True')", TRUE),
        ("bool('0')", FALSE),
        ("bool('tRUE')", ERR),
        ("double('1e400')", ERR),
        ("double('1e-400')", r#"{"double":"0000000000000000"}"#),
        ("double('nan')", r#"{"double":"7ff8000000000000"}"#),
        ("double('-nan')", ERR),
        ("double('+Infinity')", r#"{"double":"7ff0000000000000"}"#),
        ("double('infin')", ERR),
        ("double('1_000')", ERR),
        ("double('1__0')", ERR),
        ("double('1e1_0')", ERR),
        ("double('.5')", r#"{"double":"3fe0000000000000"}"#),
        ("double('5.')", r#"{"double":"4014000000000000"}"#),
        ("double('.')", ERR),
        ("double('1e')", ERR),
        ("double('0x1.8p1')", ERR),
        ("double('0x_1p0')", ERR),
        ("double('0x1_p0')", ERR),
        ("double('0x1')", ERR),
        ("double('0x1p-1075')", ERR),
        ("double('0x1.8p-1074')", ERR),
        ("double('0x1.fffffffffffff8p1023')", ERR),
        ("double('0x123456789abcdef0123p0')", ERR),
        ("double('2.4703282292062328e-324')", r#"{"double":"0000000000000001"}"#),
    ]);
}

#[test]
fn logic_and_containers() {
    scalar(&[
        ("true || 1 / 0 == 1", TRUE),
        ("1 / 0 == 1 || true", TRUE),
        ("1 / 0 == 1 || false", ERR),
        ("1 / 0 == 1 && false", FALSE),
        ("1 / 0 == 1 && true", ERR),
        ("true ? 1 : 1 / 0", r#"{"int":"1"}"#),
        ("1 / 0 == 1 ? 1 : 2", ERR),
        ("[1, 1 / 0]", ERR),
        ("{1: 2, 1: 3}", r#"{"map":[[{"int":"1"},{"int":"3"}]]}"#),
        ("{'a': 1, ?'a': optional.none()}", r#"{"map":[]}"#),
        ("[1, ?optional.of(2), ?optional.none()]", r#"{"list":[{"int":"1"},{"int":"2"}]}"#),
        ("{1: 'a'}[2]", ERR),
        ("[1, 2][-1]", ERR),
        ("1u in [1, 'a']", TRUE),
        ("[1.0, ''][0] in {1: 'a'}", TRUE),
        ("[1.5, ''][0] in {1: 'a'}", FALSE),
        ("size('héllo')", r#"{"int":"5"}"#),
        ("'hello'.startsWith('he')", TRUE),
        ("'hello'.endsWith('')", TRUE),
        ("'hello'.contains('lo')", TRUE),
        ("{'a': 1}.b", ERR),
        ("has({'a': 1}.b)", FALSE),
        ("{'a': 1}.?a", r#"{"optional":{"int":"1"}}"#),
        ("[1, 2][?5]", r#"{"optional":null}"#),
        ("{'a': {'b': 1}}.?a.c", r#"{"optional":null}"#),
        ("optional.of({'a': 1}).a", r#"{"optional":{"int":"1"}}"#),
        ("[optional.none(), optional.of({'a': 1})][0].a", r#"{"optional":null}"#),
        ("has([optional.none(), optional.of({'a': 1})][0].a)", FALSE),
        ("(false ? {'a': 1} : {'b': 2}).a", ERR),
    ]);
}

#[test]
fn optionals_and_macros() {
    scalar(&[
        ("[optional.none(), optional.of(1)][0].value()", ERR),
        ("optional.none().orValue(2)", r#"{"int":"2"}"#),
        ("optional.of(1).orValue(1 / 0)", r#"{"int":"1"}"#),
        ("optional.none().or(optional.of(2))", r#"{"optional":{"int":"2"}}"#),
        ("optional.of(1).hasValue()", TRUE),
        ("optional.ofNonZeroValue(-0.0)", r#"{"optional":null}"#),
        ("optional.ofNonZeroValue([{}, {'a': 1}][0])", r#"{"optional":null}"#),
        ("optional.ofNonZeroValue([optional.none(), optional.of(1)][0])", r#"{"optional":{"optional":null}}"#),
        ("optional.ofNonZeroValue('a')", r#"{"optional":{"string":"a"}}"#),
        ("[1, 0, 3].all(x, 10 / x > 0)", ERR),
        ("[0, 1].all(x, 10 / x > 50)", FALSE),
        ("[1, 0, 3].exists(x, 10 / x > 5)", TRUE),
        ("[0].exists(x, 10 / x > 5)", ERR),
        ("[1, 2, 3].exists_one(x, x > 2)", TRUE),
        ("[1, 2, 3].exists_one(x, x > 1)", FALSE),
        ("[1, 2].map(x, x * 2)", r#"{"list":[{"int":"2"},{"int":"4"}]}"#),
        ("[1, 2, 3].filter(x, x > 1)", r#"{"list":[{"int":"2"},{"int":"3"}]}"#),
        ("{'a': 1, 'bb': 2}.all(k, size(k) < 3)", TRUE),
        ("[].all(x, x)", TRUE),
        ("[1, 2].all(x, [x].all(x, x > 0))", TRUE),
    ]);
}

const SCHEMA: &str = r#""r":{"$type":"record","i8":"s8","u64":"u64","f":"f32","c":"char","s":"string",
    "l":{"$type":"list","of":"r2"},"e":{"$type":"enum","cases":["red","green","blue"]},
    "nb":{"$type":"option","of":{"$type":"box","of":"r2"}},"res":{"$type":"result","ok":"u8","error":"string"},
    "fg":{"$type":"flags","flags":["a0","a1","a2","a3","a4","a5","a6","a7","a8","a9"]},"t":{"$type":"tuple","items":["u8"]},
    "lo":{"$type":"list","of":{"$type":"option","of":"r2"}},"lt":{"$type":"list","of":{"$type":"tuple","items":["u8","string"]}}},
    "r2":{"$type":"record","x":"s32","y":{"$type":"list","of":"string"}}"#;

fn memory() -> Vec<u8> {
    let mut mem = vec![0u8; 8 + 88];
    let put = |mem: &mut Vec<u8>, off: usize, b: &[u8]| mem[off..off + b.len()].copy_from_slice(b);
    let alloc = |mem: &mut Vec<u8>, n: usize| {
        mem.resize(mem.len().next_multiple_of(4), 0);
        let off = mem.len();
        mem.resize(off + n, 0);
        off as u32
    };
    let string = |mem: &mut Vec<u8>, off: usize, s: &str| {
        let p = alloc(mem, s.len());
        put(mem, p as usize, s.as_bytes());
        put(mem, off, &p.to_le_bytes());
        put(mem, off + 4, &(s.len() as u32).to_le_bytes());
    };
    let r2 = |mem: &mut Vec<u8>, off: usize, x: i32, ys: &[&str]| {
        put(mem, off, &x.to_le_bytes());
        let p = alloc(mem, 8 * ys.len());
        for (i, y) in ys.iter().enumerate() {
            string(mem, p as usize + 8 * i, y);
        }
        put(mem, off + 4, &p.to_le_bytes());
        put(mem, off + 8, &(ys.len() as u32).to_le_bytes());
    };
    let r = 8;
    put(&mut mem, r, &[(-5i8) as u8]);
    put(&mut mem, r + 8, &u64::MAX.to_le_bytes());
    put(&mut mem, r + 16, &0.1f32.to_le_bytes());
    put(&mut mem, r + 20, &0xe9u32.to_le_bytes());
    string(&mut mem, r + 24, "héllo");
    let l = alloc(&mut mem, 36);
    r2(&mut mem, l as usize, 1, &["a", "b"]);
    r2(&mut mem, l as usize + 12, 2, &[]);
    r2(&mut mem, l as usize + 24, 1, &["a", "b"]);
    put(&mut mem, r + 32, &l.to_le_bytes());
    put(&mut mem, r + 36, &3u32.to_le_bytes());
    put(&mut mem, r + 40, &[2]);
    let nb = alloc(&mut mem, 12);
    r2(&mut mem, nb as usize, 5, &["z"]);
    put(&mut mem, r + 44, &[1]);
    put(&mut mem, r + 48, &nb.to_le_bytes());
    put(&mut mem, r + 52, &[1]);
    string(&mut mem, r + 56, "bad");
    put(&mut mem, r + 64, &0b10_0000_0101u16.to_le_bytes());
    put(&mut mem, r + 66, &[7]);
    let lo = alloc(&mut mem, 32);
    put(&mut mem, lo as usize, &[1]);
    r2(&mut mem, lo as usize + 4, 3, &[]);
    put(&mut mem, r + 68, &lo.to_le_bytes());
    put(&mut mem, r + 72, &2u32.to_le_bytes());
    let lt = alloc(&mut mem, 36);
    for (i, s) in ["a", "b", "a"].iter().enumerate() {
        put(&mut mem, lt as usize + 12 * i, &[1]);
        string(&mut mem, lt as usize + 12 * i + 4, s);
    }
    put(&mut mem, r + 76, &lt.to_le_bytes());
    put(&mut mem, r + 80, &3u32.to_le_bytes());
    mem
}

#[test]
fn schema_values() {
    check(
        SCHEMA,
        "r",
        &memory(),
        &[
            ("this.i8", r#"{"int":"-5"}"#),
            ("this.u64", r#"{"uint":"18446744073709551615"}"#),
            ("this.u64 + 1u", ERR),
            ("this.f", r#"{"double":"3fb99999a0000000"}"#),
            ("this.c", r#"{"string":"é"}"#),
            ("size(this.s)", r#"{"int":"5"}"#),
            ("this.e", r#"{"string":"blue"}"#),
            ("this.l[0].y", r#"{"list":[{"string":"a"},{"string":"b"}]}"#),
            ("this.l[0] == this.l[2]", TRUE),
            ("this.l[0] == this.l[1]", FALSE),
            ("this.l == this.l", TRUE),
            ("this.l[1] in this.l", TRUE),
            ("this.l[3]", ERR),
            ("this.l.map(x, x.x)", r#"{"list":[{"int":"1"},{"int":"2"},{"int":"1"}]}"#),
            ("this.nb.x", r#"{"optional":{"int":"5"}}"#),
            ("this.nb.?x", r#"{"optional":{"int":"5"}}"#),
            ("this.?nb", r#"{"optional":{"optional":{"object":"r2"}}}"#),
            ("this.res.error", r#"{"string":"bad"}"#),
            ("this.res.ok", ERR),
            ("has(this.res.ok)", FALSE),
            ("this.res.?ok", r#"{"optional":null}"#),
            ("this.fg.a9", TRUE),
            ("this.fg.a8", FALSE),
            ("this.t == this.t", TRUE),
            ("this.t != this.t", FALSE),
            ("[this.t] == [this.t]", TRUE),
            ("this == this", TRUE),
            ("this.lt[0] == this.lt[2]", TRUE),
            ("this.lt[0] == this.lt[1]", FALSE),
            ("this.lt == [this.lt[0], this.lt[1], this.lt[0]]", TRUE),
            ("this.lt == [this.lt[0], this.lt[1], this.lt[1]]", FALSE),
            ("[this.lt[1]] == [this.lt[0]]", FALSE),
            ("this.lo[0].x", r#"{"optional":{"int":"3"}}"#),
            ("this.lo[1].x", r#"{"optional":null}"#),
            ("has(this.lo[1].x)", FALSE),
            ("this.lo.map(o, has(o.x))", r#"{"list":[{"bool":true},{"bool":false}]}"#),
            ("optional.ofNonZeroValue(this.l[1].y)", r#"{"optional":null}"#),
            ("this.l[1].y + this.l[0].y", r#"{"list":[{"string":"a"},{"string":"b"}]}"#),
        ],
    );
}

#[test]
fn regexes() {
    scalar(&[
        ("'abc'.matches('^a.c$')", TRUE),
        ("['abc', 'xbc'].map(s, s.matches('^a')) == [true, false]", TRUE),
    ]);
    let l = common::loader::link(br#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#);
    let mut env = Env::new(l);
    let t = l.get("t").unwrap();
    for src in ["'a'.matches('[')", "['a', 'b'].exists(s, s.matches('('))"] {
        assert!(env.compile(t, src).is_err(), "{src}");
    }
}

#[test]
fn patterns() {
    let l = common::loader::link(br#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#);
    let mut env = Env::new(l);
    let mut compile = |src: &str| env.compile_with(src, &[("s", TypeId::STRING)]).map(|_| ()).map_err(|e| e.to_string());
    assert_eq!(compile("['a', 'b', '['].map(s, s.matches('^[ab]$'))"), Ok(()));
    let unknown = |at: u32| Err(format!("{at}: a pattern is a string literal or a param of the rule"));
    assert_eq!(compile("['a'].map(s, s.matches(s))"), unknown(23));
    assert_eq!(compile("'a'.matches(s + 'b')"), unknown(12));
    assert_eq!(compile("true && 'a'.matches('(')"), Err("20: error parsing regexp: missing closing ): `(`".into()));
    assert!(compile(&format!("'a'.matches('{}')", "a".repeat(1 << 16))).is_err());
    assert_eq!(compile(&format!("'a'.matches('{}')", "a".repeat((1 << 16) - 2))), Ok(()));
}

fn unlimited() -> Limits {
    Limits { steps: u64::MAX, bytes: Limits::MAX_BYTES, output: 0, depth: 0 }
}

#[test]
fn large_values_take_linear_time() {
    let n = 200_000;
    let l = common::loader::link(br#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#);
    let mut env = Env::new(l);
    let big = Value::List((0..n).map(Value::Int).collect());
    for src in ["size(x.map(y, y))", "size(x.filter(y, true))"] {
        let x = env.ty("list<s64>").unwrap();
        let p = env.compile_with(src, &[("x", x)]).unwrap();
        let mut work = Arena::new();
        let (v, _) = env.eval_with(&mut work, &p, &[], std::slice::from_ref(&big), unlimited(), &mut |_, _, _| unreachable!()).unwrap();
        assert!(matches!(v, ValueRef::Int(i) if i == n), "{src}: {v:?}");
    }
}

#[test]
fn long_strings_stop() {
    let l = common::loader::link(br#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#);
    let mut env = Env::new(l);
    env.declare_strings();
    let text = "a".repeat(1 << 20);
    let values = [Value::String(text.as_str().into()), Value::List((0..(1 << 12) + 1).map(|_| Value::String("".into())).collect())];
    let vars = [("s", TypeId::STRING), ("empty", env.ty("list<string>").unwrap())];
    let entries = vec!["s:0"; 1 << 12].join(",");
    for src in ["s.substring(0, 4096).replace('a', s)", "empty.join(s)", &format!("{{{entries}}}")] {
        let p = env.compile_with(src, &vars).unwrap();
        let mut work = Arena::new();
        let limits = Limits { steps: 1 << 20, ..unlimited() };
        let r = env.eval_with(&mut work, &p, &[], &values, limits, &mut |_, _, _| unreachable!());
        assert!(matches!(r, Err(EvalError::Limit { limit: Limit::Cost, .. })), "{:.40}: {r:?}", src);
    }
}

#[test]
fn deep_expressions_fit_a_small_stack() {
    let run = || {
        let l = common::loader::link(br#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#);
        let mut env = Env::new(l);
        let map3 = format!("{}1{}", "[1].map(x, true, ".repeat(249), ")".repeat(249));
        let p = env.compile_with(&map3, &[]).unwrap();
        let mut work = Arena::new();
        let (mut v, _) = env.eval_with(&mut work, &p, &[], &[], unlimited(), &mut |_, _, _| unreachable!()).unwrap();
        let mut depth = 0;
        while let ValueRef::List(l) = v {
            (v, depth) = (l.get(0).unwrap(), depth + 1);
        }
        assert!(depth == 249 && matches!(v, ValueRef::Int(1)), "{depth} {v:?}");
        let list = format!(".map(x, {}x{})", "[".repeat(127), "]".repeat(127));
        assert!(env.compile_with(&format!("[1]{list}{list}"), &[]).is_ok());
    };
    std::thread::Builder::new().stack_size(128 << 10).spawn(run).unwrap().join().unwrap();
}

#[test]
fn env_is_send() {
    fn send<T: Send>() {}
    send::<Env>();
}

#[test]
fn hinted_operands_fuzz() {
    use common::sets::compile;
    use laze::templates::{Instance, Mode, Set};
    use laze::Budget;
    let cases: u64 = std::env::var("LAZE_HINT_FUZZ").map_or(6000, |n| n.parse().unwrap());
    let l = common::loader::link(format!(r#"{{"$schema":"laze:schema","$package":"example:case",{SCHEMA}}}"#).as_bytes());
    let mut env = Env::new(l);
    let t = l.get("r").unwrap();
    let mem = memory();
    let set_package = common::sets::package(r#"{"$schema":"laze:schema","$package":"example:case"}"#, "", &[], &common::sets::main_of("string"));
    let atoms = [
        "1", "-3", "9223372036854775807", "-9223372036854775808", "0", "1u", "0u", "18446744073709551615u", "0.5",
        "-0.0", "(0.0 / 0.0)", "'a'", "''", "'é'", "true", "[]", "{}", "[1, 'a'][0]", "['b', 2u][0]",
        "[0.5, true][1]", "[['x', 1], 2][0]", "[[2.5, 1u], 2][0]", "this.i8", "this.u64", "this.f", "this.c", "this.s", "this.e", "this.l", "this.l[0].y",
        "this.res.ok", "this.nb", "this.lo", "this.fg.a0", "this.nb.x", "this.lo[1].x", "this.lo[0].?x",
    ];
    let mut pool: Vec<String> = atoms.map(String::from).into();
    let forms = [
        "(A + B)", "(A - B)", "(A * B)", "(A / B)", "(A % B)", "(A < B)", "(A <= B)", "(A > B)", "(A >= B)",
        "(A == B)", "(A != B)", "(A in B)", "-A", "!A", "(A && B)", "(A || B)", "[A, B]", "[A, B][1]", "[A][0]",
        "{A: B}", "{'k': A}.k", "(true ? A : B)", "(A ? B : A)", "size(A)", "int(A)", "uint(A)", "double(A)",
        "string(A)", "A[B]", "A.map(x, [x, B][0])", "A.filter(x, x == B)", "A.exists(x, x < B)",
        "A.all(x, B > x)", "optional.of(A).orValue(B)", "optional.of(A).value()", "A.orValue(B)",
        "[A][?5].orValue(B)", "([A] + B)[1]", "[A][?5].or(B).value()",
    ];
    let mut seed = 0u64;
    let mut next = |n: usize| {
        seed = seed.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((z ^ (z >> 31)) % n as u64) as usize
    };
    let (mut ran, mut rendered) = (0, 0);
    let mut work = Arena::new();
    for _ in 0..cases {
        let form = forms[next(forms.len())];
        let mut pick = || if next(2) == 0 { atoms[next(atoms.len())].to_string() } else { pool[next(pool.len())].clone() };
        let src = form.replace('A', &pick()).replace('B', &pick());
        if src.len() > 200 {
            continue;
        }
        let Ok(p) = env.compile(t, &src) else { continue };
        let limits = Limits { steps: 1 << 20, bytes: 1 << 20, output: 0, depth: 0 };
        let _ = env.eval_at(&mut work, &p, &mem, 8, limits);
        ran += 1;
        let ty = match env.types.get(p.ty()) {
            Type::Bool => "bool",
            Type::S64 => "s64",
            Type::U64 => "u64",
            Type::F64 => "f64",
            Type::String => "string",
            _ => "",
        };
        if !ty.is_empty() && !src.contains("this") {
            let set = |arg: &str| {
                format!(
                    "{{% define f(a: {ty}) %}}{{% let b = a %}}{{% for x in [b, a] %}}\
                     {{% if x == b %}}y{{% end %}}{{% if x != a %}}n{{% end %}}{{% if x < b %}}l{{% end %}}\
                     {{% end %}}{{% end %}}{{% define main %}}{{% let v = {src} %}}{{% for w in [v] %}}\
                     {{% if w == v %}}=={{% end %}}{{% end %}}{arg}{{% end %}}"
                )
            };
            let compile = |arg| compile(Mode::Text, set_package, &[("main.tmpl", &set(arg))]);
            let program = compile("{{ f(v) }}").unwrap_or_else(|e| {
                assert_eq!(e.message.as_str(), "f's argument a has a type known only at render", "{src}");
                compile("").unwrap()
            });
            let set = Set::load(&program, &[set_package, set_package.import(0)]).unwrap();
            let instance = Instance::new(&set, &[]).unwrap();
            let limits = laze::Limits { steps: 1 << 20, bytes: 1 << 20, output: 1 << 20, depth: 8 };
            let _ = instance.export("page").unwrap().func("main").unwrap().render(&mut work, &mut [laze::link::Arg::Sink(&mut Vec::new())], Budget::Fixed(limits));
            rendered += 1;
        }
        if pool.len() < 1000 {
            pool.push(src);
        } else {
            let i = next(pool.len());
            pool[i] = src;
        }
    }
    eprintln!("{ran} expressions and {rendered} templates of {cases} ran");
    assert!(ran > cases / 10 && rendered > cases / 100, "{ran} expressions and {rendered} templates of {cases} ran");
}
