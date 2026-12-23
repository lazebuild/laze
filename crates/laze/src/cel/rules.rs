use crate::cel::ast::Lit;
use crate::cel::call::{arg_value, parse_call};
use crate::cel::check::lit_type;
use crate::cel::infer::{TypeId, Types};
use crate::cel::lower::{self, Arg, Builder, Emitter, Node, Var, MAX_PROGRAM};
use Arg::Imm;
use crate::cel::scope::Fields;
use crate::cel::{Error, Scope};
use crate::formats::layout::{NodeBaseCase, NodeKind as Kind, NodeShapeCase};
use crate::formats::meta::{self, RuleEntryCase, Schema, TypeCase};
use crate::formats::program::Opcode;
use crate::schemas::fault::Fault;
use crate::schemas::Code;
use crate::view::{List, Str};
use crate::{Package, Type};
use alloc::collections::btree_map::{BTreeMap, Entry};
use alloc::{format, vec, vec::Vec};

/// A rule of a type.
#[derive(Clone, Debug)]
pub struct Rule<'s> {
    /// The id of the rule.
    pub id: Str<'s>,
    pub message: Option<Str<'s>>,
    /// The CEL expression, which is true for a value that keeps the rule.
    pub expression: Str<'s>,
    /// The arguments of a rule call by param name. Empty for a rule written in place.
    pub args: Vec<(Str<'s>, Lit)>,
}

/// The rules written on the type expression of `t`, in order. The base of a refinement has rules of
/// its own, which run before these.
///
/// # Panics
///
/// If a rule call does not resolve. In a compiled schema every call does.
pub fn rules_of<'s>(t: Type<'s>) -> impl Iterator<Item = Rule<'s>> {
    let list = t.expr().and_then(|x| x.rules());
    list.into_iter().flatten().map(move |e| match e.case() {
        RuleEntryCase::Inline(r) => {
            Rule { id: r.id(), message: r.message().get(), expression: r.expression(), args: Vec::new() }
        }
        RuleEntryCase::Call(src) => {
            let kind = meta::Kind::from_disc(t.node().kind() as u32).expect("a data kind");
            let p = t.package();
            call(p.linked().schema, |i| p.import(i).linked().schema, src.as_str(), kind).expect("a checked rule call")
        }
    })
}

pub(crate) fn call<'s>(doc: Schema<'s>, import: impl Fn(u32) -> Schema<'s>, src: &str, kind: meta::Kind) -> Result<Rule<'s>, Code> {
    let (alias, name, args) = parse_call(src).ok_or(Code::BadCall)?;
    let (mut decls, mut not_rule) = (doc.declarations(), Code::NotRule);
    if let Some(alias) = alias {
        let i = doc.uses().get().and_then(|m| m.find(&alias).ok()).ok_or(Code::UnknownImport)?;
        decls = import(i).declarations();
    } else if decls.get(&name).is_none() {
        (decls, not_rule) = (meta::SCHEMAS[0].schema.declarations(), Code::UnknownRule);
    }
    let decl = decls.entries().get(decls.find(&name).map_err(|_| Code::UnknownRule)?);
    let meta::TypeCase::Rule(r) = decl.value().case() else { return Err(not_rule) };
    let params = r.params().get();
    if params.map_or(0, |ps| ps.len()) as usize != args.len() {
        return Err(Code::ArgCount);
    }
    let has = |of: List<'_, meta::Kind>| of.iter().any(|k| k == kind);
    let expression = match r.overloads().get() {
        Some(os) => os.iter().find(|o| has(o.of())).map(|o| o.expression()),
        None => r.of().get().filter(|&of| has(of)).and_then(|_| r.expression().get()),
    };
    let expression = expression.ok_or(Code::NoOverload)?;
    let args = params.into_iter().flatten().zip(&args);
    let args = args.map(|(p, a)| Some((p.name(), arg_value(param_kind(p.type_()), a)?)));
    let args = args.collect::<Option<_>>().ok_or(Code::BadArg)?;
    Ok(Rule { id: r.id().get().unwrap_or(decl.key()), message: r.message().get(), expression, args })
}

pub(crate) fn param_kind(p: meta::ParamKind) -> meta::Kind {
    match p {
        meta::ParamKind::String => meta::Kind::String,
        p => meta::Kind::from_disc(p as u32).expect("a param kind is a kind"),
    }
}

