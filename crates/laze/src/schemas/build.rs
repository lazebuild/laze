use alloc::borrow::Cow;
use alloc::collections::BTreeMap;
use alloc::{format, string::String, string::ToString, vec, vec::Vec};
use core::cell::OnceCell;
use core::fmt;
use core::ops::Bound;
use std::sync::OnceLock;

use super::check_json::check_json;
use super::fault::{key_path, Fault};
use super::hash::{document_hash, document_sha};
use super::interfaces::{check_params, func_hashes, worlds};
use super::layout_hash::{decl_hashes, layout_hashes};
use super::make_json::json_entries;
use super::make_layout::{make_layout, Parts};
use super::nodes::{number, Numbered, NONE};
use super::rules::{check_declarations, check_rules};
use super::sizes::{check_inhabited, lay_out};
use super::SCHEMA_PACKAGE;
use crate::formats::bundle::Compiled as CompiledFile;
use crate::cel;
use crate::linked::{line, line_of, split, MAX_PATH};
use crate::node::nodes;
use crate::machine::check::{CheckError, Rules};
use crate::formats::meta::{self, Schema};
use crate::formats::program::Program;
use crate::view::{self, Arena, Elem, ValidateError, Validator, View, MAX_DEPTH};
use crate::formats::layout::NodeKind;
use crate::formats::{bundle, layout, program};
use crate::link::Refused;
use crate::Budget;
use crate::{json, Linked, Package, Schemas, RESERVED};

/// Why a schema document is rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// The `$package` name of the document at fault.
    pub package: String,
    /// What is wrong.
    pub code: Code,
    /// The RFC 6901 pointer of the value at fault in the document.
    pub pointer: String,
    /// What the code leaves out, such as the message of the broken rule, why an expression does not
    /// compile, or the package that has no document. Empty if there is nothing to add.
    pub message: String,
}

impl Error {
    pub(super) fn new(package: &str, code: Code, pointer: String) -> Error {
        Error { package: package.into(), code, pointer, message: String::new() }
    }

    fn because(self, message: impl ToString) -> Error {
        Error { message: message.to_string(), ..self }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at \"{}#{}\"", self.code, self.package, self.pointer)?;
        match self.message.as_str() {
            "" => Ok(()),
            m => write!(f, ": {m}"),
        }
    }
}

impl core::error::Error for Error {}

/// What is wrong with a schema document (`spec/schema.md` Errors).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    /// The document does not decode as `schema.json#schema`.
    Json(json::Code),
    /// The document breaks the rule of `schema.json` with this id, such as `"pattern"`.
    Rule(&'static str),
    /// A `$rules` call gives another number of arguments than the rule takes.
    ArgCount,
    /// An argument of a `$rules` call is not a literal of its param's kind.
    BadArg,
    /// A `$rules` entry is not a call of the form `rule(args)`.
    BadCall,
    /// A rule's expression does not compile. The message says why.
    BadExpression,
    /// A list with the `$json` option `base64` is not a list of `u8`.
    Base64Type,
    /// A type holds itself inline.
    Cycle,
    /// Two fields or cases of a type have one JSON name.
    DuplicateJsonName,
    /// An enum's cases or a flags type's flags have a name twice.
    DuplicateName,
    /// A world names an interface twice on one side.
    DuplicateInterface,
    /// Two inline rules of one `$rules` have one id.
    DuplicateRuleId,
    /// A list with the `$json` option `entries` has elements that are not entries. An entry is a
    /// record of two fields whose JSON names are their names, and the first field is a string.
    EntriesType,
    /// A `$use` entry leads back to a package that uses it, through the packages that the build
    /// selects.
    ImportCycle,
    /// A path of imports passes through more than 65 schemas.
    ImportDepth,
    /// A `$json` option is on a type that does not take it.
    JsonPosition,
    /// A `$use` names a package that has no document. The message is the name, or the host's
    /// reason.
    Load,
    /// The key of a map is a float, or is not of a primitive kind.
    MapKey,
    /// A document other than the built-in `schema.json` has the package `laze:schema`.
    MetaPackage,
    /// No overload of a rule takes the kind of the type it is on.
    NoOverload,
    /// A reference names a rule, an interface or a world where a type must be.
    NotData,
    /// A world names something other than an interface.
    NotInterface,
    /// A `$rules` call names a declaration that is not a rule.
    NotRule,
    /// A chain of references runs into a loop.
    ReferenceLoop,
    /// A type is more than 64 refinements from its data type.
    RefinementDepth,
    /// Two documents of one package differ. A built-in package counts as a document.
    PackageChanged,
    /// A `...` field is not a map with string keys or a list of entries.
    RestType,
    /// Two roots are of the same package and compatibility line, or a `$use` names a higher version
    /// of a root's line than the root.
    RootLine,
    /// A source reads neither bytes nor a trusted type.
    SourceOf,
    /// The payload of a case does not suit the `$json` option `tag` of its variant.
    TagType,
    /// A document, a type or a program is larger than it may be.
    TooLarge,
    /// A build would reach more than 4096 packages, with the roots and the built-in packages.
    TooManySchemas,
    /// A func has more than 16 wasm params. A scalar, a sink or a source is 1, and any other param
    /// is 2.
    TooManyParams,
    /// A type has no value.
    Uninhabited,
    /// A reference names an alias that `$use` does not have.
    UnknownImport,
    /// A `$rules` call names a rule that is not declared.
    UnknownRule,
    /// A reference names a declaration that does not exist.
    UnknownType,
    /// A case of an untagged variant has no JSON class of its own.
    UntaggedType,
}

