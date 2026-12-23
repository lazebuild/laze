use core::fmt::{self, Debug, Write};

use crate::formats::layout::NodeKind as Kind;
use crate::formats::meta::TypeCase;
use crate::view::{View, MAX_DEPTH};
use crate::Type;

impl<'m> Type<'m> {
    /// Shows the valid value of this type at `at` with `{:?}`, with the names in the schema.
    ///
    /// - A record is `profile { id: 1, name: "ann" }`, named by its declaration, or by its kind if
    ///   it has none.
    /// - A case is `suspended("away")`.
    /// - An option is `Some(1)` or `None`.
    /// - Flags are the set of those that are on.
    /// - A part past level [`MAX_DEPTH`] is `..`.
    ///
    /// `{:#?}` writes each part on its own line.
    pub fn debug<'v>(self, at: View<'v>) -> impl Debug + use<'m, 'v> {
        Value { ty: self, at }
    }
}

struct Value<'m, 'v> {
    ty: Type<'m>,
    at: View<'v>,
}

#[derive(Clone, Copy)]
struct Frame<'m> {
    ty: Type<'m>,
    off: u32,
    ptr: u32,
    size: u32,
    i: u32,
    n: u32,
    options: u32,
}

impl Debug for Value<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mem = self.at.mem;
        let (mut ty, mut v) = (self.ty, self.at);
        let mut stack = [Frame { ty, off: 0, ptr: 0, size: 0, i: 0, n: 0, options: 0 }; MAX_DEPTH as usize + 1];
        let mut len = 0;
        loop {
            ty = ty.deref();
            let mut options = 0;
            loop {
                match ty.node().kind() {
                    Kind::Box => v = View { mem, off: v.u32(0) },
                    Kind::Option if v.bool(0) && options <= MAX_DEPTH => {
                        f.write_str("Some(")?;
                        v = v.at(ty.node().payload_offset());
                        options += 1;
                    }
                    _ => break,
                }
                ty = ty.child(ty.node().elem_ty());
            }
            let n = ty.node();
            let mut fr = Frame { ty, off: v.off, ptr: 0, size: 0, i: 0, n: 0, options };
            match n.kind() {
                Kind::Bool => v.bool(0).fmt(f)?,
                Kind::S8 => v.s8(0).fmt(f)?,
                Kind::U8 => v.u8(0).fmt(f)?,
                Kind::S16 => v.s16(0).fmt(f)?,
                Kind::U16 => v.u16(0).fmt(f)?,
                Kind::S32 => v.s32(0).fmt(f)?,
                Kind::U32 => v.u32(0).fmt(f)?,
                Kind::S64 => v.s64(0).fmt(f)?,
                Kind::U64 => v.u64(0).fmt(f)?,
                Kind::F32 => v.f32(0).fmt(f)?,
                Kind::F64 => v.f64(0).fmt(f)?,
                Kind::Char => v.char(0).fmt(f)?,
                Kind::String | Kind::Trusted => super::Str(v).fmt(f)?,
                Kind::Sink | Kind::Source => unreachable!("a sink or a source has no value"),
                Kind::List => {
                    f.write_str("[")?;
                    let (ptr, len) = if n.len() > 0 { (v.off, n.len()) } else { (v.u32(0), v.u32(4)) };
                    (fr.ptr, fr.size, fr.n) = (ptr, ty.at(n.elem_ty()).node().size(), len);
                }
                Kind::Map => {
                    f.write_str("{")?;
                    (fr.ptr, fr.size, fr.n) = (v.u32(0), ty.at(n.elem_ty()).node().size(), 2 * v.u32(4));
                }
                Kind::Record | Kind::Tuple => {
                    f.write_str(ty.name())?;
                    fr.n = n.fields().len();
                    if fr.n > 0 {
                        let record = n.kind() == Kind::Record;
                        f.write_str(match (record, f.alternate()) {
                            (true, true) => " {",
                            (true, false) => " { ",
                            (false, _) => "(",
                        })?;
                    }
                }
                Kind::Option => f.write_str(if v.bool(0) { ".." } else { "None" })?,
                Kind::Variant | Kind::Result => {
                    let case = v.uint(0, n.disc_size()) as u32;
                    f.write_str(ty.names().nth(case as usize).expect("a valid case"))?;
                    if n.case(case).is_some() {
                        f.write_str("(")?;
                        fr.n = 1;
                    }
                }
                Kind::Enum => f.write_str(ty.names().nth(v.uint(0, n.disc_size()) as usize).expect("a valid case"))?,
                Kind::Flags => {
                    f.write_str("{")?;
                    let mut i = 0;
                    for (_, name) in (0..n.len()).zip(ty.names()).filter(|&(i, _)| v.flag(i)) {
                        gap(f, i, len + 1)?;
                        f.write_str(name)?;
                        i += 1;
                    }
                    if i > 0 && f.alternate() {
                        gap(f, 1, len)?;
                    }
                    f.write_str("}")?;
                }
                Kind::Box | Kind::Rule | Kind::Interface | Kind::World => {
                    unreachable!("a box is followed, and a rule, an interface or a world has no value")
                }
            }
            if fr.n > 0 {
                stack[len] = fr;
                len += 1;
            } else {
                match n.kind() {
                    Kind::List => f.write_str("]")?,
                    Kind::Map => f.write_str("}")?,
                    _ => {}
                }
                (0..options).try_for_each(|_| f.write_str(")"))?;
            }
            loop {
                if len == 0 {
                    return Ok(());
                }
                let fr = &mut stack[len - 1];
                let n = fr.ty.node();
                if fr.i == fr.n {
                    if f.alternate() {
                        gap(f, 1, len - 1)?;
                    }
                    f.write_str(match n.kind() {
                        Kind::List => "]",
                        Kind::Map => "}",
                        Kind::Record if !f.alternate() => " }",
                        Kind::Record => "}",
                        _ => ")",
                    })?;
                    (0..fr.options).try_for_each(|_| f.write_str(")"))?;
                    len -= 1;
                    continue;
                }
                let (i, at) = (fr.i, View { mem, off: fr.off });
                fr.i += 1;
                match n.kind() {
                    Kind::Map if i % 2 == 1 => f.write_str(": ")?,
                    Kind::Map => gap(f, i / 2, len)?,
                    _ => gap(f, i, len)?,
                }
                (ty, v) = match n.kind() {
                    Kind::List => (fr.ty.at(n.elem_ty()), View { mem, off: fr.ptr.saturating_add(i.saturating_mul(fr.size)) }),
                    Kind::Map => {
                        let x = fr.ty.at(n.elem_ty()).node().fields().get(i % 2);
                        let entry = fr.ptr.saturating_add((i / 2).saturating_mul(fr.size));
                        (fr.ty.at(x.type_()), View { mem, off: entry.saturating_add(x.offset()) })
                    }
                    Kind::Record | Kind::Tuple => {
                        if n.kind() == Kind::Record {
                            let Some(TypeCase::Record(r)) = fr.ty.expr().map(|x| x.case()) else {
                                unreachable!("a record has its expression")
                            };
                            f.write_str(r.fields().get(i).name().as_str())?;
                            f.write_str(": ")?;
                        }
                        let x = n.fields().get(i);
                        (fr.ty.at(x.type_()), at.at(x.offset()))
                    }
                    _ => {
                        let case = at.uint(0, n.disc_size()) as u32;
                        (fr.ty.at(n.case(case).expect("a payload")), at.at(n.payload_offset()))
                    }
                };
                if len > MAX_DEPTH as usize {
                    f.write_str("..")?;
                    continue;
                }
                break;
            }
        }
    }
}

fn gap(f: &mut fmt::Formatter<'_>, i: u32, d: usize) -> fmt::Result {
    if !f.alternate() {
        return f.write_str(if i > 0 { ", " } else { "" });
    }
    if i > 0 {
        f.write_char(',')?;
    }
    f.write_char('\n')?;
    (0..d).try_for_each(|_| f.write_str("    "))
}