pub(crate) fn check_rule(kind: meta::Kind, params: &[(&str, meta::Kind)], expression: &str) -> Result<(), Error> {
    let scope = Scope::new(Default::default());
    let mut types = Types::default();
    let this = types.of_rule_kind(Kind::from(kind));
    let params: Vec<(&str, TypeId)> = params.iter().map(|&(n, k)| (n, types.of_rule_kind(Kind::from(k)))).collect();
    let mut b = Builder::new(&scope, None);
    lower(&scope, &mut types, &mut b, expression, this, &params, &mut Fields::default()).map(|_| ())
}

fn lower<'s>(
    scope: &Scope<'s>,
    types: &mut Types,
    b: &mut Builder<'_, 's>,
    expression: &str,
    this: TypeId,
    params: &[(&str, TypeId)],
    fields: &mut Fields<'s>,
) -> Result<(u32, Vec<bool>), Error> {
    let vars: Vec<(&str, TypeId)> = [("this", this)].into_iter().chain(params.iter().copied()).collect();
    let p = scope.check(types, expression, &vars, fields)?;
    if p.ty() != TypeId::BOOL {
        return Err(Error::whole(format!("expression is {}, not bool", types.name(scope, p.ty()))));
    }
    let names: Vec<(&str, Var)> = vars.iter().zip(0..).map(|(&(n, _), i)| (n, if i == 0 { Var::Local(i) } else { Var::Arg(i) })).collect();
    let (func, mut patterns) = b.lower(types, &p, &names)?;
    patterns.remove(0);
    Ok((func, patterns))
}