impl Code {
    /// The name of the code in the specification, such as `"bad_expression"`, or the id of the
    /// broken rule.
    pub fn name(self) -> &'static str {
        match self {
            Code::Json(c) => c.name(),
            Code::Rule(id) => id,
            Code::ArgCount => "arg_count",
            Code::BadArg => "bad_arg",
            Code::BadCall => "bad_call",
            Code::BadExpression => "bad_expression",
            Code::Base64Type => "base64_type",
            Code::Cycle => "cycle",
            Code::DuplicateJsonName => "duplicate_json_name",
            Code::DuplicateName => "duplicate_name",
            Code::DuplicateInterface => "duplicate_interface",
            Code::DuplicateRuleId => "duplicate_rule_id",
            Code::EntriesType => "entries_type",
            Code::ImportCycle => "import_cycle",
            Code::ImportDepth => "import_depth",
            Code::JsonPosition => "json_position",
            Code::Load => "load",
            Code::MapKey => "map_key",
            Code::MetaPackage => "meta_package",
            Code::NoOverload => "no_overload",
            Code::NotData => "not_data",
            Code::NotInterface => "not_interface",
            Code::NotRule => "not_rule",
            Code::ReferenceLoop => "reference_loop",
            Code::RefinementDepth => "refinement_depth",
            Code::PackageChanged => "package_changed",
            Code::RestType => "rest_type",
            Code::RootLine => "root_line",
            Code::SourceOf => "source_of",
            Code::TagType => "tag_type",
            Code::TooLarge => "too_large",
            Code::TooManySchemas => "too_many_schemas",
            Code::TooManyParams => "too_many_params",
            Code::Uninhabited => "uninhabited",
            Code::UnknownImport => "unknown_import",
            Code::UnknownRule => "unknown_rule",
            Code::UnknownType => "unknown_type",
            Code::UntaggedType => "untagged_type",
        }
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The schemas that a [`build`] compiled, each after the schemas it imports. It owns their `.laze`
/// files.
#[derive(Clone, Debug)]
pub struct Built {
    compiled: Vec<Compiled>,
}

impl Built {
    /// The compiled schemas, in order.
    pub fn compiled(&self) -> &[Compiled] {
        &self.compiled
    }

    /// The compiled schemas, in order.
    pub fn into_compiled(self) -> Vec<Compiled> {
        self.compiled
    }

