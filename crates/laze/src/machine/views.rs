use super::read::{bytes, elem, part, peek, start};
use super::{kind, space, Cell, Run, Slot, HEADER};
use crate::view::View;
use crate::Type;
use core::fmt;

#[derive(Clone, Copy)]
pub(crate) struct At<'v> {
    pub(crate) run: Run<'v>,
    pub(crate) cells: &'v [Cell],
}

/// A value that the machine holds: an argument of a host function, or the value of an expression.
/// It borrows strings, lists and maps from the memory that holds them.
#[derive(Clone, Copy, Debug)]
pub enum ValueRef<'v> {
    Bool(bool),
    Int(i64),
    Uint(u64),
    Double(f64),
    /// A `string` or a trusted type.
    String(StrRef<'v>),
    List(ListRef<'v>),
    Map(MapRef<'v>),
    Optional(OptionalRef<'v>),
    Object(ObjectRef<'v>),
    /// An error, which an expression may evaluate to.
    Error,
}

impl<'v> ValueRef<'v> {
    pub(crate) fn of(at: At<'v>, s: Slot) -> ValueRef<'v> {
        let items = |width: usize| match s.kind {
            kind::LIST_BUILT | kind::MAP_BUILT => &at.cells[s.b as usize + 1..][..width * s.a as usize],
            _ => &[],
        };
        match s.tag() {
            kind::BOOL => ValueRef::Bool(s.b != 0),
            kind::INT => ValueRef::Int(s.b as i64),
            kind::UINT => ValueRef::Uint(s.b),
            kind::DOUBLE => ValueRef::Double(s.as_double()),
            kind::STR => ValueRef::String(StrRef::of(at, s)),
            kind::LIST_MEM | kind::LIST_BUILT => ValueRef::List(ListRef { at, s, items: items(1) }),
            kind::MAP_MEM | kind::MAP_BUILT => ValueRef::Map(MapRef { at, s, items: items(2) }),
            kind::OBJECT => ValueRef::Object(ObjectRef { at, s }),
            kind::OPTIONAL => ValueRef::Optional(OptionalRef { at, s: Slot { somes: 0, ..s }, somes: s.somes as u32 }),
            _ => ValueRef::Error,
        }
    }

    fn read(at: At<'v>, m: u8, (t, off): (u32, u32)) -> ValueRef<'v> {
        match peek(&at.run, m, t, off) {
            (s, 0, _) => ValueRef::of(at, s),
            (s, somes, _) => ValueRef::Optional(OptionalRef { at, s, somes }),
        }
    }
}

impl<'v> From<&'v str> for ValueRef<'v> {
    fn from(s: &'v str) -> Self {
        ValueRef::String(StrRef(Text::Ref(s)))
    }
}

impl From<bool> for ValueRef<'_> {
    fn from(b: bool) -> Self {
        ValueRef::Bool(b)
    }
}

impl From<i64> for ValueRef<'_> {
    fn from(i: i64) -> Self {
        ValueRef::Int(i)
    }
}

impl From<u64> for ValueRef<'_> {
    fn from(u: u64) -> Self {
        ValueRef::Uint(u)
    }
}

impl From<f64> for ValueRef<'_> {
    fn from(d: f64) -> Self {
        ValueRef::Double(d)
    }
}

/// A string.
#[derive(Clone, Copy)]
pub struct StrRef<'v>(Text<'v>);

#[derive(Clone, Copy)]
enum Text<'v> {
    Ref(&'v str),
    Inline([u8; 4], u8),
}

impl<'v> StrRef<'v> {
    fn of(at: At<'v>, s: Slot) -> StrRef<'v> {
        if s.b >> 32 == space::INLINE {
            return StrRef(Text::Inline((s.b as u32).to_le_bytes(), s.a as u8));
        }
        let b = bytes(&at.run, at.cells.as_flattened(), s);
        StrRef(Text::Ref(core::str::from_utf8(b).expect("a string is UTF-8")))
    }

    /// The text with the lifetime of the values of the machine. It is None for a `char` in memory,
    /// whose text the view itself holds.
    pub fn borrowed(&self) -> Option<&'v str> {
        match self.0 {
            Text::Ref(s) => Some(s),
            Text::Inline(..) => None,
        }
    }

    pub fn as_str(&self) -> &str {
        match &self.0 {
            Text::Ref(s) => s,
            Text::Inline(b, n) => core::str::from_utf8(&b[..*n as usize]).expect("a string is UTF-8"),
        }
    }
}

impl fmt::Debug for StrRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

/// A list, or the arguments of a host function.
#[derive(Clone, Copy)]
pub struct ListRef<'v> {
    pub(crate) at: At<'v>,
    pub(crate) s: Slot,
    pub(crate) items: &'v [Cell],
}

