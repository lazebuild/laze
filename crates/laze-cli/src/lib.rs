//! The commands of the `laze` tool, without its argument parsing. Only [`TemplateSet::read`] reads
//! files, and nothing here writes them. README.md describes the commands.
//!
//! A generator is a template set whose world imports the interface `input` and exports `generator`,
//! both of the package `laze:generator` ([`generator`]). [`TemplateSet::generate`] runs a generator
//! for each package of a build, and [`Generator::run`] for one package.
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

use alloc::{format, string::String, string::ToString, vec, vec::Vec};
use laze::link::{Arg, Call, CallError, Implementation, Refused, Sink};
use laze::schemas::{Built, Code};
use laze::templates::{At, CompileError, Diagnostic, Error, Export, Instance, Mode, RenderError, Set, Severity};
use laze::view::{self, Arena, Str};
use laze::formats::{bundle, layout, meta, program};
use laze::{Budget, Interface, Limits, Linked, Package, Schemas, Text, html};
use core::sync::atomic::{AtomicBool, Ordering};
#[cfg(feature = "std")]
use std::path::Path;
#[cfg(feature = "std")]
use std::{fs, io};

/// Views of `generator.json`, the package `laze:generator`: what a generator reads and writes. The
/// repository's CONTRIBUTING.md says how to regenerate them.
pub mod generator;
mod nodes;
mod worlds;

/// The packages that a run writes no code for, unless one is its input.
pub static BUILT_IN: [Package<'static>; 6] =
    [meta::PACKAGE, layout::PACKAGE, program::PACKAGE, bundle::PACKAGE, html::PACKAGE, generator::PACKAGE];

/// Builds `root` with the documents `uses` and that of `laze:generator`. The list of schemas ends
/// with `root`.
fn build_with(root: meta::Schema<'_>, uses: &[meta::Schema<'_>]) -> Result<Built, laze::schemas::Error> {
    let mut all = uses.to_vec();
    all.push(generator::PACKAGE.linked().schema);
    let mut error = None;
    let built = laze::schemas::build(&[root], &all, &mut |e| {
        error = Some(e.clone());
        Ok(())
    });
    built.map_err(|_| {
        let mut e = error.expect("a build error");
        if e.code == Code::Load {
            e.message = format!("no document of {}", e.message);
        }
        e
    })
}

/// The root of a build, which is last in its list.
fn last<'a>(schemas: &'a Schemas<'a>) -> Package<'a> {
    schemas.at(schemas.list().len() as u32 - 1).expect("a build has its root")
}

fn decoded<'a>(label: &str, text: &[u8], arena: &'a mut Arena) -> Result<meta::Schema<'a>, Error> {
    let off = laze::json::decode(meta::TYPE_SCHEMA, text, arena).map_err(|e| {
        let message = Text::new(format_args!("{} at \"#{}\"", e.code.name(), laze::json::decode_pointer(text, e)));
        Error { at: At::Source(Text::new(label)), message }
    })?;
    let arena: &'a Arena = arena;
    let doc: meta::SchemaRef = arena.ref_at(off);
    Ok(arena.get(doc))
}

/// The limits of a generator's render. README.md says how large an output they allow.
pub const LIMITS: Limits = Limits { steps: 1 << 30, bytes: 1 << 28, output: 1 << 28, depth: 64 };

/// The texts of a template set (`spec/template.md` Sets), each with the label that errors name.
#[derive(Clone)]
pub struct TemplateSet {
    /// The label and the JSON document of the set's package.
    pub package: (String, Vec<u8>),
    /// The label and the text of each source.
    pub sources: Vec<(String, String)>,
}