    /// The schemas as a list to find packages and types in.
    pub fn schemas(&self) -> Schemas<'_> {
        Schemas::new(self.compiled.iter().map(Compiled::linked).collect())
    }
}

/// A compiled schema in a list.
#[derive(Clone, Debug)]
pub struct Compiled {
    /// Its `.laze` file, which holds its document, layout and program (`spec/bundle.md`). The file
    /// of a built-in package is borrowed.
    pub file: Cow<'static, [u8]>,
    /// Its hash (`spec/schema.md` Hash).
    pub hash: Cow<'static, str>,
    /// The place in the list of each schema that it imports, in alias order.
    pub imports: Vec<u32>,
}

impl Compiled {
    /// The schema as an entry of a [`Schemas`] list.
    pub fn linked(&self) -> Linked<'_> {
        Linked::embed(&self.file, &self.hash, &self.imports)
    }
}

/// A schema document after the checks that need none of the schemas it uses (`spec/schema.md`
/// Compiling one schema).
pub(crate) struct Checked {
    package: String,
    uses: Vec<(String, String)>,
    file: Result<(Vec<u8>, [u8; 32]), Error>,
}

/// Checks the document `doc` alone: its depth, the rules of `schema.json`, `meta_package` and its
/// rule declarations, in that order. Keeps the first error for [`Checked::compile`] to return.
pub(crate) fn check(doc: Schema<'_>) -> Checked {
    check_document(&mut Arena::with_max(WORK_BYTES), doc)
}

impl Checked {
    /// The alias and package name of each `$use` entry, in alias order. Empty if the document
    /// breaks a rule of `schema.json`.
    #[cfg(test)]
    pub(crate) fn uses(&self) -> &[(String, String)] {
        &self.uses
    }

    pub(crate) fn error(&self) -> Option<&Error> {
        self.file.as_ref().err()
    }

    /// Compiles the document as [`compile`] does, or returns the error that [`check`] found.
    pub(crate) fn compile(&self, schemas: &[Linked<'_>], imports: &[u32]) -> Result<Compiled, Error> {
        let (file, sha) = self.file.as_ref().map_err(Clone::clone)?;
        assert_eq!(imports.len(), self.uses.len(), "a compile is given a schema for each $use entry");
        let packages: Vec<Package<'_>> = imports.iter().map(|&schema| Package { schemas, schema }).collect();
        for ((_, name), p) in self.uses.iter().zip(&packages) {
            assert!(accepts(name, p.linked().package()), "the schema given for {name} is {}", p.linked().package());
        }
        if let Some(k) = packages.iter().position(|p| p.linked().import_height() == MAX_PATH) {
            return Err(Error::new(&self.package, Code::ImportDepth, use_pointer(&self.uses[k].0)));
        }
        let height = 1 + packages.iter().map(|p| p.linked().import_height()).max().unwrap_or(0);
        let (file, hash) = compile_types(file, sha, schemas, &packages, height as u8).map_err(|e| {
            let pointer = e.pointer(document(file));
            Error { package: self.package.clone(), code: e.code, pointer, message: e.message }
        })?;
        Ok(Compiled { file: Cow::Owned(file), hash: Cow::Owned(hash), imports: imports.to_vec() })
    }
}

fn check_document(work: &mut Arena, doc: Schema<'_>) -> Checked {
    let (mut package, mut uses) = (String::from(doc.package().as_str()), Vec::new());
    let file = 'check: {
        let too_large = || Error::new(&package, Code::Json(json::Code::TooLarge), String::new());
        let Some(canonical) = canonical(doc) else {
            break 'check Err(too_large());
        };
        let Some(file) = file_of(doc) else {
            break 'check Err(too_large());
        };
        // The file holds the document one level down, so the document may nest one level less than
        // other values. The JSON decoder does not check this.
        let mut c = Validator::new(&file, work.claims());
        let result = c.values(meta::TYPE_SCHEMA, DOC, 1, false);
        *work = c.claims.mem;
        match result {
            Ok(()) => {}
            Err(ValidateError::Invalid(e)) => {
                assert_eq!(e.code, view::Code::DepthLimit, "a valid document fails only its depth");
                let hint = format!("a schema is at most {MAX_SCHEMA_DEPTH} levels deep, so declare an inner type by name");
                break 'check Err(Error::new(&package, Code::Json(json::Code::DepthLimit), depth_pointer(doc)).because(hint));
            }
            Err(ValidateError::Arena) => break 'check Err(too_large()),
        }
        if let Err((code, pointer, message)) = check_meta_rules(work, &file) {
            break 'check Err(Error::new(&package, code, pointer).because(message));
        }
        let doc = document(&file);
        let entries = doc.uses().get().into_iter().flatten();
        uses = entries.map(|e| (e.key().as_str().into(), e.value().as_str().into())).collect();
        package = doc.package().as_str().into();
        if package == SCHEMA_PACKAGE && Some(&canonical) != self::canonical(meta::PACKAGE.linked().schema).as_ref() {
            break 'check Err(Error::new(&package, Code::MetaPackage, "/$package".into()));
        }
        match check_declarations(doc) {
            Ok(()) => Ok((file, document_sha(canonical))),
            Err(e) => Err(Error { package: package.clone(), code: e.code, pointer: e.pointer(doc), message: e.message }),
        }
    };
    Checked { package, uses, file }
}

