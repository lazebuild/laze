use crate::formats::layout::NodeKind as Kind;
use crate::view::{same_arena, Arena, Error, KeyKind, ListRef, Place, Ref, Scalar, StrRef};
use crate::Type;

impl Arena {
    /// Allocates a zero value of `ty`.
    pub fn alloc_value(&mut self, ty: Type<'_>) -> Result<Ref<()>, Error> {
        let n = ty.deref().node();
        let off = self.alloc_raw(n.size(), n.align() as u32)?;
        Ok(Ref::new(off, self.id()))
    }

    /// The [`Writer`] of the value of `ty` at `r`.
    #[track_caller]
    pub fn writer<'t>(&mut self, ty: Type<'t>, r: Ref<()>) -> Writer<'_, 't> {
        same_arena(r.arena(), self.id());
        Writer { place: Place { arena: self, off: r.off() }, ty: ty.deref() }
    }
}

/// A write view of a value whose [`Type`] is known only at run time.
///
/// Each method is for the kinds that it names, and panics on any other: pick the method by
/// [`Writer::kind`]. A method returns `None` for a name that the type does not declare, or an index
/// past the last item.
///
/// The writer does not check the rules of the type. [`values::Rules`](crate::values::Rules) does.
///
/// ```
/// use laze::schemas::build;
/// use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
/// use laze::json;
/// use laze::view::{Arena, View};
///
/// let doc = br#"{"$schema": "laze:schema", "$package": "example:shop",
///     "size": {"$type": "variant", "small": null, "custom": "u16"},
///     "item": {"$type": "record", "name": "string", "qty": "u32", "size": "size",
///         "tags": {"$type": "list", "of": "string"},
///         "stock": {"$type": "map", "key": "string", "value": "u32"}}}"#;
/// let mut a = Arena::new();
/// let off = json::decode(TYPE_SCHEMA, doc, &mut a)?;
/// let doc: SchemaRef = a.ref_at(off);
/// let built = build(&[a.get(doc)], &[], &mut |_| Ok(()))?;
/// let schemas = built.schemas();
/// let item = schemas.get("example:shop#item").unwrap();
///
/// let mut v = Arena::new();
/// let r = v.alloc_value(item)?;
/// let mut w = v.writer(item, r);
/// let pen = w.arena().alloc_str("pen")?;
/// w.field("name").unwrap().set_str(pen);
/// w.field("qty").unwrap().set(3u32);
/// let mut size = w.field("size").unwrap();
/// size.set_case("custom").unwrap();
/// size.payload().set(12u16);
/// let mut tags = w.field("tags").unwrap();
/// let mut b = tags.build();
/// let blue = b.arena().alloc_str("blue")?;
/// b.push()?.set_str(blue);
/// let list = b.finish()?;
/// tags.set_list(list);
/// let mut stock = w.field("stock").unwrap();
/// let mut b = stock.build();
/// for (shop, n) in [("north", 4u32), ("east", 1)] {
///     let shop = b.arena().alloc_str(shop)?;
///     let mut e = b.push()?;
///     e.item(0).unwrap().set_str(shop);
///     e.item(1).unwrap().set(n);
/// }
/// let entries = b.finish()?;
/// stock.set_list(entries);
///
/// let mut text = Vec::new();
/// laze::json::encode(&mut Arena::new(), item, View { mem: v.as_bytes(), off: r.off() }, &mut text)?;
/// let json = r#"{"name":"pen","qty":3,"size":{"custom":12},"tags":["blue"],"stock":{"east":1,"north":4}}"#;
/// assert_eq!(String::from_utf8(text)?, json);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct Writer<'a, 't> {
    place: Place<'a>,
    ty: Type<'t>,
}

