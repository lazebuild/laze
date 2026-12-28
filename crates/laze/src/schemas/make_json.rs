use alloc::vec;
use alloc::vec::Vec;

use crate::codec::node::name_hash;
use crate::formats::layout::{self, Alphabet, Node, NodeKind as Kind};
use crate::formats::meta::{self, TypeCase};
use crate::view::{Arena, Error, Opt, Ref, MAX_DEPTH};
use crate::expr::JSON_REST;
use crate::{Package, Type};

const SEEDS: u32 = 64;

#[derive(Default)]
pub(super) struct Entry<'a> {
    names: Vec<&'a str>,
    skip: Option<u32>,
    tag: Option<&'a str>,
    classes: Option<[Option<u32>; 6]>,
    shorthand: bool,
    untagged: bool,
    entries: bool,
    base64: Option<meta::Base64>,
}

#[derive(Default)]
struct Index {
    slots: Vec<u32>,
    seed: u32,
    shift: u8,
    probes: u32,
}

impl Entry<'_> {
    fn is_empty(&self) -> bool {
        let options = self.skip.is_some() || self.tag.is_some() || self.classes.is_some() || self.base64.is_some();
        self.names.is_empty() && !options && !self.shorthand && !self.untagged && !self.entries
    }

    pub(super) fn write(&self, kind: Kind, a: &mut Arena, node: Ref<Node<'static>>) -> Result<(), Error> {
        if self.is_empty() {
            return Ok(());
        }
        let x = index(&self.names, self.skip);
        let r = a.alloc::<layout::NodeJson>()?;
        let (names, slots) = (a.alloc_strs(&self.names)?, a.alloc_slice(&x.slots)?);
        let tag = self.tag.map(|t| a.alloc_str(t)).transpose()?;
        let cs = self.classes.as_ref().map_or(&[][..], |cs| &cs[..]);
        let classes = a.alloc_list::<Opt<u32>>(cs.len() as u32)?;
        for (j, &c) in cs.iter().enumerate() {
            a.at(classes.at(j as u32)).set(c);
        }
        let mut v = a.at(r);
        v.set_names(names);
        v.set_slots(slots);
        v.set_seed(x.seed);
        v.set_probes(x.probes);
        match kind {
            Kind::Record => v.rest().set(self.skip),
            Kind::Variant => v.fallback().set(self.skip),
            _ => {}
        }
        if let Some(tag) = tag {
            v.tag().insert().set(tag);
        }
        v.set_classes(classes);
        v.set_shift(x.shift);
        v.set_shorthand(self.shorthand);
        v.set_untagged(self.untagged);
        v.set_entries(self.entries);
        v.base64().set(self.base64.map(|b| Alphabet::from_disc(b as u32).expect("an alphabet")));
        a.at(node).json().insert().set(r);
        Ok(())
    }
}