/// The canonical bytes of a valid document (`spec/layout.md`), or none if it is too large.
fn canonical(doc: Schema<'_>) -> Option<Vec<u8>> {
    let mut a = Arena::new();
    let off = meta::TYPE_SCHEMA.copy(doc.0, &mut a).ok()?;
    assert_eq!(off, RESERVED, "a copy into an empty arena starts at its reserved bytes");
    Some(a.into_vec())
}

fn check_meta_rules(work: &mut Arena, file: &[u8]) -> Result<(), (Code, String, &'static str)> {
    static RULES: OnceLock<Rules<'static>> = OnceLock::new();
    let rules = RULES.get_or_init(|| Rules::new(meta::TYPE_SCHEMA).expect("schema.json's program is current"));
    let mut broken = None;
    let v = View { mem: file, off: DOC };
    let r = rules.violations(work, v, meta::TYPE_SCHEMA.measure(file, DOC).0, &mut |v| {
        broken = Some((Code::Rule(v.rule()), v.path(), v.message()));
        Err(Refused)
    }, Budget::Untrusted);
    match (broken, r) {
        (Some(b), _) => Err(b),
        (None, Err(CheckError::Limit { path, .. })) => Err((Code::TooLarge, path, "")),
        (None, Err(CheckError::Arena)) => Err((Code::TooLarge, String::new(), "")),
        (None, Err(CheckError::Invalid(_) | CheckError::Refused)) => unreachable!("violations does not validate, and the sink refuses only after a violation"),
        (None, Ok(_)) => Ok(()),
    }
}

