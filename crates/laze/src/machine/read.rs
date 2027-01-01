use super::{kind, space, Bundles, Cell, Counters, Limit, Run, Slot, Stop, HEADER};
use crate::formats::layout::{Node, NodeKind as Kind};
use crate::formats::program::Load;
use crate::view::{KeyKind, KeyRef, Mem};
use crate::node::LayoutNode;
use core::cmp::Ordering;
use core::convert::Infallible;

#[inline]
pub(crate) fn read(run: &Run, counters: &mut Counters, m: u8, t: u32, off: u32) -> Result<Slot, Stop> {
    read_as(run, counters, m, t, off, false)
}

#[inline]
pub(crate) fn read_bits(run: &Run, counters: &mut Counters, m: u8, t: u32, off: u32) -> Result<Slot, Stop> {
    read_as(run, counters, m, t, off, true)
}

#[inline]
fn read_as(run: &Run, counters: &mut Counters, m: u8, t: u32, off: u32, bits: bool) -> Result<Slot, Stop> {
    let t = run.bundles.deref(t);
    let ty = run.bundles.node(t);
    match ty.kind() {
        Kind::Box | Kind::Option => read_in(run, counters, m, t, off, bits),
        _ => Ok(value_at(run, m, ty, t, off, bits)),
    }
}

#[inline(never)]
fn read_in(run: &Run, counters: &mut Counters, m: u8, t: u32, off: u32, bits: bool) -> Result<Slot, Stop> {
    let mut somes = 0u16;
    let at = follow(run, m, t, off, |some, _| {
        counters.steps(1)?;
        somes = somes.checked_add(some as u16).ok_or(Stop::Limit(Limit::Cost))?;
        Ok(())
    })?;
    Ok(Slot { somes, ..at.map_or(Slot::NONE, |(ty, t, off)| value_at(run, m, ty, t, off, bits)) })
}

pub(crate) fn peek(run: &Run, m: u8, t: u32, off: u32) -> (Slot, u32, u32) {
    let t = run.bundles.deref(t);
    let (mut somes, mut around) = (0, run.bundles.node(t).size());
    let Ok(at) = follow(run, m, t, off, |some, target| {
        somes += some as u32;
        around += if some { 0 } else { target };
        Ok::<_, Infallible>(())
    });
    let Some((ty, t, off)) = at else { return (Slot::NONE, somes, around) };
    let s = value_at(run, m, ty, t, off, false);
    let inline = s.kind == kind::OBJECT || s.kind == kind::LIST_MEM && ty.len() > 0;
    (s, somes, if inline { around - ty.size() } else { around })
}

fn follow<'m, E>(
    run: &Run<'m>,
    m: u8,
    t: u32,
    off: u32,
    mut each: impl FnMut(bool, u32) -> Result<(), E>,
) -> Result<Option<(LayoutNode<'m>, u32, u32)>, E> {
    let (b, mem) = (run.bundles, run.mem(m));
    let (mut t, mut off) = (t, off);
    loop {
        let ty = b.node(t);
        let some = match ty.kind() {
            Kind::Option if mem.at(off).u8(0) == 0 => return Ok(None),
            Kind::Option => true,
            Kind::Box => false,
            _ => return Ok(Some((ty, t, off))),
        };
        t = b.elem(t);
        each(some, b.node(t).size())?;
        off = if some { off + ty.payload_offset() } else { mem.at(off).u32(0) };
    }
}

