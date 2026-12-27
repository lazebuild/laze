use super::{space, Sizes, Slot, VERSION};
use crate::heap::{self, Heap};
use crate::node::{Base, LayoutNode};
use crate::{Linked, Package, Text, Type};
use alloc::vec::Vec;
use core::alloc::AllocError;
use core::fmt;

/// Why a program does not load, as a message for a person. The file does not hold a program, the
/// program has another version or links a schema that is not given, or the heap refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadError(pub Text);

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::error::Error for LoadError {}

impl From<AllocError> for LoadError {
    fn from(_: AllocError) -> LoadError {
        LoadError("the heap has no room for the program".into())
    }
}

#[derive(Clone)]
pub(crate) struct Schemas<'a> {
    packages: Vec<Package<'a>, Heap>,
    linked: Vec<&'a Linked<'a>, Heap>,
    base: Vec<u32, Heap>,
    owner: Vec<u32, Heap>,
    /// The place of each schema, in the order of their hashes.
    by_hash: Vec<u32, Heap>,
}

impl<'a> Schemas<'a> {
    pub(crate) fn new(roots: &[Package<'a>], heap: Heap) -> Result<Schemas<'a>, AllocError> {
        let mut s = Schemas {
            packages: Vec::new_in(heap),
            linked: Vec::new_in(heap),
            base: Vec::new_in(heap),
            owner: Vec::new_in(heap),
            by_hash: Vec::new_in(heap),
        };
        let (mut seen, mut work) = (Vec::new_in(heap), Vec::new_in(heap));
        for &root in roots {
            seen.clear();
            heap::extend(&mut seen, core::iter::repeat_n(false, root.schemas.len()))?;
            heap::extend(&mut work, [root])?;
            while let Some(p) = work.pop() {
                let l = p.linked();
                if core::mem::replace(&mut seen[p.schema as usize], true) {
                    continue;
                }
                let Err(at) = s.search(l.hash) else { continue };
                let k = s.linked.len() as u32;
                heap::extend(&mut s.by_hash, [k])?;
                s.by_hash[at..].rotate_right(1);
                heap::extend(&mut s.packages, [p])?;
                heap::extend(&mut s.linked, [l])?;
                heap::extend(&mut s.base, [s.owner.len() as u32])?;
                heap::extend(&mut s.owner, core::iter::repeat_n(k, l.count() as usize))?;
                heap::extend(&mut work, l.imports.iter().rev().map(|&schema| Package { schema, ..p }))?;
            }
        }
        Ok(s)
    }

    /// Where in `by_hash` the schema `hash` is, or where it would be.
    fn search(&self, hash: &str) -> Result<usize, usize> {
        self.by_hash.binary_search_by(|&k| self.linked[k as usize].hash.cmp(hash))
    }

    fn heap(&self) -> Heap {
        *self.linked.allocator()
    }

    pub(crate) fn check(&self) -> Result<(), LoadError> {
        let fail = |message: fmt::Arguments<'_>| LoadError(Text::new_in(message, self.heap()));
        for l in &self.linked {
            let version = l.program.version();
            if version != VERSION {
                return Err(fail(format_args!(
                    "the program of {} is of version {version}, and this runtime reads version {VERSION}: run laze gen on its schema again, with a laze that writes version {VERSION}",
                    l.hash
                )));
            }
            if let Some(h) = l.program.links().iter().find(|h| self.find(h.as_str()).is_none()) {
                return Err(fail(format_args!(
                    "the program of {} links the schema {}, which is not loaded: run laze gen again on its schema and on those it imports",
                    l.hash,
                    h.as_str()
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn list(&self) -> &[Package<'a>] {
        &self.packages
    }

    pub(crate) fn linked(&self, k: u32) -> &'a Linked<'a> {
        self.linked[k as usize]
    }

    pub(crate) fn count(&self) -> u32 {
        self.owner.len() as u32
    }

    pub(crate) fn find(&self, hash: &str) -> Option<u32> {
        self.search(hash).ok().map(|at| self.by_hash[at])
    }

    pub(crate) fn id(&self, t: Type<'_>) -> u32 {
        self.base[self.find(t.linked().hash).expect("a type of a loaded schema") as usize] + t.index
    }

    pub(crate) fn type_of(&self, g: u32) -> Type<'a> {
        self.packages[self.owner(g) as usize].at(self.index(g))
    }

    pub(crate) fn owner(&self, g: u32) -> u32 {
        self.owner[g as usize]
    }

    pub(crate) fn index(&self, g: u32) -> u32 {
        g - self.base[self.owner(g) as usize]
    }
}

pub(crate) struct Bundles<'a> {
    pub(crate) schemas: Schemas<'a>,
    globals: Vec<Global<'a>, Heap>,
}

#[derive(Clone, Copy)]
struct Global<'a> {
    node: LayoutNode<'a>,
    based_on: u32,
    data: u32,
}

impl<'a> Bundles<'a> {
    pub(crate) fn load(roots: &[Package<'a>], heap: Heap) -> Result<Bundles<'a>, LoadError> {
        let schemas = Schemas::new(roots, heap)?;
        schemas.check()?;
        Ok(Bundles::number(schemas)?)
    }

    pub(crate) fn number(schemas: Schemas<'a>) -> Result<Bundles<'a>, AllocError> {
        let n = schemas.count();
        let mut globals = heap::list(n as usize, schemas.heap())?;
        for (&p, &base) in schemas.packages.iter().zip(&schemas.base) {
            let l = p.linked();
            globals.extend((0..l.count()).map(|i| {
                let node = l.node(i);
                let based_on = match node.base() {
                    None => u32::MAX,
                    Some(Base::Local(to)) => base + to,
                    Some(Base::Import { from, decl }) => schemas.id(p.import(from).at(decl)),
                };
                Global { node, based_on, data: 0 }
            }));
        }
        let mut b = Bundles { schemas, globals };
        for g in 0..n {
            b.globals[g as usize].data = core::iter::successors(Some(g), |&g| b.base_of(g)).last().expect("itself");
        }
        Ok(b)
    }

    pub(crate) fn base_of(&self, g: u32) -> Option<u32> {
        Some(self.globals[g as usize].based_on).filter(|&t| t != u32::MAX)
    }

    pub(crate) fn deref(&self, g: u32) -> u32 {
        self.globals[g as usize].data
    }

    #[inline]
    pub(crate) fn node(&self, g: u32) -> LayoutNode<'a> {
        self.globals[g as usize].node
    }

    pub(crate) fn child(&self, g: u32, local: u32) -> u32 {
        self.deref(self.schemas.base[self.schemas.owner(g) as usize] + local)
    }

    pub(crate) fn elem(&self, g: u32) -> u32 {
        self.child(g, self.node(g).elem())
    }

    pub(crate) fn field(&self, g: u32, i: u32) -> (u32, u32) {
        let f = self.node(g).field(i);
        (self.child(g, f.ty), f.offset)
    }

    pub(crate) fn case(&self, g: u32, i: u32) -> Option<u32> {
        self.node(g).case(i).map(|c| self.child(g, c))
    }

    pub(crate) fn name(&self, g: u32, i: u32) -> Slot {
        let k = self.schemas.owner(g);
        let p = self.schemas.linked(k).program;
        constant(p.consts().get(p.nodes().get(self.schemas.index(g)).names() + i), space::PROGRAM + k as u64)
    }

    /// The func of the check of node `g`, if it has one, in the program of the node's schema
    /// (`spec/program.md` Checks).
    pub(crate) fn check(&self, g: u32) -> Option<u32> {
        self.schemas.linked(self.schemas.owner(g)).program.nodes().get(self.schemas.index(g)).check().get()
    }

    pub(crate) fn arena(&self, s: u64) -> &'a [u8] {
        self.schemas.linked((s - space::PROGRAM) as u32).program.0.mem
    }
}

#[inline]
fn constant(c: crate::formats::program::Constant<'_>, s: u64) -> Slot {
    use crate::formats::program::ConstantCase as C;
    match c.case() {
        C::Bool(b) => Slot::bool(b),
        C::Int(v) => Slot::int(v),
        C::Uint(v) => Slot::uint(v),
        C::Double(v) => Slot::double(v),
        C::String(x) => Slot::str(s, x.0.u32(0), x.0.u32(4)),
    }
}

/// A rule: its func, and its `n` arguments from `args` on in [`Bound::args`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct RuleCall {
    pub(crate) func: u32,
    pub(crate) args: u32,
    pub(crate) n: u32,
}

/// A check that code calls: the schema and the func, and the data node and size of the value to
/// check.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Callee {
    pub(crate) k: u32,
    pub(crate) func: u32,
    pub(crate) node: u32,
    pub(crate) size: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct Bound {
    pub(super) space: u64,
    pub(crate) types: Vec<u32, Heap>,
    pub(crate) checks: Vec<Callee, Heap>,
    pub(crate) rules: Vec<RuleCall, Heap>,
    pub(crate) args: Vec<Slot, Heap>,
    pub(super) consts: Vec<Slot, Heap>,
    /// The number of params of each host function.
    pub(crate) hosts: Vec<u32, Heap>,
    pub sizes: Sizes,
}

impl Bound {
    pub(crate) fn new(bundles: &Bundles<'_>, program: crate::formats::program::Program<'_>, own: Option<u32>, hosts: Vec<u32, Heap>) -> Result<Bound, AllocError> {
        let (schemas, heap) = (&bundles.schemas, bundles.schemas.heap());
        let links = heap::collect(program.links().iter().map(|h| schemas.find(h.as_str()).expect("a loaded program's links are loaded")), heap)?;
        let node = |link: u32, node: u32| {
            let k = match link {
                0 => own.expect("a bundle's own type"),
                l => links[l as usize - 1],
            };
            schemas.base[k as usize] + node
        };
        let types = heap::collect(program.types().iter().map(|t| bundles.deref(node(t.link(), t.node()))), heap)?;
        let checks = heap::collect(program.checks().iter().map(|t| {
            let g = node(t.link(), t.node());
            let func = bundles.check(g).expect("a check that code calls exists");
            let node = bundles.deref(g);
            Callee { k: schemas.owner(g), func, node, size: bundles.node(node).size() }
        }), heap)?;
        let l = program.sizes();
        let space = space::PROGRAM + own.unwrap_or(schemas.linked.len() as u32) as u64;
        let consts = heap::collect(program.consts().iter().map(|c| constant(c, space)), heap)?;
        let mut args = heap::list(program.rules().iter().map(|r| r.args().len() as usize).sum(), heap)?;
        let rules = heap::collect(program.rules().iter().map(|r| {
            let call = RuleCall { func: r.func(), args: args.len() as u32, n: r.args().len() };
            args.extend(r.args().iter().map(|c| consts[c as usize]));
            call
        }), heap)?;
        let sizes = Sizes { stack: l.stack(), locals: l.locals(), regex: l.regex() };
        Ok(Bound { space, types, checks, rules, args, consts, hosts, sizes })
    }
}
