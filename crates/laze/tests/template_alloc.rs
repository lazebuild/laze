#[allow(dead_code)]
#[path = "../benches/template.rs"]
mod template;

use laze::Budget;
use laze::view::Arena;
use laze::Spent;
use laze::link::{Arg, Implementation};
use laze::templates::RenderError;

#[test]
fn warm_render_allocates_nothing() {
    for w in template::workloads() {
        let mut work = Arena::new();
        let mut out = Vec::new();
        w.render(&mut work, &mut out);
        assert!(out.len() > 1000, "{}: {} bytes", w.name, out.len());
        let (allocs, _) = template::allocs(|| w.render(&mut work, &mut std::io::sink()));
        assert_eq!(allocs, 0.0, "{}", w.name);
    }
}

#[test]
fn sized_work_arena_allocates_nothing() {
    for w in template::workloads().into_iter().filter(|w| !w.name.starts_with("host")) {
        let mut work = Arena::from_vec(vec![0; 1 << 20]);
        work.truncate(laze::RESERVED);
        let before = template::ALLOCS.get();
        w.render(&mut work, &mut std::io::sink());
        assert_eq!(template::ALLOCS.get(), before, "{}", w.name);
    }
}

#[test]
fn renders_grow_to_max() {
    for w in template::workloads() {
        let render = |work: &mut Arena| -> (Vec<u8>, Result<Spent, RenderError>) {
            let mut out = Vec::new();
            let arg = Arg::Value(laze::view::View { mem: &w.mem, off: w.arg });
            let r = template::sets::render_to(&w.export, 0, &[arg], Budget::Untrusted, work, &mut out, &mut Vec::new());
            (out, r)
        };
        let mut sized = Arena::from_vec(vec![0; 1 << 20]);
        sized.truncate(laze::RESERVED);
        let want = render(&mut sized);
        assert!(want.1.is_ok(), "{}: {want:?}", w.name);
        let mut work = Arena::with_max(1 << 20);
        let value = work.push_raw(b"a value", 1).unwrap();
        assert_eq!(render(&mut work), want, "{}", w.name);
        assert_eq!((work.len(), &work.as_bytes()[value as usize..]), (value + 7, &b"a value"[..]), "{}", w.name);
        let (_, short) = render(&mut Arena::with_max(1 << 10));
        assert!(matches!(short, Err(RenderError::Arena)), "{}: {short:?}", w.name);
    }
}

#[test]
fn nested_sets_share_one_max() {
    const SETS: usize = 16;
    const MAX: u32 = 1 << 20;
    let docs: Vec<String> = (0..SETS)
        .map(|i| {
            let (uses, imports) = if i + 1 < SETS { (format!(r#""$use":{{"n":"example:p{}"}},"#, i + 1), r#""imports":["n.i"],"#) } else { Default::default() };
            format!(r#"{{"$schema":"laze:schema","$package":"example:p{i}",{uses}"i":{{"$type":"interface","f":{{"$type":"func","params":{{"x":{{"$type":"list","of":"string"}},"out":{{"$type":"sink","of":"u8"}}}}}}}},"w":{{"$type":"world",{imports}"exports":["i"]}}}}"#)
        })
        .collect();
    let ls = template::sets::packages(&docs.iter().map(String::as_str).collect::<Vec<_>>());
    let mut next: Option<&'static laze::templates::Export<'static>> = None;
    for l in ls.iter().rev() {
        let src = if next.is_some() { "{% define f %}{{ n.i.f([x[0] + 'y']) }}{% end %}" } else { "{% define f %}{{ size(x[0]) }}{% end %}" };
        let hosts: Vec<&'static dyn Implementation> = next.iter().map(|e| *e as _).collect();
        let set = template::sets::set(*l, &[("f.tmpl", src)]).unwrap();
        next = Some(Box::leak(Box::new(template::sets::instance(set, &hosts).export("i").unwrap())));
    }
    let export = next.unwrap();
    let i = export.interface();
    let list = i.at(i.members().get(0).params().get(0).type_());
    let fits = |work: &mut Arena, n: usize| {
        let mut x = Arena::new();
        let off = laze::json::decode(list, format!("[{:?}]", "x".repeat(n)).as_bytes(), &mut x).unwrap();
        let args = [Arg::Value(laze::view::View { mem: x.as_bytes(), off })];
        let mut out = Vec::new();
        let r = template::sets::render_to(export, 0, &args, Budget::Untrusted, work, &mut out, &mut Vec::new());
        match r {
            Ok(_) => out == (n + SETS - 1).to_string().as_bytes() || panic!("{n}: {:?}", String::from_utf8_lossy(&out)),
            Err(RenderError::Arena) => false,
            Err(e) => panic!("{n}: {e}"),
        }
    };
    let mut warm = Arena::with_max(MAX);
    let sizes = || (1..60).map(|k| k * 1_000);
    let mut fit = Vec::new();
    for n in sizes().chain(sizes().rev()) {
        let before = template::BYTES.get();
        let new = fits(&mut Arena::with_max(MAX), n);
        let took = template::BYTES.get() - before;
        assert!(took < 6 * MAX as u64, "{n} bytes take {took}");
        assert_eq!(fits(&mut warm, n), new, "{n} bytes in an arena that rendered before");
        fit.push((n, new));
    }
    let share = MAX as usize / (2 * (SETS - 1));
    assert!(fit.iter().all(|&(n, f)| f == (n < share)), "{share}: {fit:?}");
}

#[test]
fn labels_are_not_copied() {
    let l = template::sets::package(r#"{"$schema":"laze:schema","$package":"example:case"}"#, "", &[], &template::sets::main_of("string"));
    let text = format!("{{% define main %}}{}{{% end %}}", "{% let v = 1 %}".repeat(1000));
    let bytes = |label: &str| {
        let before = template::BYTES.get();
        let mut warnings = 0;
        laze::templates::compile(laze::templates::Mode::Text, l, &[(label, &text)], &mut |_| {
            warnings += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(warnings, 1000);
        template::BYTES.get() - before
    };
    let long = "x".repeat(1 << 16);
    let (short, long) = (bytes("x"), bytes(&long));
    assert!(long - short < 8 << 16, "{short} bytes, then {long} with a label 2^16 bytes longer");
}