pub(crate) fn load_of(n: Node<'_>) -> Load {
    match n.kind() {
        Kind::Bool => Load::Bool,
        Kind::S8 => Load::S8,
        Kind::U8 => Load::U8,
        Kind::S16 => Load::S16,
        Kind::U16 => Load::U16,
        Kind::S32 => Load::S32,
        Kind::U32 => Load::U32,
        Kind::S64 => Load::S64,
        Kind::U64 => Load::U64,
        Kind::F32 => Load::F32,
        Kind::F64 => Load::F64,
        Kind::Char => Load::Char,
        Kind::String | Kind::Trusted => Load::String,
        Kind::List if n.len() == 0 => Load::List,
        Kind::Map => Load::Map,
        Kind::List | Kind::Enum | Kind::Option | Kind::Box => Load::General,
        Kind::Record | Kind::Tuple | Kind::Variant | Kind::Result | Kind::Flags | Kind::Rule => Load::Object,
        Kind::Sink | Kind::Source | Kind::Interface | Kind::World => unreachable!("a sink, a source, an interface or a world has no value"),
    }
}

fn load_and_type(run: &Run, t: u32) -> (Load, u32) {
    let ty = run.bundles.node(t);
    let load = load_of(ty.view());
    (load, if matches!(load, Load::List | Load::Map) { run.bundles.elem(t) } else { t })
}

#[inline(always)]
pub(crate) fn load(run: &Run, counters: &mut Counters, m: u8, load: Load, t: u32, off: u32) -> Result<Slot, Stop> {
    match load {
        Load::General => read(run, counters, m, t, off),
        _ => Ok(decode(run.mem(m), m, load, t, off)),
    }
}

pub(crate) fn scalar(b: &Bundles, t: u32, bits: u64) -> Option<Slot> {
    let ty = b.node(t);
    if !fits(ty.view(), bits) {
        return None;
    }
    Some(match ty.kind() {
        Kind::Enum => b.name(t, bits as u32),
        _ => decode(Mem::new(&bits.to_le_bytes()), 0, load_of(ty.view()), t, 0),
    })
}

pub(crate) fn fits(n: Node<'_>, bits: u64) -> bool {
    match n.kind() {
        Kind::Bool => bits <= 1,
        Kind::Char => u32::try_from(bits).ok().and_then(char::from_u32).is_some(),
        Kind::Enum => bits < n.len() as u64,
        _ => true,
    }
}

/// Empties `out`, and writes the scalar `bits` of type `ty` to it as a result in memory.
pub(crate) fn store(ty: crate::Type<'_>, bits: u64, out: &mut crate::view::Arena) -> Result<(), crate::view::Error> {
    let node = ty.deref().node();
    let n = node.size() as usize;
    out.clear();
    out.alloc_raw(n as u32, node.align() as u32)?;
    out.as_bytes_mut()[crate::RESERVED as usize..][..n].copy_from_slice(&bits.to_le_bytes()[..n]);
    Ok(())
}

#[inline(never)]
fn decode(mem: Mem<'_>, m: u8, load: Load, t: u32, off: u32) -> Slot {
    let at = mem.at(off);
    let items = |kind| Slot { kind, mark: m << 1 | HEADER, a: at.u32(4), b: (t as u64) << 32 | off as u64, ..Slot::EMPTY };
    match load {
        Load::Bool => Slot::bool(at.u8(0) == 1),
        Load::S8 => Slot::int(at.s8(0) as i64),
        Load::U8 => Slot::uint(at.u8(0) as u64),
        Load::S16 => Slot::int(at.s16(0) as i64),
        Load::U16 => Slot::uint(at.u16(0) as u64),
        Load::S32 => Slot::int(at.s32(0) as i64),
        Load::U32 => Slot::uint(at.u32(0) as u64),
        Load::S64 => Slot::int(at.s64(0)),
        Load::U64 => Slot::uint(at.u64(0)),
        Load::F32 => Slot::double(at.f32(0) as f64),
        Load::F64 => Slot::double(at.f64(0)),
        Load::Char => {
            let mut buf = [0; 4];
            let n = at.char(0).encode_utf8(&mut buf).len();
            Slot { b: space::INLINE << 32 | u32::from_le_bytes(buf) as u64, ..Slot::str(0, 0, n as u32) }
        }
        Load::String => Slot::str(m as u64, at.u32(0), at.u32(4)),
        Load::List => items(kind::LIST_MEM),
        Load::Map => items(kind::MAP_MEM),
        Load::Object => Slot { kind: kind::OBJECT, mark: m << 1, a: t, b: off as u64, ..Slot::EMPTY },
        Load::None | Load::General => unreachable!("a load that takes the node"),
    }
}

