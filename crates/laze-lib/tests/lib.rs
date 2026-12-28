//! Calls the interfaces of `laze:lib` through their generated clients, as a host of `liblaze.wasm`
//! or `liblazec.wasm` does.

use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
use laze::link::{Call, CallError, Refused, Source, Values};
use laze::view::{Arena, Elem, Family, List, StrRef, View, ViewOf};
use laze::formats::meta;
use laze::RESERVED;
use laze_lib::Lib;
use laze_lib::api::*;

fn read_file(rel: &str) -> Vec<u8> {
    let p = format!("{}/../../{rel}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

/// Runs a call of a client, and returns its result arena.
fn called(f: impl FnOnce(&mut Call<'_>) -> Result<(), CallError>) -> Result<Arena, CallError> {
    let mut out = Arena::new();
    f(&mut Call::new(&mut out))?;
    Ok(out)
}

fn result<T: Family>(out: &Arena) -> ViewOf<'_, T> {
    out.get(out.ref_at::<T>(RESERVED))
}

/// The value of `T` at `RESERVED` of `a`.
fn root<'a, T: Elem<'a>>(a: &'a Arena) -> T {
    T::of(View { mem: a.as_bytes(), off: RESERVED })
}

/// An arena with the documents `texts` as a `list<meta.schema>`.
fn docs(texts: &[&[u8]]) -> Arena {
    let mut a = Arena::new();
    let r = a.alloc::<List<meta::Schema>>().unwrap();
    let l = a.alloc_list::<meta::Schema>(texts.len() as u32).unwrap();
    for (i, text) in (0..).zip(texts) {
        let mut d = Arena::new();
        let doc = laze::json::decode(TYPE_SCHEMA, text, &mut d).map(|off| -> SchemaRef { d.ref_at(off) }).unwrap();
        <meta::Schema<'static> as Family>::copy(d.get(doc), a.at(l.at(i)).0).unwrap();
    }
    a.at(r).set(l);
    a
}

/// The result arena of a build, and the errors in its diagnostics.
struct Built(Arena, Vec<String>);

fn build(roots: &[&[u8]], uses: &[&[u8]]) -> Built {
    let (r, u) = (docs(roots), docs(uses));
    let x = implement_schemas(&Lib);
    let mut errors = Vec::new();
    let mut put = |v: View<'_>| {
        let e = ResolveError(v);
        errors.push(format!("{} {} {} {}", e.package(), e.code(), e.pointer(), e.message()));
        Ok(())
    };
    let out = called(|c| SchemasClient::new(&x).unwrap().build(root(&r), root(&u), &mut put, c).map(drop)).unwrap();
    Built(out, errors)
}

fn built(out: &Built) -> Result<List<'_, Linked<'_>>, String> {
    result::<SchemasBuildResult>(&out.0).get().map_err(|()| out.1.join("\n"))
}

fn names(list: List<'_, Linked<'_>>) -> Vec<String> {
    let name = |l: Linked<'_>| laze::formats::bundle::Compiled(View { mem: l.file().bytes(), off: RESERVED }).document().get().package().to_string();
    list.iter().map(name).collect()
}

fn place(list: List<'_, Linked<'_>>, name: &str) -> u32 {
    names(list).iter().position(|n| n == name).unwrap() as u32
}

/// An arena with the `typeRef` of the type `name` of the schema at place `k`.
fn type_ref(list: List<'_, Linked<'_>>, k: u32, name: &str) -> Arena {
    let file = list.get(k).file().bytes();
    let compiled = laze::formats::bundle::Compiled::open(file, &mut Arena::new()).unwrap();
    let linked = [laze::Linked::embed(file, compiled.hash().as_str(), &[])];
    let index = laze::Package::new(&linked, 0).get(name).unwrap().index();
    raw_ref(k, index)
}

fn raw_ref(schema: u32, index: u32) -> Arena {
    let mut a = Arena::new();
    let r = a.alloc::<TypeRef>().unwrap();
    let mut t = a.at(r);
    t.set_schema(schema);
    t.set_index(index);
    a
}

const BOOK: &[u8] = br#"{"path":"p","isbn":["1","2"],"price":3,"published":true,"edition":4,"author":[{"givenName":"G","familyName":"F"}]}"#;

/// Builds the bookstore, and finds its type `book`.
fn bookstore() -> (Built, Arena) {
    let out = build(&[&read_file("examples/bookstore/schema.json")], &[]);
    let list = built(&out).unwrap();
    let t = type_ref(list, place(list, "example:bookstore"), "book");
    (out, t)
}

#[test]
fn build_gives_each_package_after_its_imports() {
    let (api, library) = (read_file("conformance/gen/linked/api.json"), read_file("conformance/gen/linked/library.json"));
    let out = build(&[&library], &[&api]);
    assert_eq!(names(built(&out).unwrap()), ["example:api", "example:library"]);
    let out = build(&[br#"{"$schema":"laze:schema","$package":"example:a","$use":{"x":"example:none"}}"#], &[]);
    assert_eq!(built(&out).unwrap_err(), "example:a load /$use/x example:none");
}

#[test]
fn files_not_read() {
    let (out, _) = bookstore();
    let file = built(&out).unwrap().get(0).file().bytes().to_vec();
    let older = [&laze::COMPILED_HEADER[..4], &[10, 0, 0, 0], &file[8..]].concat();
    let program = [&laze::PROGRAM_HEADER[..], &file[8..]].concat();
    let x = implement_values(&Lib);
    for bad in [Vec::new(), older, program] {
        let mut a = Arena::new();
        let r = a.alloc::<List<Linked>>().unwrap();
        let l = a.alloc_list::<Linked>(1).unwrap();
        let file = a.alloc_slice(&bad).unwrap();
        a.at(l.at(0)).set_file(file);
        a.at(r).set(l);
        let t = raw_ref(0, 0);
        let e = called(|c| ValuesClient::new(&x).unwrap().validate(root(&a), root(&t), &[0; 8], 0, c).map(drop)).unwrap_err();
        assert!(e.to_string().contains("schema 0 is not a compiled schema's .laze file of this laze"), "{e}");
    }
}

#[test]
fn a_type_ref_names_no_type() {
    let (out, _) = bookstore();
    let list = built(&out).unwrap();
    let (n, x) = (list.len(), implement_values(&Lib));
    for (schema, index) in [(n - 1, 1000), (n, 0)] {
        let t = raw_ref(schema, index);
        let e = called(|c| ValuesClient::new(&x).unwrap().validate(list, root(&t), &[0; 8], 0, c).map(drop)).unwrap_err();
        assert_eq!(e, CallError::Failed(format!("schema {schema} of {n} has no type {index}").into()));
    }
}

/// Builds the package of a template set that uses `example:library`.
fn set_build() -> Built {
    let (api, library) = (read_file("conformance/gen/linked/api.json"), read_file("conformance/gen/linked/library.json"));
    let set = concat!(
        r#"{"$schema":"laze:schema","$package":"example:set","$use":{"lib":"example:library"},"#,
        r#""pages":{"$type":"interface","main":{"$type":"func","params":{"out":{"$type":"sink","of":"u8"}}}},"#,
        r#""web":{"$type":"world","exports":["pages"]}}"#
    );
    build(&[set.as_bytes()], &[&library, &api])
}

/// An arena with a list of records of two strings, a `list<sourceFile>` or a `list<param>`.
fn pairs<T: Family>(files: &[(&str, &str)], set: impl Fn(laze::view::MutOf<'_, T>, StrRef, StrRef)) -> Arena {
    let mut a = Arena::new();
    let r = a.alloc::<List<T>>().unwrap();
    let l = a.alloc_list::<T>(files.len() as u32).unwrap();
    for (i, &(name, value)) in (0..).zip(files) {
        let (name, value) = (a.alloc_str(name).unwrap(), a.alloc_str(value).unwrap());
        set(a.at(l.at(i)), name, value);
    }
    a.at(r).set(l);
    a
}

fn sources(files: &[(&str, &str)]) -> Arena {
    pairs::<SourceFile>(files, |mut s, label, text| {
        s.set_label(label);
        s.set_text(text);
    })
}

fn template_error(e: TemplateError<'_>) -> String {
    format!("{}:{}:{}: {}", e.label(), e.line(), e.col(), e.message())
}

/// Compiles the set of `files` for the package at place `k` of the build `out`.
fn compile(out: &Built, k: u32, files: &[(&str, &str)], html: bool) -> Result<Vec<u8>, String> {
    let s = sources(files);
    let x = implement_templates(&Lib);
    let c = TemplatesClient::new(&x).unwrap();
    let list = built(out).unwrap();
    let mode = if html { Mode::Html } else { Mode::Text };
    let mut errors = Vec::new();
    let mut put = |v: View<'_>| {
        let d = Diagnostic(v);
        if d.severity() == Severity::Error {
            errors.push(format!("{}:{}:{}: {}", d.label(), d.line(), d.col(), d.message()));
        }
        Ok(())
    };
    let res = called(|call| c.compile(list, k, mode, root(&s), &mut put, call).map(drop)).unwrap();
    let program = result::<TemplatesCompileResult>(&res).get().map_err(|()| errors.join("\n"))?;
    let mut file = Arena::from(&laze::PROGRAM_HEADER[..]);
    file.copy(program).unwrap();
    Ok(file.as_bytes().to_vec())
}

#[test]
fn compile_and_errors() {
    let out = set_build();
    let k = built(&out).unwrap().len() - 1;
    let main = |body: &str| format!("{{% define main %}}{body}{{% end %}}");
    let file = compile(&out, k, &[("t", &main("hi"))], false).unwrap();
    laze::formats::program::Program::open(&file, &mut Arena::new()).unwrap();
    assert_eq!(compile(&out, k, &[("t", &main("{{ x }}"))], false).unwrap_err(), "t:1:21: type error: undeclared reference to 'x'");
    assert_eq!(compile(&out, k, &[], false).unwrap_err(), ":0:0: pages.main: no define for the func main");
    let long = "a".repeat(70_000);
    let message = compile(&out, k, &[("t", &main(&format!("{{{{ {long} }}}}")))], false).unwrap_err();
    assert_eq!(message.len() - "t:1:21: ".len(), laze_lib::MAX_MESSAGE, "{message:.100}");
}

/// A sink of violations that keeps each as `path: rule: message`, and refuses past `most`.
struct Kept {
    seen: Vec<String>,
    most: usize,
}

impl Values for Kept {
    fn put(&mut self, v: View<'_>) -> Result<(), Refused> {
        if self.seen.len() == self.most {
            return Err(Refused);
        }
        let x = Violation::of(v);
        self.seen.push(format!("{}: {}: {}", x.path(), x.rule(), x.message()));
        Ok(())
    }
}

/// Decodes the JSON `text` as `t` for an arena that holds `base` bytes. Returns the bytes of the
/// arena and the offset of the value.
fn decode(out: &Built, t: &Arena, text: &[u8], base: u32) -> (Vec<u8>, u32) {
    let x = implement_json(&Lib);
    let res = called(|c| JsonClient::new(&x).unwrap().decode(built(out).unwrap(), root(t), text, base, u32::MAX, c).map(drop)).unwrap();
    let d = result::<DecodeResult>(&res).get().unwrap();
    let mut mem = vec![0; base as usize];
    mem.extend_from_slice(d.tail().bytes());
    (mem, d.off())
}

#[test]
fn validate_and_check() {
    let (out, t) = bookstore();
    let list = built(&out).unwrap();
    let (mem, off) = decode(&out, &t, &String::from_utf8_lossy(BOOK).replace(r#""price":3"#, r#""price":-3"#).into_bytes(), RESERVED);
    let x = implement_values(&Lib);
    let c = ValuesClient::new(&x).unwrap();
    let res = called(|call| c.validate(list, root(&t), &mem, off, call).map(drop)).unwrap();
    let n = result::<ValuesValidateResult>(&res).get().unwrap() as usize;
    assert!(n > 0 && n <= mem.len() - off as usize, "{n}");
    let res = called(|call| c.validate(list, root(&t), &mem[..off as usize + 4], off, call).map(drop)).unwrap();
    assert_eq!(result::<ValuesValidateResult>(&res).get().unwrap_err().code().as_str(), "out_of_bounds");

    let mut kept = Kept { seen: Vec::new(), most: 9 };
    let res = called(|call| c.check(list, root(&t), &mem, off, &mut kept, call).map(drop)).unwrap();
    result::<ValuesCheckResult>(&res).get().unwrap();
    assert_eq!(kept.seen, ["/price: price.non_negative: price must not be negative"]);
    let mut refusing = Kept { seen: Vec::new(), most: 0 };
    assert_eq!(called(|call| c.check(list, root(&t), &mem, off, &mut refusing, call).map(drop)).unwrap_err(), CallError::Refused);
}

/// The result arena of a guest holds fewer than 2^28 bytes. A larger result is the error
/// `too_large`, and does not fail the call.
#[test]
fn results_of_2_28_bytes() {
    let name = "x".repeat(1 << 16);
    let doc = format!(
        r#"{{"$schema":"laze:schema","$package":"example:big",
            "zeros":{{"$type":"record","of":{{"$type":"option","of":{{"$type":"list","of":"u8","len":{}}}}}}},
            "long":{{"$type":"list","of":{{"$type":"record","n":{{"$type":"u8","$json":{{"name":"{name}"}}}}}}}}}}"#,
        (1 << 28) - 20
    );
    let out = build(&[doc.as_bytes()], &[]);
    let list = built(&out).unwrap();
    let x = implement_json(&Lib);
    let c = JsonClient::new(&x).unwrap();
    let mut guest = Arena::with_max((1 << 28) - 1);
    let mut call = Call::new(&mut guest);

    let r = c.decode(list, root(&type_ref(list, 0, "zeros")), b"{}", RESERVED, u32::MAX, &mut call).unwrap();
    assert_eq!(call.out.get(r).get().unwrap_err().code().as_str(), "too_large");
    call.out.clear();
    let mut a = Arena::new();
    let r = a.alloc::<List<u8>>().unwrap();
    let l = a.alloc_slice(&[1u8; 1 << 12]).unwrap();
    a.at(r).set(l);
    let r = c.encode(list, root(&type_ref(list, 0, "long")), a.as_bytes(), RESERVED, &mut call).unwrap();
    assert_eq!(call.out.get(r).get().unwrap_err().code().as_str(), "too_large");
}

#[test]
fn decode_at_a_base_and_encode() {
    let (out, t) = bookstore();
    let list = built(&out).unwrap();
    let empty = br#"{"path":"","isbn":[],"price":3,"published":true,"edition":4,"author":[]}"#;
    let x = implement_json(&Lib);
    let c = JsonClient::new(&x).unwrap();
    for (input, base) in [BOOK, &empty[..]].into_iter().flat_map(|i| [RESERVED, 13, 64, 77, 1 << 20].map(|n| (i, n))) {
        let (mem, off) = decode(&out, &t, input, base);
        let res = called(|call| c.encode(list, root(&t), &mem, off, call).map(drop)).unwrap();
        assert_eq!(result::<EncodeResult>(&res).get().unwrap().bytes(), input);
    }
    let res = called(|call| c.decode(list, root(&t), br#"{"path":"","x":1}"#, RESERVED, u32::MAX, call).map(drop)).unwrap();
    let e = result::<DecodeResult>(&res).get().unwrap_err();
    assert_eq!((e.code().as_str(), e.offset(), e.pointer().as_str()), ("unknown_key", 15, "/x"));
}

#[test]
fn decode_is_that_of_the_callers_arena() {
    let (out, t) = bookstore();
    let list = built(&out).unwrap();
    let doc = docs(&[&read_file("examples/bookstore/schema.json")]);
    let native = laze::schemas::build(&[root::<List<meta::Schema>>(&doc).get(0)], &[], &mut |e| panic!("{e}")).unwrap();
    let native = native.schemas();
    let ty = native.get("example:bookstore#book").unwrap();
    let x = implement_json(&Lib);
    let c = JsonClient::new(&x).unwrap();
    let mut fits = 0;
    for (base, room) in [RESERVED, 13, 64].into_iter().flat_map(|b| (0..600).step_by(3).map(move |n| (b, n))) {
        let mut a = Arena::with_max(base + room);
        a.alloc_raw(base - RESERVED, 1).unwrap();
        let want = laze::json::decode(ty, BOOK, &mut a).map_err(|e| (e.code.name(), e.offset));
        fits += want.is_ok() as u32;
        let whole = called(|call| c.decode(list, root(&t), BOOK, base, base + room, call).map(drop)).unwrap();
        let read = called(|call| c.decode_from(list, root(&t), &mut Bytewise(BOOK), base, base + room, call).map(drop)).unwrap();
        for res in [&whole, &read] {
            let got = result::<DecodeResult>(res).get().map(|d| (d.off(), d.tail().bytes()));
            let want = want.map(|off| (off, &a.as_bytes()[base as usize..]));
            assert_eq!(got.map_err(|e| (e.code().as_str(), e.offset())), want, "{base} bytes and room for {room}");
        }
    }
    assert!((1..600).contains(&fits), "{fits} of the decodes fit");
}

/// A source that returns one byte for each read.
struct Bytewise<'a>(&'a [u8]);

impl Source for Bytewise<'_> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused> {
        let n = self.0.len().min(buf.len()).min(1);
        buf[..n].copy_from_slice(&self.0[..n]);
        self.0 = &self.0[n..];
        Ok(n)
    }
}

#[test]
fn decode_from_and_encode_to() {
    let (out, t) = bookstore();
    let list = built(&out).unwrap();
    let x = implement_json(&Lib);
    let c = JsonClient::new(&x).unwrap();
    let res = called(|call| c.decode_from(list, root(&t), &mut Bytewise(BOOK), 64, u32::MAX, call).map(drop)).unwrap();
    let d = result::<DecodeResult>(&res).get().unwrap();
    let mut mem = vec![0; 64];
    mem.extend_from_slice(d.tail().bytes());
    let mut text = Vec::new();
    let res = called(|call| c.encode_to(list, root(&t), &mem, d.off(), &mut text, call).map(drop)).unwrap();
    result::<EncodeToResult>(&res).get().unwrap();
    assert_eq!(text, BOOK);

    let mut refuse = |_: &[u8]| Err(Refused);
    assert_eq!(called(|call| c.encode_to(list, root(&t), &mem, d.off(), &mut refuse, call).map(drop)).unwrap_err(), CallError::Refused);
    let res = called(|call| c.encode_to(list, root(&t), &mem[..d.off() as usize + 4], d.off(), &mut text, call).map(drop)).unwrap();
    assert_eq!(result::<EncodeToResult>(&res).get().unwrap_err().code().as_str(), "out_of_bounds");
    let res = called(|call| c.decode_from(list, root(&t), &mut Bytewise(br#"{"path":"","x":1}"#), RESERVED, u32::MAX, call).map(drop)).unwrap();
    let e = result::<DecodeResult>(&res).get().unwrap_err();
    assert_eq!((e.code().as_str(), e.offset(), e.pointer().as_str()), ("unknown_key", 15, ""));
}

#[test]
fn cbor() {
    let (out, t) = bookstore();
    let list = built(&out).unwrap();
    let (mem, off) = decode(&out, &t, BOOK, 64);
    let x = implement_cbor(&Lib);
    let c = CborClient::new(&x).unwrap();
    let mut sizes = Vec::new();
    for form in [Form::Map, Form::Array] {
        let mut a = Arena::new();
        let options = a.alloc::<CborEncodeOptions>().unwrap();
        a.at(options).set_form(form);
        let options = a.get(options);
        let res = called(|call| c.encode(list, root(&t), &mem, off, options, call).map(drop)).unwrap();
        let data = result::<EncodeResult>(&res).get().unwrap().bytes();
        sizes.push(data.len());
        let whole = called(|call| c.decode(list, root(&t), data, 64, u32::MAX, call).map(drop)).unwrap();
        let read = called(|call| c.decode_from(list, root(&t), &mut Bytewise(data), 64, u32::MAX, call).map(drop)).unwrap();
        for res in [&whole, &read] {
            let d = result::<DecodeResult>(res).get().unwrap();
            assert_eq!((d.off(), d.tail().bytes()), (off, &mem[64..]));
        }
        let mut written = Vec::new();
        let res = called(|call| c.encode_to(list, root(&t), &mem, off, options, &mut written, call).map(drop)).unwrap();
        result::<EncodeToResult>(&res).get().unwrap();
        assert_eq!(written, data);
    }
    assert!(sizes[1] < sizes[0] && sizes[0] < BOOK.len(), "{sizes:?}");

    let bad = b"\xa2\x64path\x60\x61x\x01"; // {"path": "", "x": 1}
    let res = called(|call| c.decode(list, root(&t), bad, RESERVED, u32::MAX, call).map(drop)).unwrap();
    let e = result::<DecodeResult>(&res).get().unwrap_err();
    assert_eq!((e.code().as_str(), e.offset(), e.pointer().as_str()), ("unknown_key", 9, "/x"));
}

const GENERATOR: &str = concat!(
    r#"{"$schema":"laze:schema","$package":"example:generator","$use":{"gen":"laze:generator"},"#,
    r#""params":{"$type":"interface","pkg":"string"},"#,
    r#""generate":{"$type":"world","imports":["gen.input","params"],"exports":["gen.generator"]}}"#
);

/// Runs a generator whose define `main` is `main`. Returns the path of the code, the path of the
/// `.laze` file and the code.
fn generate(main: &str, params: &[(&str, &str)]) -> Result<(String, Option<String>, String), String> {
    let case = br#"{"$schema":"laze:schema","$package":"example:case","a":"u8"}"#;
    let out = build(&[case, GENERATOR.as_bytes()], &[&read_file("crates/laze-cli/src/generator.json")]);
    let list = built(&out).unwrap();
    let set = [("main.tmpl", format!("{{% define main %}}{main}{{% end %}}{{% define path %}}out.txt{{% end %}}"))];
    let set: Vec<(&str, &str)> = set.iter().map(|(l, t)| (*l, t.as_str())).collect();
    let file = compile(&out, place(list, "example:generator"), &set, false)?;
    let program = laze::formats::program::Program::open(&file, &mut Arena::new()).unwrap();
    let ps = pairs::<Param>(params, |mut p, name, value| {
        p.set_name(name);
        p.set_value(value);
    });
    let links = pairs::<Link>(&[], |_, _, _| {});
    let x = implement_templates(&Lib);
    let mut code = Vec::new();
    let target = place(list, "example:case");
    let res = called(|c| TemplatesClient::new(&x).unwrap().generate(program, list, target, root(&links), root(&ps), &mut code, c).map(drop));
    let res = res.unwrap();
    let g = result::<TemplatesGenerateResult>(&res).get().map_err(template_error)?;
    Ok((g.path().to_string(), g.embed().get().map(|e| e.to_string()), String::from_utf8(code).unwrap()))
}

#[test]
fn generate_and_errors() {
    let main = "{{ params.pkg }} {{ gen.input.layout.types.size() }} {{ gen.input.nodes[0].path }}";
    assert_eq!(generate(main, &[("pkg", "p")]).unwrap(), ("out.txt".into(), None, "p 1 a".into()));
    let embed = generate("{{ gen.input.embed.hash.size() }}", &[]).unwrap();
    assert_eq!(embed, ("out.txt".into(), Some("out.laze".into()), "71".into()));
    assert!(generate("{{ params.pkg }}", &[]).unwrap_err().ends_with("no -D pkg"));
}

#[test]
fn built_in_hashes() {
    let doc = String::from_utf8(read_file("spec/bundle.md")).unwrap();
    let section = doc.split("## Built-in packages\n").nth(1).unwrap();
    let cell = |key: &str| {
        let row = section.lines().find(|l| l.starts_with(&format!("| {key} |"))).unwrap_or_else(|| panic!("no row {key}"));
        row.rsplit('|').nth(1).unwrap().trim().trim_matches('`').to_string()
    };
    let held = [
        ("`laze:schema`", meta::SCHEMA_HASH),
        ("`laze:layout`", laze::formats::layout::SCHEMA_HASH),
        ("`laze:program`", laze::formats::program::SCHEMA_HASH),
        ("`laze:bundle`", laze::formats::bundle::SCHEMA_HASH),
        ("`laze:html`", laze::html::SCHEMA_HASH),
        ("`laze:guest`", laze::wasm::info::SCHEMA_HASH),
        ("`laze:generator`", laze_cli::generator::SCHEMA_HASH),
        ("`laze:lib`", laze_lib::api::SCHEMA_HASH),
    ];
    for (package, hash) in held {
        assert_eq!(cell(package), hash, "{package}");
    }
    let file = u16::from_le_bytes([laze::COMPILED_HEADER[4], laze::COMPILED_HEADER[5]]);
    assert_eq!(cell("File format (File)"), file.to_string());
    assert_eq!(cell("Program (`program.md`)"), meta::PACKAGE.linked().program.version().to_string());
}