pub(super) fn json_entries(package: Package<'_>) -> Vec<Entry<'_>> {
    (0..package.linked().count()).map(|i| entry(package.at(i))).collect()
}

fn entry(t: Type<'_>) -> Entry<'_> {
    let mut e = Entry::default();
    let n = t.node();
    if n.base().is_some() {
        return e;
    }
    let x = t.expr().map(|x| x.case());
    match (n.kind(), x) {
        (Kind::Record, Some(TypeCase::Record(r))) => {
            for (i, f) in r.fields().iter().enumerate() {
                let name = f.type_().json_name().unwrap_or(f.name()).as_str();
                if name == JSON_REST {
                    e.skip = Some(i as u32);
                }
                e.names.push(name);
            }
        }
        (Kind::Variant, Some(TypeCase::Variant(v))) => {
            for c in v.cases() {
                e.names.push(
                    c.type_()
                        .get()
                        .and_then(|t| t.json_name())
                        .unwrap_or(c.name())
                        .as_str(),
                );
            }
            if let Some(j) = v.json().get() {
                e.tag = j.tag().get().map(|s| s.as_str());
                e.skip = j.fallback().get().map(|fb| {
                    v.cases()
                        .iter()
                        .position(|c| c.name() == fb)
                        .expect("fallback is a case") as u32
                });
                e.shorthand = j.shorthand().get() == Some(true);
                e.untagged = j.untagged().get() == Some(true);
            }
            if e.untagged {
                e.classes = Some(classes(t, n));
            }
        }
        (Kind::Result, _) => e.names = vec!["ok", "error"],
        (Kind::Enum, Some(TypeCase::Enum(c))) => {
            e.names = c.cases().iter().map(|s| s.as_str()).collect()
        }
        (Kind::Flags, Some(TypeCase::Flags(f))) => {
            e.names = f.flags().iter().map(|s| s.as_str()).collect()
        }
        (Kind::List, Some(_)) => {
            let x = t.expr().expect("a list's expression");
            e.entries = entries(x);
            e.base64 = base64(x);
        }
        (k @ (Kind::Record | Kind::Variant | Kind::Enum | Kind::Flags), _) => {
            panic!("{} without its expression", k.name())
        }
        _ => {}
    }
    e
}

fn index(names: &[&str], skip: Option<u32>) -> Index {
    let indexed = || (0u32..).zip(names).filter(|&(i, _)| skip != Some(i));
    let n = indexed().count() as u32;
    if n == 0 {
        return Index::default();
    }
    let log = 32 - (2 * n - 1).leading_zeros();
    let (count, shift) = (1u32 << log, 32 - log);
    let home = |name: &str, seed| name_hash(name.as_bytes(), seed) >> shift;

    let (mut best, mut seed) = (u64::MAX, 0);
    let mut homes = vec![0u32; count as usize];
    for s in 0..SEEDS {
        homes.fill(0);
        for (_, name) in indexed() {
            homes[home(name, s) as usize] += 1;
        }
        let (mut waiting, mut displaced) = (0, 0u64);
        for _ in 0..2 {
            displaced = 0;
            for h in &homes {
                waiting = (waiting + h).saturating_sub(1);
                displaced += waiting as u64;
            }
        }
        if displaced < best {
            (best, seed) = (displaced, s);
        }
        if best == 0 {
            break;
        }
    }

    let mut order: Vec<(u32, u32)> = indexed().map(|(i, name)| (home(name, seed), i)).collect();
    order.sort_unstable();
    let mut slots = vec![0u32; count as usize];
    let (mut next, mut wrapped) = (0, 0);
    for (home, i) in order {
        let mut slot = home.max(next);
        if slot >= count {
            while slots[wrapped as usize] != 0 {
                wrapped += 1;
            }
            slot = wrapped;
        } else {
            next = slot + 1;
        }
        slots[slot as usize] = i + 1;
    }
    let empty = slots.iter().position(|&s| s == 0).expect("half the slots are empty");
    let (mut run, mut longest) = (0, 0);
    for &s in slots[empty..].iter().chain(&slots[..empty]) {
        run = if s == 0 { 0 } else { run + 1 };
        longest = longest.max(run);
    }
    Index { slots, seed, shift: shift as u8, probes: longest + 1 }
}

pub(super) fn unbox_type(mut t: Type<'_>) -> Type<'_> {
    for _ in 0..=MAX_DEPTH {
        t = t.deref();
        let n = t.node();
        if n.kind() != Kind::Box {
            return t;
        }
        t.index = n.elem_ty();
    }
    unreachable!("a type has a value at most {MAX_DEPTH} boxes deep")
}

fn base64(x: meta::Type<'_>) -> Option<meta::Base64> {
    match x.case() {
        TypeCase::List(l) => l.json().get().and_then(|j| j.base64().get()),
        _ => None,
    }
}

pub(super) fn entries(x: meta::Type<'_>) -> bool {
    match x.case() {
        TypeCase::List(l) => l.json().get().and_then(|j| j.entries().get()) == Some(true),
        _ => false,
    }
}

pub(super) fn json_class(p: Package<'_>, c: Option<u32>) -> Option<usize> {
    let Some(ty) = c else { return Some(0) };
    let t = unbox_type(p.at(ty));
    let k = t.node().kind();
    Some(match k {
        Kind::Bool => 1,
        Kind::Char | Kind::String | Kind::Enum => 3,
        Kind::List if t.expr().and_then(base64).is_some() => 3,
        _ if k.is_primitive() => 2,
        Kind::List if !t.expr().is_some_and(entries) => 4,
        Kind::Record | Kind::Map | Kind::List => 5,
        _ => return None,
    })
}

fn classes(t: Type<'_>, n: Node<'_>) -> [Option<u32>; 6] {
    let mut out = [None; 6];
    let cs = n.cases();
    for i in (0..cs.len()).rev() {
        out[json_class(t.package(), cs.get(i).get()).expect("an untagged case has a class")] = Some(i);
    }
    if out[3].is_none() {
        out[3] = cs
            .iter()
            .position(|c| {
                c.get().is_some_and(|x| {
                    matches!(unbox_type(t.at(x)).node().kind(), Kind::S64 | Kind::U64)
                })
            })
            .map(|i| i as u32);
    }
    out
}

#[cfg(test)]
mod tests {
    use alloc::{format, string::String, vec::Vec};

    use super::index;

    #[test]
    fn middle_byte() {
        let names: Vec<String> = (b'a'..=b'z')
            .map(|c| format!("field_{}_name", c as char))
            .collect();
        let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let x = index(&refs, None);
        assert_eq!(x.slots.len(), 64);
        assert!(x.probes <= 5, "{} probes", x.probes);
    }

    #[test]
    fn finds_every_name() {
        let names: Vec<String> = (0..1 << 12).map(|i| format!("a{i}")).collect();
        let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let x = index(&refs, Some(7));
        let mask = x.slots.len() as u32 - 1;
        for (i, name) in refs.iter().enumerate() {
            let home = super::name_hash(name.as_bytes(), x.seed) >> x.shift;
            let found = (0..x.probes).map(|k| x.slots[((home + k) & mask) as usize]).take_while(|&s| s != 0);
            assert_eq!(found.into_iter().any(|s| s == i as u32 + 1), i != 7, "{name}");
        }
    }
}