fn compile_types(file: &[u8], sha: &[u8; 32], schemas: &[Linked<'_>], imports: &[Package<'_>], height: u8) -> Result<(Vec<u8>, String), Fault> {
    let doc = document(file);
    let Numbered { mut nodes, ends, interfaces } = number(doc, imports)?;
    check_rules(doc, &nodes, &ends, imports)?;
    lay_out(&mut nodes, &ends)?;
    check_inhabited(&mut nodes)?;
    check_params(&nodes, &ends, &interfaces)?;
    let worlds = worlds(doc, imports, &interfaces)?;

    let whole = || Fault::at(Code::TooLarge, 0);
    let decls = doc.declarations().len();
    let mut roots: Vec<u32> = (0..decls).collect();
    for m in interfaces.iter().flat_map(|i| &i.members) {
        let flow = |t: u32| if matches!(nodes[t as usize].kind, NodeKind::Sink | NodeKind::Source) { nodes[t as usize].elem } else { t };
        roots.extend(m.params.iter().flatten().map(|&(_, t)| flow(t)));
        roots.extend([m.ty].into_iter().filter(|&t| t != NONE));
    }
    let node_hashes = layout_hashes(doc, &nodes, &ends, &roots, imports);
    let hashes = decl_hashes(&nodes, &ends, &node_hashes, decls);
    let funcs = func_hashes(doc, &nodes, &ends, &node_hashes, &interfaces, imports);
    let parts = Parts { hashes: &hashes, imports, height, interfaces: &interfaces, funcs: &funcs, worlds: &worlds };
    let laid = make_layout(file.to_vec(), &nodes, &parts, &[]).ok_or_else(whole)?;
    let hash = document_hash(sha, imports.iter().map(|p| p.linked().hash));
    let program = crate::cel::emit::empty();
    let program = crate::formats::program::Program(View { mem: &program, off: RESERVED });
    let places: Vec<u32> = imports.iter().map(|p| p.schema).collect();
    let me = schemas.len() as u32;
    let with = |file| schemas.iter().copied().chain([linked(file, program, &hash, &places)]).collect::<Vec<_>>();
    let list = with(&laid);
    check_json(Package { schemas: &list, schema: me })?;
    let file = make_layout(file.to_vec(), &nodes, &parts, &json_entries(Package { schemas: &list, schema: me })).ok_or_else(whole)?;
    let list = with(&file);
    let mut file = Arena::from_vec(cel::rules::compile(Package { schemas: &list, schema: me }, &file)?);
    let schema = file.ref_at::<CompiledFile>(RESERVED);
    let h = file.alloc_str(&hash).map_err(|_| whole())?;
    file.at(schema).set_hash(h);
    Ok((file.into_vec(), hash))
}

fn linked<'a>(file: &'a [u8], program: Program<'a>, hash: &'a str, imports: &'a [u32]) -> Linked<'a> {
    let layout = CompiledFile(View { mem: file, off: RESERVED }).layout().get();
    Linked { schema: document(file), layout, program, hash, imports, nodes: nodes(file, layout.0.off) }
}

pub(crate) fn accepts(want: &str, got: &str) -> bool {
    match (split(want), split(got)) {
        ((w, None), (g, _)) => w == g,
        ((w, Some(wv)), (g, Some(gv))) => w == g && line(wv) == line(gv) && gv >= wv,
        (_, (_, None)) => false,
    }
}

