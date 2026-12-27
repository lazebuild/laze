use laze::link::{Arg, ArgKind, CallError, Implementation, Refused, Sink};
use laze::templates::{Error, Export, Instance, Mode, RenderError, Set, Severity};
use laze::view::{Arena, View};
use laze::Spent;
use laze::{Budget, Interface, Package};

use super::given::{give, Host};
use super::loader::leak;

/// Calls [`laze::templates::compile`], and returns the first error that it writes.
pub fn compile(mode: Mode, package: Package<'_>, sources: &[(&str, &str)]) -> Result<Vec<u8>, Error> {
    let mut first = None;
    let compiled = laze::templates::compile(mode, package, sources, &mut |d| {
        if d.severity == Severity::Error && first.is_none() {
            first = Some(Error { at: d.at.clone(), message: d.message.clone() });
        }
        Ok(())
    });
    compiled.map_err(|_| first.expect("an error"))
}

pub fn packages(docs: &[&str]) -> Vec<Package<'static>> {
    thread_local! {
        static LINKED: std::cell::RefCell<std::collections::HashMap<Vec<String>, Vec<Package<'static>>>> = Default::default();
    }
    let key: Vec<String> = docs.iter().map(|d| d.to_string()).collect();
    if let Some(ls) = LINKED.with(|m| m.borrow().get(&key).cloned()) {
        return ls;
    }
    let texts: Vec<(String, Vec<u8>)> = docs.iter().map(|d| (super::loader::package_of(d.as_bytes()), d.as_bytes().to_vec())).collect();
    let texts: &'static [(String, Vec<u8>)] = Box::leak(texts.into_boxed_slice());
    let ls: Vec<_> = texts.iter().map(|(name, text)| leak(text, texts).unwrap_or_else(|e| panic!("{name}: {e}"))).collect();
    LINKED.with(|m| m.borrow_mut().insert(key, ls.clone()));
    ls
}

/// HTML mode if an exported func takes a sink of reports, or else text mode.
pub fn mode_of(package: Package<'_>) -> Mode {
    let world = package.linked().layout.worlds().get(0);
    let html = world.exports().iter().any(|e| {
        let of = if e.package() == 0 { package } else { package.import(e.package() - 1) };
        let i = of.interface_at(e.interface());
        i.members().iter().any(|m| m.params().iter().any(|p| i.at(p.type_()).arg_kind() == ArgKind::Values))
    });
    if html { Mode::Html } else { Mode::Text }
}

pub fn set(package: Package<'static>, sources: &[(&str, &str)]) -> Result<&'static Set<'static>, Error> {
    set_in(mode_of(package), package, sources)
}

pub fn set_in(mode: Mode, package: Package<'static>, sources: &[(&str, &str)]) -> Result<&'static Set<'static>, Error> {
    let program: &'static [u8] = Box::leak(compile(mode, package, sources)?.into_boxed_slice());
    let mut all = Vec::new();
    super::schemas::add(package, &mut all);
    Ok(Box::leak(Box::new(Set::load(program, &all).unwrap_or_else(|e| panic!("{e}")))))
}

pub fn answers(interface: Interface<'static>, json: &[(&str, &str)]) -> Host<'static> {
    let json: Vec<(String, String)> = json.iter().map(|(m, v)| (m.to_string(), v.to_string())).collect();
    Host {
        interface,
        answer: Box::new(move |name, _, call| {
            let (_, v) = json.iter().find(|(m, _)| m == name).ok_or_else(|| CallError::Failed(format!("no answer for {name}").into()))?;
            let i = interface.members().get(interface.member(name).unwrap());
            give(interface.at(i.type_().get().unwrap()), v, call)
        }),
    }
}

pub fn instance(set: &'static Set<'static>, implementations: &[&'static dyn Implementation]) -> &'static Instance<'static> {
    Box::leak(Box::new(Instance::new(set, implementations).unwrap_or_else(|e| panic!("{e}"))))
}

pub fn render(export: &Export<'_>, func: &str, args: &[Arg<'_>], budget: Budget) -> Result<(String, Vec<String>), RenderError> {
    let (mut out, mut reports) = (Vec::new(), Vec::new());
    render_to(export, export_member(export, func), args, budget, &mut Arena::new(), &mut out, &mut reports)?;
    Ok((String::from_utf8(out).expect("rendered text is UTF-8"), reports))
}

/// Renders `member` with `args`, then `out`, then `reports` if the set writes HTML.
pub fn render_to(export: &Export<'_>, member: u32, args: &[Arg<'_>], budget: Budget, work: &mut Arena, out: &mut dyn Sink, reports: &mut Vec<String>) -> Result<Spent, RenderError> {
    let mut put = |v: View<'_>| -> Result<(), Refused> {
        reports.push(laze::html::Report(v).to_string());
        Ok(())
    };
    let i = export.interface();
    if member == u32::MAX {
        let error = Error::plain(format!("{} has no func", i.name()));
        return Err(RenderError::Failed { error, spent: Spent::default() });
    }
    let name = i.members().get(member).name();
    let func = export.func(name.as_str()).expect("an exported func");
    let kinds: Vec<ArgKind> = i.members().get(member).params().iter().map(|p| i.at(p.type_()).arg_kind()).collect();
    let mut all: Vec<Arg<'_>> = args.iter().map(copy).collect();
    if kinds.contains(&ArgKind::Sink) {
        all.push(Arg::Sink(out));
    }
    if kinds.contains(&ArgKind::Values) {
        all.push(Arg::Values(&mut put));
    }
    func.render(work, &mut all, budget)
}