impl<'a, 't> Writer<'a, 't> {
    /// The type of the value, with its references followed.
    pub fn ty(&self) -> Type<'t> {
        self.ty
    }

    /// The kind of the type.
    pub fn kind(&self) -> Kind {
        self.ty.node().kind()
    }

    /// The arena, to allocate what the value points to.
    pub fn arena(&mut self) -> &mut Arena {
        self.place.arena
    }

    fn at(&mut self, n: u32, ty: u32) -> Writer<'_, 't> {
        Writer { place: self.place.at(n), ty: self.ty.child(ty).deref() }
    }

    #[track_caller]
    fn expect(&self, ok: bool, method: &str) {
        assert!(ok, "laze: Writer::{method} of a {} value", self.kind().name());
    }

    /// Writes the primitive `x`, whose Rust type must match the kind, such as `u32` for `u32`.
    pub fn set<T: Scalar>(&mut self, x: T) {
        let k = self.kind();
        self.expect(T::KIND == k && k.is_primitive(), "set");
        x.store(&mut self.place)
    }

    /// Points the `string` at `s`.
    #[track_caller]
    pub fn set_str(&mut self, s: StrRef) {
        self.expect(self.kind() == Kind::String, "set_str");
        self.place.put_str(0, s)
    }

    /// Points the list or map at `l`, whose elements must be of the element type.
    /// [`ListWriter::finish`] or an allocation such as [`Arena::alloc_slice`] returns `l`.
    #[track_caller]
    pub fn set_list<T>(&mut self, l: ListRef<T>) {
        let n = self.ty.node();
        self.expect(n.kind() == Kind::Map || n.kind() == Kind::List && n.len() == 0, "set_list");
        self.place.put_list(0, l)
    }

    /// Points the box at `r`, a value of the type in the box that [`Arena::alloc_value`] allocated.
    #[track_caller]
    pub fn set_box(&mut self, r: Ref<()>) {
        self.expect(self.kind() == Kind::Box, "set_box");
        self.place.put_box(0, r)
    }

    /// The field `name` of the record.
    pub fn field(&mut self, name: &str) -> Option<Writer<'_, 't>> {
        self.expect(self.kind() == Kind::Record, "field");
        let i = self.ty.names().position(|n| n == name)? as u32;
        let f = self.ty.node().fields().get(i);
        Some(self.at(f.offset(), f.type_()))
    }

    /// Item `i` of the tuple, or of the list of fixed length.
    pub fn item(&mut self, i: u32) -> Option<Writer<'_, 't>> {
        let n = self.ty.node();
        match n.kind() {
            Kind::Tuple if i < n.fields().len() => {
                let f = n.fields().get(i);
                Some(self.at(f.offset(), f.type_()))
            }
            Kind::List if n.len() > 0 && i < n.len() => {
                let size = self.ty.child(n.elem_ty()).node().size();
                Some(self.at(i * size, n.elem_ty()))
            }
            Kind::Tuple => None,
            Kind::List if n.len() > 0 => None,
            _ => panic!("laze: Writer::item of a {} value", n.kind().name()),
        }
    }

    /// Sets the value to case `name` with a zero payload. The cases of an option are `none` and
    /// `some`, and those of a result are `ok` and `error`.
    pub fn set_case(&mut self, name: &str) -> Option<()> {
        let n = self.ty.node();
        let i = match n.kind() {
            Kind::Option => ["none", "some"].iter().position(|&c| c == name)?,
            Kind::Variant | Kind::Enum | Kind::Result => self.ty.names().position(|c| c == name)?,
            k => panic!("laze: Writer::set_case of a {} value", k.name()),
        };
        self.place.put_case(n.size(), n.disc_size(), i as u32);
        Some(())
    }

    /// The payload of the current case.
    ///
    /// # Panics
    ///
    /// If the case has no payload.
    pub fn payload(&mut self) -> Writer<'_, 't> {
        let n = self.ty.node();
        self.expect(matches!(n.kind(), Kind::Variant | Kind::Option | Kind::Result), "payload");
        let case = self.place.view().uint(0, n.disc_size()) as u32;
        let ty = n.case(case).expect("laze: Writer::payload of a case without one");
        self.at(n.payload_offset(), ty)
    }

    /// Sets the flag `name` to `on`.
    pub fn set_flag(&mut self, name: &str, on: bool) -> Option<()> {
        self.expect(self.kind() == Kind::Flags, "set_flag");
        let i = self.ty.names().position(|f| f == name)? as u32;
        self.place.put_flag(i, on);
        Some(())
    }

    /// The value that the box points to.
    ///
    /// # Panics
    ///
    /// If the box points to nothing.
    pub fn target(&mut self) -> Writer<'_, 't> {
        let n = self.ty.node();
        self.expect(n.kind() == Kind::Box, "target");
        let ptr = self.place.view().u32(0);
        assert!(ptr != 0, "laze: Writer::target of a null box");
        let ty = self.ty.child(n.elem_ty()).deref();
        Writer { place: Place { arena: self.place.arena, off: ptr }, ty }
    }

    /// Starts a [`ListWriter`] of a list or map of this type.
    pub fn build(&mut self) -> ListWriter<'_, 't> {
        let n = self.ty.node();
        let k = n.kind();
        self.expect(k == Kind::Map || k == Kind::List && n.len() == 0, "build");
        let elem = self.ty.child(n.elem_ty()).deref();
        let e = elem.node();
        let key = (k == Kind::Map).then(|| KeyKind::of(elem.child(e.fields().get(0).type_()).deref().node().kind()));
        let arena = &mut *self.place.arena;
        let base = arena.top_len();
        ListWriter { arena, base, n: 0, elem, size: e.size(), align: e.align() as u32, key }
    }
}

/// Builds a list or map as a [`Builder`](crate::view::Builder) and a
/// [`MapBuilder`](crate::view::MapBuilder) do. The element of a map is a tuple of the key and the
/// value.
///
/// # Panics
///
/// If a nested builder has not finished before the next [`ListWriter::push`] or
/// [`ListWriter::finish`].
pub struct ListWriter<'a, 't> {
    arena: &'a mut Arena,
    base: u32,
    n: u32,
    elem: Type<'t>,
    size: u32,
    align: u32,
    key: Option<KeyKind>,
}