type Text<'a> = (&'a str, Vec<(&'a str, TypeId)>);

type FuncKey = (u32, TypeId);

pub(crate) fn compile(package: Package<'_>, file: &[u8]) -> Result<Vec<u8>, Fault> {
    compile_within(package, file, MAX_PROGRAM)
}

fn compile_within<'l>(package: Package<'l>, file: &[u8], max: u64) -> Result<Vec<u8>, Fault> {
    let linked = package.linked();
    let scope = Scope::for_rules(package);
    let mut b = Builder::new(&scope, Some(linked));
    b.max = max;
    let too_large = |t: Type<'_>| Fault::at(Code::TooLarge, t.node().expr());
    let decls = || (0..linked.count()).map(|index| package.at(index)).filter(|t| t.node().kind().is_type());
    let ruled = |t: Type<'_>| t.expr().and_then(|x| x.rules()).is_some_and(|r| !r.is_empty());
    let walk = walks(package, &ruled);
    let has_check = |t: Type<'_>| match t.linked().hash == linked.hash {
        true => walk[t.index as usize] && (t.node().base().is_none() || ruled(t)),
        false => t.linked().program.nodes().get(t.index).check().get().is_some(),
    };
    let target = |t: Type<'l>| core::iter::successors(Some(t), |t| t.base()).find(|&t| has_check(t));
    let mut nodes: Vec<Node> = (0..linked.count()).map(|_| Node::default()).collect();
    let mut fields = Fields::default();
    let mut types = Types::default();
    let mut funcs: BTreeMap<FuncKey, (u32, Vec<bool>)> = BTreeMap::new();
    let mut texts: BTreeMap<Text, u32> = BTreeMap::new();
    let mut reports: BTreeMap<(&str, &str), u32> = BTreeMap::new();
    // The numbers of the text of a rule and of its id and message, by the address of its
    // expression. The strings of a declared rule are then compared once, however many types call
    // it.
    let mut places: BTreeMap<*const u8, (u32, u32)> = BTreeMap::new();
    let mut rules: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for r in decls().filter(|&t| has_check(t)) {
        let chain: Vec<Type<'l>> = core::iter::successors(Some(r), |t| t.base()).collect();
        let mut e = Emitter::default();
        for &t in chain.iter().rev() {
            let rules = match rules.entry(scope.schemas.id(t)) {
                Entry::Occupied(own) => own.into_mut(),
                Entry::Vacant(own) => {
                    let te = t.expr();
                    let mut ids = Vec::new();
                    for (rule, i) in rules_of(t).zip(0..) {
                        let inline = matches!(te.and_then(|x| x.rules()).map(|r| r.get(i).case()), Some(RuleEntryCase::Inline(_)));
                        let fail = |e: Error| {
                            let te = te.expect("a type with rules has an expression");
                            Fault::new(Code::BadExpression, te, &format!("/$rules/{i}{}", if inline { "/expression" } else { "" })).because(e)
                        };
                        let this = match inline {
                            true => types.schema(&scope, t).ok_or_else(|| fail(Error::whole("type of this nests too deeply")))?,
                            // The code of a declared rule is the same for each type of a class, so
                            // types such as u8 and u32 share its funcs.
                            false => {
                                let this = types.of_rule_kind(t.node().kind());
                                types.class(this).widest().unwrap_or(this)
                            }
                        };
                        let params: Vec<(&str, TypeId)> = rule.args.iter().map(|(n, a)| (n.as_str(), lit_type(a))).collect();
                        let (id, message) = (rule.id, rule.message.filter(|m| !m.is_empty()).unwrap_or(rule.id));
                        let (text, report) = *places.entry(rule.expression.bytes().as_ptr()).or_insert_with(|| {
                            let (text, report) = (texts.len() as u32, reports.len() as u32);
                            let text = *texts.entry((rule.expression.as_str(), params.clone())).or_insert(text);
                            (text, *reports.entry((id.as_str(), message.as_str())).or_insert(report))
                        });
                        let (func, patterns) = &*match funcs.entry((text, this)) {
                            Entry::Occupied(f) => f.into_mut(),
                            Entry::Vacant(f) => {
                                let expression = rule.expression.as_str();
                                b.grow(expression.len() + params.iter().map(|p| p.0.len()).sum::<usize>());
                                let lowered = lower(&scope, &mut types, &mut b, expression, f.key().1, &params, &mut fields);
                                if b.full() {
                                    return Err(too_large(r));
                                }
                                f.insert(lowered.map_err(fail)?)
                            }
                        };
                        let mut args = Vec::with_capacity(rule.args.len());
                        for ((_, a), &pattern) in rule.args.iter().zip(patterns) {
                            let arg = match (a, pattern) {
                                (Lit::String(s), true) => {
                                    let re = b.pattern(s);
                                    if b.full() {
                                        return Err(too_large(r));
                                    }
                                    Lit::Uint(re.map_err(|m| fail(Error::whole(m)))? as u64)
                                }
                                _ => a.clone(),
                            };
                            args.push(b.constant(&arg));
                        }
                        ids.push(b.rule(report, lower::Rule { id, message, func: *func, args }));
                    }
                    own.insert(ids)
                }
            };
            for &r in &*rules {
                e.emit(Opcode::Rule, [Imm(r), Arg::None, Arg::None], 0);
            }
        }
        let d = r.deref();
        let n = d.node();
        match n.kind() {
            Kind::Record | Kind::Tuple => {
                let tuple = (n.kind() == Kind::Tuple) as u32;
                for (f, j) in n.fields().iter().zip(0..) {
                    if let Some(c) = target(d.at(f.type_())) {
                        e.emit(Opcode::Check, [Imm(b.check_ref(c)), Imm(j << 2 | tuple), Arg::None], 0);
                    }
                }
            }
            Kind::Option | Kind::Box => {
                if let Some(c) = target(d.at(n.elem_ty())) {
                    let place = if n.kind() == Kind::Option { 2 } else { 3 };
                    e.emit(Opcode::Check, [Imm(b.check_ref(c)), Imm(place), Arg::None], 0);
                }
            }
            Kind::Variant | Kind::Result => {
                let cases: Vec<u32> = n.cases().iter().map(|c| c.get().and_then(|p| target(d.at(p))).map_or(0, |c| b.check_ref(c) + 1)).collect();
                if cases.iter().any(|&c| c > 0) {
                    e.table(Opcode::CheckCase, cases.len() as u32 | (flat(d) as u32) << 23, &cases);
                }
            }
            Kind::List | Kind::Map => {
                if let Some(c) = target(d.at(n.elem_ty())) {
                    e.emit(Opcode::Each, [Imm(b.check_ref(c)), Imm(elem_step(d)), Arg::None], 0);
                }
            }
            _ => {}
        }
        let f = b.push_check(e.finish_check()).map_err(|_| too_large(r))?;
        if b.full() {
            return Err(too_large(r));
        }
        nodes[r.index as usize].check = Some(f);
    }
    for t in decls().filter(|t| t.node().base().is_none()) {
        let mut names = t.names().peekable();
        if names.peek().is_some() {
            nodes[t.index as usize].names = b.names(names);
        }
        if b.full() {
            return Err(too_large(t));
        }
    }
    b.nodes = nodes;
    b.finish(Some(file)).ok_or_else(|| Fault::at(Code::TooLarge, 0))
}