impl TemplateSet {
    /// Reads `package.json` and each `*.tmpl` file of the directory `dir`. The label of a source is
    /// its file name.
    #[cfg(feature = "std")]
    pub fn read(dir: &Path) -> io::Result<TemplateSet> {
        let failed = |path: &Path, e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", path.display()));
        let mut sources = Vec::new();
        for e in fs::read_dir(dir).map_err(|e| failed(dir, e))? {
            let path = e?.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if name.ends_with(".tmpl") {
                sources.push((name, fs::read_to_string(&path).map_err(|e| failed(&path, e))?));
            }
        }
        sources.sort();
        let package = dir.join("package.json");
        let text = fs::read(&package).map_err(|e| failed(&package, e))?;
        Ok(TemplateSet { package: ("package.json".into(), text), sources })
    }

    fn sources(&self) -> Vec<(&str, &str)> {
        self.sources.iter().map(|(label, text)| (label.as_str(), text.as_str())).collect()
    }

    fn build(&self, uses: &[meta::Schema<'_>], input: Option<meta::Schema<'_>>) -> Result<Built, Error> {
        let mut uses = uses.to_vec();
        uses.extend(input);
        let label = &self.package.0;
        let mut a = Arena::new();
        let doc = decoded(label, &self.package.1, &mut a)?;
        build_with(doc, &uses).map_err(|e| Error { at: At::Source(Text::new(label)), message: e.to_string().into() })
    }

    /// Builds the set's package with the documents `uses`, then compiles the set to a `.laze` file
    /// as [`laze::templates::compile`] does. Writes each error and warning to `diagnostics`. If the
    /// package does not build, the error is at the package's label.
    pub fn compile(
        &self,
        mode: Mode,
        uses: &[meta::Schema<'_>],
        diagnostics: &mut dyn FnMut(&Diagnostic) -> Result<(), Refused>,
    ) -> Result<Vec<u8>, CompileError> {
        let built = match self.build(uses, None) {
            Ok(built) => built,
            Err(Error { at, message }) => {
                diagnostics(&Diagnostic { severity: Severity::Error, at, message }).map_err(|Refused| CompileError::Refused)?;
                return Err(CompileError::Invalid);
            }
        };
        let schemas = built.schemas();
        laze::templates::compile(mode, last(&schemas), &self.sources(), diagnostics)
    }

    /// Runs the set as a generator, once for each package in the build of the JSON document `root`,
    /// and returns the files it wrote, those of `root` first.
    ///
    /// `uses` holds the documents that the set's package and `root` may use.
    ///
    /// `links` holds pairs of a package name and the place of that package's generated code, such
    /// as a Rust path. A name without a version applies to each version that has no link of its
    /// own. No code is written for a package that has a link, nor for a built-in package, unless it
    /// is `root`.
    ///
    /// `params` holds the names and values of the set's interface `params`.
    ///
    /// Fails if two packages have the same path.
    pub fn generate(
        &self,
        (label, root): (&str, &[u8]),
        uses: &[meta::Schema<'_>],
        links: &[(String, String)],
        params: &[(String, String)],
    ) -> Result<Vec<File>, Error> {
        let fail = |message: String| Error { at: At::Source(Text::new(label)), message: message.into() };
        let mut a = Arena::new();
        let doc = decoded(label, root, &mut a)?;
        let built_in = BUILT_IN.iter().find(|b| b.linked().package() == doc.package().as_str());
        let set = self.build(uses, built_in.is_none().then_some(doc))?;
        let set = set.schemas();
        let (compiled, built, list);
        let root = match built_in {
            Some(b) => {
                let imports = b.linked().imports;
                let mut error = None;
                let one = laze::schemas::compile(doc, b.schemas(), imports, &mut |e| {
                    error = Some(e.to_string());
                    Ok(())
                });
                compiled = one.map_err(|_| fail(error.expect("a compile error")))?;
                let mut l = b.schemas().to_vec();
                l[b.place() as usize] = Linked::embed(&compiled.file, &compiled.hash, imports);
                list = Schemas::new(&l);
                list.at(b.place()).expect("a built-in package's place")
            }
            None => {
                built = build_with(doc, uses).map_err(|e| fail(e.to_string()))?;
                list = built.schemas();
                last(&list)
            }
        };
        let mut first = None;
        let program = laze::templates::compile(Mode::Text, last(&set), &self.sources(), &mut |d| {
            if d.severity == Severity::Error && first.is_none() {
                first = Some(Error { at: d.at.clone(), message: d.message.clone() });
            }
            Ok(())
        });
        let program = program.map_err(|_| first.expect("a compile error"))?;
        let generator = Generator::new(&program, &[last(&set)])?;
        let mut files: Vec<File> = Vec::new();
        let all = closure(root);
        for (k, &l) in all.iter().rev().enumerate() {
            if k > 0 && (BUILT_IN.iter().any(|b| b.linked().hash == l.linked().hash) || linked_by(links, l).is_some()) {
                continue;
            }
            let mut code = Vec::new();
            let g = generator.run(l, links, params, &mut code)?;
            let embed = g.embed.map(|path| File { path, bytes: l.linked().schema.0.mem.to_vec() });
            for f in embed.into_iter().chain([File { path: g.path, bytes: code }]) {
                if files.iter().any(|g| g.path == f.path) {
                    return Err(Error::plain(format!("two packages have the file {}", f.path)));
                }
                files.push(f);
            }
        }
        Ok(files)
    }
}

fn linked_by<'a>(links: &'a [(String, String)], package: Package<'_>) -> Option<&'a str> {
    let full = package.linked().package();
    let of = |name: &str| links.iter().find(|(n, _)| n == name).map(|(_, link)| link.as_str());
    of(full).or_else(|| of(full.split('@').next()?))
}

/// The package `p` and all that it imports, each after those it imports. Generated code embeds
/// `SCHEMAS` in this order.
fn closure(p: Package<'_>) -> Vec<Package<'_>> {
    let mut out: Vec<Package<'_>> = Vec::new();
    let mut work = vec![(p, 0)];
    while let Some((q, next)) = work.pop() {
        if out.iter().any(|o| o.linked().hash == q.linked().hash) {
            continue;
        }
        if next < q.linked().imports.len() as u32 {
            work.push((q, next + 1));
            work.push((q.import(next), 0));
            continue;
        }
        out.push(q);
    }
    out
}

/// A file that a generator wrote.
pub struct File {
    /// The path in the output directory. It never leads out of the directory.
    pub path: String,
    pub bytes: Vec<u8>,
}

/// A loaded generator.
pub struct Generator<'s> {
    set: Set<'s>,
}

/// The paths of what [`Generator::run`] wrote, in the output directory. Neither leads out of the
/// directory.
pub struct Generated {
    /// The path of the package's code.
    pub path: String,
    /// The path for the package's `.laze` file, which is beside the code, or `None` if the code
    /// does not read it.
    pub embed: Option<String>,
}

impl<'s> Generator<'s> {
    /// Loads the generator of the `.laze` file `file` as [`Set::load`] does.
    pub fn new(file: &'s [u8], packages: &[Package<'s>]) -> Result<Generator<'s>, Error> {
        let set = Set::load(file, packages).map_err(|e| Error::plain(e.0))?;
        Ok(Generator { set })
    }

    /// Runs the generator for `package` within [`LIMITS`], writes the code to `code`, and returns
    /// its paths. `links` and `params` are those of [`TemplateSet::generate`]. Every built-in
    /// package that `package` uses must have a link.
    pub fn run(&self, package: Package<'_>, links: &[(String, String)], params: &[(String, String)], code: &mut dyn Sink) -> Result<Generated, Error> {
        let all = closure(package);
        let imported = &all[..all.len() - 1];
        let place = |q: Package<'_>| imported.iter().position(|o| o.linked().hash == q.linked().hash).expect("an import") as u32;
        let froms: Vec<Vec<Package<'_>>> = (0..package.linked().imports.len() as u32).map(|k| closure(package.import(k))).collect();
        let schemas = imported
            .iter()
            .map(|&q| {
                let mut from = froms.iter().zip(0..).filter_map(|(c, link)| Some((link, c.iter().position(|o| o.linked().hash == q.linked().hash)? as u32)));
                let (link, at) = from.next().expect("a schema that a used package imports");
                (link, at, (0..q.linked().imports.len() as u32).map(|i| place(q.import(i))).collect())
            })
            .collect();
        let mut uses = Vec::new();
        let entries = package.linked().schema.uses().get().into_iter().flatten();
        for (e, k) in entries.zip(0..) {
            let l = package.import(k);
            let (hash, name) = (l.linked().hash, l.linked().package());
            let link = match linked_by(links, l) {
                Some(link) => link,
                None if BUILT_IN.iter().any(|b| b.linked().hash == hash) => {
                    return Err(Error::plain(format!("no -L for {name} (package {})", e.key().as_str())));
                }
                None => "",
            };
            uses.push((e.key().as_str(), name, hash, link, place(l)));
        }
        let location = linked_by(links, package).unwrap_or_default();
        let input = Input { package, location, uses, schemas, embedded: AtomicBool::new(false) };
        let mut implementations: Vec<&dyn Implementation> = Vec::new();
        let params = Params { interface: None, params };
        let mut found = None;
        for i in self.set.imports() {
            match i.name() {
                "input" if i.linked().hash == generator::SCHEMA_HASH => implementations.push(&input),
                "params" => found = Some(i),
                name => return Err(Error::plain(format!("the generator imports {name}, which laze gen does not implement"))),
            }
        }
        let params = Params { interface: found, ..params };
        if found.is_some() {
            implementations.insert(self.set.imports().position(|i| i.name() == "params").expect("params"), &params);
        }
        let instance = Instance::new(&self.set, &implementations).map_err(|e| Error::plain(e.to_string()))?;
        let export = instance.export("generator").ok_or_else(|| Error::plain("the set does not export generator"))?;
        let mut path = Vec::new();
        render(&export, "path", &mut path)?;
        let path = String::from_utf8(path).map_err(|e| Error::plain(e.to_string()))?;
        if path.split('/').any(|name| matches!(name, "" | "." | "..") || name.contains(['\\', ':'])) {
            return Err(Error::plain(format!("generator.path gives {path:?}, not names separated by \"/\"")));
        }
        render(&export, "main", code)?;
        if !input.embedded.load(Ordering::Relaxed) {
            return Ok(Generated { path, embed: None });
        }
        let (dir, name) = path.rsplit_once('/').map_or(("", path.as_str()), |(d, n)| (d, n));
        let stem = name.split('.').next().unwrap_or(name);
        let embed = if dir.is_empty() { format!("{stem}.laze") } else { format!("{dir}/{stem}.laze") };
        if embed == path {
            return Err(Error::plain(format!("the file {embed} has the name of the package's .laze file")));
        }
        Ok(Generated { path, embed: Some(embed) })
    }
}

fn render(export: &Export<'_>, func: &str, out: &mut dyn Sink) -> Result<(), Error> {
    let f = export.func(func).ok_or_else(|| Error::plain(format!("generator has no func {func}")))?;
    f.render(&mut Arena::new(), &mut [Arg::Sink(out)], Budget::Fixed(LIMITS)).map_err(|e| match e {
        RenderError::Limit { limit, at, .. } => Error { at, message: limit.name().into() },
        RenderError::Failed { error, .. } => error,
        RenderError::Arena | RenderError::Refused => Error::plain(e.to_string()),
    })?;
    Ok(())
}

struct Input<'p> {
    package: Package<'p>,
    location: &'p str,
    uses: Vec<(&'p str, &'p str, &'p str, &'p str, u32)>,
    schemas: Vec<(u32, u32, Vec<u32>)>,
    embedded: AtomicBool,
}

