use alloc::vec::Vec;
use core::alloc::AllocError;
use core::fmt;

use crate::formats::bundle::Compiled;
use crate::formats::layout::{InterfaceDecl, Layout, Member, Node, NodeBase, NodeBaseCase, NodeCheck, NodeField, NodeKind, NodeRecord, NodeShapeCase};
use crate::formats::meta::{self, Schema, TypeCase};
use crate::heap::{self, Heap, GLOBAL};
use crate::node::{nodes, Base, LayoutNode, Shape, NODE};
use crate::view::{self, List, Opt, View};
#[cfg(feature = "compile")]
use crate::schemas::{accepts, check};
use crate::RESERVED;

pub(crate) const MAX_REFINEMENTS: u32 = 64;

pub(crate) const MAX_PATH: usize = 65;

pub(crate) const MAX_REFERENCES: u32 = 2 * (MAX_REFINEMENTS + MAX_PATH as u32) - 1;

/// The first 8 bytes of a `.laze` file of a compiled schema (`spec/bundle.md` File): `LAZE`, the
/// file format version as a little-endian `u16`, then the kind 1.
pub const COMPILED_HEADER: [u8; 8] = *b"LAZE\x02\x00\x01\x00";

/// The first 8 bytes of the `.laze` file of a template set: `LAZE`, the file format version, then
/// the kind 2.
pub const PROGRAM_HEADER: [u8; 8] = *b"LAZE\x02\x00\x02\x00";

const DOCUMENT: u32 = RESERVED;
const LAYOUT: u32 = RESERVED + 4;
const PROGRAM: u32 = RESERVED + 8;
const HASH: u32 = RESERVED + 12;

fn open<'a, T: view::Elem<'a> + view::Typed>(file: &'a [u8], header: &[u8; 8], work: &mut view::Arena) -> Result<T, view::ValidateError> {
    if !file.starts_with(header) {
        return Err(view::Error { code: view::Code::BadHeader, offset: 0 }.into());
    }
    view::validate::<T>(work, View { mem: file, off: RESERVED })
}

impl<'a> Compiled<'a> {
    /// Checks the header of a `.laze` file and validates its value, as [`view::validate`] does.
    /// This does not make a file from elsewhere safe to run: see [`Package::check`].
    pub fn open(file: &'a [u8], work: &mut view::Arena) -> Result<Compiled<'a>, view::ValidateError> {
        open(file, &COMPILED_HEADER, work)
    }
}

impl<'a> crate::formats::program::Program<'a> {
    /// Checks the header of a `.laze` file and validates its value, as [`view::validate`] does.
    /// This does not make a file from elsewhere safe to run.
    pub fn open(file: &'a [u8], work: &mut view::Arena) -> Result<crate::formats::program::Program<'a>, view::ValidateError> {
        open(file, &PROGRAM_HEADER, work)
    }
}

/// A compiled schema in a list, with the places in the list of the schemas that it imports. A list
/// holds each schema after those that it imports.
///
/// Generated code has a list, `SCHEMAS`. [`build`](crate::schemas::build) makes one from schema
/// documents, and [`Linked::embed`] makes an entry from a `.laze` file. Everything that takes a
/// list trusts it. For a list from elsewhere, call [`Package::check`] first.
#[derive(Clone, Copy)]
pub struct Linked<'a> {
    /// The document of the schema.
    pub schema: Schema<'a>,
    /// The layout of the types of the schema.
    pub layout: Layout<'a>,
    /// The compiled rules of the schema.
    pub program: crate::formats::program::Program<'a>,
    /// The identity of the schema: `sha256:` and 64 hex digits (`spec/schema.md` Hash).
    pub hash: &'a str,
    /// The place in the list of the schema that each `$use` entry names, in alias order.
    pub imports: &'a [u32],
    /// The `types` of `layout`, each as its bytes.
    #[doc(hidden)]
    pub nodes: &'a [[u8; NODE]],
}

/// A list of schemas, to find a package or a type in by name.
/// [`Built::schemas`](crate::schemas::Built::schemas) returns the list of a build.
///
/// ```
/// use laze::Schemas;
///
/// let schemas = Schemas::new(&laze::formats::bundle::SCHEMAS);
/// let compiled = schemas.get("laze:bundle#compiled").unwrap();
/// assert_eq!(compiled, laze::formats::bundle::TYPE_COMPILED);
/// ```
#[derive(Clone)]
pub struct Schemas<'a> {
    list: Vec<Linked<'a>, Heap>,
}