#[inline(never)]
fn value_at(run: &Run, m: u8, ty: LayoutNode<'_>, t: u32, off: u32, bits: bool) -> Slot {
    let (b, mem) = (run.bundles, run.mem(m));
    match ty.kind() {
        Kind::Enum | Kind::Char if bits => Slot::uint(mem.at(off).uint(0, ty.size())),
        Kind::Enum => {
            let d = disc(ty, mem, off);
            assert!(d < ty.len(), "a validated enum");
            b.name(t, d)
        }
        Kind::List if ty.len() > 0 => {
            Slot { kind: kind::LIST_MEM, mark: m << 1, a: ty.len(), b: (b.elem(t) as u64) << 32 | off as u64, ..Slot::EMPTY }
        }
        _ => {
            let (load, t) = load_and_type(run, t);
            decode(mem, m, load, t, off)
        }
    }
}

pub(crate) fn disc(ty: LayoutNode<'_>, mem: Mem<'_>, off: u32) -> u32 {
    mem.at(off).uint(0, ty.disc_size()) as u32
}

pub(crate) fn span(ty: LayoutNode<'_>, mem: Mem<'_>, off: u32) -> (u32, u32) {
    if ty.len() > 0 {
        return (off, ty.len());
    }
    let at = mem.at(off);
    (at.u32(0), at.u32(4))
}

pub(crate) fn text<'x>(run: &Run<'x>, text: &'x [u8], s: &Slot, buf: &'x mut [u8; 4]) -> &'x [u8] {
    match s.b >> 32 {
        space::INLINE => {
            *buf = (s.b as u32).to_le_bytes();
            &buf[..s.a as usize]
        }
        _ => bytes(run, text, *s),
    }
}

pub(crate) fn bytes<'x>(run: &Run<'x>, text: &'x [u8], s: Slot) -> &'x [u8] {
    let (off, len) = (s.b as u32 as usize, s.a as usize);
    let bytes = match s.b >> 32 {
        sp if sp < space::MEMS => return run.mem(sp as u8).region(off as u32, len as u32),
        space::TEXT => text,
        sp if sp == run.bound.space => run.program.0.mem().bytes(),
        sp => run.bundles.arena(sp),
    };
    &bytes[off..off + len]
}

pub(crate) fn item(run: &Run, counters: &mut Counters, cells: &[Cell], s: Slot, i: u32) -> Result<Slot, Stop> {
    match s.kind {
        kind::LIST_MEM => {
            let (t, off) = elem(run, s, i);
            read(run, counters, s.mem(), t, off)
        }
        kind::LIST_BUILT => Ok(Slot::load(&cells[s.b as usize + 1 + i as usize])),
        _ => Ok(key(run, cells, s, i)),
    }
}

pub(crate) fn items(run: &Run, v: Slot) -> Slot {
    let start = match v.kind {
        kind::LIST_BUILT => return Slot { kind: kind::LIST_BUILT, a: 1, b: v.b + 1, ..Slot::EMPTY },
        kind::MAP_BUILT => return Slot { kind: kind::LIST_BUILT, a: 2, b: v.b + 1, ..Slot::EMPTY },
        _ => start(run, v),
    };
    let e = (v.b >> 32) as u32;
    let (t, offset) = if v.kind == kind::MAP_MEM { run.bundles.field(e, 0) } else { (e, 0) };
    let (load, t) = load_and_type(run, t);
    let b = (t as u64) << 32 | (start + offset) as u64;
    Slot { kind: kind::LIST_MEM, mark: load as u8, somes: v.mem() as u16, a: run.bundles.node(e).size(), b }
}