const BUILT_IN: [Package<'static>; 5] = [meta::PACKAGE, layout::PACKAGE, program::PACKAGE, bundle::PACKAGE, crate::html::PACKAGE];

/// A package that the walk reached: its document, and the place in the walk of the package that
/// each `$use` entry names.
struct Reached {
    package: String,
    doc: Result<Checked, &'static Linked<'static>>,
    uses: Vec<(String, String)>,
    targets: Vec<usize>,
}

/// Compiles the documents `roots` and the packages that they use (`spec/schema.md` Build). The
/// result also holds each built-in package that they use.
///
/// Each document is a value of [`meta::TYPE_SCHEMA`], such as [`json::decode`] makes from JSON
/// text. `uses` holds the document of each package that a `$use` names, except the built-in
/// packages. If one is missing, the build fails with [`Code::Load`] at the `$use` entry.
///
/// A document nests at most 63 levels, one less than other values, because its `.laze` file holds
/// it one level down.
///
/// A build stops at its first error. It writes the error to `diagnostics` and fails with
/// [`CompileError::Invalid`], or with [`CompileError::Refused`] if `diagnostics` refuses it.
///
/// ```
/// use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
/// use laze::json::decode;
/// use laze::schemas::{build, CompileError};
/// use laze::view::Arena;
///
/// let money = br#"{"$schema":"laze:schema","$package":"example:money@2.1.0","amount":"s64"}"#;
/// let shop = br#"{"$schema":"laze:schema","$package":"example:shop","$use":{"money":"example:money@2.1.0"},"order":{"$type":"record","total":"money.amount"}}"#;
/// let mut a = Arena::new();
/// let (shop, money) = (decode(TYPE_SCHEMA, shop, &mut a)?, decode(TYPE_SCHEMA, money, &mut a)?);
/// let (shop, money): (SchemaRef, SchemaRef) = (a.ref_at(shop), a.ref_at(money));
/// let mut errors = Vec::new();
/// let mut diagnostics = |e: &laze::schemas::Error| {
///     errors.push(e.to_string());
///     Ok(())
/// };
/// let built = build(&[a.get(shop)], &[a.get(money)], &mut diagnostics)?;
/// assert!(built.schemas().get("example:shop#order").is_some());
///
/// // Without the document of `example:money`, the build fails.
/// assert_eq!(build(&[a.get(shop)], &[], &mut diagnostics).unwrap_err(), CompileError::Invalid);
/// assert_eq!(errors.len(), 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn build(
    roots: &[Schema<'_>],
    uses: &[Schema<'_>],
    diagnostics: &mut dyn FnMut(&Error) -> Result<(), Refused>,
) -> Result<Built, CompileError> {
    build_list(roots, uses).map(|compiled| Built { compiled }).or_else(|e| {
        diagnostics(&e).map_err(|Refused| CompileError::Refused)?;
        Err(CompileError::Invalid)
    })
}

/// Compiles one document against schemas that are already compiled (`spec/schema.md` Compiling one
/// schema). `imports` holds the place in `schemas` of the schema that each `$use` entry names, in
/// alias order. A tool compiles the document of a built-in package in this way.
///
/// `schemas` are trusted, as [`Linked`] says. Errors are those of [`build`].
///
/// # Panics
///
/// If `imports` does not have one schema for each `$use` entry, of the package and compatibility
/// line that the entry names and of an equal or higher version.
pub fn compile(
    doc: Schema<'_>,
    schemas: &[Linked<'_>],
    imports: &[u32],
    diagnostics: &mut dyn FnMut(&Error) -> Result<(), Refused>,
) -> Result<Compiled, CompileError> {
    check(doc).compile(schemas, imports).or_else(|e| {
        diagnostics(&e).map_err(|Refused| CompileError::Refused)?;
        Err(CompileError::Invalid)
    })
}

/// Why [`build`] or [`compile`] failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompileError {
    /// A document has an error, which `diagnostics` received.
    Invalid,
    /// `diagnostics` refused the error.
    Refused,
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CompileError::Invalid => "a schema document has an error",
            CompileError::Refused => "the diagnostics refused a write",
        })
    }
}

impl core::error::Error for CompileError {}

pub(crate) fn build_list(roots: &[Schema<'_>], uses: &[Schema<'_>]) -> Result<Vec<Compiled>, Error> {
    let mut docs: BTreeMap<&str, Vec<Schema<'_>>> = BTreeMap::new();
    for p in &BUILT_IN {
        let l = p.linked();
        docs.entry(l.package()).or_default().push(l.schema);
    }
    for &d in roots.iter().chain(uses) {
        docs.entry(d.package().as_str()).or_default().push(d);
    }
    let mut walk = Walk { docs, work: Arena::with_max(WORK_BYTES), reached: Vec::new(), of: BTreeMap::new(), asked: BTreeMap::new() };
    let mut tops: Vec<usize> = Vec::with_capacity(roots.len());
    for root in roots {
        let package = root.package().as_str();
        let len = walk.reached.len();
        let r = walk.reach(package, (package, String::new()))?;
        if tops.iter().any(|&t| line_of(&walk.reached[t].package) == line_of(package)) {
            return Err(Error::new(package, Code::RootLine, String::new()));
        }
        tops.push(r);
        if r == len {
            walk.walk(r)?;
        }
    }
    let selected = selected(&walk.reached, &tops);
    let order = order(&walk.reached, &tops, &selected)?;
    compile_list(&walk.reached, &selected, &order)
}

struct Walk<'d> {
    docs: BTreeMap<&'d str, Vec<Schema<'d>>>,
    work: Arena,
    reached: Vec<Reached>,
    /// The place of each reached package, by its package name.
    of: BTreeMap<String, usize>,
    /// The place of the package that each name in a `$use` reached.
    asked: BTreeMap<String, usize>,
}