impl<'a> Schemas<'a> {
    /// Copies a list, which must hold each schema after the schemas that it imports. It is trusted,
    /// as [`Linked`] says.
    pub fn new(list: &[Linked<'a>]) -> Schemas<'a> {
        Schemas::new_in(list, GLOBAL).expect("memory for the list")
    }

    /// Copies a list as [`Schemas::new`] does, on `heap`. Fails if `heap` refuses.
    pub fn new_in(list: &[Linked<'a>], heap: Heap) -> Result<Schemas<'a>, AllocError> {
        Ok(Schemas { list: heap::collect(list.iter().copied(), heap)? })
    }

    /// The schemas, in order.
    pub fn list(&self) -> &[Linked<'a>] {
        &self.list
    }

    /// The schema at `place` in the list, if there is one.
    pub fn at(&self, place: u32) -> Option<Package<'_>> {
        ((place as usize) < self.list.len()).then_some(Package { schemas: &self.list, schema: place })
    }

    /// The schema of the package `name`, if the list holds it.
    pub fn package(&self, name: &str) -> Option<Package<'_>> {
        let place = self.list.iter().position(|l| l.package() == name)?;
        Some(Package { schemas: &self.list, schema: place as u32 })
    }

    /// The type that `path` names as `package#name`, such as `example:bookstore#book`, if there is
    /// one.
    pub fn get(&self, path: &str) -> Option<Type<'_>> {
        let (package, name) = path.rsplit_once('#')?;
        self.package(package)?.get(name)
    }
}

/// A schema in a list. [`Schemas`] finds one, and generated code has one, `PACKAGE`.
#[derive(Clone, Copy)]
pub struct Package<'a> {
    pub(crate) schemas: &'a [Linked<'a>],
    pub(crate) schema: u32,
}

/// A type of a schema in a list. Two types are equal if they are the same type of the same compiled
/// schema, even in two lists.
#[derive(Clone, Copy)]
pub struct Type<'a> {
    pub(crate) schemas: &'a [Linked<'a>],
    pub(crate) schema: u32,
    pub(crate) index: u32,
}

/// An interface of a schema in a list (`spec/interface.md`). Two interfaces are equal if they are
/// the same interface of the same compiled schema, even in two lists.
#[derive(Clone, Copy)]
pub struct Interface<'a> {
    pub(crate) schemas: &'a [Linked<'a>],
    pub(crate) schema: u32,
    pub(crate) index: u32,
}

impl<'a> Linked<'a> {
    /// Whether both are the same compiled schema, which have the same hash. A program may hold
    /// several copies of the file of a schema.
    pub fn is(&self, other: &Linked<'_>) -> bool {
        core::ptr::eq(self.hash, other.hash) || self.hash == other.hash
    }
}

impl PartialEq for Interface<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.linked().is(other.linked()) && self.index == other.index
    }
}

impl Eq for Interface<'_> {}

impl fmt::Debug for Interface<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Interface({:?}, {:?})", self.linked().package(), self.name())
    }
}

impl<'a> Interface<'a> {
    /// The index of the interface in the `interfaces` of the layout, which are in declaration
    /// order.
    pub fn index(self) -> u32 {
        self.index
    }

    /// The schema that declares the interface.
    #[inline(always)]
    pub fn linked(self) -> &'a Linked<'a> {
        &self.schemas[self.schema as usize]
    }