#[inline(always)]
pub(crate) fn next(run: &Run, counters: &mut Counters, cells: &[Cell], items: Slot, i: u32) -> Result<Slot, Stop> {
    if items.kind == kind::LIST_BUILT {
        return Ok(Slot::load(&cells[items.b as usize + i as usize * items.a as usize]));
    }
    let how = Load::from_disc(items.mark as u32).expect("a load");
    load(run, counters, items.somes as u8, how, (items.b >> 32) as u32, (items.b as u32) + i * items.a)
}

pub(crate) fn elem(run: &Run, l: Slot, i: u32) -> (u32, u32) {
    let t = (l.b >> 32) as u32;
    (t, start(run, l) + i * run.bundles.node(t).size())
}

#[inline(always)]
pub(crate) fn start(run: &Run, l: Slot) -> u32 {
    match l.mark & HEADER {
        0 => l.b as u32,
        _ => run.mem(l.mem()).at(l.b as u32).u32(0),
    }
}

pub(crate) fn key(run: &Run, cells: &[Cell], m: Slot, i: u32) -> Slot {
    if m.kind == kind::MAP_BUILT {
        return Slot::load(&cells[m.b as usize + 1 + 2 * i as usize]);
    }
    let (t, off) = part(run, m, i, 0);
    peek(run, m.mem(), t, off).0
}

pub(crate) fn value(run: &Run, counters: &mut Counters, cells: &[Cell], m: Slot, i: u32) -> Result<Slot, Stop> {
    if m.kind == kind::MAP_BUILT {
        return Ok(Slot::load(&cells[m.b as usize + 2 + 2 * i as usize]));
    }
    let (t, off) = part(run, m, i, 1);
    read(run, counters, m.mem(), t, off)
}

pub(crate) fn part(run: &Run, m: Slot, i: u32, part: u32) -> (u32, u32) {
    let (e, off) = elem(run, m, i);
    let (t, o) = run.bundles.field(e, part);
    (t, off + o)
}

pub(crate) fn find(run: &Run, cells: &[Cell], m: Slot, k: Slot) -> Option<u32> {
    let text = cells.as_flattened();
    if m.kind == kind::MAP_MEM {
        return find_mem(run, text, m, k);
    }
    let (n, at) = (m.a as usize, m.b as usize + 1);
    if n == 0 {
        return None;
    }
    let k = match Slot::load(&cells[at]).tag() {
        t @ (kind::INT | kind::UINT) => number_as(k, t)?,
        t if t == k.tag() => k,
        _ => return None,
    };
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        match key_order(run, text, Slot::load(&cells[at + 2 * mid]), k) {
            Ordering::Less => lo = mid + 1,
            Ordering::Greater => hi = mid,
            Ordering::Equal => return Some(mid as u32),
        }
    }
    None
}

fn find_mem(run: &Run, text: &[u8], m: Slot, k: Slot) -> Option<u32> {
    let b = run.bundles;
    let e = (m.b >> 32) as u32;
    let (kt, offset) = b.field(e, 0);
    let mut buf = [0; 4];
    let kind = KeyKind::of(b.node(kt).kind());
    let key = match kind {
        KeyKind::Bool if k.tag() == kind::BOOL => KeyRef::Bool(k.b != 0),
        KeyKind::S8 | KeyKind::S16 | KeyKind::S32 | KeyKind::S64 => KeyRef::Int(number_as(k, kind::INT)?.b as i64),
        KeyKind::U8 | KeyKind::U16 | KeyKind::U32 | KeyKind::U64 => KeyRef::Uint(number_as(k, kind::UINT)?.b),
        KeyKind::Char | KeyKind::String if k.tag() == kind::STR => {
            let s = self::text(run, text, &k, &mut buf);
            if kind == KeyKind::Char {
                let mut cs = core::str::from_utf8(s).expect("a string is UTF-8").chars();
                let (Some(c), None) = (cs.next(), cs.next()) else { return None };
                c.into()
            } else {
                KeyRef::Str(s)
            }
        }
        _ => return None,
    };
    kind.search(run.mem(m.mem()), start(run, m) + offset, b.node(e).size(), m.a, key).ok()
}