impl Implementation for Input<'_> {
    fn interface(&self) -> Interface<'_> {
        generator::INTERFACE_INPUT
    }

    fn call(&self, member: u32, _: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
        let (p, out) = (self.package, &mut *call.out);
        let l = p.linked();
        let result = match generator::INTERFACE_INPUT.members().get(member).name().as_str() {
            "schema" => meta::TYPE_SCHEMA.copy(l.schema.0, out),
            "layout" => layout::TYPE_LAYOUT.copy(l.layout.0, out),
            "location" => {
                let r = out.alloc::<Str>()?;
                let s = out.alloc_str(self.location)?;
                out.at(r).set(s);
                Ok(r.off())
            }
            "nodes" => {
                let r = out.alloc::<generator::Nodes>()?;
                let l = nodes::write(p, out)?;
                out.at(r).set(l);
                Ok(r.off())
            }
            "links" => {
                let r = out.alloc::<generator::Links>()?;
                let to = out.alloc_list::<generator::Link>(self.uses.len() as u32)?;
                for (i, &(alias, package, hash, link, at)) in (0..).zip(&self.uses) {
                    let (alias, package) = (out.alloc_str(alias)?, out.alloc_str(package)?);
                    let (hash, link) = (out.alloc_str(hash)?, out.alloc_str(link)?);
                    let mut m = out.at(to.at(i));
                    m.set_alias(alias);
                    m.set_package(package);
                    m.set_hash(hash);
                    m.set_link(link);
                    m.set_at(at);
                }
                out.at(r).set(to);
                Ok(r.off())
            }
            "schemas" => {
                let r = out.alloc::<generator::Schemas>()?;
                let to = out.alloc_list::<generator::Imported>(self.schemas.len() as u32)?;
                for (i, (link, at, imports)) in (0..).zip(&self.schemas) {
                    let imports = out.alloc_slice(imports)?;
                    let mut m = out.at(to.at(i));
                    m.set_link(*link);
                    m.set_at(*at);
                    m.set_imports(imports);
                }
                out.at(r).set(to);
                Ok(r.off())
            }
            "embed" => {
                let r = out.alloc::<generator::Embed>()?;
                let hash = out.alloc_str(l.hash)?;
                out.at(r).set_hash(hash);
                self.embedded.store(true, Ordering::Relaxed);
                Ok(r.off())
            }
            "inline" => {
                let r = out.alloc::<generator::Inline>()?;
                let (hash, text) = (out.alloc_str(l.hash)?, out.alloc_str(&base64(l.schema.0.mem))?);
                let mut m = out.at(r);
                m.set_hash(hash);
                m.set_base64(text);
                Ok(r.off())
            }
            _ => {
                let r = out.alloc::<generator::Worlds>()?;
                let l = worlds::write(p, out)?;
                out.at(r).set(l);
                Ok(r.off())
            }
        };
        result.map(u64::from).map_err(|e: view::Error| CallError::Failed(e.to_string().into()))
    }
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let bits = (0..3).fold(0u32, |n, i| n << 8 | u32::from(group.get(i).copied().unwrap_or(0)));
        for i in 0..4 {
            text.push(if i <= group.len() { ALPHABET[(bits >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    text
}

struct Params<'a> {
    interface: Option<Interface<'a>>,
    params: &'a [(String, String)],
}

impl Implementation for Params<'_> {
    fn interface(&self) -> Interface<'_> {
        self.interface.expect("an interface params")
    }

    fn call(&self, member: u32, _: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
        let name = self.interface().members().get(member).name().as_str();
        let (_, value) = self.params.iter().find(|(n, _)| n == name).ok_or_else(|| CallError::Failed(format!("no -D {name}").into()))?;
        let r = call.out.alloc::<Str>()?;
        let s = call.out.alloc_str(value)?;
        call.out.at(r).set(s);
        Ok(r.off().into())
    }
}