    /// Type `index` of the layout of the interface's schema, such as the type of a member.
    pub fn at(self, index: u32) -> Type<'a> {
        Type { schemas: self.schemas, schema: self.schema, index }
    }

    /// The name of the interface.
    pub fn name(self) -> &'a str {
        self.linked().schema.declarations().entries().get(self.decl().node()).key().as_str()
    }

    /// The name of the package that declares the interface.
    pub fn package(self) -> &'a str {
        self.linked().package()
    }

    /// The record of the interface in the layout.
    pub fn decl(self) -> InterfaceDecl<'a> {
        self.linked().layout.interfaces().get(self.index)
    }

    /// The members, in document order. [`Interface::at`] returns the [`Type`] of a member or of a
    /// param from its `type`.
    pub fn members(self) -> List<'a, Member<'a>> {
        self.decl().members()
    }

    /// The index of the member `name`.
    pub fn member(self, name: &str) -> Option<u32> {
        self.members().iter().position(|m| m.name().as_str() == name).map(|i| i as u32)
    }
}

impl PartialEq for Type<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index && self.linked().is(other.linked())
    }
}

impl Eq for Type<'_> {}

impl fmt::Debug for Type<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Type({:?}, {})", self.linked().package(), self.index)
    }
}

impl fmt::Debug for Package<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Package({:?}, {})", self.linked().package(), self.schema)
    }
}

impl fmt::Debug for Linked<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Linked").field("package", &self.package()).field("hash", &self.hash).finish()
    }
}

/// Why [`Package::check`] failed.
#[derive(Debug)]
pub struct LinkError<'a> {
    /// What is wrong.
    pub code: LinkCode,
    /// The schema at fault.
    pub linked: &'a Linked<'a>,
    /// The index of the import at fault for [`LinkCode::Hash`] and [`LinkCode::Package`]. It is 0
    /// for the others.
    pub index: u32,
}

/// What is wrong with a [`LinkError`] (`spec/schema.md` Links).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkCode {
    /// The list gives the schema the wrong number of imports, or an import that is not before it.
    Imports,
    /// The schema at the place of an import has another hash.
    Hash,
    /// The schema at the place of an import is not of the package and compatibility line that the
    /// `$use` entry names, or is of a lower version.
    Package,
    /// The file is not what its document compiles to against its imports, or the hash is not that
    /// of the document.
    File,
}

impl LinkCode {
    /// The name of the code in the specification, such as `"hash"`.
    pub fn name(self) -> &'static str {
        match self {
            LinkCode::Imports => "imports",
            LinkCode::Hash => "hash",
            LinkCode::Package => "package",
            LinkCode::File => "file",
        }
    }
}

impl fmt::Display for LinkCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl fmt::Display for LinkError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the file of {} does not link, {} at {}: give the schemas it was compiled against, in the order of its imports, or run laze gen again on its schema and on those it imports",
            self.linked.hash, self.code, self.index
        )
    }
}

impl core::error::Error for LinkError<'_> {}

/// Whether two strings are equal, in a `const` context. Generated code asserts with it that the
/// `SCHEMA_HASH` of an import is the one that it was generated against.
///
/// ```compile_fail
/// const _: () = assert!(laze::hash_eq("sha256:00", "sha256:01"), "changed: regenerate this file");
/// ```
#[doc(hidden)]
pub const fn hash_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

impl<'a> Linked<'a> {
    /// An entry of a list from a trusted `.laze` file, without a copy.
    ///
    /// # Panics
    ///
    /// If `file` does not start with [`COMPILED_HEADER`], or if its hash is not `hash`. In a
    /// `const` this is a compile error.
    pub const fn embed(file: &'a [u8], hash: &'a str, imports: &'a [u32]) -> Linked<'a> {
        let mut i = 0;
        while i < COMPILED_HEADER.len() {
            assert!(file[i] == COMPILED_HEADER[i], "not a .laze file of a compiled schema of the version laze reads: regenerate it");
            i += 1;
        }
        let (ptr, len) = (u32_at(file, HASH as usize) as usize, u32_at(file, HASH as usize + 4) as usize);
        assert!(len == hash.len(), "the .laze file is of another schema: regenerate it");
        let mut i = 0;
        while i < len {
            assert!(file[ptr + i] == hash.as_bytes()[i], "the .laze file is of another schema: regenerate it");
            i += 1;
        }
        Linked {
            schema: Schema(View { mem: file, off: u32_at(file, DOCUMENT as usize) }),
            layout: Layout(View { mem: file, off: u32_at(file, LAYOUT as usize) }),
            program: crate::formats::program::Program(View { mem: file, off: u32_at(file, PROGRAM as usize) }),
            hash,
            imports,
            nodes: nodes(file, u32_at(file, LAYOUT as usize)),
        }
    }

    /// The name of the package.
    pub fn package(&self) -> &'a str {
        self.schema.package().as_str()
    }