/// The number `k` as a key of kind `to`, an `int` or a `uint`, if the value is exact.
fn number_as(k: Slot, to: u8) -> Option<Slot> {
    let (i, d) = (k.b as i64, k.as_double());
    Some(match (k.tag(), to) {
        (kind::INT, kind::INT) | (kind::UINT, kind::UINT) => k,
        (kind::INT, kind::UINT) => Slot::uint(u64::try_from(i).ok()?),
        (kind::UINT, kind::INT) => Slot::int(i64::try_from(k.b).ok()?),
        (kind::DOUBLE, kind::INT) => Slot::int(checked_int(d).filter(|&i| i as f64 == d)?),
        (kind::DOUBLE, kind::UINT) => Slot::uint(checked_uint(d).filter(|&u| u as f64 == d)?),
        _ => return None,
    })
}

/// The order of two keys of one kind: `false` before `true`, numbers by value and strings by
/// their bytes (`spec/program.md` Key order).
pub(crate) fn key_order(run: &Run, text: &[u8], x: Slot, y: Slot) -> Ordering {
    debug_assert_eq!(x.tag(), y.tag(), "the keys of a map are of one kind");
    match x.tag() {
        kind::INT => (x.b as i64).cmp(&(y.b as i64)),
        kind::STR => {
            let (mut bx, mut by) = ([0; 4], [0; 4]);
            self::text(run, text, &x, &mut bx).cmp(self::text(run, text, &y, &mut by))
        }
        _ => x.b.cmp(&y.b),
    }
}

pub(crate) fn checked_int(d: f64) -> Option<i64> {
    (d.is_finite() && d > i64::MIN as f64 && d < i64::MAX as f64).then_some(d as i64)
}

pub(crate) fn checked_uint(d: f64) -> Option<u64> {
    (0.0..18446744073709551616.0).contains(&d).then_some(d as u64)
}

/// The order of two numbers of any kinds, as cel-go has it. NaN is unordered, and so is an operand
/// that is not a number.
pub(crate) fn num_cmp(x: Slot, y: Slot) -> Option<Ordering> {
    let double_int = |d: f64, i: i64| {
        if d < i64::MIN as f64 {
            Some(Ordering::Less)
        } else if d > i64::MAX as f64 {
            Some(Ordering::Greater)
        } else {
            d.partial_cmp(&(i as f64))
        }
    };
    let double_uint = |d: f64, u: u64| {
        if d < 0.0 {
            Some(Ordering::Less)
        } else if d > u64::MAX as f64 {
            Some(Ordering::Greater)
        } else {
            d.partial_cmp(&(u as f64))
        }
    };
    let int_uint = |i: i64, u: u64| if i < 0 || u > i64::MAX as u64 { Ordering::Less } else { i.cmp(&(u as i64)) };
    let (a, b) = (x.b, y.b);
    match (x.tag(), y.tag()) {
        (kind::DOUBLE, _) if x.as_double().is_nan() => None,
        (_, kind::DOUBLE) if y.as_double().is_nan() => None,
        (kind::INT, kind::INT) => Some((a as i64).cmp(&(b as i64))),
        (kind::UINT, kind::UINT) => Some(a.cmp(&b)),
        (kind::DOUBLE, kind::DOUBLE) => x.as_double().partial_cmp(&y.as_double()),
        (kind::INT, kind::UINT) => Some(int_uint(a as i64, b)),
        (kind::UINT, kind::INT) => Some(int_uint(b as i64, a).reverse()),
        (kind::DOUBLE, kind::INT) => double_int(x.as_double(), b as i64),
        (kind::INT, kind::DOUBLE) => double_int(y.as_double(), a as i64).map(Ordering::reverse),
        (kind::DOUBLE, kind::UINT) => double_uint(x.as_double(), b),
        (kind::UINT, kind::DOUBLE) => double_uint(y.as_double(), a).map(Ordering::reverse),
        _ => None,
    }
}