/// Copies an argument that is not a sink or a source.
pub fn copy<'a: 'b, 'b>(a: &Arg<'a>) -> Arg<'b> {
    match *a {
        Arg::Scalar(bits) => Arg::Scalar(bits),
        Arg::Text(s) => Arg::Text(s),
        Arg::Bytes(b) => Arg::Bytes(b),
        Arg::Value(v) => Arg::Value(v),
        Arg::Sink(_) | Arg::Values(_) | Arg::Source(_) => panic!("an argument to copy holds no sink or source"),
    }
}

pub fn export_member(export: &Export<'_>, func: &str) -> u32 {
    export.interface().member(func).unwrap_or(u32::MAX)
}

pub fn doc(decls: &str, imports: &[&str], page: &str) -> String {
    let imports = match imports {
        [] => String::new(),
        is => format!(r#""imports":[{}],"#, is.iter().map(|i| format!("{i:?}")).collect::<Vec<_>>().join(",")),
    };
    let sep = if decls.is_empty() { "" } else { "," };
    format!(
        r#"{{"$schema":"laze:schema","$package":"example:set","$use":{{"c":"example:case","html":"laze:html"}}{sep}{decls},"page":{{"$type":"interface",{page}}},"web":{{"$type":"world",{imports}"exports":["page"]}}}}"#
    )
}

/// The declaration of a func `main` whose output is `result`, `html.html` or `string`.
pub fn main_of(result: &str) -> String {
    main_with(&[], result)
}

fn sinks(result: &str) -> &'static str {
    match result {
        "html.html" => r#""out":{"$type":"sink","of":"html.html"},"reports":{"$type":"sink","of":"html.report"}"#,
        "string" => r#""out":{"$type":"sink","of":"u8"}"#,
        _ => panic!("a result of html.html or string, not {result}"),
    }
}

pub fn package(case: &str, decls: &str, imports: &[&str], page: &str) -> Package<'static> {
    packages(&[&doc(decls, imports, page), case])[0]
}

pub fn main_with(params: &[(&str, &str)], result: &str) -> String {
    let mut ps: Vec<String> = params.iter().map(|(n, t)| format!("{n:?}:{}", if t.starts_with('{') { t.to_string() } else { format!("{t:?}") })).collect();
    ps.push(sinks(result).to_string());
    format!(r#""main":{{"$type":"func","params":{{{}}}}}"#, ps.join(","))
}

pub fn run(l: Package<'static>, sources: &[(&str, &str)], hosts: &[&dyn Implementation], args: &[Arg<'_>], budget: Budget) -> Result<(String, Vec<String>), String> {
    let program = compile(mode_of(l), l, sources).map_err(|e| e.to_string())?;
    let mut all = Vec::new();
    super::schemas::add(l, &mut all);
    let set = Set::load(&program, &all).unwrap_or_else(|e| panic!("{e}"));
    let used: Vec<&dyn Implementation> = hosts.iter().copied().filter(|h| set.imports().any(|i| i.name() == h.interface().name())).collect();
    let instance = Instance::new(&set, &used).map_err(|e| e.to_string())?;
    let export = instance.export("page").expect("an export page");
    render(&export, "main", args, budget).map_err(|e| e.to_string())
}