    /// The number of schemas on the longest path of imports from this one, itself included
    /// (`spec/schema.md` Links). It is at most 65.
    pub fn import_height(&self) -> usize {
        self.layout.import_height() as usize
    }

    #[inline(always)]
    pub(crate) const fn node(&self, i: u32) -> LayoutNode<'a> {
        LayoutNode::new(self.layout.0.mem, &self.nodes[i as usize])
    }

    /// The number of nodes in the layout.
    pub fn count(&self) -> u32 {
        self.nodes.len() as u32
    }

    /// The number of declarations, which are the first nodes.
    pub fn decl_count(&self) -> u32 {
        self.schema.declarations().len()
    }
}

impl<'a> Package<'a> {
    /// The schema at the place `schema` of the list `schemas`, for generated code. A host uses
    /// [`Schemas`].
    #[doc(hidden)]
    pub const fn new(schemas: &'a [Linked<'a>], schema: u32) -> Package<'a> {
        Package { schemas, schema }
    }

    /// The list that the schema is in.
    pub fn schemas(self) -> &'a [Linked<'a>] {
        self.schemas
    }

    /// The place of the schema in the list.
    pub fn place(self) -> u32 {
        self.schema
    }

    /// The schema.
    #[inline(always)]
    pub fn linked(self) -> &'a Linked<'a> {
        &self.schemas[self.schema as usize]
    }

    /// Type `index` of the layout.
    pub const fn at(self, index: u32) -> Type<'a> {
        Type { schemas: self.schemas, schema: self.schema, index }
    }

    /// The type declared as `name`. A rule, interface or world is not a type.
    pub fn get(self, name: &str) -> Option<Type<'a>> {
        let l = self.linked();
        let i = l.schema.declarations().find(name).ok()?;
        let t = self.at(i);
        (i < l.count() && t.node().kind().is_type()).then_some(t)
    }

    /// The interface declared as `name`.
    pub fn interface(self, name: &str) -> Option<Interface<'a>> {
        self.interface_of(self.linked().schema.declarations().find(name).ok()?)
    }

    /// Interface `index` of the `interfaces` of the layout, which are in declaration order.
    pub const fn interface_at(self, index: u32) -> Interface<'a> {
        Interface { schemas: self.schemas, schema: self.schema, index }
    }

    pub(crate) fn interface_of(self, decl: u32) -> Option<Interface<'a>> {
        let xs = self.linked().layout.interfaces();
        let (mut lo, mut hi) = (0, xs.len());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match xs.get(mid).node().cmp(&decl) {
                core::cmp::Ordering::Less => lo = mid + 1,
                core::cmp::Ordering::Greater => hi = mid,
                core::cmp::Ordering::Equal => return Some(Interface { schemas: self.schemas, schema: self.schema, index: mid }),
            }
        }
        None
    }

    /// The layout hash of the type declared as `name` (`spec/layout.md` Layout hash).
    ///
    /// Two types with equal layout hashes have the same layout and names, so the bytes of a value
    /// of one can be read as the other. The hash leaves out the rules, which may differ.
    pub fn layout_hash(self, name: &str) -> Option<&'a [u8; 32]> {
        let t = self.get(name)?;
        Some(self.linked().layout.hashes().get(t.index).bytes().try_into().expect("32 bytes"))
    }

    /// The schema of `$use` entry `i`, in alias order.
    pub fn import(self, i: u32) -> Package<'a> {
        Package { schemas: self.schemas, schema: self.linked().imports[i as usize] }
    }

    /// Checks that the file of this schema is what [`compile`](crate::schemas::compile) makes from
    /// its document and its imports, and that the imports are the ones that it was compiled
    /// against.
    ///
    /// A host that gets a list from elsewhere opens each file with [`Compiled::open`], then calls
    /// this for each schema in order. The list may be trusted once every schema passes.
    #[cfg(feature = "compile")]
    pub fn check(self) -> Result<(), LinkError<'a>> {
        let l = self.linked();
        let fail = |code, index| Err(LinkError { code, linked: l, index });
        let hashes = l.layout.imports();
        if hashes.len() as usize != l.imports.len() || l.imports.iter().any(|&i| i >= self.schema) {
            return fail(LinkCode::Imports, 0);
        }
        let imports = || l.imports.iter().map(|&i| &self.schemas[i as usize]);
        if let Some(i) = hashes.iter().zip(imports()).position(|(h, imp)| h.bytes() != imp.hash.as_bytes()) {
            return fail(LinkCode::Hash, i as u32);
        }
        if l.schema.uses().get().map_or(0, |u| u.len()) as usize != l.imports.len() {
            return fail(LinkCode::Imports, 0);
        }
        let names = l.schema.uses().get().into_iter().flatten().map(|e| e.value().as_str());
        if let Some(i) = names.zip(imports()).position(|(name, imp)| !accepts(name, imp.package())) {
            return fail(LinkCode::Package, i as u32);
        }
        let Ok(c) = check(l.schema).compile(self.schemas, l.imports) else {
            return fail(LinkCode::File, 0);
        };
        let at = |part: u32| u32_at(&c.file, part as usize);
        let parts = [(l.schema.0, DOCUMENT), (l.layout.0, LAYOUT), (l.program.0, PROGRAM)];
        let same = parts.iter().all(|&(v, part)| v.mem == c.file && v.off == at(part))
            && l.nodes == nodes(&c.file, at(LAYOUT))
            && c.hash == l.hash;
        if !same {
            return fail(LinkCode::File, 0);
        }
        Ok(())
    }
}