/// Whether a value of each node may break a rule, because the node, one that it refines or one
/// inside it has rules (`spec/program.md` Checks).
fn walks(package: Package<'_>, ruled: &impl Fn(Type<'_>) -> bool) -> Vec<bool> {
    let linked = package.linked();
    let n = linked.count() as usize;
    let mut above: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut marked = Vec::new();
    for (t, i) in linked.layout.types().iter().zip(0..) {
        match t.shape().case() {
            NodeShapeCase::Elem(e) => above[e.type_() as usize].push(i),
            NodeShapeCase::Record(f) => f.fields().iter().for_each(|f| above[f.type_() as usize].push(i)),
            NodeShapeCase::Variant(c) => c.cases().iter().filter_map(|c| c.get()).for_each(|c| above[c as usize].push(i)),
            NodeShapeCase::Leaf | NodeShapeCase::Labels(_) | NodeShapeCase::Base(_) => {}
        }
        let imported = match t.base().map(|b| b.case()) {
            Some(NodeBaseCase::Alias(to) | NodeBaseCase::Refines(to)) => {
                above[to as usize].push(i);
                false
            }
            Some(NodeBaseCase::Import(p)) => {
                let t = package.import(p.from()).at(p.decl());
                core::iter::successors(Some(t), |t| t.base()).any(|t| t.linked().program.nodes().get(t.index).check().get().is_some())
            }
            None => false,
        };
        if imported || ruled(package.at(i)) {
            marked.push(i);
        }
    }
    let mut walk = vec![false; n];
    while let Some(i) = marked.pop() {
        if !core::mem::replace(&mut walk[i as usize], true) {
            marked.append(&mut above[i as usize]);
        }
    }
    walk
}

/// Whether the case of a variant adds no step to a path (`spec/rules.md` Paths).
fn flat(d: Type<'_>) -> bool {
    let Some(TypeCase::Variant(v)) = d.expr().map(|x| x.case()) else { return false };
    v.json().get().is_some_and(|j| {
        j.tag().get().is_some() || j.fallback().get().is_some() || j.shorthand().get() == Some(true) || j.untagged().get() == Some(true)
    })
}

