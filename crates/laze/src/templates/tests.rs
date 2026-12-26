use crate::Limits;
use crate::Budget;
use super::compile::{MAX_NESTING, MAX_SOURCE, MAX_SOURCES};
use super::parse::{self, Node};
use super::*;
use crate::common::given::{self, Host};
use crate::common::sets::{self, answers, compile, main_of, main_with, package};
use crate::link::{Arg, CallError, Implementation};
use crate::view::{Arena, View};
use crate::Package;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;

#[derive(Debug, Default, PartialEq)]
struct Check {
    errors: Vec<Error>,
    warnings: Vec<Error>,
}

fn check(mode: Mode, package: Package<'_>, sources: &[(&str, &str)]) -> Check {
    let mut c = Check::default();
    let _ = super::compile(mode, package, sources, &mut |d| {
        let e = Error { at: d.at.clone(), message: d.message.clone() };
        match d.severity {
            Severity::Error => c.errors.push(e),
            Severity::Warning => c.warnings.push(e),
        }
        Ok(())
    });
    c
}

pub(crate) fn define_main(body: &str) -> String {
    format!("{{% define main %}}\n{body}{{% end %}}")
}

pub(crate) fn main_package(params: &[(&str, &str)], result: &str) -> Package<'static> {
    package(SCHEMA, "", &[], &main_with(params, result))
}

fn flat(src: &str) -> String {
    let defines = parse::parse(src).unwrap_or_else(|e| panic!("{src:?}: {e:?}"));
    let mut out = String::new();
    for d in &defines {
        out.push_str(&format!("[define {}", d.name.text));
        if let Some(params) = &d.params {
            let params: Vec<String> = params.iter().map(|(n, t)| format!("{}:{}", n.text, t.text)).collect();
            out.push_str(&format!("({})", params.join(",")));
        }
        out.push(':');
        for n in &d.body {
            match n {
                Node::Text(t) => out.push_str(&t.text),
                Node::Expr(e) => out.push_str(&format!("<{}>", e.text)),
                Node::If(c) => out.push_str(&format!("[if {}:", c.text)),
                Node::Elif(_, c) => out.push_str(&format!("[elif {}:", c.text)),
                Node::Else(_) => out.push_str("[else:"),
                Node::For { index, var, list } => {
                    let i = index.as_ref().map(|i| format!("{},", i.text)).unwrap_or_default();
                    out.push_str(&format!("[for {i}{} in {}:", var.text, list.text));
                }
                Node::Let { name, value } => out.push_str(&format!("[let {}={}]", name.text, value.text)),
                Node::End => out.push(']'),
            }
        }
        out.push(']');
    }
    out
}

fn flat_body(body: &str) -> String {
    let all = flat(&define_main(body));
    all.strip_prefix("[define main:").and_then(|s| s.strip_suffix(']')).unwrap().to_string()
}