impl<'a> Type<'a> {
    /// The index of the node of the type in the layout. The declarations come first.
    pub fn index(self) -> u32 {
        self.index
    }

    /// The schema of the type.
    #[inline(always)]
    pub fn linked(self) -> &'a Linked<'a> {
        &self.schemas[self.schema as usize]
    }

    /// The schema of the type, in its list.
    pub fn package(self) -> Package<'a> {
        Package { schemas: self.schemas, schema: self.schema }
    }

    /// Type `index` of the same layout.
    pub fn at(self, index: u32) -> Type<'a> {
        Type { index, ..self }
    }

    /// The layout node of the type.
    #[inline]
    pub fn node(self) -> Node<'a> {
        self.linked().layout.types().get(self.index)
    }

    /// The type at the end of the chain of aliases, refinements and import stubs. It is the type
    /// itself for a data node.
    #[inline]
    pub fn deref(self) -> Type<'a> {
        let t = data(&self.schemas, self.ty());
        Type { schema: t.place, index: t.index, ..self }
    }

    /// The package and the name of the trusted type that this is, with its references followed.
    pub fn trusted(self) -> Option<(&'a str, &'a str)> {
        let t = self.deref();
        (t.node().kind() == NodeKind::Trusted).then(|| (t.linked().package(), t.linked().schema.declarations().entries().get(t.index).key().as_str()))
    }

    /// Whether both types have the same layout hash, with references followed.
    #[cfg(feature = "compile")]
    pub(crate) fn same(self, other: Type<'_>) -> bool {
        let (a, b) = (self.deref(), other.deref());
        a.linked().layout.hashes().get(a.index).bytes() == b.linked().layout.hashes().get(b.index).bytes()
    }

    /// The type that this reference names. None for a data node.
    pub fn base(self) -> Option<Type<'a>> {
        let t = target(&self.schemas, self.ty(), self.layout_node().base()?);
        Some(Type { schema: t.place, index: t.index, ..self })
    }

    #[inline(always)]
    pub(crate) fn ty(self) -> Ty {
        Ty { place: self.schema, index: self.index }
    }

    /// Type `index` of the same layout, with its references followed.
    #[inline]
    pub fn child(self, index: u32) -> Type<'a> {
        self.at(index).deref()
    }

    /// The fields, cases or flags of the type in order, each with the expression of its type if it
    /// has one. A reference has none.
    pub fn members(self) -> impl Iterator<Item = (&'a str, Option<meta::Type<'a>>)> {
        let (mut fields, mut cases, mut labels, mut result, mut members) = (None, None, None, None, None);
        match self.expr().map(|x| x.case()) {
            Some(TypeCase::Interface(x)) => members = Some(x.members()),
            Some(TypeCase::Record(r)) => fields = Some(r.fields()),
            Some(TypeCase::Variant(v)) => cases = Some(v.cases()),
            Some(TypeCase::Enum(e)) => labels = Some(e.cases()),
            Some(TypeCase::Flags(f)) => labels = Some(f.flags()),
            Some(TypeCase::Result(x)) => result = Some([("ok", x.ok()), ("error", x.error())]),
            _ => {}
        }
        let fields = fields.into_iter().flatten().map(|f| (f.name().as_str(), Some(f.type_())));
        let cases = cases.into_iter().flatten().map(|c| (c.name().as_str(), c.type_().get()));
        let labels = labels.into_iter().flatten().map(|s| (s.as_str(), None));
        let result = result.into_iter().flatten().map(|(name, x)| (name, x.get().map(|x| x.get())));
        let members = members.into_iter().flatten().map(|m| (m.name().as_str(), Some(m.type_())));
        fields.chain(cases).chain(labels).chain(result).chain(members)
    }

    /// The names of [`Type::members`].
    pub fn names(self) -> impl Iterator<Item = &'a str> {
        self.members().map(|(name, _)| name)
    }

    /// The expression of the type in its document. A primitive without `$rules`, an import stub and
    /// the entry of a map have none.
    pub fn expr(self) -> Option<meta::Type<'a>> {
        let n = self.node();
        let x = meta::Type(View { mem: self.linked().schema.0.mem, off: n.expr() });
        if let Some(b) = n.base() {
            return (!matches!(b.case(), NodeBaseCase::Import(_))).then_some(x);
        }
        let k = n.kind();
        if k == NodeKind::Tuple && matches!(x.case(), TypeCase::Map(_)) {
            return None;
        }
        if k <= NodeKind::String && self.index >= self.linked().decl_count() && x.rules().is_none() {
            return None;
        }
        Some(x)
    }

    pub(crate) fn name(self) -> &'a str {
        if self.index < self.linked().decl_count() {
            return self.linked().schema.declarations().entries().get(self.index).key().as_str();
        }
        self.node().kind().name()
    }
}

