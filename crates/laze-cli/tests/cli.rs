mod common;

use laze::Budget;
use laze::link::{Arg, Refused};
use laze::templates::{Instance, Set};
use laze::view::View;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SCHEMA: &str = r#"{"$schema":"laze:schema","$package":"example:case","a":"u8"}"#;

struct Dir(PathBuf);

impl std::ops::Deref for Dir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for Dir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn empty(name: &str) -> Dir {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    Dir(dir)
}

const SET: &str = r#"{
  "$schema": "laze:schema",
  "$package": "example:gen",
  "$use": { "gen": "laze:generator" },
  "params": { "$type": "interface", "pkg": "string" },
  "generate": { "$type": "world", "imports": ["gen.input", "params"], "exports": ["gen.generator"] }
}
"#;
const MAIN: &str = "{% define path %}{{ gen.input.schema.package.split(\":\")[1] }}.txt{% end %}
{% define main %}{{ params.pkg }} {{ gen.input.schema.declarations.map(k, k).join(\",\") }} {{ gen.input.embed.hash.size() }}{% end %}
";

fn dir(name: &str, set: &[(&str, &str)]) -> Dir {
    let dir = empty(name);
    fs::create_dir(dir.join("set")).unwrap();
    fs::write(dir.join("schema.json"), SCHEMA).unwrap();
    for (file, text) in set {
        fs::write(dir.join("set").join(file), text).unwrap();
    }
    dir
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_laze")).current_dir(dir).args(args).output().unwrap()
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

#[test]
fn out_dir() {
    let d = dir("cli-out", &[("package.json", SET), ("main.tmpl", MAIN)]);
    let out = run(&d, &["gen", "-t", "set", "-D", "pkg=p", "-o", "gen", "schema.json"]);
    assert_eq!((out.status.code(), text(&out.stdout), text(&out.stderr)), (Some(0), "", ""));
    assert_eq!(fs::read_to_string(d.join("gen/case.txt")).unwrap(), "p a 71");
    assert!(fs::read(d.join("gen/case.laze")).unwrap() == common::loader::link(SCHEMA.as_bytes()).linked().schema.0.mem);
    assert_eq!(names(&d), ["gen", "schema.json", "set"]);
    assert_eq!(names(&d.join("gen")), ["case.laze", "case.txt"]);
}

#[test]
fn build() {
    let main = "{% define path %}{{ gen.input.schema.package.split(\":\")[1].split(\"@\")[0] }}.txt{% end %}
{% define main %}{% for l in gen.input.links %}{{ l.package }}={{ l.link }};{% end %}{% end %}";
    let d = dir("cli-build", &[("package.json", SET), ("main.tmpl", main)]);
    for v in ["1.2.0", "1.10.0"] {
        let doc = format!(r#"{{"$schema":"laze:schema","$package":"example:api@{v}","t":"u8"}}"#);
        fs::write(d.join(format!("api-{v}.json")), doc).unwrap();
    }
    let lib = r#"{"$schema":"laze:schema","$package":"example:lib","$use":{"api":"example:api","m":"laze:schema"},"a":"api.t"}"#;
    fs::write(d.join("lib.json"), lib).unwrap();
    let (a, b) = ("api-1.2.0.json", "api-1.10.0.json");
    let out = run(&d, &["gen", "-t", "set", "-use", a, "-use", b, "-L", "laze:schema=m", "-o", "all", "lib.json"]);
    assert_eq!((out.status.code(), text(&out.stderr)), (Some(0), ""));
    assert_eq!(fs::read_to_string(d.join("all/lib.txt")).unwrap(), "example:api@1.10.0=;laze:schema=m;");
    assert_eq!(names(&d.join("all")), ["api.txt", "lib.txt"]);
    let args = ["gen", "-t", "set", "-use", a, "-use", b, "-L", "example:api=crate::api?v=2", "-L", "laze:schema=m", "-o", "one", "lib.json"];
    let out = run(&d, &args);
    assert_eq!((out.status.code(), text(&out.stderr)), (Some(0), ""));
    assert_eq!(fs::read_to_string(d.join("one/lib.txt")).unwrap(), "example:api@1.10.0=crate::api?v=2;laze:schema=m;");
    assert_eq!(names(&d.join("one")), ["lib.txt"]);
    let doc = r#"{"$schema":"laze:schema","$package":"example:api@2.0.0","t":"u8"}"#;
    fs::write(d.join("api-2.0.0.json"), doc).unwrap();
    let both = r#"{"$schema":"laze:schema","$package":"example:both","$use":{"a":"example:api@1.2.0","b":"example:api@2.0.0"},"t":"a.t"}"#;
    fs::write(d.join("both.json"), both).unwrap();
    for (one, want, files) in [
        (None, "example:api@1.2.0=;example:api@2.0.0=two;", &["api.txt", "both.txt"][..]),
        (Some("example:api=one"), "example:api@1.2.0=one;example:api@2.0.0=two;", &["both.txt"]),
    ] {
        let mut args = vec!["gen", "-t", "set", "-use", a, "-use", "api-2.0.0.json"];
        args.extend(one.iter().flat_map(|l| ["-L", l]));
        args.extend(["-L", "example:api@2.0.0=two", "-o", "both", "both.json"]);
        let out = run(&d, &args);
        assert_eq!((out.status.code(), text(&out.stderr)), (Some(0), ""));
        assert_eq!(fs::read_to_string(d.join("both/both.txt")).unwrap(), want);
        assert_eq!(names(&d.join("both")), files);
        fs::remove_dir_all(d.join("both")).unwrap();
    }
    let out = run(&d, &["gen", "-t", "set", "-use", a, "-use", b, "-o", "none", "lib.json"]);
    assert_eq!(text(&out.stderr), "laze: no -L for laze:schema (package m)\n");
    let main = "{% define path %}x.txt{% end %}{% define main %}{% end %}";
    fs::write(d.join("set/main.tmpl"), main).unwrap();
    let out = run(&d, &["gen", "-t", "set", "-use", a, "-use", b, "-L", "laze:schema=m", "-o", "two", "lib.json"]);
    assert_eq!(text(&out.stderr), "laze: two packages have the file x.txt\n");
    assert!(!d.join("two").exists());
}

#[test]
fn location() {
    let main = "{% define path %}x.txt{% end %}{% define main %}[{{ gen.input.location }}]{% end %}";
    let d = dir("cli-location", &[("package.json", SET), ("main.tmpl", main)]);
    for (link, want) in [(None, "[]"), (Some("example:case=a/case"), "[a/case]")] {
        let mut args = vec!["gen", "-t", "set", "-o", "gen"];
        args.extend(link.iter().flat_map(|l| ["-L", l]));
        args.push("schema.json");
        let out = run(&d, &args);
        assert_eq!((out.status.code(), text(&out.stderr)), (Some(0), ""));
        assert_eq!(fs::read_to_string(d.join("gen/x.txt")).unwrap(), want);
    }
}

#[test]
fn errors() {
    let d = dir("cli-errors", &[("package.json", SET), ("main.tmpl", MAIN)]);
    let usage = "laze: usage: laze gen -t <template dir> [-D name=value]... [-use file]... \
                 [-L name=location]... -o <dir> input.json\n";
    let all = format!(
        "{usage}             laze check [--html] -t <template dir> [-use file]...\n             laze compile [--html] -t <template dir> [-use file]... -o <out>\n"
    );
    let all = all.as_str();
    let cases: [(&[&str], &str); 16] = [
        (&[], all),
        (&["gen"], usage),
        (&["gen", "-o", "gen", "schema.json"], usage),
        (&["generate", "-t", "set", "-o", "gen", "schema.json"], all),
        (&["gen", "-t", "set", "-o", "gen"], usage),
        (&["gen", "-t", "set", "schema.json"], usage),
        (&["gen", "-t", "set", "-o", "gen", "-D", "pkg", "schema.json"], usage),
        (&["gen", "-t", "set", "-o", "gen", "-x", "schema.json"], usage),
        (&["gen", "-t", "set", "-o", "gen", "schema.json", "other.json"], usage),
        (&["gen", "-t", "set", "-t", "set", "-o", "gen", "schema.json"], usage),
        (&["gen", "-t", "set", "-o", "x", "-o", "x", "schema.json"], usage),
        (&["gen", "-t", "set", "-o", "gen", "-D", "pkg=p", "-D", "pkg=q", "schema.json"], usage),
        (&["gen", "-t", "set", "-o", "gen", "-L", "x:a=a", "-L", "x:a=b", "schema.json"], usage),
        (&["gen", "-t", "set", "-o", "gen", "schema.json"], "laze: the value params.pkg: call_failed: no -D pkg\n"),
        (&["gen", "-t", "bad", "-o", "gen", "schema.json"], "laze: main.tmpl:1:1: unclosed {{\n"),
        (&["gen", "-t", "fails", "-o", "gen", "schema.json"], "laze: main.tmpl:1:48: no such key: b\n"),
    ];
    for (name, main) in [("bad", "{{"), ("fails", "{% define path %}x{% end %}{% define main %}{{ {'a': 'x'}['b'] }}{% end %}")] {
        fs::create_dir(d.join(name)).unwrap();
        fs::write(d.join(name).join("main.tmpl"), main).unwrap();
        fs::write(d.join(name).join("package.json"), SET).unwrap();
    }
    for (args, want) in cases {
        let out = run(&d, args);
        assert_eq!((out.status.code(), text(&out.stdout), text(&out.stderr)), (Some(1), "", want), "{args:?}");
    }
    assert_eq!(names(&d), ["bad", "fails", "schema.json", "set"]);

    let out = run(&d, &["gen", "-t", "none", "-o", "gen", "schema.json"]);
    assert_eq!(text(&out.stderr), "laze: none: No such file or directory (os error 2)\n");
    let imports = r#"{"$schema":"laze:schema","$package":"example:case","$use":{"api":"x:api"},"a":"u8"}"#;
    fs::write(d.join("imports.json"), imports).unwrap();
    let out = run(&d, &["gen", "-t", "set", "-o", "gen", "imports.json"]);
    assert_eq!(text(&out.stderr), "laze: imports.json: load at \"example:case#/$use/api\": no document of x:api\n");
    let out = run(&d, &["gen", "-t", "set", "-use", "missing.json", "-o", "gen", "imports.json"]);
    let err = text(&out.stderr);
    assert!(err.starts_with("laze: missing.json: "), "{err}");
    fs::write(d.join("other.json"), imports.replace(r#""a":"u8""#, r#""a":"u16""#)).unwrap();
    let out = run(&d, &["gen", "-t", "set", "-use", "other.json", "-o", "gen", "imports.json"]);
    assert_eq!(text(&out.stderr), "laze: imports.json: package_changed at \"example:case#\": two documents of example:case differ\n");
}

#[test]
fn places() {
    let d = dir("cli-places", &[("package.json", SET), ("main.tmpl", MAIN)]);
    fs::create_dir_all(d.join("o/case.laze")).unwrap();
    let out = run(&d, &["gen", "-t", "set", "-D", "pkg=p", "-o", "o", "schema.json"]);
    assert_eq!((out.status.code(), text(&out.stdout), text(&out.stderr)), (Some(1), "", "laze: o/case.laze: is a directory\n"));
    assert_eq!(names(&d.join("o")), ["case.laze"]);
}

#[cfg(unix)]
#[test]
fn write_fails() {
    let main = format!("{{% define path %}}a.{}{{% end %}}{{% define main %}}{{% end %}}", "x".repeat(250));
    let d = dir("cli-write-fails", &[("package.json", SET), ("main.tmpl", &main)]);
    let out = run(&d, &["gen", "-t", "set", "-o", "o", "schema.json"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).starts_with("laze: o/a.xxx"), "{}", text(&out.stderr));
    assert_eq!(names(&d.join("o")), [""; 0]);
}

#[cfg(unix)]
#[test]
fn links_and_permissions() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let d = dir("cli-links", &[("package.json", SET), ("main.tmpl", MAIN)]);
    fs::create_dir_all(d.join("o/real")).unwrap();
    fs::write(d.join("o/real/case.txt"), "old").unwrap();
    symlink("real/case.txt", d.join("o/case.txt")).unwrap();
    fs::set_permissions(d.join("o/real/case.txt"), fs::Permissions::from_mode(0o755)).unwrap();
    let out = run(&d, &["gen", "-t", "set", "-D", "pkg=p", "-o", "o", "schema.json"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(fs::symlink_metadata(d.join("o/case.txt")).unwrap().file_type().is_symlink());
    assert_eq!(fs::read_to_string(d.join("o/real/case.txt")).unwrap(), "p a 71");
    assert_eq!(fs::metadata(d.join("o/real/case.txt")).unwrap().permissions().mode() & 0o777, 0o755);
    assert_eq!(names(&d.join("o")), ["case.laze", "case.txt", "real"]);
    assert_eq!(names(&d.join("o/real")), ["case.txt"]);

    fs::create_dir(d.join("p")).unwrap();
    fs::write(d.join("p/case.laze"), "old").unwrap();
    symlink("case.laze", d.join("p/case.txt")).unwrap();
    let out = run(&d, &["gen", "-t", "set", "-D", "pkg=p", "-o", "p", "schema.json"]);
    assert_eq!((out.status.code(), text(&out.stderr)), (Some(1), "laze: p/case.txt: is the place of another file\n"));
    assert_eq!(fs::read_to_string(d.join("p/case.laze")).unwrap(), "old");
}

#[test]
fn check() {
    let package = r#"{
  "$schema": "laze:schema",
  "$package": "example:gen",
  "$use": { "g": "laze:generator", "l": "laze:layout" },
  "names": { "$type": "interface", "of": { "$type": "func", "params": { "n": "g.node" }, "result": "string" } },
  "generate": { "$type": "world", "imports": ["g.input", "names"], "exports": ["g.generator"] }
}
"#;
    let main = "{% define path %}x{% end %}{% define main %}{% for i, n in g.input.nodes %}{{ names.of(n) }}{% end %}\n{% let x = 1 %}{% end %}\n";
    let defs = "{% define f(a: s64) %}{{ h() }}{% end %}\n{% define h() %}{% for y in [1] %}{{ y }}{% end %}{% end %}\n";
    let d = dir("cli-check", &[("package.json", package), ("main.tmpl", main), ("defs.tmpl", defs)]);
    let out = run(&d, &["check", "-t", "set"]);
    let warnings = "defs.tmpl:1:11: warning: define f is never called
defs.tmpl:1:13: warning: param a is never used
main.tmpl:1:52: warning: loop variable i is never used
main.tmpl:2:8: warning: let x is never used
";
    assert_eq!((out.status.code(), text(&out.stdout), text(&out.stderr)), (Some(0), "", warnings));

    let out = run(&d, &["gen", "-t", "set", "-o", "gen", "schema.json"]);
    let want = "laze: the generator imports names, which laze gen does not implement\n";
    assert_eq!((out.status.code(), text(&out.stdout), text(&out.stderr)), (Some(1), "", want));

    let bad = "{% define f(a: s64) %}{{ names.of(a) }}{% end %}\n{% define h() %}{{ c }}{% end %}\n";
    fs::write(d.join("set/defs.tmpl"), bad).unwrap();
    fs::write(d.join("set/main.tmpl"), "{% define path %}x{% end %}{% define main %}{{ g.input.layout.nope }}{% end %}\n").unwrap();
    let out = run(&d, &["check", "-t", "set"]);
    let errors = "defs.tmpl:1:26: type error: names.of's argument n is of type s64, which names.of can't take
defs.tmpl:2:20: type error: undeclared reference to 'c'
main.tmpl:1:48: type error: undefined field 'nope'
";
    assert_eq!((out.status.code(), text(&out.stdout), text(&out.stderr)), (Some(1), "", errors));

    fs::write(d.join("set/defs.tmpl"), "{% define f() %}{% if %}").unwrap();
    fs::write(d.join("set/main.tmpl"), "{% end %}").unwrap();
    let out = run(&d, &["check", "-t", "set"]);
    let errors = "defs.tmpl:1:23: expected a condition\nmain.tmpl:1:1: end without a block to close\n";
    assert_eq!((out.status.code(), text(&out.stderr)), (Some(1), errors));

    fs::write(d.join("set/package.json"), package.replace("g.node\"", "g.nope\"")).unwrap();
    let out = run(&d, &["check", "-t", "set"]);
    let err = text(&out.stderr);
    assert!(out.status.code() == Some(1) && err.starts_with("package.json: "), "{err}");

    let usage = "laze: usage: laze check [--html] -t <template dir> [-use file]...\n";
    let args = [
        &["check"][..],
        &["check", "-t"],
        &["check", "-t", "set", "-t", "set"],
        &["check", "-x", "y"],
        &["check", "-t", "set", "-use"],
        &["check", "-t", "set", "-I", "x"],
        &["check", "--html", "--html", "-t", "set"],
    ];
    for args in args {
        let out = run(&d, args);
        assert_eq!((out.status.code(), text(&out.stderr)), (Some(1), usage), "{args:?}");
    }
}

const PAGES: &str = r#"{
  "$schema": "laze:schema",
  "$package": "example:pages",
  "$use": { "shop": "example:shop", "html": "laze:html" },
  "pages": { "$type": "interface", "page": { "$type": "func", "params": { "o": "shop.order", "out": { "$type": "sink", "of": "html.html" }, "reports": { "$type": "sink", "of": "html.report" } } } },
  "web": { "$type": "world", "exports": ["pages"] }
}"#;

#[test]
fn check_schema() {
    let page = "{% define page %}{{ o.id }}{{ city(o) }}{% end %}{% define city(o: shop.order) %}{{ o.to.city }}{% end %}";
    let d = dir("cli-check-schema", &[("package.json", PAGES), ("page.tmpl", page)]);
    let shop = r#"{"$schema":"laze:schema","$package":"example:shop",
        "$use":{"geo":"example:geo"},"order":{"$type":"record","id":"u32","to":"geo.place"}}"#;
    fs::write(d.join("shop.json"), shop).unwrap();
    let geo = r#"{"$schema":"laze:schema","$package":"example:geo",
        "place":{"$type":"record","city":"string"}}"#;
    fs::write(d.join("geo.json"), geo).unwrap();
    let (s, g) = ("shop.json", "geo.json");
    let cases = [
        (&["check", "--html", "-t", "set", "-use", s, "-use", g][..], Some(0), ""),
        (&["check", "-t", "set", "-use", s, "-use", g][..], Some(1), "pages.page: a func that a template set exports ends with a sink of u8, and has no result\n"),
        (&["check", "--html", "-t", "set"], Some(1), "package.json: load at \"example:pages#/$use/shop\": no document of example:shop\n"),
        (&["check", "--html", "-t", "set", "-use", s], Some(1), "package.json: load at \"example:shop#/$use/geo\": no document of example:geo\n"),
    ];
    for (args, code, want) in cases {
        let out = run(&d, args);
        assert_eq!((out.status.code(), text(&out.stderr)), (code, want), "{args:?}");
    }
}

#[test]
fn compile() {
    let page = "{% define page %}<p>{{ o.id }}</p>{% end %}{% define unused(a: s64) %}{% end %}";
    let d = dir("cli-compile", &[("package.json", PAGES), ("page.tmpl", page)]);
    let shop = r#"{"$schema":"laze:schema","$package":"example:shop",
        "order":{"$type":"record","id":"u32"}}"#;
    fs::write(d.join("shop.json"), shop).unwrap();
    let args = ["compile", "--html", "-t", "set", "-use", "shop.json", "-o", "out/pages.laze"];
    let pages = common::loader::leak(PAGES.as_bytes(), &[("example:shop".to_string(), shop.as_bytes().to_vec())]).unwrap();
    let shop = (0..pages.linked().imports.len() as u32).map(|i| pages.import(i)).find(|i| i.linked().package() == "example:shop").unwrap();
    let order = shop.get("order").unwrap();
    let mut mem = laze::view::Arena::new();
    let off = laze::json::decode(order, br#"{"id":7}"#, &mut mem).unwrap();
    let render = || {
        let file = fs::read(d.join("out/pages.laze")).unwrap();
        let set = Set::load(&file, &[pages, shop]).unwrap();
        let instance = Instance::new(&set, &[]).unwrap();
        let export = instance.export("pages").unwrap();
        let mut page = Vec::new();
        let mut reports = |_: View<'_>| -> Result<(), Refused> { Ok(()) };
        let mut args = [Arg::Value(View { mem: mem.as_bytes(), off }), Arg::Sink(&mut page), Arg::Values(&mut reports)];
        export.func("page").unwrap().render(&mut laze::view::Arena::new(), &mut args, Budget::Untrusted).unwrap();
        String::from_utf8(page).unwrap()
    };
    let warned = "page.tmpl:1:54: warning: define unused is never called\npage.tmpl:1:61: warning: param a is never used\n";
    for (page, want, warnings) in [(page, "<p>7</p>", warned), ("{% define page %}<b>{{ o.id }}</b>{% end %}", "<b>7</b>", "")] {
        fs::write(d.join("set/page.tmpl"), page).unwrap();
        let out = run(&d, &args);
        assert_eq!((out.status.code(), text(&out.stdout), text(&out.stderr)), (Some(0), "", warnings));
        assert_eq!(render(), want);
    }

    let bad = "{% define page %}{{ o.nope }}{% end %}\n{% define f() %}{{ x }}{% end %}";
    fs::write(d.join("set/page.tmpl"), bad).unwrap();
    let out = run(&d, &args);
    let errors = "page.tmpl:1:21: type error: undefined field 'nope'
page.tmpl:2:20: type error: undeclared reference to 'x'
";
    assert_eq!((out.status.code(), text(&out.stdout), text(&out.stderr)), (Some(1), "", errors));
    assert_eq!(render(), "<b>7</b>");
    assert_eq!(names(&d.join("out")), ["pages.laze"]);

    let usage = "laze: usage: laze compile [--html] -t <template dir> [-use file]... -o <out>\n";
    for args in [&["compile", "-t", "set"][..], &["compile", "-o", "x"], &["compile", "-t", "set", "-o"]] {
        let out = run(&d, args);
        assert_eq!((out.status.code(), text(&out.stderr)), (Some(1), usage), "{args:?}");
    }
}
