use super::{space, Sizes, Slot, VERSION};
use crate::node::{Base, LayoutNode};
use crate::{Linked, Package, Type};
use alloc::collections::BTreeMap;
use alloc::{format, string::String, vec, vec::Vec};
use core::fmt;

/// Why a program does not load, as a message for a person: its version is another, it links a
/// schema that is not given, or the file does not hold a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadError(pub String);

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::error::Error for LoadError {}

#[derive(Clone, Default)]
pub(crate) struct Schemas<'a> {
    packages: Vec<Package<'a>>,
    linked: Vec<&'a Linked<'a>>,
    base: Vec<u32>,
    owner: Vec<u32>,
    by_hash: BTreeMap<&'a str, u32>,
}

impl<'a> Schemas<'a> {
    pub(crate) fn new(roots: &[Package<'a>]) -> Schemas<'a> {
        let mut s = Schemas::default();
        for &root in roots {
            let mut seen = vec![false; root.schemas.len()];
            let mut work = vec![root];
            while let Some(p) = work.pop() {
                let l = p.linked();
                if core::mem::replace(&mut seen[p.schema as usize], true) || s.by_hash.contains_key(l.hash) {
                    continue;
                }
                let k = s.linked.len() as u32;
                s.by_hash.insert(l.hash, k);
                s.packages.push(p);
                s.linked.push(l);
                s.base.push(s.owner.len() as u32);
                s.owner.resize(s.owner.len() + l.count() as usize, k);
                work.extend(l.imports.iter().rev().filter(|&&i| !seen[i as usize]).map(|&schema| Package { schema, ..p }));
            }
        }
        s
    }

    pub(crate) fn check(&self) -> Result<(), LoadError> {
        for l in &self.linked {
            let version = l.program.version();
            if version != VERSION {
                return Err(LoadError(format!(
                    "the program of {} is of version {version}, and this runtime reads version {VERSION}: run laze gen on its schema again, with a laze that writes version {VERSION}",
                    l.hash
                )));
            }
            if let Some(h) = l.program.links().iter().find(|h| self.find(h.as_str()).is_none()) {
                return Err(LoadError(format!(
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
        self.by_hash.get(hash).copied()
    }

    pub(crate) fn id(&self, t: Type<'_>) -> u32 {
        self.base[self.by_hash[t.linked().hash] as usize] + t.index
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
    globals: Vec<Global<'a>>,
}

#[derive(Clone, Copy)]
struct Global<'a> {
    node: LayoutNode<'a>,
    based_on: u32,
    data: u32,
}

impl<'a> Bundles<'a> {
    pub(crate) fn load(roots: &[Package<'a>]) -> Result<Bundles<'a>, LoadError> {
        let schemas = Schemas::new(roots);
        schemas.check()?;
        Ok(Bundles::number(schemas))
    }

    pub(crate) fn number(schemas: Schemas<'a>) -> Bundles<'a> {
        let n = schemas.count();
        let mut globals = Vec::with_capacity(n as usize);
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
        b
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
        self.schemas.linked((s - space::PROGRAM) as u32).program.0.mem().bytes()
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
    pub(crate) types: Vec<u32>,
    pub(crate) checks: Vec<Callee>,
    pub(crate) rules: Vec<RuleCall>,
    pub(crate) args: Vec<Slot>,
    pub(super) consts: Vec<Slot>,
    /// The number of params of each host function.
    pub(crate) hosts: Vec<u32>,
    pub sizes: Sizes,
}

impl Bound {
    pub(crate) fn new(bundles: &Bundles<'_>, program: crate::formats::program::Program<'_>, own: Option<u32>, hosts: Vec<u32>) -> Bound {
        let links: Vec<u32> =
            program.links().iter().map(|h| bundles.schemas.find(h.as_str()).expect("a loaded program's links are loaded")).collect();
        let types: Vec<u32> = program
            .types()
            .iter()
            .map(|t| {
                let k = match t.link() {
                    0 => own.expect("a bundle's own type"),
                    l => links[l as usize - 1],
                };
                bundles.deref(bundles.schemas.base[k as usize] + t.node())
            })
            .collect();
        let checks = program
            .checks()
            .iter()
            .map(|t| {
                let k = match t.link() {
                    0 => own.expect("a bundle's own type"),
                    l => links[l as usize - 1],
                };
                let g = bundles.schemas.base[k as usize] + t.node();
                let func = bundles.check(g).expect("a check that code calls exists");
                let node = bundles.deref(g);
                Callee { k: bundles.schemas.owner(g), func, node, size: bundles.node(node).size() }
            })
            .collect();
        let l = program.sizes();
        let space = space::PROGRAM + own.unwrap_or(bundles.schemas.linked.len() as u32) as u64;
        let consts: Vec<Slot> = program.consts().iter().map(|c| constant(c, space)).collect();
        let args: Vec<Slot> = program.rules().iter().flat_map(|r| r.args().iter()).map(|c| consts[c as usize]).collect();
        let mut at = 0;
        let rules = program
            .rules()
            .iter()
            .map(|r| {
                let call = RuleCall { func: r.func(), args: at, n: r.args().len() };
                at += call.n;
                call
            })
            .collect();
        let sizes = Sizes { stack: l.stack(), locals: l.locals(), regex: l.regex() };
        Bound {
            space,
            types,
            checks,
            rules,
            args,
            consts,
            hosts,
            sizes,
        }
    }
}
