use alloc::collections::BTreeSet;
use alloc::{format, string::String, vec, vec::Vec};

use super::fault::Fault;
use super::Code;
use super::nodes::{Base, Node};
use crate::cel::rules::{call, check_rule, param_kind};
use crate::formats::layout::NodeKind;
use crate::formats::meta::{self, Kind, RuleEntryCase, RuleType, Schema, TypeCase};
use crate::view::{List, View};
use crate::Package;

pub(super) fn check_declarations(doc: Schema<'_>) -> Result<(), Fault> {
    for d in doc.declarations() {
        let te = d.value();
        if let TypeCase::Rule(r) = te.case() {
            rule(te, r)?;
        }
    }
    Ok(())
}

pub(super) fn check_rules(doc: Schema<'_>, nodes: &[Node], ends: &[u32], imports: &[Package<'_>]) -> Result<(), Fault> {
    for n in nodes {
        let te = meta::Type(View::new(doc.0.mem().bytes(), n.expr));
        let entry = n.kind == NodeKind::Tuple && matches!(te.case(), TypeCase::Map(_));
        if entry || matches!(n.base, Some(Base::Import { .. })) {
            continue;
        }
        let kind = || Kind::from_disc(n.kind as u32).expect("a data kind");
        let mut ids = BTreeSet::new();
        for (i, e) in te.rules().into_iter().flatten().enumerate() {
            let code = match e.case() {
                RuleEntryCase::Call(src) => match call(doc, |i| imports[i as usize].linked().schema, src.as_str(), kind()) {
                    Ok(_) => continue,
                    Err(code) => code,
                },
                RuleEntryCase::Inline(r) if !ids.insert(r.id().as_str()) => Code::DuplicateRuleId,
                RuleEntryCase::Inline(_) => continue,
            };
            return Err(Fault::new(code, te, &format!("/$rules/{i}")));
        }
        if n.kind == NodeKind::Map && n.base.is_none() {
            let key = nodes[n.elem as usize].fields[0].ty;
            let key = nodes[ends[key as usize] as usize].kind;
            if !key.is_primitive() || matches!(key, NodeKind::F32 | NodeKind::F64) {
                return Err(Fault::new(Code::MapKey, te, "/key"));
            }
        }
    }
    Ok(())
}

fn rule(te: meta::Type<'_>, r: RuleType<'_>) -> Result<(), Fault> {
    let params: Vec<_> = r.params().get().into_iter().flatten().map(|p| (p.name().as_str(), param_kind(p.type_()))).collect();
    let overloads: Vec<(List<'_, Kind>, &str, String)> = match r.overloads().get() {
        Some(os) => os.iter().zip(0..).map(|(o, i)| (o.of(), o.expression().as_str(), format!("/overloads/{i}"))).collect(),
        None => vec![(r.of().get().expect("rule.form"), r.expression().get().expect("rule.form").as_str(), String::new())],
    };
    for (of, expression, at) in overloads {
        for k in of {
            check_rule(k, &params, expression)
                .map_err(|e| Fault::new(Code::BadExpression, te, &format!("{at}/expression")).because(e))?;
        }
    }
    Ok(())
}