impl<'d> Walk<'d> {
    /// Visits each `$use` entry from the package `top` on, depth first and in alias order.
    fn walk(&mut self, top: usize) -> Result<(), Error> {
        let mut stack = vec![(top, 0usize)];
        while let Some(&(n, next)) = stack.last() {
            let at = stack.len() - 1;
            let Some((alias, want)) = self.reached[n].uses.get(next).cloned() else {
                stack.pop();
                continue;
            };
            let t = match self.asked.get(&want) {
                Some(&t) => t,
                None => {
                    let len = self.reached.len();
                    let from = self.reached[n].package.clone();
                    let t = self.reach(&want, (&from, use_pointer(&alias)))?;
                    if t == len {
                        stack.push((t, 0));
                    }
                    self.asked.insert(want, t);
                    t
                }
            };
            stack[at].1 += 1;
            self.reached[n].targets.push(t);
        }
        Ok(())
    }

    /// The place of the package that `name` reaches, whose document is checked the first time. `at`
    /// is the package and pointer that an error names.
    fn reach(&mut self, name: &str, at: (&str, String)) -> Result<usize, Error> {
        let fail = |code| Error::new(at.0, code, at.1.clone());
        let found = match self.docs.get(name) {
            Some(_) => Some(name),
            None if split(name).1.is_some() => None,
            None => {
                let after = self.docs.range::<str, _>((Bound::Excluded(name), Bound::Unbounded)).map(|(p, _)| *p);
                let versions = after.take_while(|p| p.starts_with(name)).filter(|p| split(p).0 == name && split(p).1.is_some());
                versions.max_by_key(|p| split(p).1)
            }
        };
        let Some(package) = found else {
            return Err(fail(Code::Load).because(name));
        };
        if let Some(&i) = self.of.get(package) {
            return Ok(i);
        }
        let docs = &self.docs[package];
        let first = (docs.len() > 1).then(|| canonical(docs[0]));
        if first.is_some_and(|first| docs[1..].iter().any(|&d| canonical(d) != first)) {
            return Err(fail(Code::PackageChanged).because(format!("two documents of {package} differ")));
        }
        if self.reached.len() == MAX_SCHEMAS {
            return Err(fail(Code::TooManySchemas));
        }
        let (doc, uses) = match BUILT_IN.iter().map(|p| p.linked()).find(|l| l.package() == package) {
            Some(l) => {
                let entries = l.schema.uses().get().into_iter().flatten();
                (Err(l), entries.map(|e| (e.key().as_str().into(), e.value().as_str().into())).collect())
            }
            None => {
                let c = check_document(&mut self.work, docs[0]);
                if let Some(e) = c.error() {
                    return Err(e.clone());
                }
                let uses = c.uses.clone();
                (Ok(c), uses)
            }
        };
        self.of.insert(package.into(), self.reached.len());
        let targets = Vec::with_capacity(uses.len());
        self.reached.push(Reached { package: package.into(), doc, uses, targets });
        Ok(self.reached.len() - 1)
    }
}

/// The place of the package that each reached package selects: the root of its compatibility line,
/// or else the highest version of the line that the walk reached.
fn selected(reached: &[Reached], tops: &[usize]) -> Vec<usize> {
    let mut best: BTreeMap<_, usize> = BTreeMap::new();
    for &t in tops {
        best.insert(line_of(&reached[t].package), t);
    }
    for (i, r) in reached.iter().enumerate() {
        let b = best.entry(line_of(&r.package)).or_insert(i);
        if !tops.contains(b) && split(&r.package).1 > split(&reached[*b].package).1 {
            *b = i;
        }
    }
    reached.iter().map(|r| best[&line_of(&r.package)]).collect()
}

