use crate::cel::functions::StdFn;
use alloc::{string::String, vec, vec::Vec};

#[derive(Clone, Debug)]
pub(crate) struct Expr {
    pub(crate) nodes: Vec<Node>,
    pub(crate) root: NodeRef,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct NodeRef(pub(crate) u32);

impl core::ops::Index<NodeRef> for Expr {
    type Output = Node;

    fn index(&self, r: NodeRef) -> &Node {
        &self.nodes[r.0 as usize]
    }
}

impl Expr {
    pub(crate) fn root(&self) -> &Node {
        &self[self.root]
    }

    pub(crate) fn fold_names(&mut self, is: impl Fn(&str) -> bool) {
        let mut bound: Vec<(String, Option<usize>)> = Vec::new();
        let mut work = vec![(self.root, None)];
        while let Some((r, b)) = work.pop() {
            let e = &self[r];
            if let (ExprKind::Select { .. }, Some(name)) = (&e.kind, qualified_name(&self.nodes, e)) {
                let root = name.split('.').next().expect("a name");
                let mut at = b;
                while let Some(i) = at.filter(|&i: &usize| bound[i].0 != root) {
                    at = bound[i].1;
                }
                if at.is_none() && is(&name) {
                    self.nodes[r.0 as usize].kind = ExprKind::Ident(name);
                    continue;
                }
            }
            match &self[r].kind {
                ExprKind::Lit(_) | ExprKind::Ident(_) => {}
                ExprKind::Select { operand, .. } => work.push((*operand, b)),
                ExprKind::Call { target, args, .. } => work.extend(target.iter().chain(args).map(|x| (*x, b))),
                ExprKind::List(elems) => work.extend(elems.iter().map(|x| (x.node, b))),
                ExprKind::Map(entries) => work.extend(entries.iter().flat_map(|en| [(en.key, b), (en.value, b)])),
                ExprKind::Comprehension { var, range, init, cond, step, result, .. } => {
                    work.extend([(*range, b), (*init, b)]);
                    bound.push((var.clone(), b));
                    let inner = Some(bound.len() - 1);
                    work.extend([cond, step, result].map(|x| (*x, inner)));
                }
            }
        }
    }
}

pub(crate) fn qualified_name<'a>(nodes: &'a [Node], mut e: &'a Node) -> Option<String> {
    let mut parts = Vec::new();
    loop {
        match &e.kind {
            ExprKind::Ident(name) => {
                parts.push(name.as_str());
                break;
            }
            ExprKind::Select { operand, field, optional: false, test: false } => {
                parts.push(field);
                e = &nodes[operand.0 as usize];
            }
            _ => return None,
        }
    }
    parts.reverse();
    Some(parts.join("."))
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub(crate) id: u32,
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) kind: ExprKind,
}

#[derive(Clone, Debug)]
pub(crate) enum ExprKind {
    Lit(Lit),
    Ident(String),
    Select {
        operand: NodeRef,
        field: String,
        optional: bool,
        test: bool,
    },
    Call {
        target: Option<NodeRef>,
        func: Callee,
        args: Vec<NodeRef>,
    },
    List(Vec<ListElem>),
    Map(Vec<MapEntry>),
    Comprehension {
        macro_: Macro,
        var: String,
        range: NodeRef,
        init: NodeRef,
        cond: NodeRef,
        step: NodeRef,
        result: NodeRef,
    },
}

#[derive(Clone, Debug)]
pub(crate) enum Callee {
    Std(StdFn),
    Declared(u32),
    Undeclared(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Macro {
    All,
    Exists,
    ExistsOne,
    Map,
    MapFilter,
    Filter,
}

impl Macro {
    pub(crate) fn parts(self, e: &Expr, step: NodeRef) -> (Option<&Node>, Option<&Node>) {
        let arg = |r: NodeRef, i: usize| match &e[r].kind {
            ExprKind::Call { args, .. } => args.get(i).copied(),
            _ => None,
        };
        let appended = |step: NodeRef| match &e[arg(step, 1)?].kind {
            ExprKind::List(elems) => elems.first().map(|x| &e[x.node]),
            _ => None,
        };
        match self {
            Macro::All | Macro::Exists => (arg(step, 1).map(|r| &e[r]), None),
            Macro::ExistsOne => (arg(step, 0).map(|r| &e[r]), None),
            Macro::Map => (None, appended(step)),
            Macro::MapFilter | Macro::Filter => (arg(step, 0).map(|r| &e[r]), arg(step, 1).and_then(appended)),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ListElem {
    pub(crate) node: NodeRef,
    pub(crate) optional: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct MapEntry {
    pub(crate) key: NodeRef,
    pub(crate) value: NodeRef,
    pub(crate) optional: bool,
}

/// The value of a literal.
#[derive(Clone, Debug, PartialEq)]
pub enum Lit {
    Bool(bool),
    Int(i64),
    Uint(u64),
    Double(f64),
    /// A `string`, with its escapes resolved.
    String(String),
}