impl<'t> ListWriter<'_, 't> {
    /// The arena, to allocate what the next element points to.
    pub fn arena(&mut self) -> &mut Arena {
        self.arena
    }

    /// Adds a zero element, and returns its writer.
    pub fn push(&mut self) -> Result<Writer<'_, 't>, Error> {
        let off = self.arena.stage(self.base, self.n, self.size)?;
        self.n += 1;
        Ok(Writer { place: Place { arena: self.arena, off }, ty: self.elem })
    }

    /// Copies the elements into the values of the arena, and returns the list or map. Set the field
    /// with [`Writer::set_list`].
    pub fn finish(self) -> Result<ListRef<()>, Error> {
        let (ptr, n) = self.arena.finish(self.base, self.n, self.size, self.align, self.key)?;
        Ok(ListRef::new(ptr, n, self.arena.id()))
    }
}

impl Drop for ListWriter<'_, '_> {
    fn drop(&mut self) {
        self.arena.truncate_top(self.base);
    }
}

#[cfg(all(test, feature = "compile"))]
mod tests {
    use crate::view::{Arena, View};
    use crate::Type;

    fn shop() -> crate::Package<'static> {
        let doc = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../conformance/json/schema.json")).unwrap();
        crate::schemas::leak_link(doc.leak())
    }

    /// Writes a value of the type `name` with `f`, and returns it as JSON, which also validates it.
    fn written(name: &str, f: impl FnOnce(super::Writer<'_, '_>)) -> String {
        let ty: Type<'_> = shop().get(name).unwrap();
        let mut a = Arena::new();
        let r = a.alloc_value(ty).unwrap();
        f(a.writer(ty, r));
        let mut text = Vec::new();
        let v = View { mem: a.as_bytes(), off: r.off() };
        crate::json::encode(&mut Arena::new(), ty, v, &mut text).unwrap_or_else(|e| panic!("{name}: {e}"));
        String::from_utf8(text).unwrap()
    }

    #[test]
    fn writes_each_kind() {
        assert_eq!(written("vChar", |mut w| w.set('x')), r#""x""#);
        assert_eq!(written("vF64", |mut w| w.set(1.5f64)), "1.5");
        assert_eq!(written("fixed", |mut w| w.item(1).unwrap().set(7u8)), "[0,7]");
        let tup = written("tup", |mut w| {
            let b = w.arena().alloc_str("b").unwrap();
            w.item(1).unwrap().set_str(b);
        });
        assert_eq!(tup, r#"[0,"b"]"#);
        assert_eq!(written("en", |mut w| w.set_case("b").unwrap()), r#""b""#);
        let opt = written("opt", |mut w| {
            w.set_case("some").unwrap();
            w.payload().set(5u8);
        });
        assert_eq!(opt, "5");
        let res = written("res", |mut w| {
            let no = w.arena().alloc_str("no").unwrap();
            w.set_case("ok").unwrap();
            w.set_case("error").unwrap();
            w.payload().set_str(no);
        });
        assert_eq!(res, r#"{"error":"no"}"#);
        assert_eq!(written("fl", |mut w| w.set_flag("z", true).unwrap()), r#"["z"]"#);
        let bx = written("bx", |mut w| {
            let elem = w.ty().child(w.ty().node().elem_ty());
            let r = w.arena().alloc_value(elem).unwrap();
            w.set_box(r);
            w.target().set(9u8);
        });
        assert_eq!(bx, "9");
        let mb = written("mBool", |mut w| {
            let mut m = w.build();
            for k in [true, false, true] {
                let mut e = m.push().unwrap();
                e.item(0).unwrap().set(k);
                e.item(1).unwrap().set(k as u8 + 1);
            }
            let entries = m.finish().unwrap();
            w.set_list(entries);
        });
        assert_eq!(mb, r#"{"false":1,"true":2}"#);
        let boxed = written("optBox", |mut w| {
            w.set_case("some").unwrap();
            let mut some = w.payload();
            let elem = some.ty().child(some.ty().node().elem_ty());
            let r = some.arena().alloc_value(elem).unwrap();
            some.set_box(r);
            some.target().set(9u8);
        });
        assert_eq!(boxed, "9");
    }

    #[test]
    fn unknown_names_give_none() {
        written("rec", |mut w| assert!(w.field("z").is_none()));
        written("var", |mut w| assert!(w.set_case("z").is_none()));
        written("fl", |mut w| assert!(w.set_flag("w", true).is_none()));
        written("tup", |mut w| assert!(w.item(2).is_none()));
    }

    #[test]
    #[should_panic(expected = "Writer::set_str of a u8 value")]
    fn wrong_method_panics() {
        written("vU8", |mut w| {
            let x = w.arena().alloc_str("x").unwrap();
            w.set_str(x)
        });
    }

    #[test]
    #[should_panic(expected = "Writer::set of a u8 value")]
    fn wrong_scalar_panics() {
        written("vU8", |mut w| w.set(1u32));
    }
}
