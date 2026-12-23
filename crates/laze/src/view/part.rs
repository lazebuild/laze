use core::marker::PhantomData;

use super::{
    Boxed, Elem, ElemMut, Family, FixedList, List, ListRef, Map, MapRef, MutOf, Opt, Pair, Place, Ref, Scalar, Str, StrRef,
    Typed, View,
};
use crate::formats::layout::NodeKind as Kind;
use crate::linked::stale;
use crate::node::{self, Shape};
use crate::Type;

/// A part of a value: a [`Field`], or the payload of a [`Case`].
///
/// Generated code names a part by its index in the schema. The compiler finds its type and its
/// offset in the layout of the schema's file, so generated code has no offsets of its own.
#[doc(hidden)]
pub trait Part: Typed {
    /// The offset of the part in the value.
    const OFFSET: u32;
}

/// Field `I` of the record or tuple `S`.
#[doc(hidden)]
pub struct Field<S, const I: u32>(PhantomData<S>);

impl<S: Typed, const I: u32> Typed for Field<S, I> {
    const TYPE: Type<'static> = target::<S>(record::<S>().field(S::TYPE.file(), I).ty);
}

impl<S: Typed, const I: u32> Part for Field<S, I> {
    const OFFSET: u32 = record::<S>().field(S::TYPE.file(), I).offset;
}

/// The payload of case `I` of the variant or result `S`.
#[doc(hidden)]
pub struct Case<S, const I: u32>(PhantomData<S>);

impl<S: Typed, const I: u32> Typed for Case<S, I> {
    const TYPE: Type<'static> = target::<S>(payload::<S>(I));
}

impl<S: Typed, const I: u32> Part for Case<S, I> {
    const OFFSET: u32 = S::TYPE.align();
}

/// What the list, map, option or box `S` holds. That of a map is the tuple of a key and its value.
#[doc(hidden)]
pub struct Item<S>(PhantomData<S>);

impl<S: Typed> Typed for Item<S> {
    const TYPE: Type<'static> = target::<S>(held::<S>().ty);
}

/// All of the value `S`.
#[doc(hidden)]
pub struct Whole<S>(PhantomData<S>);

impl<S: Typed> Typed for Whole<S> {
    const TYPE: Type<'static> = S::TYPE;
}

impl<S: Typed> Part for Whole<S> {
    const OFFSET: u32 = 0;
}

const fn record<S: Typed>() -> node::Record {
    match S::TYPE.shape() {
        Shape::Record(r) => r,
        _ => panic!(stale!()),
    }
}

/// The type of the payload of case `i` of the variant or result `S`.
const fn payload<S: Typed>(i: u32) -> u32 {
    match variant::<S>().case(S::TYPE.file(), i) {
        Some(index) => index,
        None => panic!(stale!()),
    }
}

const fn variant<S: Typed>() -> node::Variant {
    match S::TYPE.shape() {
        Shape::Variant(v) => v,
        _ => panic!(stale!()),
    }
}

const fn held<S: Typed>() -> node::Held {
    match S::TYPE.shape() {
        Shape::Elem(e) => e,
        _ => panic!(stale!()),
    }
}

/// Type `index` of the schema of `S`, with its references followed.
///
/// The loop takes the list of schemas from `S` at each step, because Aeneas translates no loop that
/// a slice of [`Linked`](crate::Linked) is live in.
const fn target<S: Typed>(index: u32) -> Type<'static> {
    let (schema, index) = follow::<S>(S::TYPE.schema, index);
    Type { schemas: S::TYPE.schemas, schema, index }
}

const fn follow<S: Typed>(mut schema: u32, mut index: u32) -> (u32, u32) {
    let mut left = crate::linked::MAX_REFERENCES;
    while let Some(next) = step::<S>(schema, index) {
        assert!(left > 0, "a reference chain is too long");
        left -= 1;
        (schema, index) = next;
    }
    (schema, index)
}

const fn step<S: Typed>(schema: u32, index: u32) -> Option<(u32, u32)> {
    Type { schemas: S::TYPE.schemas, schema, index }.reference()
}

/// A read view, and the types that it reads.
///
/// Every view implements this for every type `N`. It does not compile to read an `N` with a view of
/// another type. The compiler finds this only in code that is used, so a wrong accessor that nothing
/// calls compiles.
///
/// ```
/// use laze::formats::layout::MemberParam;
/// use laze::view::{Field, View};
///
/// let node = |v: View<'_>| v.read::<Field<MemberParam, 1>, u32>();
/// assert_eq!(node(View { mem: &[0, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0], off: 0 }), 7);
/// ```
///
/// A type of the same size is another type:
///
/// ```compile_fail
/// # use laze::{formats::layout::MemberParam, view::{Field, View}};
/// View { mem: &[0; 12], off: 0 }.read::<Field<MemberParam, 1>, i32>();
/// ```
///
/// So is a part that the type does not have:
///
/// ```compile_fail
/// # use laze::{formats::layout::MemberParam, view::{Field, View}};
/// View { mem: &[0; 12], off: 0 }.read::<Field<MemberParam, 2>, u32>();
/// ```
///
/// ```compile_fail
/// # use laze::{formats::layout::NodeShape, view::{Case, View}};
/// View { mem: &[0; 20], off: 0 }.read::<Case<NodeShape, 0>, u32>();
/// ```
#[doc(hidden)]
pub trait Reads<'a, N: Typed>: Elem<'a> {
    /// Whether the view reads values of the type `N`.
    const READS: bool;
}

macro_rules! reads {
    ($($t:ty, $kind:ident;)*) => {$(
        impl<'a, N: Typed> Reads<'a, N> for $t {
            const READS: bool = N::TYPE.is(Kind::$kind);
        }
    )*};
}

