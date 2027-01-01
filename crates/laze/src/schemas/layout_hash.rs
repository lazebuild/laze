use alloc::{format, string::String, vec, vec::Vec};
use core::fmt::Write as _;

use super::nodes::{Base, Node, NONE};
use super::hash::hex;
use crate::formats::layout::NodeKind as Kind;
use crate::formats::meta::{Type, TypeCase};
use super::sha::sha256;
use crate::linked::line_of;
use crate::formats::meta::Schema;
use crate::view::View;
use crate::Package;

const UNNUMBERED: u32 = u32::MAX;

struct Hasher<'a> {
    mem: &'a [u8],
    nodes: &'a [Node],
    ends: &'a [u32],
    hashes: Vec<Option<[u8; 32]>>,
    num: Vec<u32>,
    cycle: Vec<u32>,
    text: String,
}

/// The word of the trusted type at node `t`, which is a declaration or an import stub
/// (`spec/layout.md` Trusted words).
pub(super) fn trusted_word(doc: Schema<'_>, nodes: &[Node], imports: &[Package<'_>], t: u32) -> String {
    let (package, name) = match nodes[t as usize].base {
        Some(Base::Import { from, decl }) => {
            let l = imports[from as usize].linked();
            (l.package(), l.schema.declarations().entries().get(decl).key().as_str())
        }
        _ => (doc.package().as_str(), doc.declarations().entries().get(t).key().as_str()),
    };
    // `example:sql@2.4.1` becomes `example:sql@2`, and `example:sql@0.3.1` becomes
    // `example:sql@0.3`.
    match line_of(package) {
        (pkg, None) => format!("trusted {pkg}#{name}"),
        (pkg, Some((i, v))) => format!("trusted {pkg}@{}{v}#{name}", "0.".repeat(i)),
    }
}

pub(super) fn layout_hashes(doc: Schema<'_>, nodes: &[Node], ends: &[u32], roots: &[u32], imports: &[Package<'_>]) -> Vec<Option<[u8; 32]>> {
    let hashes = nodes.iter().zip(0..).map(|(n, t)| match n.base {
        Some(Base::Import { from, decl }) => {
            let hash = imports[from as usize].linked().layout.hashes().get(decl);
            Some(hash.bytes().try_into().expect("32 bytes"))
        }
        None if n.kind == Kind::Trusted => Some(sha256(format!("layout 1\n{}\n", trusted_word(doc, nodes, imports, t)).as_bytes())),
        _ => None,
    });
    let mem = doc.0.mem().bytes();
    let mut h = Hasher {
        mem,
        nodes,
        ends,
        hashes: hashes.collect(),
        num: vec![UNNUMBERED; nodes.len()],
        cycle: Vec::new(),
        text: String::new(),
    };
    let (mut reached, mut low) = (vec![0u32; nodes.len()], vec![0u32; nodes.len()]);
    let (mut open, mut count): (Vec<u32>, u32) = (Vec::new(), 0);
    let mut path: Vec<(u32, usize)> = Vec::new();
    for &root in roots {
        let mut next = Some(ends[root as usize]).filter(|&t| nodes[t as usize].kind.is_type());
        loop {
            if let Some(t) = next {
                let i = t as usize;
                if h.hashes[i].is_none() && reached[i] == 0 {
                    count += 1;
                    (reached[i], low[i]) = (count, count);
                    open.push(t);
                    path.push((t, 0));
                } else if h.hashes[i].is_none() {
                    let (p, _) = path[path.len() - 1];
                    low[p as usize] = low[p as usize].min(reached[i]);
                }
            }
            let Some(top) = path.last_mut() else { break };
            let t = top.0;
            if let Some(p) = part(nodes, t, top.1) {
                top.1 += 1;
                next = (p != NONE).then(|| ends[p as usize]).filter(|&p| !nodes[p as usize].kind.is_primitive());
                continue;
            }
            next = None;
            path.pop();
            if let Some(&(p, _)) = path.last() {
                low[p as usize] = low[p as usize].min(low[t as usize]);
            }
            if low[t as usize] == reached[t as usize] {
                let at = open.iter().rposition(|&x| x == t).expect("an open node");
                h.hash(&open[at..]);
                open.truncate(at);
            }
        }
    }
    h.hashes
}

