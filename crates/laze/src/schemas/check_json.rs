use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use super::fault::{key_path, Fault};
use super::Code;
use super::make_json::{entries, json_class, unbox_type};
use crate::formats::layout::NodeKind;
use crate::formats::meta::{RecordField, TypeCase as C};
use crate::expr::JSON_REST;
use crate::{Package, Type};

pub(super) fn check_json(package: Package<'_>) -> Result<(), Fault> {
    let mut members: BTreeMap<(u32, u32), BTreeMap<&str, Type<'_>>> = BTreeMap::new();
    for index in 0..package.linked().count() {
        let t = package.at(index);
        if t.node().base().is_some() {
            continue;
        }
        let Some(te) = t.expr() else { continue };
        let fail = |code, key: &str| Err(Fault::new(code, te, &key_path(key)));
        match te.case() {
            C::Record(_) => {
                let mut seen = BTreeSet::new();
                for (name, key, ty) in fields(t) {
                    if !seen.insert(key) {
                        return fail(Code::DuplicateJsonName, name);
                    }
                    if key == JSON_REST && !takes_rest(unbox_type(ty)) {
                        return fail(Code::RestType, name);
                    }
                }
            }
            C::Variant(v) => {
                let mut seen = BTreeSet::new();
                for c in v.cases() {
                    let key = c.type_().get().and_then(|x| x.json_name()).unwrap_or(c.name());
                    if !seen.insert(key.as_str()) {
                        return fail(Code::DuplicateJsonName, c.name().as_str());
                    }
                }
                let Some(j) = v.json().get() else { continue };
                let payloads = t.node().cases();
                let cases = v.cases().iter().zip(payloads.iter()).map(|(c, p)| (c.name(), p.get()));
                if let Some(tag) = j.tag().get() {
                    for (name, payload) in cases {
                        let payload = payload.map(|p| unbox_type(t.at(p)));
                        let member = payload.and_then(|p| {
                            let members = members.entry((p.schema, p.index));
                            let of = members.or_insert_with(|| fields(p).into_iter().map(|f| (f.1, f.2)).collect());
                            of.get(tag.as_str()).copied()
                        });
                        let ok = if j.fallback().get() == Some(name) {
                            member.is_some_and(|m| unbox_type(m).node().kind() == NodeKind::String)
                        } else {
                            member.is_none() && payload.is_none_or(|p| p.node().kind() == NodeKind::Record)
                        };
                        if !ok {
                            return fail(Code::TagType, name.as_str());
                        }
                    }
                } else if j.untagged().get() == Some(true) {
                    let mut seen = [false; 6];
                    for (name, payload) in cases {
                        match json_class(package, payload) {
                            Some(c) if !seen[c] => seen[c] = true,
                            _ => return fail(Code::UntaggedType, name.as_str()),
                        }
                    }
                }
            }
            C::List(l) => {
                let elem = t.at(t.node().elem_ty());
                if entries(te) && !is_entry(unbox_type(elem)) {
                    return fail(Code::EntriesType, "$json");
                }
                let base64 = l.json().get().is_some_and(|j| j.base64().get().is_some());
                if base64 && elem.deref().node().kind() != NodeKind::U8 {
                    return fail(Code::Base64Type, "$json");
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn takes_rest(t: Type<'_>) -> bool {
    match t.node().kind() {
        NodeKind::Map => {
            let entry = t.at(t.node().elem_ty());
            t.at(entry.node().fields().get(0).type_()).deref().node().kind() == NodeKind::String
        }
        NodeKind::List => t.expr().is_some_and(entries),
        _ => false,
    }
}

fn is_entry(t: Type<'_>) -> bool {
    let fs = fields(t);
    fs.len() == 2 && fs.iter().all(|f| f.1 == f.0) && unbox_type(fs[0].2).node().kind() == NodeKind::String
}

fn fields<'a>(t: Type<'a>) -> Vec<(&'a str, &'a str, Type<'a>)> {
    let Some(C::Record(r)) = t.expr().map(|x| x.case()) else {
        return Vec::new();
    };
    let json_name = |f: RecordField<'a>| f.type_().json_name().unwrap_or(f.name()).as_str();
    let tys = t.node().fields();
    r.fields().iter().zip(tys.iter()).map(|(f, x)| (f.name().as_str(), json_name(f), t.at(x.type_()))).collect()
}
