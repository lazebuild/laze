//! What `extract.sh` translates: what this file calls, and all that those functions call. It is a
//! module of `laze` only there.

use crate::view::*;

fn of<'a, T: Elem<'a>>(v: View<'a>) -> T {
    T::of(v)
}

pub fn roots<'a, T: Elem<'a> + Typed, U: Elem<'a>, const N: u32>(
    work: &mut Arena,
    v: View<'a>,
    i: u32,
    kind: KeyKind,
    key: KeyRef<'_>,
) {
    let _ = validate::<T>(work, v);

    (of::<u8>(v), of::<u16>(v), of::<u32>(v), of::<u64>(v));
    (of::<i8>(v), of::<i16>(v), of::<i32>(v), of::<i64>(v));
    (of::<bool>(v), of::<char>(v), v.flag(i));

    let s = of::<Str>(v);
    (s.bytes(), s.as_str(), s.len(), s.is_empty());

    let l = of::<List<T>>(v);
    (l.len(), l.is_empty(), l.get(i), l.iter().next());
    of::<List<u8>>(v).bytes();

    let l = of::<FixedList<T, N>>(v);
    (l.len(), l.is_empty(), l.get(i), l.iter().next());
    of::<FixedList<u8, N>>(v).bytes();

    of::<Boxed<T>>(v).get();
    of::<Opt<T>>(v).get();

    let e = of::<Pair<T, U>>(v);
    (e.key(), e.value());

    let m = of::<Map<T, U>>(v);
    (m.entries(), m.len(), m.is_empty(), m.iter().next());
    let _ = kind.search(v.mem, v.off, i, i, key);
}

/// What generated code calls to read a value of the type `N`: all of it, a field, the payload of a case, which case it
/// is, and a flag.
pub fn generated<'a, N: Typed, T: Reads<'a, Whole<N>>, F: Reads<'a, Field<N, I>>, C: Reads<'a, Case<N, I>>, const I: u32>(v: View<'a>) {
    (v.read::<Whole<N>, T>(), v.read::<Field<N, I>, F>(), v.read::<Case<N, I>, C>());
    (v.case::<N>(), v.label::<N, I>());
}

/// What the macros of generated code call for the view of a type `G`, where code reads an `N` with it.
pub fn written<G: Typed, N: Typed>() {
    (G::TYPE.size(), G::TYPE.align(), G::TYPE.labels(), N::TYPE.is_same(G::TYPE));
}

/// The library's own views, of a type each.
pub fn library<'a, P: Part, K: Reads<'a, Field<P, 0>>, V: Reads<'a, Field<P, 1>>, T: Reads<'a, Item<P>>, const L: u32>(v: View<'a>) {
    (v.read::<P, bool>(), v.read::<P, char>(), v.read::<P, Str>());
    (v.read::<P, u8>(), v.read::<P, u16>(), v.read::<P, u32>(), v.read::<P, u64>());
    (v.read::<P, i8>(), v.read::<P, i16>(), v.read::<P, i32>(), v.read::<P, i64>());
    (v.read::<P, List<T>>(), v.read::<P, FixedList<T, L>>(), v.read::<P, Boxed<T>>(), v.read::<P, Opt<T>>());
    v.read::<P, Pair<K, V>>();
}

pub fn map<'a, P: Part, K: Reads<'a, Field<Item<P>, 0>>, V: Reads<'a, Field<Item<P>, 1>>>(v: View<'a>) {
    v.read::<P, Map<K, V>>();
}