pub(super) fn decl_hashes(nodes: &[Node], ends: &[u32], hashes: &[Option<[u8; 32]>], decls: u32) -> Vec<[u8; 32]> {
    let hash = |i: usize| if nodes[i].kind.is_type() { hashes[ends[i] as usize].expect("a hashed type") } else { [0; 32] };
    (0..decls as usize).map(hash).collect()
}

fn part(nodes: &[Node], t: u32, i: usize) -> Option<u32> {
    let n = &nodes[t as usize];
    let field = |n: &Node| n.fields.get(i).map(|f| f.ty);
    match n.kind {
        Kind::List | Kind::Option | Kind::Box => (i == 0).then_some(n.elem),
        Kind::Map => field(&nodes[n.elem as usize]),
        Kind::Record | Kind::Tuple => field(n),
        Kind::Variant | Kind::Result => n.cases.get(i).copied(),
        _ => None,
    }
}

impl Hasher<'_> {
    fn hash(&mut self, types: &[u32]) {
        let first = *types.iter().min().expect("a type");
        self.text.clear();
        self.text.push_str("layout 1\n");
        self.cycle.clear();
        self.cycle.push(first);
        self.num[first as usize] = 0;
        let (mut i, mut cyclic) = (0, false);
        while let Some(&t) = self.cycle.get(i) {
            cyclic |= self.line(t);
            i += 1;
        }
        debug_assert_eq!(self.cycle.len(), types.len(), "a cycle's types reach each other");
        let sum = sha256(self.text.as_bytes());
        for (n, &t) in self.cycle.iter().enumerate() {
            let hash = if cyclic { sha256(format!("{} {n}\n", hex(&sum)).as_bytes()) } else { sum };
            self.hashes[t as usize] = Some(hash);
        }
    }

    fn line(&mut self, t: u32) -> bool {
        let (nodes, n) = (self.nodes, &self.nodes[t as usize]);
        self.text.push_str(n.kind.name());
        if n.kind == Kind::List && n.len > 0 {
            _ = write!(self.text, " {}", n.len);
        }
        let x = Type(View::new(self.mem, n.expr));
        let names: Vec<&str> = match x.case() {
            TypeCase::Record(x) => x.fields().iter().map(|f| f.name().as_str()).collect(),
            TypeCase::Variant(x) => x.cases().iter().map(|c| c.name().as_str()).collect(),
            TypeCase::Result(_) => vec!["ok", "error"],
            TypeCase::Enum(x) => x.cases().iter().map(|s| s.as_str()).collect(),
            TypeCase::Flags(x) => x.flags().iter().map(|s| s.as_str()).collect(),
            _ => Vec::new(),
        };
        let mut cyclic = false;
        for i in 0.. {
            let part = part(nodes, t, i);
            if part.is_none() && i >= names.len() {
                break;
            }
            self.text.push(' ');
            if let Some(name) = names.get(i) {
                self.text.push_str(name);
            }
            let Some(p) = part.filter(|&p| p != NONE) else { continue };
            if !names.is_empty() {
                self.text.push(':');
            }
            let p = self.ends[p as usize] as usize;
            if nodes[p].kind.is_primitive() {
                self.text.push_str(nodes[p].kind.name());
            } else if let Some(hash) = &self.hashes[p] {
                self.text.push_str(&hex(hash));
            } else {
                cyclic = true;
                if self.num[p] == UNNUMBERED {
                    self.num[p] = self.cycle.len() as u32;
                    self.cycle.push(p as u32);
                }
                _ = write!(self.text, "@{}", self.num[p]);
            }
        }
        self.text.push('\n');
        cyclic
    }
}