fn parse_err(src: &str) -> String {
    match compile(Mode::Text, main_package(&[], "string"), &[("t.tmpl", src)]) {
        Ok(_) => panic!("{src:?} compiled"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn whitespace() {
    let cases = [
        ("a\n{% if x %}\nb\n{% end %}\nc\n", "a\n[if x:b\n]c\n"),
        ("a\n  {% if x %}  \n  b\n\t{% end %}\t\n", "a\n[if x:  b\n]"),
        ("a\r\n  {% if x %}\r\nb\r\n{% end %}\r\nc", "a\r\n[if x:b\r\n]c"),
        ("{% if x %}{% end %}\nz\n", "[if x:]z\n"),
        (" {% let a = 1 %} {% let b = 2 %} \nz", "[let a=1][let b=2]z"),
        ("a\n  {% let x = 1 %}", "a\n[let x=1]"),
        ("a\n{% let x = 1 %}  ", "a\n[let x=1]"),
        ("{% let x = 1 %}", "[let x=1]"),
        ("a {% let x = 1 %}\nb", "a [let x=1]\nb"),
        ("{% let x = 1 %}b\n", "[let x=1]b\n"),
        ("{{ x }}\n", "<x>\n"),
        ("  {{ x }} {% let y = 1 %}\n", "  <x> [let y=1]\n"),
        ("{% if x %}{{ y }}{% end %}\n", "[if x:<y>]\n"),
        ("{# c #}\nb", "b"),
        ("a{# c #}b\n", "ab\n"),
        ("  {# a\nb #}  \nc", "c"),
        ("{# c #}{% let x = 1 %}\n", "[let x=1]"),
        ("\n \n\t\n", "\n \n\t\n"),
        ("", ""),
        ("a\n{% let x = 1 %}\n\nb", "a\n[let x=1]\nb"),
    ];
    for (src, want) in cases {
        assert_eq!(flat_body(src), want, "{src:?}");
    }
    assert_eq!(flat("\u{feff}{% define f %}\na\u{feff}{% end %}\n"), "[define f:a\u{feff}]");
}

#[test]
fn tags() {
    let cases = [
        ("{% if a %}1{% elif b %}2{% elif c %}3{% else %}4{% end %}", "[if a:1[elif b:2[elif c:3[else:4]"),
        ("{% for x in xs %}{{ x }}{% end %}", "[for x in xs:<x>]"),
        ("{%for i,x in xs.map(y, y)%}{% end %}", "[for i,x in xs.map(y, y):]"),
        ("{% let x = a == b %}", "[let x=a == b]"),
        ("{{ '}}' + \"%}\" }}", "<'}}' + \"%}\">"),
        ("{{ {'a': {'b': 1}}['a'] }}", "<{'a': {'b': 1}}['a']>"),
        ("{{ '''a'}}'b''' }}", "<'''a'}}'b'''>"),
        ("{{ 'a\\'}}' }}", "<'a\\'}}'>"),
        ("{{ r'a\\' }}", "<r'a\\'>"),
        ("{% if x % 2 == 0 %}{% end %}", "[if x % 2 == 0:]"),
        ("{{ \"{{\" }}", "<\"{{\">"),
        ("{{ pkg // it's\n }}", "<pkg // it's>"),
        ("{% if a // don't\n && b %}{% end %}", "[if a // don't\n && b:]"),
        ("{{ pkg // {\n }}", "<pkg // {>"),
        ("{% let s = \"it's\" // can't\n %}", "[let s=\"it's\" // can't]"),
        ("{{ pkg // }}", "<pkg //>"),
        ("{% if a // %}b{% end %}", "[if a //:b]"),
        ("{{ {'a': 1 // }}\n}['a'] }}", "<{'a': 1 // }}\n}['a']>"),
        ("a }} %} #} { b", "a }} %} #} { b"),
    ];
    for (src, want) in cases {
        assert_eq!(flat_body(src), want, "{src:?}");
    }
    let defines = [
        (
            "{% define f(a: string, b: map<string, list<s64>>) %}{{ a }}{% end %}",
            "[define f(a:string,b:map<string, list<s64>>):<a>]",
        ),
        ("{% define g( ) %}x{% end %}\n{# c #}\n  {% define h %}{% end %}", "[define g():x][define h:]"),
    ];
    for (src, want) in defines {
        assert_eq!(flat(src), want, "{src:?}");
    }
}

#[test]
fn parse_errors() {
    let bodies = [
        ("ab\n  {{ x", "t.tmpl:3:3: unclosed {{"),
        ("{{ 'x }}", "t.tmpl:2:4: unterminated string"),
        ("{{ pkg' }}\n{{ 'x' }}", "t.tmpl:2:7: unterminated string"),
        ("{{ pkg' }}\nit's {{ pkg }}", "t.tmpl:2:7: unterminated string"),
        ("{{ \"a\r\n\" }}", "t.tmpl:2:4: unterminated string"),
        ("{%\u{a0}if x %}", "t.tmpl:2:3: expected a tag name"),
        ("{% end\u{a0}%}", "t.tmpl:2:7: unexpected \"\\u{a0}\""),
        ("{% if a %}{% else %}{% else %}{% end %}", "t.tmpl:2:21: else outside an if, or after its else"),
        ("{% if a %}{% else %}{% elif b %}{% end %}", "t.tmpl:2:21: elif outside an if, or after its else"),
        ("{% for x in xs %}{% elif b %}{% end %}", "t.tmpl:2:18: elif outside an if, or after its else"),
        ("{% bogus %}", "t.tmpl:2:1: unknown tag \"bogus\""),
        ("{% %}", "t.tmpl:2:4: expected a tag name"),
        ("{{ }}", "t.tmpl:2:4: expected an expression"),
        ("{% if %}", "t.tmpl:2:7: expected a condition"),
        ("{% end x %}", "t.tmpl:2:8: unexpected \"x\""),
        ("{% for x xs %}", "t.tmpl:2:10: expected \"in\""),
        ("{% for 1 in xs %}", "t.tmpl:2:8: expected a variable"),
        ("{% let x == 1 %}", "t.tmpl:2:10: expected \"=\""),
        ("{% let x 1 %}", "t.tmpl:2:10: expected \"=\""),
        ("{% if a %}{% define f() %}{% end %}{% end %}", "t.tmpl:2:11: define is only allowed at the top level"),
    ];
    for (body, want) in bodies {
        assert_eq!(parse_err(&define_main(body)), want, "{body:?}");
    }
    let sources = [
        ("\u{feff}{% define main %}{{ }}", "t.tmpl:1:24: expected an expression"),
        ("\u{feff}\n {# c #}\n x", "t.tmpl:3:2: only a define may be here"),
        ("{% define main %}{% end %} {{ 1 }}", "t.tmpl:1:28: only a define may be here"),
        ("{% if a %}{% end %}", "t.tmpl:1:1: only a define may be here"),
        ("{% let x = 1 %}", "t.tmpl:1:1: only a define may be here"),
        ("{% end %}", "t.tmpl:1:1: end without a block to close"),
        ("{% else %}", "t.tmpl:1:1: else outside an if, or after its else"),
        ("{% bogus %}", "t.tmpl:1:1: unknown tag \"bogus\""),
        ("{% %}", "t.tmpl:1:4: expected a tag name"),
        ("{%\u{a0}define main %}", "t.tmpl:1:3: expected a tag name"),
        ("{% define main %}", "t.tmpl:1:1: block has no end"),
        ("{% define %}{% end %}", "t.tmpl:1:11: expected a name"),
        ("{% define f(): html %}{% end %}", "t.tmpl:1:14: unexpected \": html\""),
        ("{% define f: html %}{% end %}", "t.tmpl:1:12: expected \"(\""),
        ("{% define f(a) %}{% end %}", "t.tmpl:1:14: expected \":\""),
        ("{% define f(1: s64) %}{% end %}", "t.tmpl:1:13: expected a param name"),
        ("{% define f(a: ) %}{% end %}", "t.tmpl:1:16: expected a type"),
        ("{% define f(a: s64: html.html %}{% end %}", "t.tmpl:1:16: expected \")\""),
        ("{% define main x %}{% end %}", "t.tmpl:1:16: expected \"(\""),
    ];
    for (src, want) in sources {
        assert_eq!(parse_err(src), want, "{src:?}");
    }
}

#[test]
fn nesting_limit() {
    let n = MAX_NESTING - 1;
    flat_body(&("{% if a %}".repeat(n) + &"{% end %}".repeat(n)));
    let deep = "{% if a %}".repeat(n + 1);
    assert_eq!(parse_err(&define_main(&deep)), format!("t.tmpl:2:{}: blocks nest more than 100 deep", n * 10 + 1));
    parse_err(&define_main(&"{% for x in a %}".repeat(100_000)));
}

const SCHEMA: &str = r#"{
  "$schema": "laze:schema", "$package": "example:case",
  "model": { "$type": "record", "name": "string", "flag": "bool", "items": { "$type": "list", "of": "item" } },
  "item": { "$type": "record", "name": "string", "n": "u32" },
  "color": { "$type": "enum", "cases": ["red"] }
}"#;

const GEN: Limits = Limits { steps: 1 << 30, bytes: 1 << 28, output: 256 << 20, depth: 64 };

const MODEL: &str = r#"{"name":"m","flag":true,"items":[{"name":"a","n":1},{"name":"b","n":2},{"name":"c","n":3}]}"#;

fn model_schema() -> Package<'static> {
    crate::schemas::leak_link(SCHEMA.as_bytes())
}

fn decode(l: Package<'_>, json: &str, arena: &mut Arena) -> (u32, u64) {
    let ty = l.get("model").unwrap();
    let off = crate::json::decode(ty, json.as_bytes(), arena).unwrap();
    (off, ty.validate(&mut Arena::new(), View { mem: arena.as_bytes(), off }).unwrap())
}

fn render_within(defines: &str, body: &str, limits: Limits) -> Result<String, String> {
    let l = main_package(&[("schema", "c.model"), ("pkg", "string")], "string");
    let mut arena = Arena::new();
    let (off, _) = decode(model_schema(), MODEL, &mut arena);
    let args = [Arg::Value(View { mem: arena.as_bytes(), off }), Arg::Text("p")];
    let sources = [("defs.tmpl", defines), ("main.tmpl", &define_main(body))];
    sets::run(l, &sources, &[], &args, Budget::Fixed(limits)).map(|r| r.0)
}

fn main(defines: &str, body: &str) -> String {
    render_within(defines, body, GEN).unwrap_or_else(|e| panic!("{defines:?} {body:?}: {e}"))
}

fn main_err(defines: &str, body: &str) -> String {
    match render_within(defines, body, GEN) {
        Ok(out) => panic!("{defines:?} {body:?} rendered {out:?}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn render_basics() {
    let cases = [
        ("{{ pkg }}: {{ schema.name }}\n", "p: m\n"),
        (
            "{% for i, it in schema.items %}\n{{ i }} {{ it.name }}={{ it.n }}\n{% end %}\n",
            "0 a=1\n1 b=2\n2 c=3\n",
        ),
        ("{{ -3 }} {{ 18446744073709551615u }}", "-3 18446744073709551615"),
        ("{% if schema.flag %}\nyes\n{% else %}\nno\n{% end %}\n", "yes\n"),
        ("{% for it in schema.items %}{% if it.n == 1u %}one{% elif it.n == 2u %}two{% else %}many{% end %} {% end %}", "one two many "),
        ("{% let x = schema.items.map(i, i.name) %}{{ x.join(', ') }}", "a, b, c"),
        ("{{ 'a-b'.replace('-', '_').upperAscii() }}", "A_B"),
        ("{% let x = 1 %}{% for x in ['a'] %}{% let x = 'b' %}{{ x }}{% end %}{{ x }}", "b1"),
        ("{% if true %}{% let y = 2 %}{{ y }}{% end %}{% let y = 'z' %}{{ y }}", "2z"),
        ("{{ \"{{\" }} x }}", "{{ x }}"),
        ("{{ {\"a\": {\"b\": 1}}[\"a\"][\"b\"] }}", "1"),
        ("{{ pkg // it's\n }}{% if schema.flag // {\n %}y{% end %}", "py"),
        ("{{ pkg // }}", "p"),
        ("a{# {{ nope }} #}b", "ab"),
    ];
    for (src, want) in cases {
        assert_eq!(main("", src), want, "{src:?}");
    }
}

#[test]
fn defines() {
    let cases = [
        ("\n{% define hi(s: string) %}hi {{ s }}\n{% end %}\n\n", "{{ hi(pkg) }}!", "hi p\n!"),
        ("{% define stars(n: s64) %}{% if n > 0 %}*{{ stars(n - 1) }}{% end %}{% end %}", "{{ stars(3) }}", "***"),
        (
            "{% define f(it: c.item, p: string) %}{{ p }}.{{ it.name }}{% end %}",
            "{% let pk = 1 %}{{ schema.items.map(i, f(i, pkg)).join(' ') }}",
            "p.a p.b p.c",
        ),
        ("{% define a() %}A{{ b() }}{% end %}{% define b() %}B{% end %}", "{{ a() }}", "AB"),
        ("{% define e() %}{% end %}", "{% if e() == '' %}empty{% end %}", "empty"),
        (
            "{% define n(xs: list<string>, m: map<string, s64>) %}{{ size(xs) + size(m) }}{% end %}",
            "{{ n(['a'], {'k': 2}) }}{{ n([], {}) }}",
            "20",
        ),
        (
            "{% define n(xs: list<c.item>, o: option<c.item>) %}{{ size(xs) }}{{ o.hasValue() ? o.value().name : '-' }}{% end %}",
            "{{ n(schema.items, optional.none()) }}{{ n([schema.items[0]], optional.of(schema.items[1])) }}",
            "3-1b",
        ),
        ("{% define n(c: c.item) %}{{ c.name }}{% end %}", "{{ n(schema.items[0]) }}", "a"),
    ];
    for (defines, body, want) in cases {
        assert_eq!(main(defines, body), want, "{body:?}");
    }
    let f = "{% define f(n: s64) %}{% if n > 0 %}{{ f(n - 1) }}{% else %}done{% end %}{% end %}";
    assert_eq!(main(f, "{{ f(62) }}"), "done");
    assert_eq!(main_err(f, "{{ f(63) }}"), "defs.tmpl:1:40: define calls nest more than 64 deep");
}

#[test]
fn deep_expressions() {
    let deep = "'' + (".repeat(100) + "f(n - 1)" + &")".repeat(100);
    let f = format!("{{% define f(n: s64) %}}{{% if n > 0 %}}{{{{ {deep} }}}}{{% end %}}{{% end %}}");
    let e = main_err(&f, "{{ f(64) }}");
    assert!(e.ends_with(": define calls nest more than 64 deep"), "{e}");
}

#[test]
fn streams() {
    let l = package(SCHEMA, r#""site":{"$type":"interface","s":"string","xs":{"$type":"list","of":"s64"}}"#, &["site"], &main_of("string"));
    let src = "{% define line() %}{{ site.s }}\n{% end %}{% define main %}{% for _ in site.xs %}{{ site.s }}\n{% end %}{{ line() }}{% end %}";
    let set = sets::set(l, &[("main.tmpl", src)]).unwrap();
    let s = format!("{:?}", "x".repeat(999));
    let xs = format!("{:?}", vec![0; 99]);
    let host = answers(l.interface("site").unwrap(), &[("s", &s), ("xs", &xs)]);
    let instance = Instance::new(set, &[&host]).unwrap();
    let export = instance.export("page").unwrap();
    let mut writes = Vec::new();
    let mut sink = |b: &[u8]| -> Result<(), crate::link::Refused> {
        writes.push(b.len());
        Ok(())
    };
    sets::render_to(&export, 0, &[], Budget::Fixed(GEN), &mut Arena::new(), &mut sink, &mut Vec::new()).unwrap();
    assert_eq!(writes.iter().sum::<usize>(), 100_000);
    let (last, full) = writes.split_last().unwrap();
    assert!(full.iter().all(|&n| n == CHUNK) && *last <= CHUNK, "{writes:?}");
}

#[test]
fn compile_errors() {
    let cases = [
        ("", "a\n  {{ schema.nope }}", "main.tmpl:3:6: type error: undefined field 'nope'"),
        ("", "{{ schema.flag }}", "main.tmpl:2:4: {{ }} needs a string, an integer or html, not bool"),
        ("", "{{ schema.items }}", "main.tmpl:2:4: {{ }} needs a string, an integer or html, not list<c.item>"),
        ("", "{% if 1 %}{% end %}", "main.tmpl:2:7: a condition must be a bool, not s64"),
        ("", "{% if true %}{% elif schema %}{% end %}", "main.tmpl:2:22: a condition must be a bool, not c.model"),
        ("", "{% for x in schema.name %}{% end %}", "main.tmpl:2:13: a for loop's range must be a list, not string"),
        ("", "{% for x in schema.items %}{% end %}{{ x.name }}", "main.tmpl:2:40: type error: undeclared reference to 'x'"),
        ("", "{% for i, i in [1] %}{% end %}", "main.tmpl:2:11: i is bound twice"),
        ("{% define f(a: s64, a: s64) %}{% end %}", "", "defs.tmpl:1:21: duplicate param a"),
        ("{% define f() %}{% end %}{% define f() %}{% end %}", "", "defs.tmpl:1:36: f is defined twice"),
        ("{% define main %}{% end %}", "", "main.tmpl:1:11: main is defined twice"),
        ("{% define f %}{% end %}", "", "defs.tmpl:1:11: f is not a func of an exported interface: it needs its params"),
        ("{% define size() %}{% end %}", "", "defs.tmpl:1:11: function \"size\" is a builtin"),
        (
            "{% define f(a: s64) %}{% end %}",
            "{{ f('s') }}",
            "main.tmpl:2:4: type error: f's argument a is of type string, which f can't take",
        ),
        ("{% define f() %}{{ nope }}{% end %}", "", "defs.tmpl:1:20: type error: undeclared reference to 'nope'"),
        ("{% define f() %}{{ nope }}{% end %}{% define g(x: nope) %}{% end %}", "", "defs.tmpl:1:51: no type nope"),
        ("{% define f() %}{{ nope }}{% end %}", "{{ nope }}", "defs.tmpl:1:20: type error: undeclared reference to 'nope'"),
        ("", "{% let in = 1 %}", "main.tmpl:2:8: CEL can't refer to in"),
        ("", "{% let null = 1 %}", "main.tmpl:2:8: CEL can't refer to null"),
        ("", "{% for true in [1] %}{% end %}", "main.tmpl:2:8: CEL can't refer to true"),
        ("", "{% for i, false in [1] %}{% end %}", "main.tmpl:2:11: CEL can't refer to false"),
        ("{% define f(in: s64) %}{% end %}", "", "defs.tmpl:1:13: CEL can't refer to in"),
        ("{% define null() %}{% end %}", "", "defs.tmpl:1:11: CEL can't call null"),
    ];
    for (defines, body, want) in cases {
        assert_eq!(main_err(defines, body), want, "{defines:?} {body:?}");
    }
}

#[test]
fn arguments() {
    let defines = "{% define f(xs: list<string>) %}{% end %}{% define g(o: option<s64>) %}{% end %}\
        {% define h(m: map<string, option<s64>>) %}{% end %}{% define n(n: s64) %}{% end %}";
    for ok in [
        "{{ f([]) }}{{ h({}) }}{{ h({'a': optional.none()}) }}",
        "{{ f(['a', 'b']) }}{{ f(schema.items.map(i, i.name)) }}{{ f(schema.flag ? [] : ['a']) }}",
        "{{ f([?optional.of('a'), 'b']) }}{{ g(optional.of(1)) }}",
        "{% let xs = ['a'] %}{{ f(xs) }}{% for x in [1, 2] %}{{ n(x) }}{% end %}",
        "{{ n([1, 2].map(x, x + 1)[0]) }}",
    ] {
        assert_eq!(main(defines, ok), "", "{ok:?}");
    }
    let any = |f: &str, arg: &str, t: &str| format!("type error: {f}'s argument {arg} is of type {t}, which {f} can't take");
    let cases = [
        ("{{ f(['abc', 1][0]) }}", "2:4:", any("f", "xs", "any")),
        ("{{ f([['a'], 1][0]) }}", "2:4:", any("f", "xs", "any")),
        ("{% let e = [] %}{{ f(e) }}", "2:12:", "type error: the type of [] is not known".into()),
        ("{{ n([[1], 'a'][0] == 1 ? 1 : [1, 'a'][0]) }}", "2:4:", any("n", "n", "any")),
        ("{{ f([1, 'a'].map(x, x)) }}", "2:4:", any("f", "xs", "list<any>")),
        ("{% for x in [1, 'a'] %}{{ n(x) }}{% end %}", "2:27:", any("n", "n", "any")),
        ("{{ i18n.t(['a', 1][0], []) }}", "2:4:", any("i18n.t", "k", "any")),
    ];
    let i18n = r#""i18n":{"$type":"interface","t":{"$type":"func","params":{"k":"string","os":{"$type":"list","of":{"$type":"option","of":"s64"}}},"result":"string"}}"#;
    let l = package(SCHEMA, i18n, &["i18n"], &main_with(&[("schema", "c.model"), ("pkg", "string")], "string"));
    for (body, at, why) in cases {
        let e = compile(Mode::Text, l, &[("defs.tmpl", defines), ("main.tmpl", &define_main(body))]).unwrap_err();
        assert_eq!(e.to_string(), format!("main.tmpl:{at} {why}"), "{body:?}");
    }
}

#[test]
fn check_finds_all() {
    let check = |sources: &[(&str, &str)]| {
        let c = check(Mode::Text, main_package(&[("schema", "c.model")], "string"), sources);
        let all = |es: Vec<Error>| es.iter().map(|e| e.to_string()).collect::<Vec<_>>();
        (all(c.errors), all(c.warnings))
    };
    let (errors, _) = check(&[("a", "x {{"), ("b", "{% define main %}{{ nope }}{% end %}"), ("c", "{% end %}")]);
    assert_eq!(errors, ["a:1:3: unclosed {{", "c:1:1: end without a block to close"]);
    let defs = "{% define f(a: s64) %}{{ a + 'x' }}{% end %}\n{% define g() %}{{ nope }}{% end %}\n\
        {% define h() %}{% end %}";
    let (errors, warnings) = check(&[("defs.tmpl", defs), ("main.tmpl", "{% define main %}{{ schema.nope }}{{ h() }}{% end %}")]);
    assert_eq!(
        errors,
        [
            "defs.tmpl:1:26: type error: found no matching overload for '_+_' applied to [s64, string]",
            "defs.tmpl:2:20: type error: undeclared reference to 'nope'",
            "main.tmpl:1:21: type error: undefined field 'nope'",
        ]
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let (errors, _) = check(&[("a", "{% define f(a: s64, a: s64) %}{% end %}{% define main %}{{ nope }}{% end %}"), ("b", "{% define g %}{% end %}")]);
    assert_eq!(errors, ["a:1:21: duplicate param a", "b:1:11: g is not a func of an exported interface: it needs its params"]);
    assert_eq!(check(&[("a", "")]).0, ["page.main: no define for the func main"]);

    let defs = "{% define f(a: s64, b: s64) %}{{ b }}{{ f(a, b) }}{% end %}\n{% define g() %}{{ f(1, 2) }}{% end %}";
    let body = "{% let x = 1 %}{% let y = 2 %}{{ y }}{% for i, it in schema.items %}{% let n = it.name %}{% end %}";
    let (errors, warnings) = check(&[("main.tmpl", &define_main(body)), ("defs.tmpl", defs)]);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        warnings,
        [
            "defs.tmpl:2:11: define g is never called",
            "main.tmpl:2:8: let x is never used",
            "main.tmpl:2:45: loop variable i is never used",
            "main.tmpl:2:76: let n is never used",
        ]
    );
    let (_, warnings) = check(&[("a", "{% define main %}{% end %}{% define f(a: s64) %}{{ f(1) }}{% end %}")]);
    assert_eq!(warnings, ["page.main.schema: param schema is never used", "a:1:37: define f is never called", "a:1:39: param a is never used"]);
    let body = "{% for _ in schema.items %}{% let _ = 1 %}{% end %}{% let k = 1 %}{{ [2].map(k, k).size() }}";
    assert_eq!(check(&[("a", &define_main(body))]).1, ["a:2:59: let k is never used"]);
    let src = "{% define main %}<div>{% for x in schema.items %}{% let y = 1 %}<template></template>{{ x.name }}{% end %}</div>{% end %}";
    let c = self::check(Mode::Html, main_package(&[("schema", "c.model"), ("p", "s64")], "html.html"), &[("a", src)]);
    let warnings: Vec<String> = c.warnings.iter().map(|e| e.to_string()).collect();
    assert!(c.errors.is_empty(), "{:?}", c.errors);
    assert_eq!(warnings, ["page.main.p: param p is never used", "a:1:57: let y is never used"]);
}

#[test]
fn types() {
    let param = |t: &str| {
        let src = format!("{{% define main %}}{{% end %}}{{% define f(a: {t}) %}}{{% end %}}");
        compile(Mode::Text, main_package(&[], "string"), &[("a", &src)]).map_err(|e| e.to_string())
    };
    for t in ["bool", "s8", "s64", "u32", "u64", "f32", "f64", "char", " string ", "c.model", "list< list<s64> >", "map<bool, s64>",
        "map<string, list<option<f64>>>", "c.color", "list<c.item>", "map<u64, c.model>"] {
        assert!(param(t).is_ok(), "{t:?}: {:?}", param(t));
    }
    let deep = format!("{}s64{}", "list<".repeat(256), ">".repeat(256));
    for t in ["list<>", "list<s64, s64>", "map<s64>", "map<f64, s64>", "list<s64><s64>", "set<s64>", "string\u{a0}", "list\u{a0}<s64>", &deep] {
        assert_eq!(param(t).unwrap_err(), format!("a:1:42: invalid type {t:?}"), "{t:?}");
    }
    for (t, want) in [("int", "no type int"), ("any", "no type any"), ("list", "no type list"), ("list<nope>", "no type nope"),
        ("item", "no type item"), ("c.nope", "c has no type nope"), ("d.item", "no package d")] {
        assert_eq!(param(t).unwrap_err(), format!("a:1:42: {want}"), "{t:?}");
    }
}

#[test]
fn duplicate_source() {
    let e = compile(Mode::Text, main_package(&[], "string"), &[("a", "{% define main %}{% end %}"), ("b", ""), ("a", "{{")]).unwrap_err();
    assert_eq!(e.to_string(), "a: duplicate source");
}

#[test]
fn eval_errors() {
    let f = "{% define f(m: c.model) %}{{ [m][size(m.items)].items[9].n }}{% end %}";
    let cases = [
        ("", "x\n{{ schema.items[5].name }}", "main.tmpl:3:4: index out of bounds: 5"),
        ("", "{% if 1 / 0 == 1 %}{% end %}", "main.tmpl:2:7: division by zero"),
        (f, "{{ 'a' + f(schema) }}", "defs.tmpl:1:30: index out of bounds: 3"),
        (f, "{% if f(schema) == '' || true %}{% end %}", "defs.tmpl:1:30: index out of bounds: 3"),
    ];
    for (defines, body, want) in cases {
        assert_eq!(main_err(defines, body), want, "{body:?}");
    }
}

fn small_stack(f: impl FnOnce() + Send + 'static) {
    if cfg!(target_family = "wasm") {
        f()
    } else {
        std::thread::Builder::new().stack_size(1 << 20).spawn(f).unwrap().join().unwrap()
    }
}

#[test]
fn cel_error_locations() {
    let cases = [
        ("{% if true &&\n   1 + %}{% end %}", "main.tmpl:3:7: syntax error: unexpected end of input"),
        ("{{ pkg +\n  nope }}", "main.tmpl:3:3: type error: undeclared reference to 'nope'"),
        ("{{ [1, 2].map(x, x.y) }}", "main.tmpl:2:18: type error: type s64 does not support field selection"),
        ("{{ pkg\u{a0} }}", "main.tmpl:2:7: syntax error: token recognition error"),
        ("{{ pkg \u{a0} + pkg }}", "main.tmpl:2:8: syntax error: token recognition error"),
    ];
    for (src, want) in cases {
        assert_eq!(main_err("", src), want, "{src:?}");
    }
}

#[test]
fn value_depth() {
    let nest = |inner: &str| "[".repeat(10) + inner + &"]".repeat(10);
    let lets = |n: usize, wrap: &dyn Fn(&str) -> String| {
        let mut src = "{% let a0 = 1 %}\n".to_string();
        for i in 0..n {
            src += &format!("{{% let a{} = {} %}}\n", i + 1, wrap(&format!("a{i}")));
        }
        src + "done"
    };
    assert_eq!(main("", &lets(20, &nest)), "done");
    assert_eq!(main_err("", &lets(30, &nest)), "main.tmpl:27:14: this value may nest more than 250 deep");
    let dyn_nest = |inner: &str| format!("[{}, 1]", nest(inner));
    assert_eq!(main_err("", &lets(30, &dyn_nest)), "main.tmpl:23:14: this value may nest more than 250 deep");
    let fors = "{% for a in [[1]] %}".to_string() + &"{% for a in [[[[[[[[[[a]]]]]]]]]] %}".repeat(30);
    assert_eq!(main_err("", &(fors + &"{% end %}".repeat(31))), "main.tmpl:2:1005: this value may nest more than 250 deep");
    let src =
        lets(20, &dyn_nest).replace("done", "{{ a20 == a20 ? 'eq' : 'ne' }} {{ [a20, 1] == [a20, 2] ? 'eq' : 'ne' }}");
    small_stack(move || assert_eq!(main("", &src), "eq ne"));
}

#[test]
fn many_lets() {
    let src: String = (0..20000)
        .map(|i| format!("{{% let a{i} = {} %}}\n", if i == 0 { "1".into() } else { format!("a{} + 1", i - 1) }))
        .collect();
    assert_eq!(main("", &(src + "{{ a19999 }}")), "20000");
    let src = "{% let y = 1 %}".repeat(1 << 16);
    assert_eq!(main_err("", &src), "main.tmpl:1:11: define main holds more than 65535 values at once");
}

#[test]
fn source_limit() {
    let large = " ".repeat(MAX_SOURCE + 1);
    let want = "t: the sources are larger than 4194304 bytes";
    let half = &large[..MAX_SOURCE / 2 + 1];
    let set = compile(Mode::Text, main_package(&[], "string"), &[("s", half), ("t", half)]);
    assert_eq!(set.unwrap_err().to_string(), want);
    let label = &large[..MAX_SOURCE / 2];
    let set = compile(Mode::Text, main_package(&[], "string"), &[(label, half)]);
    assert_eq!(set.unwrap_err().message, "the sources are larger than 4194304 bytes");
    let sources = [("a", "{% define main %}{% if %}{% end %}{% end %}"), ("s", half), ("t", half)];
    let errors = check(Mode::Text, main_package(&[], "string"), &sources).errors;
    assert_eq!(errors.iter().map(|e| e.to_string()).collect::<Vec<_>>(), [want]);
    let labels: Vec<String> = (0..=MAX_SOURCES).map(|i| format!("s{i}")).collect();
    let sources: Vec<(&str, &str)> = labels.iter().map(|l| (l.as_str(), "")).collect();
    let set = compile(Mode::Text, main_package(&[], "string"), &sources);
    assert_eq!(set.unwrap_err().to_string(), "a set has more than 1024 sources");
}

#[test]
fn many_warnings_with_long_labels() {
    let package = main_package(&[], "string");
    let text = format!("{{% define main %}}{}{{% end %}}", "{% let v = 1 %}".repeat(50000));
    let timed = |prefix: &str| {
        let labels = [format!("{prefix}a"), format!("{prefix}b")];
        let sources = [(labels[1].as_str(), "{% define f() %}{% end %}"), (labels[0].as_str(), text.as_str())];
        let start = std::time::Instant::now();
        let warnings = check(Mode::Text, package, &sources).warnings;
        let elapsed = start.elapsed();
        assert_eq!(warnings.len(), 50001);
        assert_eq!(warnings[49999].to_string(), format!("{}:1:750010: let v is never used", labels[0]));
        assert_eq!(warnings[50000].to_string(), format!("{}:1:11: define f is never called", labels[1]));
        elapsed
    };
    let (short, long) = (timed(""), timed(&"x".repeat(MAX_SOURCE * 2 / 5)));
    // A busy machine can more than double a time, so the bound is loose.
    assert!(long < short * 20, "{short:?} with short labels, {long:?} with long ones");
}

#[test]
fn many_params() {
    let set = |names: &[String]| {
        let params: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "s64")).collect();
        let l = package(SCHEMA, "", &[], &main_with(&params, "string"));
        compile(Mode::Text, l, &[("a", "{% define main %}x{% end %}")]).map(|_| ())
    };
    let names: Vec<String> = (0..15).map(|i| format!("p{i}")).collect();
    assert_eq!(set(&names), Ok(()));
}

#[test]
fn many_defines() {
    let src: String = (0..4000).map(|i| format!("{{% define f{i}(a: string) %}}{{{{ a }}}}{{% end %}}\n")).collect();
    assert_eq!(main(&src, "{{ f3999('x') }}"), "x");
}

#[test]
fn budgets() {
    let mut src = "{% let s0 = 'xxxxxxxxxx' %}\n".to_string();
    for i in 1..10 {
        src += &format!("{{% let s{i} = {} %}}\n", vec![format!("s{}", i - 1); 10].join(" + "));
    }
    assert_eq!(main_err("", &(src + "{{ size(s9) }}")), "main.tmpl:9:13: memory_limit");
    let src = "{% let l = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10] %}\n\
        {% for a in l %}{% for b in l %}{% for c in l %}{% end %}{% end %}{% end %}done";
    let within = |steps| render_within("", src, Limits { steps, ..GEN }).map_err(|e| e.to_string());
    assert_eq!(within(1582).unwrap(), "done");
    assert_eq!(within(1581).unwrap_err(), "main.tmpl:3:80: cost_limit");
    assert_eq!(within(1578).unwrap_err(), "main.tmpl:3:13: cost_limit");
    assert_eq!(within(1000).unwrap_err(), "main.tmpl:3:45: cost_limit");
    let src = "{% let l = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10] %}{% let m = l.filter(x, x > 0) %}done";
    let within = |steps| render_within("", src, Limits { steps, ..GEN }).map_err(|e| e.to_string());
    assert_eq!(within(135).unwrap(), "done");
    assert_eq!(within(134).unwrap_err(), "main.tmpl:2:82: cost_limit");
    assert_eq!(within(132).unwrap_err(), "main.tmpl:2:78: cost_limit");
    assert_eq!(within(131).unwrap_err(), "main.tmpl:2:57: cost_limit");
    assert_eq!(within(50).unwrap_err(), "main.tmpl:2:57: cost_limit");
}

#[test]
fn arguments_count_together() {
    let decls = r#""ints":{"$type":"list","of":"s64"},"bytes":{"$type":"list","of":"u8"}"#;
    let l = package(SCHEMA, decls, &[], &main_with(&[("a", "ints"), ("b", "ints"), ("s", "string"), ("y", "bytes")], "string"));
    let mut arena = Arena::new();
    let off = crate::json::decode(l.get("ints").unwrap(), b"[1,2,3,4,5,6,7]", &mut arena).unwrap();
    let ints = View { mem: arena.as_bytes(), off };
    let src = define_main("{{ size(a) + size(b) + size(s) + size(y) }}");
    let within = |bytes, y: &[u8]| {
        let args = [Arg::Value(ints), Arg::Value(ints), Arg::Text("12345"), Arg::Bytes(y)];
        sets::run(l, &[("main.tmpl", &src)], &[], &args, Budget::Fixed(Limits { bytes, ..GEN })).map(|r| r.0)
    };
    let all = 4 * 8 + 2 * 64 + 5 + 3;
    assert_eq!(within(all, &[0; 3]).unwrap(), "22");
    assert_eq!(within(all - 1, &[0; 3]).unwrap_err(), "memory_limit");
    assert_eq!(within(u64::MAX, &vec![0; 1 << 28]).unwrap_err(), "memory_limit");
}

#[test]
fn define_result_bytes() {
    let l = main_package(&[("pkg", "string")], "string");
    let d = "{% define d(i: s64) %}xxxxxxxx{% end %}";
    let within = |body: &str, bytes| {
        let sources = [("defs.tmpl", d), ("main.tmpl", &define_main(body))];
        sets::run(l, &sources, &[], &[Arg::Text("p")], Budget::Fixed(Limits { bytes, ..GEN })).map(|r| r.0)
    };
    let xs = "x".repeat(16);
    assert_eq!(within("{{ d(1) }}{{ d(2) }}", 9).unwrap(), xs);
    let kept = "{% let a = d(1) %}{% let b = d(2) %}{{ a }}{{ b }}";
    assert_eq!(within(kept, 41).unwrap(), xs);
    assert_eq!(within(kept, 40).unwrap_err(), "defs.tmpl:1:31: memory_limit");
    assert_eq!(within(kept, 32).unwrap_err(), "defs.tmpl:1:23: memory_limit");
    assert_eq!(within(kept, 25).unwrap_err(), "defs.tmpl:1:23: memory_limit");
    assert_eq!(within(kept, 24).unwrap_err(), "defs.tmpl:1:31: memory_limit");
}

#[test]
fn output_limit() {
    let big = format!("{{% define big(i: s64) %}}{}{{% end %}}", "x".repeat(1 << 20));
    let body = "{% let l = [1, 1] %}\n{% for i in l %}{{ big(i) }}{% end %}";
    let within = |limits| render_within(&big, body, limits).map(|o| o.len()).map_err(|e| e.to_string());
    assert_eq!(within(Limits { output: 2 << 20, ..GEN }), Ok(2 << 20));
    assert_eq!(within(Limits { output: (2 << 20) - 1, ..GEN }), Err("defs.tmpl:1:25: the output is larger than 2097151 bytes".into()));
}

#[test]
fn exports_spend_their_callers_bytes() {
    let ui = r#"{"$schema":"laze:schema","$package":"example:ui","ui":{"$type":"interface","pad":{"$type":"func","params":{"out":{"$type":"sink","of":"u8"}}}},"w":{"$type":"world","exports":["ui"]}}"#;
    let top = r#"{"$schema":"laze:schema","$package":"example:top","$use":{"ui":"example:ui"},"page":{"$type":"interface","main":{"$type":"func","params":{"out":{"$type":"sink","of":"u8"}}}},"w":{"$type":"world","imports":["ui.ui"],"exports":["page"]}}"#;
    let ls = sets::packages(&[ui, top]);
    let pad = sets::instance(sets::set(ls[0], &[("ui.tmpl", "{% define pad %}xxxx{% end %}")]).unwrap(), &[]).export("ui").unwrap();
    let within = |main: &str, bytes| {
        let source = ("top.tmpl", main);
        sets::run(ls[1], &[source], &[&pad], &[], Budget::Fixed(Limits { bytes, ..GEN })).map(|r| r.0)
    };
    assert_eq!(within("{% define main %}{{ ui.ui.pad() }}{% end %}", 0).unwrap(), "xxxx");
    let kept = "{% define main %}{% let v = ui.ui.pad() %}{{ v }}{% end %}";
    assert_eq!(within(kept, 12).unwrap(), "xxxx");
    for bytes in 0..12 {
        assert_eq!(within(kept, bytes).unwrap_err(), "top.tmpl:1:29: memory_limit", "{bytes} bytes");
    }
}

#[test]
fn a_callee_s_report_refused_ends_the_render() {
    let sinks = r#""out":{"$type":"sink","of":"html.html"},"reports":{"$type":"sink","of":"html.report"}"#;
    let ui = format!(r#"{{"$schema":"laze:schema","$package":"example:ui","$use":{{"html":"laze:html"}},"ui":{{"$type":"interface","link":{{"$type":"func","params":{{"u":"string",{sinks}}}}}}},"w":{{"$type":"world","exports":["ui"]}}}}"#);
    let top = format!(r#"{{"$schema":"laze:schema","$package":"example:top","$use":{{"ui":"example:ui","html":"laze:html"}},"page":{{"$type":"interface","main":{{"$type":"func","params":{{{sinks}}}}}}},"w":{{"$type":"world","imports":["ui.ui"],"exports":["page"]}}}}"#);
    let ls = sets::packages(&[&ui, &top]);
    let link = sets::instance(sets::set(ls[0], &[("ui.tmpl", "{% define link %}<a href=\"{{ u }}\">x</a>{% end %}")]).unwrap(), &[]).export("ui").unwrap();
    let link: &'static dyn Implementation = Box::leak(Box::new(link));
    let set = sets::set(ls[1], &[("top.tmpl", "{% define main %}<p>{{ ui.ui.link('javascript:x') }}</p>{% end %}")]).unwrap();
    let export = sets::instance(set, &[link]).export("page").unwrap();
    let mut out = Vec::new();
    let mut refuse = |_: View<'_>| -> Result<(), crate::link::Refused> { Err(crate::link::Refused) };
    let mut args = [Arg::Sink(&mut out), Arg::Values(&mut refuse)];
    assert_eq!(export.func("main").unwrap().render(&mut Arena::new(), &mut args, Budget::Fixed(GEN)), Err(RenderError::Refused));
}

#[test]
fn a_refused_write_that_a_callee_ignores_ends_the_render() {
    let h = r#""h":{"$type":"interface","w":{"$type":"func","params":{"out":{"$type":"sink","of":"u8"}}}}"#;
    let l = package(SCHEMA, h, &["h"], &main_of("string"));
    let h = Host {
        interface: l.interface("h").unwrap(),
        answer: Box::new(|_, args, _| {
            let [Arg::Sink(out)] = args else { panic!("the sink of w") };
            let _ = out.write(b"0123456789");
            Ok(0)
        }),
    };
    let render = |body: &str, limits, out: &mut dyn crate::link::Sink| {
        let set = sets::set(l, &[("main.tmpl", &define_main(body))]).unwrap();
        let instance = Instance::new(set, &[&h]).unwrap();
        let export = instance.export("page").unwrap();
        sets::render_to(&export, 0, &[], Budget::Fixed(limits), &mut Arena::new(), out, &mut Vec::new()).map(drop).map_err(|e| e.to_string())
    };
    let (hole, value) = ("{{ h.w() }}", "{% let v = h.w() %}{{ v }}");
    assert_eq!(render(hole, Limits { output: 9, ..GEN }, &mut Vec::new()).unwrap_err(), "main.tmpl:2:4: the output is larger than 9 bytes");
    assert_eq!(render(value, Limits { bytes: 9, ..GEN }, &mut Vec::new()).unwrap_err(), "main.tmpl:2:12: memory_limit");
    let mut refuse = |_: &[u8]| Err(crate::link::Refused);
    assert_eq!(render(hole, GEN, &mut refuse).unwrap_err(), "refused");
}

#[test]
fn reports_share_the_label_of_their_source() {
    let l = main_package(&[("u", "string")], "html.html");
    let label = "x".repeat(1 << 20);
    let set = sets::set(l, &[(&label, &define_main(&"<a href=\"{{ u }}\">".repeat(5000)))]).unwrap();
    let export = sets::instance(set, &[]).export("page").unwrap();
    let mut n = 0;
    let mut count = |v: View<'_>| -> Result<(), crate::link::Refused> {
        let r = crate::html::Report(v);
        assert_eq!((r.label().as_str(), r.col()), (label.as_str(), 13 + 18 * n));
        n += 1;
        Ok(())
    };
    let mut args = [Arg::Text("javascript:x"), Arg::Sink(&mut Vec::new()), Arg::Values(&mut count)];
    export.func("main").unwrap().render(&mut Arena::new(), &mut args, Budget::Untrusted).unwrap();
    assert_eq!(n, 5000);
}

#[test]
fn exports() {
    let page = r#""page":{"$type":"func","params":{"title":"string","n":"s64","out":{"$type":"sink","of":"u8"}}},"item":{"$type":"func","params":{"i":"c.item","out":{"$type":"sink","of":"u8"}}}"#;
    let l = package(SCHEMA, r#""site":{"$type":"interface","schema":"c.model"}"#, &["site"], page);
    let src = "{% define page %}{{ title }} {{ n }}: {% for i in site.schema.items %}{{ item(i) }}{% end %}{% end %}\n\
        {% define item %}[{{ i.name }}]{% end %}{% define private() %}{% end %}";
    let set = sets::set(l, &[("pages.tmpl", src)]).unwrap();
    let host = answers(l.interface("site").unwrap(), &[("schema", MODEL)]);
    let instance = Instance::new(set, &[&host]).unwrap();
    let export = instance.export("page").unwrap();
    let call = |func: &str, args: &[Arg], limits| sets::render(&export, func, args, Budget::Fixed(limits)).map(|r| r.0).map_err(|e| e.to_string());
    let limits = Limits::untrusted(0);
    assert_eq!(call("page", &[Arg::Text("T"), Arg::Scalar(2)], limits).unwrap(), "T 2: [a][b][c]");
    let mut own = Arena::new();
    let at = crate::json::decode(model_schema().get("item").unwrap(), br#"{"name":"b","n":2}"#, &mut own).unwrap();
    let item = [Arg::Value(View { mem: own.as_bytes(), off: at })];
    assert_eq!(call("item", &item, limits).unwrap(), "[b]");
    assert_eq!(call("page", &[Arg::Text("T")], limits).unwrap_err(), "page.page takes 3 arguments, not 2");
    assert_eq!(call("page", &[Arg::Text("T"), Arg::Text("T")], limits).unwrap_err(), "page.page's argument n is not of its type");
    assert_eq!(call("item", &[Arg::Text("T")], limits).unwrap_err(), "page.item's argument i is not of its type");
    let bad = [Arg::Value(View { mem: &own.as_bytes()[..own.as_bytes().len() - 1], off: at })];
    assert!(call("item", &bad, limits).unwrap_err().starts_with("page.item's argument i: "));
    assert_eq!(call("item", &item, Limits { depth: 0, ..limits }).unwrap_err(), "define calls nest more than 0 deep");
    assert_eq!(call("item", &item, Limits { output: 2, ..limits }).unwrap_err(), "pages.tmpl:2:31: the output is larger than 2 bytes");
    assert_eq!(call("item", &item, Limits { steps: 0, ..limits }).unwrap_err(), "cost_limit");
    assert_eq!(call("item", &item, Limits { steps: 1, ..limits }).unwrap_err(), "pages.tmpl:2:18: cost_limit");
}

#[test]
fn renders_on_several_threads() {
    fn shared<T: Send + Sync>(_: &T) {}
    let l = main_package(&[("schema", "c.model")], "string");
    let src = define_main("{{ schema.name }}{% for i in schema.items %},{{ i.n }}{% end %}");
    let set = sets::set(l, &[("main.tmpl", &src)]).unwrap();
    let instance = Instance::new(set, &[]).unwrap();
    shared(&instance);
    std::thread::scope(|s| {
        for k in 0..4 {
            let instance = &instance;
            s.spawn(move || {
                let mut arena = Arena::new();
                let json = format!(r#"{{"name":"t{k}","flag":true,"items":[{{"name":"a","n":{k}}}]}}"#);
                let (off, _) = decode(model_schema(), &json, &mut arena);
                let export = instance.export("page").unwrap();
                let out = sets::render(&export, "main", &[Arg::Value(View { mem: arena.as_bytes(), off })], Budget::Untrusted).unwrap().0;
                assert_eq!(out, format!("t{k},{k}"));
            });
        }
    });
}

#[test]
fn host_functions() {
    let decls = r#""i18n":{"$type":"interface","t":{"$type":"func","params":{"key":"string"},"result":"string"}},
        "h":{"$type":"interface","money":{"$type":"func","params":{"n":"s64","code":"string"},"result":"string"},
        "now":{"$type":"func","result":"s64"}}"#;
    let l = package(SCHEMA, decls, &["i18n", "h"], &main_of("string"));
    let log = Mutex::new(Vec::new());
    let clock = AtomicI64::new(0);
    let i18n = Host {
        interface: l.interface("i18n").unwrap(),
        answer: Box::new(|_, args, call| {
            let [k] = crate::link::args(args)?;
            match k.text()? {
                "hi" => {
                    let r = call.out.alloc::<crate::view::Str>()?;
                    let s = call.out.alloc_str("hello")?;
                    call.out.at(r).set(s);
                    Ok(r.off().into())
                }
                _ => Err(CallError::Failed("no message".into())),
            }
        }),
    };
    let (log, clock) = (&*Box::leak(Box::new(log)), &*Box::leak(Box::new(clock)));
    let h = Host {
        interface: l.interface("h").unwrap(),
        answer: Box::new(move |name, args, call| {
            log.lock().unwrap().push(name.to_string());
            if name == "now" {
                return Ok((clock.fetch_add(1, Ordering::Relaxed) + 1) as u64);
            }
            let [n, c] = crate::link::args(args)?;
            let s = format!("{}.00 {}", n.scalar::<i64>()?, c.text()?);
            let r = call.out.alloc::<crate::view::Str>()?;
            let s = call.out.alloc_str(&s)?;
            call.out.at(r).set(s);
            Ok(r.off().into())
        }),
    };
    let hosts: [&dyn Implementation; 2] = [&i18n, &h];
    let render = |defines: &str, body: &str, budget| sets::run(l, &[("defs.tmpl", defines), ("main.tmpl", &define_main(body))], &hosts, &[], budget).map(|r| r.0);
    let defines = "{% define price(n: s64) %}{{ h.money(n, 'EUR') }}{% end %}{% define stamp() %}{{ h.now() }}{% end %}";
    let out = render(defines, "{{ i18n.t('hi') }} {{ price(1) }} {{ price(2) }} {{ stamp() }}{{ stamp() }} {{ h.now() }}", Budget::Untrusted);
    assert_eq!(out.unwrap(), "hello 1.00 EUR 2.00 EUR 12 3");
    assert_eq!(*log.lock().unwrap(), ["money", "money", "now", "now", "now"]);
    assert_eq!(render("", "{{ i18n.t('hi') }}", Budget::Fixed(Limits { depth: 1, ..GEN })).unwrap(), "hello");
    let e = render("{% define f() %}x{% end %}", "\n{% if f() + i18n.t('nope') == '' || true %}{% end %}", Budget::Untrusted);
    assert_eq!(e.unwrap_err(), "main.tmpl:3:13: call_failed: i18n.t: no message");
    let set = sets::set(l, &[("main.tmpl", &define_main("{{ i18n.t('hi') }}{{ h.now() }}"))]).unwrap();
    assert_eq!(Instance::new(set, &[&i18n]).err().unwrap().to_string(), "missing_interface: example:set h");
    let cases = [
        ("", "{{ i18n.t(1) }}", "main.tmpl:2:4: type error: i18n.t's argument key is of type s64, which i18n.t can't take"),
        ("", "{% let i18n = 1 %}", "main.tmpl:2:8: i18n names an imported interface"),
        ("{% define f(i18n: s64) %}{% end %}", "", "defs.tmpl:1:13: i18n names an imported interface"),
    ];
    for (defines, body, want) in cases {
        assert_eq!(render(defines, body, Budget::Untrusted).unwrap_err(), want, "{body:?}");
    }
}

#[test]
fn host_scalars_are_of_their_type() {
    let member = |ty: &str, func: bool| if func { format!(r#"{{"$type":"func","result":{ty:?}}}"#) } else { format!("{ty:?}") };
    for (ty, show, good, want, bad) in [("bool", "? 'yes' : 'no'", 1, "yes", [2, 256]), ("char", "", 65, "A", [0xd800, 1 << 32 | 65]), ("en", "", 1, "b", [2, 256])] {
        for func in [true, false] {
            let decls = format!(r#""en":{{"$type":"enum","cases":["a","b"]}},"h":{{"$type":"interface","f":{}}}"#, member(ty, func));
            let l = package(SCHEMA, &decls, &["h"], &main_of("string"));
            let src = define_main(&format!("{{{{ h.f{} {show} }}}}", if func { "()" } else { "" }));
            let give = |bits: u64| {
                let h = Host { interface: l.interface("h").unwrap(), answer: Box::new(move |_, _, _| Ok(bits)) };
                sets::run(l, &[("main.tmpl", &src)], &[&h], &[], Budget::Untrusted).map(|r| r.0)
            };
            assert_eq!(give(good).as_deref(), Ok(want));
            for bits in bad {
                let e = give(bits).unwrap_err();
                assert!(e.ends_with("is not a value of its type"), "{ty} {bits:#x}: {e}");
            }
        }
    }
}

#[test]
fn results_past_the_work_arena() {
    let l = package(SCHEMA, r#""h":{"$type":"interface","text":{"$type":"func","result":"string"},"list":{"$type":"func","result":{"$type":"list","of":"string"}}}"#, &["h"], &main_of("string"));
    let text = "x".repeat(50_000);
    let h = Host {
        interface: l.interface("h").unwrap(),
        answer: Box::new(|name, _, call| {
            if name == "list" {
                let i = l.interface("h").unwrap();
                let list = i.members().get(i.member("list").unwrap()).type_().get().unwrap();
                return given::give(l.at(list), &format!("[{text:?}]"), call).map_err(|_| CallError::Arena);
            }
            let r = call.out.alloc::<crate::view::Str>()?;
            let s = call.out.alloc_str(&text)?;
            call.out.at(r).set(s);
            Ok(r.off().into())
        }),
    };
    for (body, least) in [("{{ h.text() }}", 100_000), ("{{ h.list()[0] }}", 100_000)] {
        let set = sets::set(l, &[("main.tmpl", &define_main(body))]).unwrap();
        let instance = Instance::new(set, &[&h]).unwrap();
        let export = instance.export("page").unwrap();
        let render = |max| {
            let mut out = Vec::new();
            let r = sets::render_to(&export, 0, &[], Budget::Fixed(GEN), &mut Arena::with_max(max), &mut out, &mut Vec::new());
            let n = out.len();
            match r {
                Ok(_) => assert_eq!(n, text.len(), "{body}, max {max}"),
                Err(e) => assert!(matches!(e, RenderError::Arena), "{body}, max {max}: {e}"),
            }
            n > 0
        };
        let fits: Vec<u32> = (20_000..160_000).step_by(1_000).filter(|max| render(*max)).collect();
        assert!(least <= fits[0] && fits[0] < least + 30_000 && fits.len() as u32 == (160_000 - fits[0]) / 1_000, "{body}: {fits:?}");
    }
}

#[test]
fn invalid_results() {
    let decls = r#""h":{"$type":"interface","b":{"$type":"func","result":"bool"},"s":{"$type":"func","result":"string"},"l":{"$type":"func","result":{"$type":"list","of":"s64"}},"f":{"$type":"func","result":"rights"}},"rights":{"$type":"flags","flags":["on"]}"#;
    let l = package(SCHEMA, decls, &["h"], &main_of("string"));
    let h = Host {
        interface: l.interface("h").unwrap(),
        answer: Box::new(|name, _, _| Ok(if matches!(name, "s" | "l") { 8 } else { 2 })),
    };
    for (call, want) in [
        ("h.b() ? 1 : 2", "2:4: call_failed: h.b: its result is not a value of its type"),
        ("h.s()", "2:4: call_failed: h.s: its result is not valid: out_of_bounds at offset 8"),
        ("size(h.l())", "2:9: call_failed: h.l: its result is not valid: out_of_bounds at offset 8"),
        ("h.f().on ? 1 : 2", "2:4: call_failed: h.f: its result is not valid: bad_flags at offset 8"),
    ] {
        let got = sets::run(l, &[("main.tmpl", &define_main(&format!("{{{{ {call} }}}}")))], &[&h], &[], Budget::Untrusted);
        assert_eq!(got.unwrap_err(), format!("main.tmpl:{want}"), "{call}");
    }
}

#[test]
fn arguments_in_memory_cross_in_place() {
    let decls = r#""strs":{"$type":"list","of":"string"},"lens":{"$type":"map","key":"string","value":"s64"},
        "bytes":{"$type":"list","of":"u8"},
        "h":{"$type":"interface","f":{"$type":"func","params":{"xs":"strs","m":"lens","b":"bytes"},"result":"s64"}}"#;
    let l = package(SCHEMA, decls, &["h"], &main_with(&[("xs", "strs"), ("m", "lens"), ("b", "bytes")], "string"));
    let mut a = Arena::new();
    let xs = crate::json::decode(l.get("strs").unwrap(), br#"["a","bc"]"#, &mut a).unwrap();
    let m = crate::json::decode(l.get("lens").unwrap(), br#"{"a":1}"#, &mut a).unwrap();
    let mem = a.into_vec();
    let (at, base) = (Mutex::new(Vec::new()), mem.as_ptr() as usize);
    let h = Host {
        interface: l.interface("h").unwrap(),
        answer: Box::new(|_, args, _| {
            let [Arg::Value(xs), Arg::Value(m), Arg::Bytes(b)] = args else { panic!("the arguments of f") };
            let off = |p: &[u8]| p.as_ptr() as usize - base;
            at.lock().unwrap().extend([off(xs.mem) + xs.off as usize, off(m.mem) + m.off as usize, off(b)]);
            Ok(0)
        }),
    };
    let args = [Arg::Value(View { mem: &mem, off: xs }), Arg::Value(View { mem: &mem, off: m }), Arg::Bytes(&mem[1..3])];
    let src = define_main("{{ h.f(xs, m, b) }}");
    assert_eq!(sets::run(l, &[("main.tmpl", &src)], &[&h], &args, Budget::Untrusted).unwrap().0, "0");
    assert_eq!(*at.lock().unwrap(), [xs as usize, m as usize, 1]);
}

#[test]
fn results_after_the_most_arguments_in_memory() {
    let decls = r#""strs":{"$type":"list","of":"string"},"h":{"$type":"interface","f":{"$type":"func","result":"strs"}}"#;
    let params: Vec<(String, &str)> = (0..7).map(|i| (format!("s{i}"), "string")).collect();
    let params: Vec<(&str, &str)> = params.iter().map(|(n, t)| (n.as_str(), *t)).collect();
    let l = package(SCHEMA, decls, &["h"], &main_with(&params, "string"));
    let h = Host {
        interface: l.interface("h").unwrap(),
        answer: Box::new(|_, _, call| {
            let r = call.out.alloc::<crate::view::List<crate::view::Str>>()?;
            let l = call.out.alloc_strs(&["result"])?;
            call.out.at(r).set(l);
            Ok(r.off().into())
        }),
    };
    let args: [Arg; 7] = core::array::from_fn(|_| Arg::Text("argument"));
    let out = sets::run(l, &[("main.tmpl", &define_main("{{ h.f()[0] }} {{ s6 }}"))], &[&h], &args, Budget::Untrusted);
    assert_eq!(out.unwrap().0, "result argument");
}

#[test]
fn host_results_nest_as_their_type() {
    let lists: String = (0..99).map(|i| format!(r#""d{i}":{{"$type":"list","of":"d{}"}},"#, i + 1)).collect();
    let deep = format!(r#"{lists}"d99":"s64","h":{{"$type":"interface","deep":{{"$type":"func","result":"d0"}}}}"#);
    let l = package(SCHEMA, &deep, &["h"], &main_of("string"));
    let compile = |wraps: usize| {
        let src = define_main(&format!("{{% let x = {}h.deep(){} %}}", "[".repeat(wraps), "]".repeat(wraps)));
        sets::compile(Mode::Text, l, &[("main.tmpl", &src)]).err().map(|e| e.to_string())
    };
    assert_eq!(compile(100), None);
    assert_eq!(compile(155).as_deref(), Some("main.tmpl:2:12: this value may nest more than 250 deep"));
}

fn render_html(defines: &str, body: &str) -> Result<String, String> {
    let params = [("s", "string"), ("h", "html.html"), ("u", "html.url"), ("r", "html.resourceUrl"), ("c", "bool")];
    let args = [
        Arg::Text("<a href=\"x\">&'\0\x1b</a>"),
        Arg::Text("<b>&amp;</b>"),
        Arg::Text("/a?b=1&c=<"),
        Arg::Text("/r\""),
        Arg::Scalar(1),
    ];
    let sources = [("defs.tmpl", defines), ("main.tmpl", &define_main(body))];
    sets::run(main_package(&params, "html.html"), &sources, &[], &args, Budget::Fixed(GEN)).map(|r| r.0)
}

fn html_err(defines: &str, body: &str) -> String {
    match render_html(defines, body) {
        Ok(out) => panic!("{defines:?} {body:?} rendered {out:?}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn nested_loop_passes() {
    let n = MAX_NESTING - 2;
    let open: String = (0..n).map(|i| format!("<p>{{% for v{i} in l %}}")).collect();
    let src = format!("{{% let l = [h] %}}{open}<p><template>{}", "{% end %}<template>".repeat(n));
    let out = render_html("", &src).unwrap();
    assert_eq!(out, "<p>".repeat(n + 1) + &"<template>".repeat(n + 1));
}

#[test]
fn html_limits() {
    let n = MAX_NESTING;
    let svg = |n: usize| "<svg>".repeat(n) + &"</svg>".repeat(n);
    assert_eq!(render_html("", &svg(n)).unwrap(), svg(n));
    let deep = format!("main.tmpl:2:{}: svg, math, select and noscript elements nest more than 100 deep", 5 * n + 1);
    assert_eq!(html_err("", &svg(n + 1)), deep);
    let attrs = |a: &str, n: usize| (0..n).map(|i| format!("{a}{i} ")).collect::<String>();
    assert!(render_html("", &format!("<p {}>", attrs("a", 100))).is_ok());
    assert_eq!(html_err("", &format!("<p {}b>", attrs("a", 100))), "main.tmpl:2:394: a tag has more than 100 attributes");
    let arms = format!("<p {{% if c %}}{}{{% else %}}{}{{% end %}}>", attrs("a", 60), attrs("b", 60));
    assert_eq!(html_err("", &arms), "main.tmpl:2:10: a tag has more than 100 attributes");
}

#[test]
fn html_mode() {
    let page = |src| render_html("", src).unwrap_or_else(|e| panic!("{src:?}: {e}"));
    let cases = [
        ("{{ s }}", "&lt;a href=&#34;x&#34;&gt;&amp;&#39;\u{fffd}\u{fffd}&lt;/a&gt;"),
        ("{{ h }} {{ u }} {{ r }} {{ 1 }} {{ 2u }}", "<b>&amp;</b> /a?b=1&amp;c=&lt; /r&#34; 1 2"),
        ("{{ c ? h : h }}{% if h == h %}={% end %}", "<b>&amp;</b>="),
        ("{% let l = [h, h] %}{% for x in l %}{{ x }}{% end %}", "<b>&amp;</b><b>&amp;</b>"),
        ("{{ {'k': h}['k'] }}{{ optional.of(h).value() }}", "<b>&amp;</b><b>&amp;</b>"),
        ("a & \"b\" 'c' >", "a & \"b\" 'c' >"),
    ];
    for (src, want) in cases {
        assert_eq!(page(src), want, "{src:?}");
    }
    let defines = "{% define b(x: string) %}[{{ x }}]{% end %}\
        {% define each(xs: list<html.html>) %}{% for x in xs %}{{ x }}{% end %}{% end %}{% define e(s: string) %}{{ s }}{% end %}";
    let esc = "&lt;a href=&#34;x&#34;&gt;&amp;&#39;\u{fffd}\u{fffd}&lt;/a&gt;";
    let calls = [
        ("{{ b('&') }}{{ b('&') }}", "[&amp;][&amp;]".to_string()),
        ("{{ each([h, each([h])]) }}", "<b>&amp;</b><b>&amp;</b>".to_string()),
        ("{{ e(s) }}", esc.to_string()),
    ];
    for (body, want) in calls {
        assert_eq!(render_html(defines, body).unwrap(), want, "{body:?}");
    }
    let text = |body: &str| {
        let l = main_package(&[("h", "html.html"), ("u", "html.url")], "string");
        let args = [
            Arg::Text("<b>"),
            Arg::Text("/a"),
        ];
        sets::run(l, &[("main.tmpl", &define_main(body))], &[], &args, Budget::Untrusted).map(|r| r.0)
    };
    assert_eq!(text("{{ h }}&"), Ok("<b>&".into()));
    assert_eq!(text("{{ u }}"), Err("main.tmpl:2:4: {{ }} needs a string, an integer or html, not html.url".into()));
}

#[test]
fn html_scanner() {
    let page = |src| render_html("", src).unwrap_or_else(|e| panic!("{src:?}: {e}"));
    let x = "&lt;a href=&#34;x&#34;&gt;&amp;&#39;\u{fffd}\u{fffd}&lt;/a&gt;";
    let cases = [
        ("1 &lt; 2 > 1", "1 &lt; 2 > 1"),
        ("<!DOCTYPE html><!doctype\tHTML >", "<!DOCTYPE html><!doctype\tHTML >"),
        ("<p>{{ s }}</P >", "<p>{x}</P >"),
        ("<!-- <p a=b --><!--><!---><!-- a --!>{{ s }}", "<!-- <p a=b --><!--><!---><!-- a --!>{x}"),
        (
            "<p class=\"a {{ s }}{% if c %} b{% end %}\" title='{{ u }}' id=x lang=\"\" hidden>{{ r }}</p>",
            "<p class=\"a {x} b\" title='/a?b=1&amp;c=&lt;' id=x lang=\"\" hidden>/r&#34;</p>",
        ),
        ("<input {% if c %}disabled {% end %}/>", "<input disabled />"),
        ("<p title='{% if c %}\"{% end %}'>", "<p title='\"'>"),
        ("<title>{{ s }} < </b></title><textarea>{{ 1 }}</textarea>", "<title>{x} < </b></title><textarea>1</textarea>"),
        ("<script>if (a < b) {}</script ><style>p > a {}</style><iframe><p></iframe>", ""),
        (
            "<svg><title>{{ s }}</title><path d=\"{{ s }}\"/><svg/></svg><math><mi>{{ 1 }}</mi></math><select></select><noscript></noscript>",
            "<svg><title>{x}</title><path d=\"{x}\"/><svg/></svg><math><mi>1</mi></math><select></select><noscript></noscript>",
        ),
        (
            "<svg><desc>a &lt; b</desc><foreignObject>{{ s }}</foreignObject></svg><select><textarea>{{ s }}</textarea></select><noscript><p title=\"&lt;/noscript>\">{{ s }}</p></noscript>",
            "<svg><desc>a &lt; b</desc><foreignObject>{x}</foreignObject></svg><select><textarea>{x}</textarea></select><noscript><p title=\"&lt;/noscript>\">{x}</p></noscript>",
        ),
        ("<svg/><math/>{{ h }}", "<svg/><math/><b>&amp;</b>"),
        ("<svg><desc/><foreignObject/><rect/></svg><math><mi/><mo>+</mo><annotation-xml/></math>", ""),
        ("<script type=\"application/json\">{\"a\": 1}</script><a onclick=\"go()\" href=\"javascript:go()\">", ""),
        ("<template><colgroup><col></colgroup></template><template><p></p><col></template><table><col></table>", ""),
        ("<link rel=\"canonical\" href=\"/a\"><meta name=\"x\" content=\"{{ s }}\">", "<link rel=\"canonical\" href=\"/a\"><meta name=\"x\" content=\"{x}\">"),
    ];
    for (src, want) in cases {
        let want = if want.is_empty() { src.to_string() } else { want.replace("{x}", x) };
        assert_eq!(page(src), want, "{src:?}");
    }
    let defines = "{% define item(name: string, role: string, admin: bool) %}<a class=\"user {{ role }}\" {% if admin %}data-admin {% end %}>{{ name }}</a>{% end %}\
        {% define layout(title: string, body: html.html) %}<!DOCTYPE html>\n<title>{{ title }}</title>\n<main>{{ body }}</main>\n{% end %}";
    let calls = [
        ("{{ item('&', 'x\" onclick=\"alert(1)', true) }}", "<a class=\"user x&#34; onclick=&#34;alert(1)\" data-admin >&amp;</a>"),
        (
            "{{ layout('</title><script>alert(1)</script>', h) }}",
            "<!DOCTYPE html>\n<title>&lt;/title&gt;&lt;script&gt;alert(1)&lt;/script&gt;</title>\n<main><b>&amp;</b></main>\n",
        ),
    ];
    for (body, want) in calls {
        assert_eq!(render_html(defines, body).unwrap(), want, "{body:?}");
    }
    let src = "<input\n  type=checkbox\n  {% for i in [1, 2] %}data-x{{ '' }}=\"{{ i }}\" {% end %}>";
    assert_eq!(html_err("", src), "main.tmpl:4:24: an attribute name must end in the same literal text");
    let src = "<input\n  {% for i in [1, 2] %}data-x=\"{{ i }}\" {% end %}>";
    assert_eq!(html_err("", src), "main.tmpl:3:24: duplicate attribute data-x");
    let src = "<p {% for i in [1, 2] %}{% if c %}><p {% else %}b {% end %}{% end %}>";
    assert_eq!(html_err("", src), "main.tmpl:2:49: duplicate attribute b");
    let src = "<p {% for i in [1, 2] %}><p title=\"{{ i }}\" {% end %}>";
    assert_eq!(page(src), "<p ><p title=\"1\" ><p title=\"2\" >");
    let src = "<p class=\"{% for i in [1, 2] %}c{{ i }} {% end %}\" {% for i in [1] %} {% end %}>";
    assert_eq!(page(src), "<p class=\"c1 c2 \"  >");
    let loops = [
        (
            "<script type=\"application/json\" {% for x in [1] %}></script><script type=\"importmap\" {% end %}>{{ s }}</script>",
            "2:96: a <script> body must end with </script> in the same literal text",
        ),
        (
            "<script type=\"application/json\" {% for x in [1] %}></script><script {% end %}>{{ s }}</script>",
            "2:79: a <script> body must end with </script> in the same literal text",
        ),
        (
            "<script type=\"application/json\" {% for x in [1] %}>{{ s }}</script><script type=\"module\" {% end %}></script>",
            "2:52: a <script> body must end with </script> in the same literal text",
        ),
        (
            "<link rel=\"alternate\" {% for x in [1] %}><link rel=\"stylesheet\" {% end %}href=\"{{ s }}\">",
            "2:83: {{ }} at the start of resource URL attribute href needs a resourceUrl, not string",
        ),
        (
            "<link rel=\"canonical\" title=\"{% for x in [1] %}\"><link rel=\"stylesheet\" title=\"{% end %}\" href=\"{{ s }}\">",
            "2:100: {{ }} at the start of resource URL attribute href needs a resourceUrl, not string",
        ),
        (
            "<meta {% for a in [1] %}content=\"{% for b in [1] %}{{ s }}{% end %}\"><meta http-equiv=\"refresh\" {% end %}>",
            "2:55: {{ }} can't be in attribute content of <meta>",
        ),
    ];
    for (src, want) in loops {
        assert_eq!(html_err("", src), format!("main.tmpl:{want}"), "{src:?}");
    }
    let src = "<script type=\"application/json\" {% for x in [1, 2] %} {% end %}>{{ s }}</script>";
    assert_eq!(page(src), "<script type=\"application/json\"   >\"\\u003ca href=\\\"x\\\"\\u003e\\u0026'\\u0000\\u001b\\u003c/a\\u003e\"</script>");
    let errors = [
        ("a\0", "2:2: NUL in HTML"),
        ("<p>1 < 2</p>", "2:6: write a literal < as &lt;"),
        ("a <{{ s }}", "2:3: write a literal < as &lt;"),
        ("</ p>", "2:1: write a literal < as &lt;"),
        ("<![CDATA[x]]>", "2:1: <![CDATA[ isn't allowed in HTML"),
        ("<?xml?>", "2:1: <? isn't allowed in HTML"),
        ("<!-- {{ s }} -->", "2:1: a comment must end in the same literal text"),
        ("<!DOCTYPE html PUBLIC>", "2:1: write the doctype as <!DOCTYPE html>"),
        ("<!x>", "2:1: write a literal < as &lt;"),
        ("<p>{{ s }}</p{{ s }}>", "2:11: an end tag must end in the same literal text"),
        ("<p></p x>", "2:4: write the end tag as </p>"),
        ("<svg><math></svg>", "2:12: close <math> before </svg>"),
        ("</select>", "2:1: </select> closes no open <select>"),
        ("<svg><math></svg></math>", "2:12: close <math> before </svg>"),
        ("<svg/></svg>", "2:7: </svg> closes no open <svg>"),
        ("<input {% if c %}x=\"1\"{% end %}>", "2:23: write a space after the closing quote"),
        ("<h{{ s }}>", "2:1: a tag name must end in the same literal text"),
        ("<xmp>", "2:1: the <xmp> element isn't allowed in HTML mode"),
        ("<p><FRAMESET>", "2:4: the <frameset> element isn't allowed in HTML mode"),
        ("<svg><script>", "2:6: <script> can't be inside <svg>"),
        ("<select><style>", "2:9: <style> can't be inside <select>"),
        ("<noscript><iframe>", "2:11: <iframe> can't be inside <noscript>"),
        ("<script>var u = \"{{ s }}\"</script>", "2:18: a <script> body must end with </script> in the same literal text"),
        ("<style>p {}</styles>", "2:12: write the end tag as </style>"),
        ("<script>a<!--b</script>", "2:10: a <script> body can't contain <!--"),
        ("<input {% if c %}a {% end %}=\"x\">", "2:29: = needs an attribute name before it in the same literal text"),
        ("<p =x>", "2:4: = needs an attribute name before it in the same literal text"),
        ("<input {% if c %}disabled{% end %}>", "2:18: an attribute name must end in the same literal text"),
        ("<a data-{{ s }}=\"x\">", "2:4: an attribute name must end in the same literal text"),
        ("<p id=a ID=b>", "2:9: duplicate attribute id"),
        ("<input {% if c %}a {% end %}a>", "2:29: duplicate attribute a"),
        ("<meta content=\"x\" http-equiv=\"refresh\">", "2:19: write http-equiv before content"),
        ("<a href={{ u }}>", "2:9: quote the value of href: an unquoted value must end in the same literal text"),
        ("<a id=x{{ s }}>", "2:7: quote the value of id: an unquoted value must end in the same literal text"),
        ("<input class=\"x\"{% if c %} required{% end %}>", "2:17: write a space after the closing quote"),
        ("<input {% if c %}class=\"x\"{% end %}>", "2:27: write a space after the closing quote"),
        ("<a {{ s }}>", "2:7: {{ }} can't be in a tag outside a quoted attribute value"),
        ("<p style=\"color: {{ s }}\">", "2:21: {{ }} can't be in attribute style of <p>"),
        ("<a onclick=\"go('{{ s }}')\">", "2:20: {{ }} can't be in attribute onclick of <a>"),
        ("<a data-OnClick=\"{{ s }}\">", "2:21: {{ }} can't be in attribute data-onclick of <a>"),
        ("<a x:y:z=\"{{ s }}\">", "2:14: {{ }} can't be in attribute x:y:z of <a>"),
        ("<a hx-vals=\"{{ s }}\">", "2:16: {{ }} can't be in attribute hx-vals of <a>"),
        ("<script type=\"{{ s }}\"></script>", "2:18: {{ }} can't be in attribute type of <script>"),
        ("<link rel=\"{{ s }}\">", "2:15: {{ }} can't be in attribute rel of <link>"),
        ("<meta http-equiv=\"refresh\" content=\"0;url={{ u }}\">", "2:46: {{ }} can't be in attribute content of <meta>"),
        ("<svg><animate to=\"{{ s }}\"/></svg>", "2:22: {{ }} can't be in attribute to of <animate>"),
        ("<title>{{ h }}</title>", "2:11: {{ }} in <title> content needs a string, an integer, url or resourceUrl, not html.html"),
        ("<svg>{{ h }}</svg>", "2:9: {{ }} in element content inside <svg> needs a string, an integer, url or resourceUrl, not html.html"),
        ("<p title=\"{{ h }}\">", "2:14: {{ }} in the value of attribute title needs a string, an integer, url or resourceUrl, not html.html"),
        ("{{ c }}", "2:4: {{ }} in element content needs a string, an integer, html, url or resourceUrl, not bool"),
        ("<svg><title>{{ s }}</title><script>", "2:28: <script> can't be inside <svg>"),
        ("<noscript><a title=\"</noscript><a onclick='{{ s }}'>\">x</a></noscript>", "2:21: inside <noscript>, write a literal < as &lt;"),
        ("<noscript><p title=\"</noscript><script>{{ s }}</script>\"></p></noscript>", "2:21: inside <noscript>, write a literal < as &lt;"),
        ("<noscript><!-- </NOSCRIPT> --></noscript>", "2:16: inside <noscript>, write a literal < as &lt;"),
        ("<noscript><a title=\"<{{ s }}>\"></a></noscript>", "2:21: inside <noscript>, write a literal < as &lt;"),
        ("<noscript><noscript></noscript></noscript>", "2:11: <noscript> can't be inside <noscript>"),
        ("<svg><foreignObject><title><a title=\"</title><a onclick='{{ s }}'>\">x</a></title></foreignObject></svg>", "2:21: write a literal < as &lt; in <foreignobject> inside <svg>"),
        ("<math><mi><textarea><b title=\"</textarea><script>{{ s }}</script>\"></b></textarea></mi></math>", "2:11: write a literal < as &lt; in <mi> inside <math>"),
        ("<select><textarea><a title=\"</textarea><a onclick='{{ s }}'>\">x</a></textarea></select>", "2:19: write a literal < as &lt; in <textarea> inside <select>"),
        ("<svg><p><title><b title=\"</title><script>{{ s }}</script>\"></b></title></svg>", "2:16: write a literal < as &lt; in <title> inside <svg>"),
        ("<svg {% if c %}/{% end %}><textarea><a title=\"</textarea><a onclick='{{ s }}'>\">x</a></textarea></svg>", "2:37: write a literal < as &lt; in <textarea> inside <svg>"),
        ("<svg><foreignObject><b></svg></b></foreignObject><title><script>{{ s }}</script></title>", "2:21: write a literal < as &lt; in <foreignobject> inside <svg>"),
        ("<svg><desc><!-- x --></desc></svg>", "2:12: write a literal < as &lt; in <desc> inside <svg>"),
        ("<svg><title/><path d=\"M0\"/></svg>", "2:14: write a literal < as &lt; in <title> inside <svg>"),
        ("<select><mi/><b></b></select>", "2:14: write a literal < as &lt; in <mi> inside <select>"),
        ("<p data-xmlns=\"{{ s }}\">", "2:19: {{ }} can't be in attribute data-xmlns of <p>"),
        ("<title>x</ti{{ s }}tle>", "2:9: an end tag must end in the same literal text"),
        ("<title>x</title{{ s }}>", "2:9: an end tag must end in the same literal text"),
        ("{% if c %}<p {% end %}>", "2:7: this block ends in the <p> tag, not element content"),
        (
            "<meta name=\"a\" content=\"{% if c %}\"><meta http-equiv=\"refresh\" content=\"{% end %}{{ s }}\">",
            "2:31: this block ends in the value of attribute content of another tag",
        ),
        (
            "<link rel=\"alternate\" href=\"{% if c %}\"><link rel=\"stylesheet\" href=\"{% end %}\">",
            "2:35: a block can't be in URL attribute href",
        ),
        ("<p title=\"{% if c %}\">{% end %}", "2:17: this block ends in element content, not the value of attribute title"),
        ("{% for x in [1] %}<svg>{% end %}", "2:13: this block ends in element content inside <svg>, not element content"),
        ("{% if c %}{% else %}<title>{% end %}", "2:7: this block ends in <title> content, not element content"),
        ("<template><col><title></template><img src=\"x\" onerror=\"{{ s }}\"></title>", "2:11: a <template> can't start with <col>; write <colgroup> before it"),
        ("<template><col><style></template><script>/*</style>{{ s }}</script>", "2:11: a <template> can't start with <col>; write <colgroup> before it"),
        ("<template>x<!-- -->{{ s }}</p><title></title><col>", "2:46: a <template> can't start with <col>; write <colgroup> before it"),
        ("<template><template></template><col>", "2:32: a <template> can't start with <col>; write <colgroup> before it"),
        ("<table>{{ h }}<col>", "2:15: a <template> can't start with <col>; write <colgroup> before it"),
        ("<p>{% for x in [1] %}<col>{% if c %}<template>{% end %}{% end %}", "2:22: a <template> can't start with <col>; write <colgroup> before it"),
        ("<select><template></select></template><title><input autofocus onfocus=\"{{ s }}\"></title>", "2:9: <template> can't be inside <select>"),
        ("<svg><template></template></svg>", "2:6: <template> can't be inside <svg>"),
        ("<noscript><p </noscript><img title=\"{{ s }}\"></noscript>", "2:14: inside <noscript>, write a literal < as &lt;"),
    ];
    for (src, want) in errors {
        assert_eq!(html_err("", src), format!("main.tmpl:{want}"), "{src:?}");
    }
    let lines = [
        ("ab{# c\n #}cd\n{% let x = 1 %}\n  {# d #}\nef <", "6:4: write a literal < as &lt;"),
        ("{% if c %}\n  x\n{% end %}\n{# a\nb #}  y <", "6:9: write a literal < as &lt;"),
        ("<p\n  class=\"a\"\n  id={{ s }}>", "4:6: quote the value of id: an unquoted value must end in the same literal text"),
    ];
    for (src, want) in lines {
        assert_eq!(html_err("", src), format!("main.tmpl:{want}"), "{src:?}");
    }
    let defines = [
        ("{% define f() %}<{% end %}", "1:17: write a literal < as &lt;"),
        ("{% define f() %}<svg>{% end %}", "1:11: this block ends in element content inside <svg>, not element content"),
        ("{% define f(s: string) %}\n{# x #}\n {{ s }} <p{{ s }}>{% end %}", "3:10: a tag name must end in the same literal text"),
        (
            "{% define f(s: string) %}<col><title></template><img onerror=\"{{ s }}\"></title>{% end %}",
            "1:26: a <template> can't start with <col>; write <colgroup> before it",
        ),
    ];
    for (src, want) in defines {
        assert_eq!(html_err(src, ""), format!("defs.tmpl:{want}"), "{src:?}");
    }
}

fn url_page(body: &str, v: &str) -> Result<(String, Vec<String>), String> {
    url_set("", body, v)
}

fn url_set(defines: &str, body: &str, v: &str) -> Result<(String, Vec<String>), String> {
    let params = [("s", "string"), ("u", "html.url"), ("r", "html.resourceUrl"), ("h", "html.html"), ("n", "s64")];
    let args = [
        Arg::Text(v),
        Arg::Text("/a?b=1&c=<"),
        Arg::Text("/r\""),
        Arg::Text("<b>"),
        Arg::Scalar(7),
    ];
    let sources = [("defs.tmpl", defines), ("main.tmpl", &define_main(body))];
    sets::run(main_package(&params, "html.html"), &sources, &[], &args, Budget::Fixed(GEN))
}

#[test]
fn html_urls() {
    let bad = "about:invalid#laze";
    let url = "main.tmpl:2:13: a URL with a scheme other than http, https, mailto or tel, written as about:invalid#laze";
    let starts = [
        ("JaVaScRiPt:alert(1)", bad),
        ("https://a.example/x?q=1&r=<'\">", "https://a.example/x?q=1&amp;r=%3c%27%22%3e"),
        ("HTTP://a.example/", "HTTP://a.example/"),
        ("mailto:a@b.example", "mailto:a@b.example"),
        ("Tel:+1-555", "Tel:+1-555"),
        ("/x:y?a:b#c:d", "/x:y?a:b#c:d"),
        ("?a:b", "?a:b"),
        ("#a:b", "#a:b"),
        ("", ""),
        (" javascript:alert(1)", bad),
        (" https://a.example/", bad),
        ("\tjavascript:alert(1)", bad),
        ("\u{1}javascript:alert(1)", bad),
        ("java\tscript:alert(1)", bad),
        ("java\nscript:alert(1)", bad),
        ("java\rscript:alert(1)", bad),
        ("javascript\n:alert(1)", bad),
        ("ht\ttps://a.example/", bad),
        ("data:text/html,<script>", bad),
        ("vbscript:x", bad),
        ("javascript&colon;alert(1)", "javascript&amp;colon;alert%281%29"),
        ("javascript&#58;alert(1)", "javascript&amp;#58;alert%281%29"),
        ("javascript%3aalert(1)", "javascript%3aalert%281%29"),
        ("\\\\evil.example/x", "%5c%5cevil.example/x"),
        ("/\\evil.example", "/%5cevil.example"),
    ];
    for (v, want) in starts {
        let (out, filtered) = url_page("<a href=\"{{ s }}\">", v).unwrap();
        assert_eq!(out, format!("<a href=\"{want}\">"), "{v:?}");
        let reported: &[&str] = if want == bad { &[url] } else { &[] };
        assert_eq!(filtered, reported, "{v:?}");
    }
    let go = [
        ("<a href='{{ s }}'>", "/foo/bar?a=b&c=d", "<a href='/foo/bar?a=b&amp;c=d'>"),
        ("<a href='{{ s }}'>", "http://example.com/foo/bar?a=b&c=d", "<a href='http://example.com/foo/bar?a=b&amp;c=d'>"),
        ("<a href='{{ s }}'>", "//example.com:8000/foo/bar?a=b&c=d", "<a href='//example.com:8000/foo/bar?a=b&amp;c=d'>"),
        ("<a href=\"{{ s }}\">", "/javascript:80/foo/bar", "<a href=\"/javascript:80/foo/bar\">"),
        ("<a href='{{ s }}'>", "javascript:alert(%22pwned%22)", "<a href='about:invalid#laze'>"),
        ("<a href='  {{ s }}'>", "javascript:alert(%22pwned%22)", "<a href='  javascript%3aalert%28%2522pwned%2522%29'>"),
        (
            "<a href=\"{{ s }}\">",
            "mailto:Muhammed \"The Greatest\" Ali <m.ali@example.com>",
            "<a href=\"mailto:Muhammed%20%22The%20Greatest%22%20Ali%20%3cm.ali@example.com%3e\">",
        ),
        ("<a href='http://{{ s }}/foo'>", "javascript:80", "<a href='http://javascript%3a80/foo'>"),
        ("<a href='/search?q={{ s }}'>", "<Hello>", "<a href='/search?q=%3cHello%3e'>"),
        ("<a href='/faq#{{ s }}'>", "<Hello>", "<a href='/faq#%3cHello%3e'>"),
    ];
    for (src, v, want) in go {
        assert_eq!(url_page(src, v).unwrap().0, want, "{src:?}");
    }
    let v = "a b&c/d:e";
    let cases = [
        ("<a href=\"{{ u }}\" title=\"{{ u }}\">{{ u }}</a>", v, "<a href=\"/a?b=1&amp;c=%3c\" title=\"/a?b=1&amp;c=&lt;\">/a?b=1&amp;c=&lt;</a>", 0),
        ("<a href=\"{{ r }}\">", v, "<a href=\"/r%22\">", 0),
        ("<a href='{{ n }}'>", v, "<a href='7'>", 0),
        ("<a href=\"/search?q={{ s }}&amp;n={{ n }}\">", v, "<a href=\"/search?q=a%20b%26c%2fd%3ae&amp;n=7\">", 0),
        ("<a href=\"https://{{ s }}/\">", "evil.example/x", "<a href=\"https://evil.example%2fx/\">", 0),
        ("<a href=\"mailto:{{ s }}\">", "a@b.example", "<a href=\"mailto:a%40b.example\">", 0),
        ("<a href=\"x{{ s }}\">", "javascript:alert(1)", "<a href=\"xjavascript%3aalert%281%29\">", 0),
        ("<a href=\"{{ s }}{{ s }}\">", "java", "<a href=\"javajava\">", 0),
        ("<a href=\"/{{ s }}&x\">", "a", "<a href=\"/a&x\">", 0),
        ("<a href=\"/x{# c #}/{{ s }}\">", "a", "<a href=\"/x/a\">", 0),
        ("<p data-uri=\"{{ s }}\">", "javascript:x", "<p data-uri=\"about:invalid#laze\">", 1),
        ("<link rel=\"canonical\" href=\"{{ s }}\">", "javascript:x", "<link rel=\"canonical\" href=\"about:invalid#laze\">", 1),
        ("<a href=\"javascript:go()\" onclick=\"go()\">", v, "<a href=\"javascript:go()\" onclick=\"go()\">", 0),
        ("<script src=\"{{ r }}\"></script>", v, "<script src=\"/r%22\"></script>", 0),
        ("<link rel=\"stylesheet\" href=\"/static/{{ s }}\">", "app.css", "<link rel=\"stylesheet\" href=\"/static/app.css\">", 0),
        ("<link rel=\"stylesheet\" href=\"/static/{{ s }}\">", "//evil.example/x.css", "<link rel=\"stylesheet\" href=\"/static/laze-invalid\">", 1),
        ("<script src=\"/js/{{ s }}\"></script>", "a~b-c_d.e9", "<script src=\"/js/a~b-c_d.e9\"></script>", 0),
        ("<script src=\"/js/{{ s }}\"></script>", "", "<script src=\"/js/\"></script>", 0),
        ("<script src=\"/js/{{ s }}\"></script>", "..", "<script src=\"/js/laze-invalid\"></script>", 1),
        ("<script src=\"/js/{{ s }}\"></script>", ".x", "<script src=\"/js/laze-invalid\"></script>", 1),
        ("<script src=\"/js/{{ s }}\"></script>", "a%2f", "<script src=\"/js/laze-invalid\"></script>", 1),
        ("<script src=\"/js/{{ s }}\"></script>", "a\\b", "<script src=\"/js/laze-invalid\"></script>", 1),
        ("<script src=\"/js/{{ s }}{{ s }}\"></script>", "a?", "<script src=\"/js/laze-invalidlaze-invalid\"></script>", 2),
        ("<script src=\"HTTPS://cdn.example:8443/{{ s }}?v={{ n }}\"></script>", "x.js", "<script src=\"HTTPS://cdn.example:8443/x.js?v=7\"></script>", 0),
        ("<iframe src=\"/e/{{ n }}\"></iframe>", v, "<iframe src=\"/e/7\"></iframe>", 0),
        ("<svg><image href=\"/i/{{ s }}\"/></svg>", "x.png", "<svg><image href=\"/i/x.png\"/></svg>", 0),
    ];
    for (src, v, want, n) in cases {
        let (out, filtered) = url_page(src, v).unwrap_or_else(|e| panic!("{src:?}: {e}"));
        assert_eq!(out, want, "{src:?}");
        assert_eq!(filtered.len(), n, "{src:?}: {filtered:?}");
    }
    let (_, filtered) = url_page("<link rel=\"stylesheet\"\n href=\"/static/{{ s }}\">", "/x").unwrap();
    let rc = "main.tmpl:3:19: a resource URL component other than [A-Za-z0-9._~-]* without a leading dot, written as laze-invalid";
    assert_eq!(filtered, [rc]);
    let errors = [
        ("<a href=\"{{ s }}://{{ s }}/\">", "2:17: a : after {{ }} in a URL needs a literal /, ? or # before it"),
        ("<a href=\"{{ s }}:\">", "2:17: a : after {{ }} in a URL needs a literal /, ? or # before it"),
        ("<a href=\"x{{ s }}y:z\">", "2:19: a : after {{ }} in a URL needs a literal /, ? or # before it"),
        ("<a href=\"mailto:{{ s }}:x\">", "2:24: a : after {{ }} in a URL needs a literal /, ? or # before it"),
        ("<a href=\"javascript:{{ s }}\">", "2:24: {{ }} can't be in a URL with scheme \"javascript\""),
        ("<a href=\"JavaScript:go('{{ s }}')\">", "2:28: {{ }} can't be in a URL with scheme \"JavaScript\""),
        ("<a href=\"data:text/html,{{ s }}\">", "2:28: {{ }} can't be in a URL with scheme \"data\""),
        ("<a href=\" https://x/{{ s }}\">", "2:24: {{ }} can't be in a URL with scheme \" https\""),
        ("<a href=\"java\tscript:{{ s }}\">", "2:25: {{ }} can't be in a URL with scheme \"java\\tscript\""),
        ("<a href=\"java&#115;cript:{{ s }}\">", "2:14: write a literal & before a URL's first /, ? or # as &amp;"),
        ("<a href=\"javascript&colon;{{ s }}\">", "2:20: write a literal & before a URL's first /, ? or # as &amp;"),
        ("<a href=\"&{{ s }}\">", "2:10: write a literal & before a URL's first /, ? or # as &amp;"),
        ("<a href=\"{% if true %}/a{% end %}\">", "2:16: a block can't be in URL attribute href"),
        ("<a href=\"/{% for x in [1] %}{% end %}\">", "2:23: a block can't be in URL attribute href"),
        ("<a href=\"{{ h }}\">", "2:13: {{ }} at the start of URL attribute href needs a string, an integer, url or resourceUrl, not html.html"),
        ("<a href=\"/{{ u }}\">", "2:14: {{ }} after the start of URL attribute href needs a string or an integer, not html.url"),
        ("<a href=\"/{{ r }}\">", "2:14: {{ }} after the start of URL attribute href needs a string or an integer, not html.resourceUrl"),
        ("<script src=\"{{ s }}\"></script>", "2:17: {{ }} at the start of resource URL attribute src needs a resourceUrl, not string"),
        ("<script src=\"{{ u }}\"></script>", "2:17: {{ }} at the start of resource URL attribute src needs a resourceUrl, not html.url"),
        ("<script src=\"/x/{{ r }}\"></script>", "2:20: {{ }} after the start of resource URL attribute src needs a string or an integer, not html.resourceUrl"),
        ("<link href=\"{{ s }}\">", "2:16: {{ }} at the start of resource URL attribute href needs a resourceUrl, not string"),
        ("<link rel=\"canonical stylesheet\" href=\"{{ s }}\">", "2:43: {{ }} at the start of resource URL attribute href needs a resourceUrl, not string"),
        ("<svg><a href=\"{{ u }}\"></a></svg>", "2:18: {{ }} at the start of resource URL attribute href needs a resourceUrl, not html.url"),
        ("<object data=\"{{ s }}\"></object>", "2:18: {{ }} at the start of resource URL attribute data needs a resourceUrl, not string"),
        ("<base href=\"{{ u }}\">", "2:16: {{ }} at the start of resource URL attribute href needs a resourceUrl, not html.url"),
        ("<script src=\"{{ r }}{{ s }}\"></script>", "2:24: {{ }} in resource URL attribute src needs literal text before it that fixes the origin, such as /x or https://host/"),
        ("<script src=\"/{{ s }}\"></script>", "2:18: {{ }} in resource URL attribute src needs literal text before it that fixes the origin, such as /x or https://host/"),
        ("<script src=\"//cdn.example/{{ s }}\"></script>", "2:31: {{ }} in resource URL attribute src needs literal text before it that fixes the origin, such as /x or https://host/"),
        ("<script src=\"/\\cdn.example/{{ s }}\"></script>", "2:31: {{ }} in resource URL attribute src needs literal text before it that fixes the origin, such as /x or https://host/"),
        ("<script src=\"/\t/cdn.example/{{ s }}\"></script>", "2:32: {{ }} in resource URL attribute src needs literal text before it that fixes the origin, such as /x or https://host/"),
        ("<script src=\"/&#47;cdn.example/{{ s }}\"></script>", "2:35: {{ }} in resource URL attribute src needs literal text before it that fixes the origin, such as /x or https://host/"),
        ("<script src=\"https://{{ s }}/\"></script>", "2:25: {{ }} in resource URL attribute src needs literal text before it that fixes the origin, such as /x or https://host/"),
        ("<script src=\"https://cdn.example{{ s }}\"></script>", "2:36: {{ }} in resource URL attribute src needs literal text before it that fixes the origin, such as /x or https://host/"),
        ("<script src=\"https://a&#64;b/{{ s }}\"></script>", "2:33: {{ }} in resource URL attribute src needs literal text before it that fixes the origin, such as /x or https://host/"),
        ("<script src=\"https:/{{ s }}\"></script>", "2:24: {{ }} in resource URL attribute src needs literal text before it that fixes the origin, such as /x or https://host/"),
        ("<script src=\"js/{{ s }}\"></script>", "2:20: {{ }} in resource URL attribute src needs literal text before it that fixes the origin, such as /x or https://host/"),
        ("<script src=\"?{{ s }}\"></script>", "2:18: {{ }} in resource URL attribute src needs literal text before it that fixes the origin, such as /x or https://host/"),
    ];
    for (src, want) in errors {
        assert_eq!(url_page(src, v).unwrap_err(), format!("main.tmpl:{want}"), "{src:?}");
    }
}

#[test]
fn html_example() {
    let defines = r#"{% define layout(s: string, title: string, body: html.html) %}
<!DOCTYPE html>
<title>{{ title }}</title>
<link rel="stylesheet" href="/static/{{ s }}">
<main>{{ body }}</main>
{% end %}
{% define item(site: string, role: string, admin: bool, name: string) %}
<a href="{{ site }}" class="user {{ role }}" {% if admin %}data-admin {% end %}>{{ name }}</a>
{% end %}"#;
    let body = r#"{{ layout(s, '</title><script>alert(1)</script>', item('JaVaScRiPt:alert(1)', 'x" onclick="alert(1)', true, 'n')) }}"#;
    let (out, filtered) = url_set(defines, body, "//evil.example/x.css").unwrap();
    let want = r#"<!DOCTYPE html>
<title>&lt;/title&gt;&lt;script&gt;alert(1)&lt;/script&gt;</title>
<link rel="stylesheet" href="/static/laze-invalid">
<main><a href="about:invalid#laze" class="user x&#34; onclick=&#34;alert(1)" data-admin >n</a>
</main>
"#;
    assert_eq!(out, want);
    assert_eq!(
        filtered,
        [
            "defs.tmpl:8:13: a URL with a scheme other than http, https, mailto or tel, written as about:invalid#laze",
            "defs.tmpl:4:41: a resource URL component other than [A-Za-z0-9._~-]* without a leading dot, written as laze-invalid",
        ]
    );
    let src = r#"<script type="application/json" id="boot">{{ {"user": s, "n": n} }}</script>"#;
    let (out, _) = url_page(src, "</script><script>").unwrap();
    let want = r#"<script type="application/json" id="boot">{"n":7,"user":"\u003c/script\u003e\u003cscript\u003e"}</script>"#;
    assert_eq!(out, want);
}

#[test]
fn trusted_types() {
    for src in [
        "{{ size(h) }}",
        "{{ h + h }}",
        "{{ h + 'x' }}",
        "{{ string(h) }}",
        "{{ h.contains('a') }}",
        "{{ h.upperAscii() }}",
        "{% if h < h %}{% end %}",
        "{{ u + '/x' }}",
        "{% if r.startsWith('/') %}{% end %}",
        "{% if h == s %}{% end %}",
    ] {
        let src = format!("{{% define f() %}}{src}{{% end %}}");
        let err = html_err(&src, "");
        assert!(err.contains("type error"), "{src:?}: {err}");
    }
    let lib = "{% define f(x: html.html) %}{% end %}\
        {% define g(xs: list<html.html>) %}{% end %}\
        {% define m(x: map<string, html.url>) %}{% end %}\
        {% define o(x: option<html.resourceUrl>) %}{% end %}";
    for src in [
        "{{ f([1, s][1]) }}",
        "{{ f([1, h][1]) }}",
        "{{ f([u, h][1]) }}",
        "{{ f(c ? h : s) }}",
        "{{ f(c ? h : u) }}",
        "{{ f(c ? h : [1, s][1]) }}",
        "{{ f(c ? [1, s][1] : h) }}",
        "{{ f({'a': s, 'b': 1}['a']) }}",
        "{{ f(optional.of([1, s][1]).value()) }}",
        "{{ f([1, s].map(x, x)[1]) }}",
        "{{ g([1, s]) }}",
        "{{ g([s]) }}",
        "{{ g([[1], [s]][1]) }}",
        "{{ g([[1], [h]][1]) }}",
        "{{ g(c ? [h] : [1, s][1]) }}",
        "{{ m({'a': 1, 'b': s}) }}",
        "{{ m([{'a': s}, 1][0]) }}",
        "{{ o(optional.of([1, s][1])) }}",
        "{{ o([optional.of(s), 1][0]) }}",
        "{% let x = [1, s][1] %}{{ f(x) }}",
        "{% for x in [1, s] %}{{ f(x) }}{% end %}",
        "{{ ([1, [s]][1] + [h])[0] }}",
        "{{ [1, optional.of(s)][1].orValue(h) }}",
        "{{ [1, optional.of('<i>')][1].orValue(h) }}",
        "{{ [1, optional.of(s)][1].or(optional.of(h)).value() }}",
        "{{ [1, optional.of(u)][1].orValue(h) }}",
        "{{ f([1, optional.of(s)][1].orValue(h)) }}",
        "{{ g([1, [s]][1] + [h]) }}",
        "{{ g([h] + [1, [s]][1]) }}",
        "{% for x in [1, [s]][1] + [h] %}{{ x }}{% end %}",
        "{% let x = [1, [s]][1] + [h] %}{{ x[0] }}",
        "{{ [1, optional.of(s)][1].orValue(u) }}",
    ] {
        let err = html_err(lib, src);
        assert!(err.contains("type error"), "{src:?}: {err}");
    }
}

fn json_page(body: &str, x: f64) -> Result<String, String> {
    let params = [("s", "string"), ("h", "html.html"), ("u", "html.url"), ("r", "html.resourceUrl"), ("x", "f64"), ("schema", "c.model")];
    let mut arena = Arena::new();
    let json = r#"{"name":"</script><!--&","flag":true,"items":[{"name":"a","n":1},{"name":"<b>","n":2}]}"#;
    let (off, _) = decode(model_schema(), json, &mut arena);
    let args = [
        Arg::Text("</script><script>&\u{2028}\u{2029}<!--\"\\\n"),
        Arg::Text("<b>"),
        Arg::Text("/a?b&c"),
        Arg::Text("/r.js"),
        Arg::Scalar(x.to_bits()),
        Arg::Value(View { mem: arena.as_bytes(), off }),
    ];
    sets::run(main_package(&params, "html.html"), &[("main.tmpl", &define_main(body))], &[], &args, Budget::Fixed(GEN)).map(|r| r.0)
}

#[test]
fn html_json() {
    let script = |body: &str| format!("<script type=\"application/json\">{body}</script>");
    let cases = [
        ("{{ s }}", r#""\u003c/script\u003e\u003cscript\u003e\u0026\u2028\u2029\u003c!--\"\\\n""#),
        ("{{ [0, -2, 9007199254740991, 9007199254740992, -9223372036854775808] }}", r#"[0,-2,9007199254740991,"9007199254740992","-9223372036854775808"]"#),
        ("{{ [18446744073709551615u, 7u] }}", r#"["18446744073709551615",7]"#),
        ("{{ [1.0, 1.5e-7, 1e21, 1e20, -0.0, 0.1, x] }}", "[1,1.5e-7,1e+21,100000000000000000000,-0,0.1,2.5]"),
        (
            "{{ {'b': [true, false], 'a': {'c': optional.none(), 'd': optional.of('<')}} }}",
            r#"{"a":{"c":null,"d":"\u003c"},"b":[true,false]}"#,
        ),
        ("{{ {2: 'x', 1: 'y'} }}", r#"{"1":"y","2":"x"}"#),
        ("{{ {true: 1u, false: 2u} }}", r#"{"false":2,"true":1}"#),
        ("{{ [h, u, r] }}", r#"["\u003cb\u003e","/a?b\u0026c","/r.js"]"#),
        (
            "{{ schema }}",
            r#"{"name":"\u003c/script\u003e\u003c!--\u0026","flag":true,"items":[{"name":"a","n":1},{"name":"\u003cb\u003e","n":2}]}"#,
        ),
        ("{{ schema.items }}", r#"[{"name":"a","n":1},{"name":"\u003cb\u003e","n":2}]"#),
        ("{{ {'n': schema.items[1].n, 'xs': schema.items.map(i, i.name)} }}", r#"{"n":2,"xs":["a","\u003cb\u003e"]}"#),
        ("\n  {{ 1 }}\n", "\n  1\n"),
        ("\t{{ 1 }}\r\n", "\t1\r\n"),
    ];
    for (body, want) in cases {
        let src = script(body);
        let out = json_page(&src, 2.5).unwrap_or_else(|e| panic!("{src:?}: {e}"));
        assert_eq!(out, script(want), "{src:?}");
    }
    for (open, want) in [
        ("<script type=\"application/ld+json\">", "<script type=\"application/ld+json\">"),
        ("<script type='Application/JSON'>", "<script type='Application/JSON'>"),
        ("<script type=\" application/json\t\">", "<script type=\" application/json\t\">"),
        ("<script type=application/json>", "<script type=application/json>"),
        ("<script id=\"boot\" type=\"application/json\" >", "<script id=\"boot\" type=\"application/json\" >"),
        (
            "<script {% if true %}type=\"application/json\" {% else %}type=\"application/ld+json\" {% end %}>",
            "<script type=\"application/json\" >",
        ),
    ] {
        let src = format!("{open}{{{{ 1 }}}}</script>");
        assert_eq!(json_page(&src, 0.0).unwrap_or_else(|e| panic!("{src:?}: {e}")), format!("{want}1</script>"));
    }
    let at = "main.tmpl:2:36";
    let errors = [
        ("{{ x }}", f64::NAN, "JSON has no NaN or infinity"),
        ("{{ [x] }}", f64::NEG_INFINITY, "JSON has no NaN or infinity"),
    ];
    for (body, x, want) in errors {
        assert_eq!(json_page(&script(body), x).unwrap_err(), format!("{at}: {want}"), "{body:?}");
    }
    let body = "a JSON script holds literal JSON, or one {{ }} and whitespace";
    let errors = [
        ("{\"a\": {{ s }}}", format!("2:33: {body}")),
        ("{{ s }}, 1", format!("2:40: {body}")),
        ("{{ s }} {{ s }}", format!("2:44: {body}")),
        ("{{ s }}</scr", format!("2:40: {body}")),
        ("\x0c{{ s }}", format!("2:33: {body}")),
        ("{{ s }}\x0c", format!("2:40: {body}")),
        ("{% if true %}{{ s }}{% end %}", "2:39: a block can't be in a JSON script".to_string()),
        ("{% for i in [1] %}{% end %}", "2:45: a block can't be in a JSON script".to_string()),
    ];
    for (body, want) in errors {
        assert_eq!(json_page(&script(body), 0.0).unwrap_err(), format!("main.tmpl:{want}"), "{body:?}");
    }
}

#[test]
fn html_template_cves() {
    let script = |at: u32| format!("2:{at}: a <script> body must end with </script> in the same literal text");
    let cases = [
        // JS template literals (CVE-2023-24538) and JS whitespace (CVE-2023-24540):
        // no hole in a script.
        ("<script>let a = `${ {{ s }} }`;</script>", script(21)),
        ("<script>let a = `{{ s }}`;</script>", script(18)),
        ("<script>a = 1;\u{2028}{{ s }}</script>", script(18)),
        // CSS (CVE-2023-24539): no hole in a style element or attribute.
        ("<style>p { color: {{ s }} }</style>", "2:19: a <style> body must end with </style> in the same literal text".to_string()),
        ("<p style=\"color: {{ s }}\">", "2:21: {{ }} can't be in attribute style of <p>".to_string()),
        // Unquoted and empty attribute values (CVE-2023-29400).
        ("<p title={{ s }}>", "2:10: quote the value of title: an unquoted value must end in the same literal text".to_string()),
        ("<p title= {{ s }}>", "2:11: quote the value of title: an unquoted value must end in the same literal text".to_string()),
        // `<!--` in a script (CVE-2023-39318).
        ("<script>a = 1 <!-- b</script>", "2:15: a <script> body can't contain <!--".to_string()),
        ("<script type=\"application/json\"><!-- {}</script>", "2:33: a <script> body can't contain <!--".to_string()),
        ("<script type=\"application/json\">{} <!-- </script>", "2:36: a <script> body can't contain <!--".to_string()),
        // `</script` in a JS string (CVE-2023-39319): the first one ends the body.
        ("<script>var s = \"</script><script>{{ s }}\";</script>", script(35)),
        ("<script>var s = \"{{ s }}\";</script>", script(18)),
        ("<script type=\"module\">{{ s }}</script>", script(23)),
        ("<script type=\"text/javascript\">{{ s }}</script>", script(32)),
        ("<script type=\"\">{{ s }}</script>", script(17)),
        ("<script type=\"text/template\">{{ s }}</script>", script(30)),
        ("<script type=\"importmap\">{{ s }}</script>", script(26)),
        ("<script type=\"speculationrules\">{{ s }}</script>", script(33)),
        ("<script type=\"application/json; charset=utf-8\">{{ s }}</script>", script(48)),
        ("<script type=\"text/json\">{{ s }}</script>", script(26)),
        ("<script {% if true %}type=\"application/json\" {% end %}>{{ s }}</script>", script(56)),
        ("<meta http-equiv=\"refresh\" content=\"0;url={{ u }}\">", "2:46: {{ }} can't be in attribute content of <meta>".to_string()),
        ("<meta http-equiv=\"Refresh\" content=\"{{ s }}\">", "2:40: {{ }} can't be in attribute content of <meta>".to_string()),
        ("<meta content=\"0;url={{ s }}\" http-equiv=\"refresh\">", "2:31: write http-equiv before content".to_string()),
    ];
    for (src, want) in cases {
        assert_eq!(json_page(src, 0.0).unwrap_err(), format!("main.tmpl:{want}"), "{src:?}");
    }
}

#[test]
fn null_values() {
    let site = r#""site":{"$type":"interface","o":{"$type":"option","of":"s64"},"os":{"$type":"list","of":{"$type":"option","of":"s64"}}}"#;
    let l = package(SCHEMA, site, &["site"], &main_of("string"));
    let host = answers(l.interface("site").unwrap(), &[("o", "null"), ("os", "[null]")]);
    let body = "{{ site.o.orValue(7) }} {{ site.o.hasValue() ? 1 : 0 }} {{ site.o == optional.none() ? 1 : 0 }} {{ site.os[0].orValue(8) }}";
    let out = sets::run(l, &[("main.tmpl", &define_main(body))], &[&host], &[], Budget::Fixed(GEN));
    assert_eq!(out.unwrap().0, "7 0 1 8");
}

#[test]
fn trusted_values() {
    let site = r#""site":{"$type":"interface","h":"html.html","u":"html.url","r":"html.resourceUrl"}"#;
    let sinks = r#""out":{"$type":"sink","of":"html.html"},"reports":{"$type":"sink","of":"html.report"}"#;
    let page = format!(r#""main":{{"$type":"func","params":{{{sinks}}}}},"page":{{"$type":"func","params":{{"b":"html.html",{sinks}}}}}"#);
    let l = package(SCHEMA, site, &["site"], &page);
    let src = "{% define page %}<main>{{ b }}</main>{% end %}{% define main %}\
        {{ site.h }}<a href=\"{{ site.u }}\"></a><script src=\"{{ site.r }}\"></script>{% end %}";
    let set = sets::set(l, &[("main.tmpl", src)]).unwrap();
    let site = |url: &'static str| Host {
        interface: l.interface("site").unwrap(),
        answer: Box::new(move |name, _, call| {
            let r = call.out.alloc::<crate::view::Str>()?.off();
            match name {
                "h" => {
                    let h = crate::html::HtmlRef::escape(call.out, "<a&'\"\0")?;
                    call.out.at(call.out.ref_at::<crate::html::Html>(r)).set(h);
                }
                "u" => {
                    let u = crate::html::UrlRef::sanitize(call.out, url)?;
                    call.out.at(call.out.ref_at::<crate::html::Url>(r)).set(u);
                }
                _ => {
                    let s = call.out.alloc_str("/app.js")?;
                    call.out.at(call.out.ref_at::<crate::view::Str>(r)).set(s);
                }
            }
            Ok(r.into())
        }),
    };
    let render = |host: &Host, func: &str, args: &[Arg]| {
        let instance = Instance::new(set, &[host]).unwrap();
        sets::render(&instance.export("page").unwrap(), func, args, Budget::Fixed(GEN)).map(|r| r.0).map_err(|e| e.to_string())
    };
    let good = site("HTTPS://a.example/x y");
    let out = "&lt;a&amp;&#39;&#34;\u{fffd}<a href=\"HTTPS://a.example/x%20y\"></a><script src=\"/app.js\"></script>";
    assert_eq!(render(&good, "main", &[]).unwrap(), out);
    assert!(render(&site(" javascript:x"), "main", &[]).unwrap().contains("href=\"about:invalid#laze\""));
    assert_eq!(render(&good, "page", &[Arg::Text("<i>")]).unwrap(), "<main><i></main>");
}

#[test]
fn trusted_host_functions() {
    let one = |name: &str, result: &str| format!(r#""{name}":{{"$type":"func","params":{{"s":"string"}},"result":"{result}"}}"#);
    let t = format!(r#""t":{{"$type":"interface",{},{},{}}}"#, one("icon", "html.html"), one("link", "html.url"), one("asset", "html.resourceUrl"));
    let l = package(SCHEMA, &t, &["t"], &main_of("html.html"));
    let host = Host {
        interface: l.interface("t").unwrap(),
        answer: Box::new(|_, args, call| {
            let [s] = crate::link::args(args)?;
            let r = call.out.alloc::<crate::view::Str>()?;
            let s = call.out.alloc_str(&format!("<{}>", s.text()?))?;
            call.out.at(r).set(s);
            Ok(r.off().into())
        }),
    };
    let render = |body: &str| sets::run(l, &[("main.tmpl", &define_main(body))], &[&host], &[], Budget::Fixed(GEN)).map(|r| r.0);
    let out = render("{{ t.icon('x') }}<a href=\"{{ t.link('y') }}\"><script src=\"{{ t.asset('z') }}\"></script><p title=\"{{ t.link('w') }}\">");
    assert_eq!(out.unwrap(), "<x><a href=\"%3cy%3e\"><script src=\"%3cz%3e\"></script><p title=\"&lt;w&gt;\">");
    let cases = [
        ("<p title=\"{{ t.icon('x') }}\">", "2:14: {{ }} in the value of attribute title needs a string, an integer, url or resourceUrl, not html.html"),
        ("<script src=\"{{ t.link('x') }}\"></script>", "2:17: {{ }} at the start of resource URL attribute src needs a resourceUrl, not html.url"),
        ("<a href=\"/{{ t.link('x') }}\">", "2:14: {{ }} after the start of URL attribute href needs a string or an integer, not html.url"),
        ("<a href=\"{{ t.icon('x') }}\">", "2:13: {{ }} at the start of URL attribute href needs a string, an integer, url or resourceUrl, not html.html"),
    ];
    for (src, want) in cases {
        assert_eq!(render(src).unwrap_err(), format!("main.tmpl:{want}"), "{src:?}");
    }
}

#[test]
fn json_holes_nest_less_than_a_walk() {
    let deep = |n: usize, inner: &str| (0..n).fold(inner.to_string(), |s, _| format!("[{s}, 1]"));
    let page = |n| format!("{{% let a = {} %}}<script type=\"application/json\">{{{{ {} }}}}</script>", deep(249, "1"), deep(n, "a"));
    let out = render_html("", &page(249)).unwrap();
    assert_eq!(out.matches('[').count(), 498);
    assert!(html_err("", &page(250)).ends_with("syntax error: expression recursion limit exceeded: 250"));
    let deepest = format!("{{% let a = {} %}}", deep(250, "1"));
    assert!(html_err("", &deepest).ends_with("syntax error: expression recursion limit exceeded: 250"));
}