/// The selected packages in post-order from each root, with `$use` entries in alias order.
fn order(reached: &[Reached], tops: &[usize], selected: &[usize]) -> Result<Vec<usize>, Error> {
    let (mut order, mut state) = (Vec::new(), vec![0u8; reached.len()]);
    for &top in tops {
        if state[top] != 0 {
            continue;
        }
        state[top] = 1;
        let mut stack = vec![(top, 0usize)];
        while let Some(at) = stack.last_mut() {
            let (s, next) = *at;
            let Some(&t) = reached[s].targets.get(next) else {
                state[s] = 2;
                stack.pop();
                order.push(s);
                continue;
            };
            at.1 += 1;
            let t = selected[t];
            let (alias, want) = &reached[s].uses[next];
            let fail = |code| Error::new(&reached[s].package, code, use_pointer(alias));
            match state[t] {
                1 => return Err(fail(Code::ImportCycle)),
                _ if !accepts(want, &reached[t].package) => return Err(fail(Code::RootLine)),
                0 => {
                    state[t] = 1;
                    stack.push((t, 0));
                }
                _ => {}
            }
        }
    }
    Ok(order)
}

/// Compiles the packages in `order`. A built-in package is already compiled.
fn compile_list(reached: &[Reached], selected: &[usize], order: &[usize]) -> Result<Vec<Compiled>, Error> {
    let built: Vec<OnceCell<Compiled>> = (0..order.len()).map(|_| OnceCell::new()).collect();
    let mut place = vec![u32::MAX; reached.len()];
    let mut list: Vec<Linked<'_>> = Vec::with_capacity(order.len());
    for (n, &s) in order.iter().enumerate() {
        let r = &reached[s];
        let imports: Vec<u32> = r.targets.iter().map(|&t| place[selected[t]]).collect();
        let c = match &r.doc {
            Ok(c) => c.compile(&list, &imports)?,
            Err(l) => Compiled { file: Cow::Borrowed(l.schema.0.mem), hash: Cow::Borrowed(l.hash), imports },
        };
        place[s] = n as u32;
        list.push(built[n].get_or_init(|| c).linked());
    }
    drop(list);
    Ok(built.into_iter().map(|c| c.into_inner().expect("each package compiled")).collect())
}

const DOC: u32 = RESERVED + <CompiledFile<'static> as Elem<'static>>::SIZE;

fn document(file: &[u8]) -> Schema<'_> {
    Schema(View { mem: file, off: DOC })
}

/// The start of the file of a compiled schema: the header, then the value with only its document
/// set. None if it is too large.
fn file_of(doc: Schema<'_>) -> Option<Vec<u8>> {
    let mut file = Arena::from_vec(crate::COMPILED_HEADER.to_vec());
    let r = file.alloc::<CompiledFile>().ok()?;
    let d = file.copy(doc).ok()?;
    assert_eq!(d.off(), DOC, "a document follows the inline part of its compiled schema");
    file.at(r).set_document(d);
    Some(file.into_vec())
}

/// The pointer of the first value of `doc` that nests past [`MAX_SCHEMA_DEPTH`]. Encodes `doc` as
/// JSON and decodes the text one level down, which fails at that value. Only a document that nests
/// too deep pays for this.
fn depth_pointer(doc: Schema<'_>) -> String {
    let mut text = Vec::new();
    json::encode(&mut Arena::new(), meta::TYPE_SCHEMA, doc.0, &mut text).expect("a valid document encodes");
    let level = MAX_DEPTH - MAX_SCHEMA_DEPTH;
    let e = json::decode_inside(meta::TYPE_SCHEMA, level, json::Whole(&text), &mut Arena::new())
        .expect_err("a document too deep for its file is too deep as JSON");
    let mut p = Vec::new();
    json::decode_pointer(&text, e, &mut p);
    String::from_utf8(p).expect("a pointer of JSON text is UTF-8")
}

fn use_pointer(alias: &str) -> String {
    format!("/$use{}", key_path(alias))
}

const MAX_SCHEMA_DEPTH: u32 = MAX_DEPTH - 1;

const MAX_SCHEMAS: usize = 4096;

const WORK_BYTES: u32 = 1 << 28;