/// The step of `each` over a list or map: 0 for an index, 1 for a key, 2 for none (`spec/program.md`
/// Checks).
fn elem_step(d: Type<'_>) -> u32 {
    if d.node().kind() == Kind::Map {
        return 1;
    }
    let Some(TypeCase::List(l)) = d.expr().map(|x| x.case()) else { return 0 };
    match l.json().get() {
        Some(j) if j.entries().get() == Some(true) => 1,
        Some(j) if j.base64().get().is_some() => 2,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cel::Env;
    use crate::machine::check::{CheckError, Rules};
    use crate::link::Limit;
    use crate::view::View;
    use crate::{Budget, Limits};
    use crate::machine::{Bound, Machine, NoCalls, Run, Slot, Stop};

    #[test]
    fn patterns() {
        let check = |e: &str| check_rule(meta::Kind::String, &[("s", meta::Kind::String)], e).map_err(|e| e.offset);
        assert_eq!(check("this.matches(s)"), Ok(()));
        assert_eq!(check("this.matches(s) || this.endsWith(s)"), Err(33));
        assert_eq!(check("this.endsWith(s) || this.matches(s)"), Err(33));
        assert_eq!(check("this.matches(s + 'b')"), Err(13));
        assert_eq!(check("['a'].all(s, this.matches(s))"), Err(26));
        assert_eq!(check("this.matches('(')"), Err(13));
    }

    #[test]
    fn meta_rules() {
        let l = meta::PACKAGE;
        compile(l, &meta::BUNDLE[..l.linked().program.0.off as usize]).unwrap();
    }

    #[test]
    fn unchecked_types() {
        let l = crate::schemas::leak_link(
            br#"{"$schema":"laze:schema","$package":"example:case",
            "plain":{"$type":"list","of":"string"},
            "user":{"$type":"record","name":{"$type":"string","$rules":[{"id":"r","expression":"size(this) > 0"}]}}}"#);
        let check = |name: &str| l.linked().program.nodes().get(l.get(name).unwrap().index).check().get();
        assert!(check("plain").is_none() && check("user").is_some());
    }

    #[test]
    fn budget_of_value() {
        let doc = format!(
            r#"{{"$schema":"laze:schema","$package":"example:case","s":{{"$type":"string","$rules":[{{"id":"r","expression":"[this]{}[0] != ''"}}]}}}}"#,
            ".map(s, s + s)".repeat(21)
        );
        let l = crate::schemas::leak_link(doc.as_bytes());
        let r = Rules::new(l.get("s").unwrap()).unwrap();
        let check = |pad: u32| {
            let off = 8 + pad;
            let mut mem = vec![0; off as usize];
            mem.extend((off + 8).to_le_bytes());
            mem.extend(1u32.to_le_bytes());
            mem.push(b'x');
            mem.resize(mem.len() + pad as usize, 0);
            let mut vs = Vec::new();
            let r = r.check(&mut crate::view::Arena::new(), View { mem: &mem, off }, &mut |v| {
                vs.push(v.to_string());
                Ok(())
            }, Budget::Untrusted);
            (vs, r)
        };
        let want = check(0);
        assert!(matches!(want, (_, Err(CheckError::Limit { limit: Limit::Memory, .. }))), "{want:?}");
        assert_eq!(check(1 << 16), want);
    }

    fn unprogrammed(l: Package<'static>) -> &'static [u8] {
        &l.linked().schema.0.mem[..l.linked().program.0.off as usize]
    }

    #[test]
    fn program_past_max() {
        let l = crate::schemas::leak_link(
            br#"{"$schema":"laze:schema","$package":"example:case","a":{"$type":"string","$rules":["minLength(1)"]},
            "b":{"$type":"string","$rules":["minLength(1)"]},"c":{"$type":"record","x":"u8"}}"#);
        let mut errors: Vec<_> =
            (0..).map(|max| compile_within(l, unprogrammed(l), max)).map_while(Result::err).map(|e| (e.code, e.expr)).collect();
        errors.dedup();
        let at = |name: &str| (crate::schemas::Code::TooLarge, l.get(name).unwrap().node().expr());
        assert_eq!(errors, ["a", "b", "c"].map(at));
    }

    #[test]
    fn shared_funcs() {
        let l = crate::schemas::leak_link(
            br#"{"$schema":"laze:schema","$package":"example:case",
            "above":{"$type":"rule","params":{"n":"f64"},"of":["u8","u32","s64"],"expression":"this > n"},
            "a":{"$type":"u8","$rules":["above(0)","above(-0.0)","above(0)"]},
            "b":{"$type":"u32","$rules":["above(0)"]},
            "c":{"$type":"s64","$rules":["above(0)",{"id":"d","expression":"this > 0"}]}}"#);
        let funcs = |name: &str| -> Vec<u32> {
            let check = l.linked().program.nodes().get(l.get(name).unwrap().index).check().get().unwrap();
            let code: Vec<u32> = l.linked().program.funcs().get(check).code().iter().filter(|&w| w & 0xff == Opcode::Rule as u32).collect();
            code.iter().map(|w| l.linked().program.rules().get(w >> 8).func()).collect()
        };
        assert_eq!([funcs("a"), funcs("b"), funcs("c")], [vec![0, 0, 0], vec![0], vec![3, 4]]);
    }

    #[test]
    fn refinements_share_rules() {
        let message = "m".repeat(20000);
        let types: String = (1..200).map(|i| format!(r#","t{i}":{{"$type":"t0","$rules":["minLength(1)"]}}"#)).collect();
        let doc = format!(
            r#"{{"$schema":"laze:schema","$package":"example:case","t0":{{"$type":"string","$rules":[{{"id":"r","message":"{message}","expression":"true"}}]}}{types}}}"#
        );
        let l = crate::schemas::leak_link(doc.as_bytes());
        let before = crate::counting::BYTES.get();
        compile_within(l, unprogrammed(l), MAX_PROGRAM).unwrap();
        let bytes = crate::counting::BYTES.get() - before;
        assert!(bytes < 40 * doc.len() as u64, "{bytes} of {}", doc.len());
        assert_eq!(l.linked().program.rules().len(), 2);
    }

    #[test]
    fn tuple_paths() {
        let mut items = vec![r#""u8""#; 16];
        items.push(r#"{"$type":"u8","$rules":[{"id":"r","expression":"this > 0"}]}"#);
        let doc = format!(
            r#"{{"$schema":"laze:schema","$package":"example:case","t":{{"$type":"tuple","items":[{}]}}}}"#,
            items.join(",")
        );
        let l = crate::schemas::leak_link(doc.as_bytes());
        let r = Rules::new(l.get("t").unwrap()).unwrap();
        let mut paths = Vec::new();
        r.check(&mut crate::view::Arena::new(), View { mem: &[0; 25], off: 8 }, &mut |v| {
            paths.push(v.path());
            Ok(())
        }, Budget::Untrusted)
        .unwrap();
        assert_eq!(paths, ["/16"]);
    }

    #[test]
    fn chars_validate_before_rules() {
        let doc = br#"{"$schema":"laze:schema","$package":"example:case","c":{"$type":"char","$rules":[{"id":"r","expression":"this != 'a'"}]}}"#;
        let l = crate::schemas::leak_link(doc);
        let r = Rules::new(l.get("c").unwrap()).unwrap();
        let mut mem = [0; 12];
        mem[8..].copy_from_slice(&0xD800u32.to_le_bytes());
        let e = r.check(&mut crate::view::Arena::new(), View { mem: &mem, off: 8 }, &mut |_| panic!("a rule ran"), Budget::Untrusted).unwrap_err();
        assert_eq!(e.to_string(), "bad_char at offset 8");
    }

    fn run_one(env: &Env, program: &(Vec<u8>, Bound), f: u32, this: Option<(Type<'static>, u32)>, mem: &[u8]) -> (Result<Slot, Stop>, u64) {
        let (code, bound) = program;
        let run = Run { bundles: &env.bundles, program: crate::cel::program_of(code), bound, mem, args: &[], values: &[], bounds: &[] };
        let mut work = crate::view::Arena::new();
        let mut m = Machine::new(&mut work);
        let plan = Machine::plan(&bound.sizes, 1, [0; crate::machine::REGIONS], [0; crate::machine::REGIONS]);
        m.ready(&plan, Limits { steps: u64::MAX, ..Limits::untrusted(0) }).unwrap();
        if let Some((ty, off)) = this {
            m.push_value(&run, crate::machine::host::global(&env.bundles, ty), off).unwrap();
        }
        let r = m.run(&run, f, &mut NoCalls);
        (r, m.spent().steps)
    }

    #[test]
    fn compare_depth_skips_item() {
        let schema = br#"{"$schema":"laze:schema","$package":"example:case","t":{"$type":"record","next":{"$type":"option","of":"b"},"v":"s64"},"b":{"$type":"box","of":"t"}}"#;
        let l = crate::schemas::leak_link(schema);
        let env = Env::new(l);
        let ty = l.get("t").unwrap();
        let next = ty.node().fields().get(ty.names().position(|n| n == "next").unwrap() as u32);
        assert_eq!(ty.child(next.type_()).node().disc_size(), 1);
        let mut mem = [0; 64];
        mem[next.offset() as usize] = 1;
        let mut types = Types::default();
        let this = types.schema(&env.scope, ty).unwrap();
        let mut eval = |src: &str| {
            let p = env.scope.check(&mut types, src, &[("this", this)], &mut Fields::default()).unwrap();
            let mut b = Builder::new(&env.scope, None);
            let f = b.lower(&types, &p, &[("this", Var::Local(0))]).unwrap().0;
            run_one(&env, &env.bind(b).unwrap(), f, Some((ty, 0)), &mem).0.unwrap()
        };
        let depth = eval("this == this");
        assert!(depth.is_error() && depth.mark == crate::formats::program::Error::CompareDepth as u8);
        assert_eq!(eval("{'a': this, 'b': 1} == {'a': this, 'b': 2}"), Slot::bool(false));
        assert_eq!(eval("{'a': this, 'b': 1} == {'a': this, 'b': 1}"), Slot::bool(true));
        assert_eq!(eval("[[this, 1]] == [[this, 2]]"), Slot::bool(false));
        assert_eq!(eval("[[this, 1]] == [[this, 1]]"), Slot::bool(true));
    }

    #[test]
    fn box_this_costs_as_its_record() {
        let schema = br#"{"$schema":"laze:schema","$package":"example:case","t":{"$type":"record","v":"s64"},"b":{"$type":"box","of":"t"}}"#;
        let l = crate::schemas::leak_link(schema);
        let env = Env::new(l);
        let mem = [4, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0];
        let mut types = Types::default();
        let mut steps = |name: &str, off: u32| {
            let ty = l.get(name).unwrap();
            let this = types.schema(&env.scope, ty).unwrap();
            let p = env.scope.check(&mut types, "this.v", &[("this", this)], &mut Fields::default()).unwrap();
            let mut b = Builder::new(&env.scope, None);
            let f = b.lower(&types, &p, &[("this", Var::Local(0))]).unwrap().0;
            let (v, steps) = run_one(&env, &env.bind(b).unwrap(), f, Some((ty, off)), &mem);
            assert_eq!(v.unwrap(), Slot::int(7));
            steps
        };
        assert_eq!(steps("b", 0), steps("t", 4) + 1);
    }
}