reads! {
    bool, Bool; char, Char; Str<'a>, String;
    u8, U8; u16, U16; u32, U32; u64, U64; i8, S8; i16, S16; i32, S32; i64, S64; f32, F32; f64, F64;
}

impl<'a, N: Typed, T: Reads<'a, Item<N>>> Reads<'a, N> for List<'a, T> {
    const READS: bool = N::TYPE.is(Kind::List) && held::<N>().len == 0 && T::READS;
}

impl<'a, N: Typed, T: Reads<'a, Item<N>>, const L: u32> Reads<'a, N> for FixedList<'a, T, L> {
    const READS: bool = N::TYPE.is(Kind::List) && L > 0 && held::<N>().len == L && T::READS;
}

impl<'a, N: Typed, T: Reads<'a, Item<N>>> Reads<'a, N> for Boxed<'a, T> {
    const READS: bool = N::TYPE.is(Kind::Box) && T::READS;
}

impl<'a, N: Typed, T: Reads<'a, Item<N>>> Reads<'a, N> for Opt<'a, T> {
    const READS: bool = N::TYPE.is(Kind::Option) && T::READS;
}

impl<'a, N: Typed, K: Reads<'a, Field<N, 0>>, V: Reads<'a, Field<N, 1>>> Reads<'a, N> for Pair<'a, K, V> {
    const READS: bool = N::TYPE.is(Kind::Tuple) && record::<N>().fields.len == 2 && K::READS && V::READS;
}

impl<'a, N: Typed, K: Elem<'a>, V: Elem<'a>> Reads<'a, N> for Map<'a, K, V>
where
    Pair<'a, K, V>: Reads<'a, Item<N>>,
{
    const READS: bool = N::TYPE.is(Kind::Map) && <Pair<'a, K, V> as Reads<'a, Item<N>>>::READS;
}

/// The offset of the part `P`, which the view `T` reads.
const fn offset<'a, P: Part, T: Reads<'a, P>>() -> u32 {
    assert!(T::READS, stale!());
    P::OFFSET
}

/// `i`, which is a flag of the flags type `S`.
const fn flag<S: Typed>(i: u32) -> u32 {
    assert!(S::TYPE.is(Kind::Flags) && i < S::TYPE.labels(), stale!());
    i
}

/// `i`, which is a case of the variant or result `S`.
const fn case<S: Typed>(i: u32) -> u32 {
    assert!(i < variant::<S>().cases.len, stale!());
    i
}

impl<'a> View<'a> {
    /// The part `P` of the value here.
    #[doc(hidden)]
    #[inline]
    pub fn read<P: Part, T: Reads<'a, P>>(self) -> T {
        T::of(self.at(const { offset::<P, T>() }))
    }

    /// The case of the variant or result `S` here.
    #[doc(hidden)]
    #[inline]
    pub fn case<S: Typed>(self) -> u32 {
        self.uint(0, const { variant::<S>().disc_size }) as u32
    }

    /// Whether flag `I` of the flags type `S` here is on.
    #[doc(hidden)]
    #[inline]
    pub fn label<S: Typed, const I: u32>(self) -> bool {
        self.flag(const { flag::<S>(I) })
    }
}

impl Place<'_> {
    /// Sets the part `P` of the value here to `x`.
    #[doc(hidden)]
    #[inline]
    #[track_caller]
    pub fn write<P: Part, X: Stores<Of: Reads<'static, P>>>(&mut self, x: X) {
        x.put(self.at(const { offset::<P, X::Of>() }))
    }

    /// The write view of the part `P` of the value here, which is of the type `T`.
    #[doc(hidden)]
    #[inline]
    pub fn part<P: Part, T: Family + Reads<'static, P>>(&mut self) -> MutOf<'_, T> {
        ElemMut::of(self.at(const { offset::<P, T>() }))
    }

    /// Sets the variant or result `S` here to case `I` with a zero payload.
    #[doc(hidden)]
    #[inline]
    pub fn set_case<S: Typed, const I: u32>(&mut self) {
        self.put_case(const { S::TYPE.size() }, const { variant::<S>().disc_size }, const { case::<S>(I) })
    }

    /// Sets flag `I` of the flags type `S` here to `on`.
    #[doc(hidden)]
    #[inline]
    pub fn set_label<S: Typed, const I: u32>(&mut self, on: bool) {
        self.put_flag(const { flag::<S>(I) }, on)
    }
}

/// What a value in an arena is set to: a scalar, or the handle of what it points to.
#[doc(hidden)]
pub trait Stores {
    /// The type of the value.
    type Of: Family;

    /// Sets the value at `p`.
    fn put(self, p: Place<'_>);
}

impl<T: Scalar> Stores for T {
    type Of = T;

    #[inline]
    fn put(self, mut p: Place<'_>) {
        self.store(&mut p)
    }
}

impl Stores for StrRef {
    type Of = Str<'static>;

    #[inline]
    #[track_caller]
    fn put(self, mut p: Place<'_>) {
        p.put_str(0, self)
    }
}

impl<T: Family> Stores for ListRef<T> {
    type Of = List<'static, T>;

    #[inline]
    #[track_caller]
    fn put(self, mut p: Place<'_>) {
        p.put_list(0, self)
    }
}

impl<K: Family, V: Family> Stores for MapRef<K, V> {
    type Of = Map<'static, K, V>;

    #[inline]
    #[track_caller]
    fn put(self, mut p: Place<'_>) {
        p.put_map(0, self)
    }
}

impl<T: Family> Stores for Ref<T> {
    type Of = Boxed<'static, T>;

    #[inline]
    #[track_caller]
    fn put(self, mut p: Place<'_>) {
        p.put_box(0, self)
    }
}