/// What the compiler says of a view that is not of the schema in the file beside it.
macro_rules! stale {
    () => {
        "this view is not of this type of the schema: regenerate its file"
    };
}
pub(crate) use stale;

/// What the compiler reads of a type, for generated code.
impl<'a> Type<'a> {
    #[inline(always)]
    pub(crate) const fn layout_node(self) -> LayoutNode<'a> {
        self.schemas[self.schema as usize].node(self.index)
    }

    /// What the type has besides its size.
    pub(crate) const fn shape(self) -> Shape {
        self.layout_node().shape()
    }

    /// The bytes of the file of the type.
    pub(crate) const fn file(self) -> &'a [u8] {
        self.layout_node().mem
    }

    /// The size of a value in bytes.
    #[doc(hidden)]
    pub const fn size(self) -> u32 {
        self.layout_node().size()
    }

    /// The alignment of a value in bytes.
    #[doc(hidden)]
    pub const fn align(self) -> u32 {
        self.layout_node().align()
    }

    /// Whether the type is of the kind `kind`.
    #[doc(hidden)]
    pub const fn is(self, kind: NodeKind) -> bool {
        self.layout_node().kind() as u8 == kind as u8
    }

    /// Whether both are the same type of the same compiled schema.
    #[doc(hidden)]
    pub const fn is_same(self, other: Type<'_>) -> bool {
        self.index == other.index && hash_eq(self.schemas[self.schema as usize].hash, other.schemas[other.schema as usize].hash)
    }

    /// The number of cases of an enum, or of flags of a flags type.
    #[doc(hidden)]
    pub const fn labels(self) -> u32 {
        match self.shape() {
            Shape::Labels(n) => n,
            _ => panic!(stale!()),
        }
    }

    /// The place of the schema and the index of the type that a reference names. None for a data
    /// node.
    pub(crate) const fn reference(self) -> Option<(u32, u32)> {
        match self.layout_node().base() {
            None => None,
            Some(Base::Local(index)) => Some((self.schema, index)),
            Some(Base::Import { from, decl }) => Some((self.schemas[self.schema as usize].imports[from as usize], decl)),
        }
    }
}