impl<'v> ListRef<'v> {
    pub(crate) fn args(at: At<'v>, items: &'v [Cell]) -> ListRef<'v> {
        ListRef { at, s: Slot { kind: kind::LIST_BUILT, a: items.len() as u32, ..Slot::EMPTY }, items }
    }

    pub fn len(&self) -> usize {
        self.s.a as usize
    }

    pub fn get(&self, i: usize) -> Option<ValueRef<'v>> {
        (i < self.len()).then(|| match self.s.kind {
            kind::LIST_MEM => ValueRef::read(self.at, self.s.mem(), elem(&self.at.run, self.s, i as u32)),
            _ => ValueRef::of(self.at, Slot::load(&self.items[i])),
        })
    }

    pub fn iter(&self) -> impl Iterator<Item = ValueRef<'v>> + 'v {
        let l = *self;
        (0..l.len()).map(move |i| l.get(i).expect("an element in range"))
    }

    pub(crate) fn elements(&self, t: Type<'_>) -> Option<View<'v>> {
        in_memory(self.at, self.s, kind::LIST_MEM, t)
    }

    pub(crate) fn value_of(&self, t: Type<'_>) -> Option<View<'v>> {
        value_in_memory(self.at, self.s, kind::LIST_MEM, t)
    }
}

fn in_memory<'v>(at: At<'v>, s: Slot, k: u8, t: Type<'_>) -> Option<View<'v>> {
    let b = at.run.bundles;
    (s.kind == k && (s.b >> 32) as u32 == b.deref(b.schemas.id(t))).then(|| View { mem: at.run.mem(s.mem()), off: start(&at.run, s) })
}

fn value_in_memory<'v>(at: At<'v>, s: Slot, k: u8, t: Type<'_>) -> Option<View<'v>> {
    let t = t.deref();
    let n = t.node();
    let fits = (n.len() > 0) == (s.mark & HEADER == 0) && (n.len() == 0 || n.len() == s.a);
    in_memory(at, s, k, t.at(n.elem_ty())).filter(|_| fits).map(|v| View { off: s.b as u32, ..v })
}

impl fmt::Debug for ListRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ListRef(len {})", self.len())
    }
}

/// A map, with its entries in ascending order of key.
#[derive(Clone, Copy)]
pub struct MapRef<'v> {
    pub(crate) at: At<'v>,
    pub(crate) s: Slot,
    pub(crate) items: &'v [Cell],
}

impl<'v> MapRef<'v> {
    pub fn len(&self) -> usize {
        self.s.a as usize
    }

    /// The key and value of entry `i`, if there is one.
    pub fn entry(&self, i: usize) -> Option<(ValueRef<'v>, ValueRef<'v>)> {
        let part = |p: usize| match self.s.kind {
            kind::MAP_MEM => ValueRef::read(self.at, self.s.mem(), part(&self.at.run, self.s, i as u32, p as u32)),
            _ => ValueRef::of(self.at, Slot::load(&self.items[2 * i + p])),
        };
        (i < self.len()).then(|| (part(0), part(1)))
    }

    #[cfg(all(test, feature = "compile"))]
    /// The entries, in ascending order of key.
    pub fn iter(&self) -> impl Iterator<Item = (ValueRef<'v>, ValueRef<'v>)> + 'v {
        let m = *self;
        (0..m.len()).map(move |i| m.entry(i).expect("an entry in range"))
    }

    pub(crate) fn entries(&self, t: Type<'_>) -> Option<View<'v>> {
        in_memory(self.at, self.s, kind::MAP_MEM, t)
    }

    pub(crate) fn value_of(&self, t: Type<'_>) -> Option<View<'v>> {
        value_in_memory(self.at, self.s, kind::MAP_MEM, t)
    }
}

impl fmt::Debug for MapRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MapRef(len {})", self.len())
    }
}

/// An optional: `optional.none()`, or one that holds a value.
#[derive(Clone, Copy)]
pub struct OptionalRef<'v> {
    pub(crate) at: At<'v>,
    pub(crate) s: Slot,
    pub(crate) somes: u32,
}

impl<'v> OptionalRef<'v> {
    pub fn get(&self) -> Option<ValueRef<'v>> {
        match self.somes {
            0 => None,
            1 => Some(ValueRef::of(self.at, self.s)),
            n => Some(ValueRef::Optional(OptionalRef { somes: n - 1, ..*self })),
        }
    }
}

impl fmt::Debug for OptionalRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.somes > 0 { "OptionalRef(some)" } else { "OptionalRef(none)" })
    }
}

/// An object of a schema type.
#[derive(Clone, Copy)]
pub struct ObjectRef<'v> {
    pub(crate) at: At<'v>,
    pub(crate) s: Slot,
}

impl<'v> ObjectRef<'v> {
    pub fn ty(&self) -> Type<'v> {
        self.at.run.bundles.schemas.type_of(self.s.a)
    }

    /// The view that a generated type reads.
    pub fn view(&self) -> View<'v> {
        View { mem: self.at.run.mem(self.s.mem()), off: self.s.b as u32 }
    }
}

impl fmt::Debug for ObjectRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ObjectRef(at {})", self.s.b)
    }
}

