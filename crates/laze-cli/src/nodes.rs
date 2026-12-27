use crate::generator;
use laze::formats::layout::{MemberKind, NodeBaseCase, NodeKind};
use laze::formats::meta::{self, TypeCase};
use laze::view::{Arena, Error, ListRef};
use laze::{Package, Type};
use alloc::{borrow::Cow, format, string::String, string::ToString, vec, vec::Vec};

/// Allocates a [`generator::Node`] for each node of the layout of `p`.
pub(crate) fn write(p: Package<'_>, a: &mut Arena) -> Result<ListRef<generator::Node<'static>>, Error> {
    let l = p.linked();
    let types = l.layout.types();
    let decls = l.schema.declarations().entries();
    let out = a.alloc_list::<generator::Node>(types.len())?;
    let stub = |n: u32| match types.get(n).base().map(|b| b.case()) {
        Some(NodeBaseCase::Import(p)) => Some(p),
        _ => None,
    };
    let ends: Vec<u32> = (0..types.len())
        .map(|mut end| {
            while let Some(NodeBaseCase::Alias(to) | NodeBaseCase::Refines(to)) = types.get(end).base().map(|b| b.case()) {
                end = to;
            }
            end
        })
        .collect();
    let next = |mut n: u32| loop {
        let node = types.get(n);
        n = match node.kind() {
            NodeKind::List | NodeKind::Option | NodeKind::Box => node.elem_ty(),
            NodeKind::Map => types.get(node.elem_ty()).fields().get(1).type_(),
            _ => return None,
        };
        n = ends[n as usize];
        if stub(n).is_some() {
            return None;
        }
        if n < decls.len() {
            let kind = types.get(n).kind();
            return matches!(kind, NodeKind::List | NodeKind::Option | NodeKind::Box | NodeKind::Map).then_some(n);
        }
    };
    let to: Vec<Option<u32>> = (0..decls.len()).map(|i| types.get(i).base().is_none().then(|| next(i)).flatten()).collect();
    let (mut walked, mut loops) = (vec![false; to.len()], vec![false; to.len()]);
    for start in 0..to.len() {
        let mut walk = Vec::new();
        let mut at = Some(start as u32);
        while let Some(i) = at.filter(|&i| !walked[i as usize]) {
            walked[i as usize] = true;
            walk.push(i);
            at = to[i as usize];
        }
        if let Some(k) = at.and_then(|i| walk.iter().position(|&w| w == i)) {
            walk[k..].iter().for_each(|&w| loops[w as usize] = true);
        }
    }
    for i in 0..types.len() {
        let t = p.at(i);
        let passes = !matches!(t.node().kind(), NodeKind::Rule | NodeKind::Interface | NodeKind::World);
        let arg = a.alloc_str(if passes { t.arg_kind().name() } else { "" })?;
        let target = stub(i).map(|s| {
            let from = p.import(s.from()).linked().schema.declarations();
            a.alloc_str(from.entries().get(s.decl()).key().as_str())
        });
        let target = target.transpose()?;
        let mut m = a.at(out.at(i));
        m.set_index(i);
        m.set_end(ends[i as usize]);
        m.set_arg(arg);
        let data = t.deref().node();
        m.set_len(if data.kind() == NodeKind::List { data.len() } else { 0 });
        m.set_loops(loops.get(i as usize).is_some_and(|&l| l));
        if let Some(target) = target {
            m.set_target(target);
        }
    }
    let mut reached = vec![false; types.len() as usize];
    let mut work: Vec<(u32, String)> = (0..).zip(decls.iter().map(|d| d.key().to_string())).collect();
    work.reverse();
    while let Some((i, path)) = work.pop() {
        if core::mem::replace(&mut reached[i as usize], true) {
            continue;
        }
        let t = p.at(i);
        let (node, members) = (t.node(), members(t));
        let path_ref = a.alloc_str(&path)?;
        let doc = a.alloc_str(t.expr().and_then(|x| x.doc()).map_or("", |d| d.as_str()))?;
        let names: Vec<&str> = members.iter().map(|(name, _)| &**name).collect();
        let names = a.alloc_strs(&names)?;
        let docs: Vec<&str> = members.iter().map(|&(_, doc)| doc).collect();
        let docs = a.alloc_strs(&docs)?;
        let mut m = a.at(out.at(i));
        m.set_path(path_ref);
        m.set_doc(doc);
        m.set_names(names);
        m.set_docs(docs);
        if node.base().is_some() {
            continue;
        }
        let member = |j: usize| format!("{path}.{}", members[j].0);
        let inner: Vec<(u32, String)> = match node.kind() {
            NodeKind::Record | NodeKind::Tuple => {
                node.fields().iter().enumerate().map(|(j, f)| (f.type_(), member(j))).collect()
            }
            NodeKind::Variant | NodeKind::Result => {
                node.cases().iter().enumerate().filter_map(|(j, c)| Some((c.get()?, member(j)))).collect()
            }
            NodeKind::List | NodeKind::Map => vec![(node.elem_ty(), format!("{path}[]"))],
            NodeKind::Option | NodeKind::Box => vec![(node.elem_ty(), path)],
            NodeKind::Interface => {
                let x = p.interface(&path).expect("an interface's declaration");
                let mut inner = Vec::new();
                for m in x.members() {
                    let at = format!("{path}.{}", m.name().as_str());
                    if m.kind() == MemberKind::Value {
                        inner.extend(m.type_().get().map(|t| (t, at)));
                        continue;
                    }
                    inner.extend(m.params().iter().map(|p| (p.type_(), format!("{at}.param.{}", p.name().as_str()))));
                    inner.extend(m.type_().get().map(|t| (t, format!("{at}.result"))));
                }
                inner
            }
            _ => Vec::new(),
        };
        if node.kind() == NodeKind::Map {
            a.at(out.at(node.elem_ty())).set_entry(true);
        }
        work.extend(inner.into_iter().rev().filter(|&(n, _)| n >= decls.len() && stub(n).is_none()));
    }
    Ok(out)
}

fn members<'a>(t: Type<'a>) -> Vec<(Cow<'a, str>, &'a str)> {
    let doc = |x: Option<meta::Type<'a>>| x.and_then(|x| x.doc()).map_or("", |d| d.as_str());
    let node = t.node();
    if node.kind() != NodeKind::Tuple || node.base().is_some() {
        return t.members().map(|(name, x)| (name.into(), doc(x))).collect();
    }
    let items = match t.expr().map(|x| x.case()) {
        Some(TypeCase::Tuple(x)) => Some(x.items()),
        _ => None,
    };
    (0..node.fields().len()).map(|i| (i.to_string().into(), doc(items.map(|x| x.get(i))))).collect()
}