/// The parts of a type. Any of these but `base` and `len` panics if a type of the kind has no such
/// part.
#[allow(clippy::len_without_is_empty)]
impl<'a> Node<'a> {
    /// The node that a reference node names. None for a data node.
    #[inline]
    pub fn base(self) -> Option<NodeBase<'a>> {
        match self.shape().case() {
            NodeShapeCase::Base(b) => Some(b),
            _ => None,
        }
    }

    /// The node of the element of a list, of the entry of a map, of the payload of an option or a
    /// box, or of what a sink writes or a source reads.
    #[inline]
    pub fn elem_ty(self) -> u32 {
        match self.shape().case() {
            NodeShapeCase::Elem(e) => e.type_(),
            _ => panic!("node has no elem"),
        }
    }

    /// The length of a fixed list, the number of cases of an enum, or the number of flags of a flags
    /// type. 0 for a list of any length and for any other kind.
    #[inline]
    pub fn len(self) -> u32 {
        match self.shape().case() {
            NodeShapeCase::Elem(e) => e.len(),
            NodeShapeCase::Labels(n) => n,
            _ => 0,
        }
    }

    /// The fields of a record, or the items of a tuple.
    #[inline]
    pub fn fields(self) -> List<'a, NodeField<'a>> {
        self.parts().fields()
    }

    /// The parts of a record or tuple that validation visits.
    #[inline]
    pub fn checks(self) -> List<'a, NodeCheck<'a>> {
        self.parts().checks()
    }

    #[inline]
    fn parts(self) -> NodeRecord<'a> {
        match self.shape().case() {
            NodeShapeCase::Record(f) => f,
            _ => panic!("node has no fields"),
        }
    }

    /// The node of the payload of each case of a variant or result, or none for a case without one.
    #[inline]
    pub fn cases(self) -> List<'a, Opt<'a, u32>> {
        match self.shape().case() {
            NodeShapeCase::Variant(c) => c.cases(),
            _ => panic!("node has no cases"),
        }
    }

    /// The node of the payload of case `i` of a variant, option or result. None for a case without
    /// one.
    #[inline]
    pub fn case(self, i: u32) -> Option<u32> {
        match self.shape().case() {
            NodeShapeCase::Variant(c) => c.cases().get(i).get(),
            NodeShapeCase::Elem(e) => (i == 1).then(|| e.type_()),
            _ => panic!("node has no cases"),
        }
    }

    /// The size of the discriminant of a variant, option, result or enum.
    #[inline]
    pub fn disc_size(self) -> u32 {
        match self.shape().case() {
            NodeShapeCase::Variant(c) => c.disc_size() as u32,
            NodeShapeCase::Elem(_) => 1,
            NodeShapeCase::Labels(_) => self.size(),
            _ => panic!("node has no discriminant"),
        }
    }

    /// Where the payload of a variant, option or result starts in the value.
    #[inline]
    pub fn payload_offset(self) -> u32 {
        self.align() as u32
    }
}

/// A type of a list: the place of its schema, and the index of its node.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Ty {
    pub place: u32,
    pub index: u32,
}

/// A list of schemas. Code that loops over types takes any `Layouts`, and not the list, because
/// Aeneas translates no loop that a slice of [`Linked`] is live in.
pub(crate) trait Layouts<'m> {
    /// The node of `t`.
    fn node(&self, t: Ty) -> LayoutNode<'m>;

    /// The place of the schema that import `from` of the schema at `place` names.
    fn import(&self, place: u32, from: u32) -> u32;
}

impl<'m> Layouts<'m> for &'m [Linked<'m>] {
    #[inline(always)]
    fn node(&self, t: Ty) -> LayoutNode<'m> {
        self[t.place as usize].node(t.index)
    }

    fn import(&self, place: u32, from: u32) -> u32 {
        self[place as usize].imports[from as usize]
    }
}

/// The type at the end of the references of `t`, whose node is a data node.
#[inline(always)]
pub(crate) fn data<'m, L: Layouts<'m>>(list: &L, t: Ty) -> Ty {
    if list.node(t).base().is_none() {
        return t;
    }
    end(list, t)
}

#[inline(never)]
fn end<'m, L: Layouts<'m>>(list: &L, mut t: Ty) -> Ty {
    for _ in 0..=MAX_REFERENCES {
        let Some(base) = list.node(t).base() else { return t };
        t = target(list, t, base);
    }
    panic!("a reference chain longer than {MAX_REFERENCES}")
}

/// The type that `base`, the base of the reference `t`, names.
#[inline(always)]
fn target<'m, L: Layouts<'m>>(list: &L, t: Ty, base: Base) -> Ty {
    match base {
        Base::Local(index) => Ty { index, ..t },
        Base::Import { from, decl } => Ty { place: list.import(t.place, from), index: decl },
    }
}

/// The little-endian `u32` at byte `i`. One check covers the 4 bytes: with a check of each, it takes
/// 5% more instructions to validate the meta schema.
#[inline(always)]
pub(crate) const fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(*b.split_at(i).1.first_chunk().expect("4 bytes"))
}

pub(crate) fn split(package: &str) -> (&str, Option<[u32; 3]>) {
    let parse = |version: &str| {
        let mut n = version.split('.').map(|x| x.parse().ok());
        let v = [n.next()??, n.next()??, n.next()??];
        n.next().is_none().then_some(v)
    };
    match package.split_once('@').map(|(name, version)| (name, parse(version))) {
        Some((name, Some(v))) => (name, Some(v)),
        _ => (package, None),
    }
}

pub(crate) fn line(v: [u32; 3]) -> (usize, u32) {
    let i = v.iter().position(|&x| x != 0).unwrap_or(2);
    (i, v[i])
}

pub(crate) fn line_of(package: &str) -> (&str, Option<(usize, u32)>) {
    let (name, version) = split(package);
    (name, version.map(line))
}

impl NodeKind {
    /// Whether this is a primitive kind, `bool` through `string`.
    pub fn is_primitive(self) -> bool {
        self <= NodeKind::String
    }

    /// Whether the values of this kind are text: a `string` or a trusted type.
    pub fn is_text(self) -> bool {
        matches!(self, NodeKind::String | NodeKind::Trusted)
    }

    /// Whether a value of this kind passes in a call as an
    /// [`Arg::Scalar`](crate::link::Arg::Scalar).
    pub fn is_scalar(self) -> bool {
        self <= NodeKind::Char || matches!(self, NodeKind::Enum | NodeKind::Flags)
    }

    /// Whether this kind has values. Only `rule`, `sink`, `source`, `interface` and `world` do not.
    pub fn is_type(self) -> bool {
        !matches!(self, NodeKind::Rule | NodeKind::Sink | NodeKind::Source | NodeKind::Interface | NodeKind::World)
    }
}

impl From<crate::formats::meta::Kind> for NodeKind {
    fn from(k: crate::formats::meta::Kind) -> NodeKind {
        NodeKind::from_disc(k as u32).expect("a kind is a node kind")
    }
}

impl crate::formats::meta::Kind {
    /// Whether this is a primitive kind, `bool` through `string`.
    pub fn is_primitive(self) -> bool {
        NodeKind::from(self).is_primitive()
    }
}
