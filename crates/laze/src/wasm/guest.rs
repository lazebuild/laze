//! The call ABI (`spec/abi.md`) for a guest written in Rust.
//!
//! The code that `templates/rust` generates for a world calls this module:
//!
//! - The guest exports [`realloc`] as `cabi_realloc`.
//! - Each export calls [`export`] with an [`Implementation`] of its interface.
//! - Each interface that the guest imports is an [`Import`], which a typed client calls.
//! - [`World`] implements the guest's [`info`](super::info).
//!
//! A call that breaks the ABI panics, and so does an implementation that fails. A panic traps, and
//! the host then drops the guest. An error that the guest's caller handles is part of the func's
//! result type instead. When the host refuses a sink or a source the export returns, and the host
//! discards its result.

use std::cell::RefCell;
use std::rc::Rc;
use std::fs::File;
use std::io::{Read, Write};
use std::mem::ManuallyDrop;
use std::vec::Vec;

use super::info::{FuncInfo, Info};
use super::{arg, export_name, lift, lower, MAX_LEN};
use crate::link::{Arg, ArgKind, Call, CallError, Implementation, Refused, Sink, Source, Values};
use crate::view::{Arena, List, Ref, View};
use crate::{Interface, Type, RESERVED};

/// The most buffers that the guest holds for its host at once. [`realloc`] makes one, and so does
/// each [`export`] with a result in memory. The host frees them.
pub const MAX_BUFFERS: usize = 64;

const MAX_ARGS: usize = 8;

const MAX_PARAMS: usize = 17;

/// A region of guest memory that the host owns. `bytes` holds it from `start` on.
#[derive(Clone, Default)]
struct Held {
    at: u32,
    len: u32,
    start: u32,
    bytes: Option<Rc<Vec<u8>>>,
}

impl Held {
    fn region(&self) -> &[u8] {
        let b = self.bytes.as_deref().expect("a held region");
        &b[self.start as usize..][..self.len as usize]
    }
}

struct State {
    held: [Held; MAX_BUFFERS],
    copies: Vec<Arena>,
    /// The address and fd of each sink and source of the export in progress. The guest may pass
    /// them to an import.
    fds: Vec<(usize, u32)>,
    /// Whether the host refused a sink or a source of the export in progress, and the guest was told.
    /// An import with a scalar result or none does not tell it.
    refused: bool,
}

thread_local! {
    static STATE: RefCell<State> = const {
        RefCell::new(State { held: [const { Held { at: 0, len: 0, start: 0, bytes: None } }; MAX_BUFFERS], copies: Vec::new(), fds: Vec::new(), refused: false })
    };
}

/// The fd of a sink or a source that the host opened for the export in progress (`spec/abi.md`
/// Sinks and sources). Dropping this does not close the fd.
struct Fd {
    file: ManuallyDrop<File>,
}

impl Fd {
    #[allow(unsafe_code)]
    fn new(fd: u32) -> Fd {
        use std::os::fd::FromRawFd;
        let fd = i32::try_from(fd).expect("laze: an fd below 2^31");
        // SAFETY: the host keeps the fd open until the call returns, and this does not outlive the
        // call. ManuallyDrop leaves the fd for the host to close.
        let file = ManuallyDrop::new(unsafe { File::from_raw_fd(fd) });
        Fd { file }
    }
}

impl Sink for Fd {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Refused> {
        self.file.write_all(bytes).map_err(|_| refuse())
    }
}

impl Source for Fd {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused> {
        self.file.read(buf).map_err(|_| refuse())
    }
}

/// Records that the host refused a sink or a source of the export in progress.
fn refuse() -> Refused {
    STATE.with_borrow_mut(|s| s.refused = true);
    Refused
}

/// A sink of values of `ty` over an [`Fd`]. It writes each as a contained value, with its length in
/// the reserved bytes 0 to 3.
struct FdValues<'t> {
    fd: Fd,
    ty: Type<'t>,
    copy: Arena,
}

impl<'t> FdValues<'t> {
    fn new(fd: u32, ty: Type<'t>) -> FdValues<'t> {
        FdValues { fd: Fd::new(fd), ty, copy: Arena::with_max(MAX_LEN - 1) }
    }
}

impl Values for FdValues<'_> {
    fn put(&mut self, v: View<'_>) -> Result<(), Refused> {
        self.copy.clear();
        self.ty.copy(v, &mut self.copy).map_err(|_| Refused)?;
        let len = self.copy.len();
        self.copy.as_bytes_mut()[..4].copy_from_slice(&len.to_le_bytes());
        self.fd.write(self.copy.as_bytes())
    }
}

enum Port<'t> {
    Sink(Fd),
    Values(FdValues<'t>),
    Source(Fd),
}

fn address<T: ?Sized>(x: &T) -> usize {
    core::ptr::from_ref(x).cast::<()>() as usize
}

fn addr(b: &[u8]) -> u32 {
    u32::try_from(b.as_ptr() as usize).expect("laze: a 32-bit address")
}

/// `cabi_realloc`, which the host calls in two forms:
///
/// - `(0, 0, 1, n)` returns a zeroed buffer of `n` bytes, for an argument or for the result of an
///   import. The guest holds the buffer until the host frees it, or until the call of the import
///   takes it.
/// - `(ptr, len, 1, 0)` frees the `len` bytes at `ptr`, which are such a buffer or the result of an
///   export.
///
/// Traps on any other arguments, on a region that the guest does not hold, if `n` is 2^28 or more,
/// and if the guest already holds [`MAX_BUFFERS`].
pub fn realloc(old: u32, old_size: u32, align: u32, new_size: u32) -> u32 {
    assert!(align == 1, "laze: cabi_realloc of alignment {align}");
    if new_size == 0 && old != 0 {
        STATE.with_borrow_mut(|s| *find(&mut s.held, old, old_size) = Held::default());
        return 0;
    }
    assert!(old == 0 && old_size == 0, "laze: cabi_realloc only allocates and frees");
    assert!(new_size < MAX_LEN, "laze: cabi_realloc of 2^28 bytes or more");
    let buf = vec![0; new_size as usize + 1];
    let at = addr(&buf);
    hold(Held { at, len: new_size, start: 0, bytes: Some(Rc::new(buf)) });
    at
}

fn hold(h: Held) {
    STATE.with_borrow_mut(|s| {
        let slot = s.held.iter_mut().find(|b| b.bytes.is_none()).expect("laze: more buffers held than MAX_BUFFERS");
        *slot = h;
    });
}

fn find(held: &mut [Held], at: u32, len: u32) -> &mut Held {
    let h = held.iter_mut().find(|b| b.bytes.is_some() && b.at == at);
    let h = h.expect("laze: no region held at the pointer");
    assert_eq!(h.len, len, "laze: a length that is not the region's");
    h
}

/// The region of `len` bytes at `ptr`. Traps if the guest does not hold it.
fn borrow(ptr: u32, len: u32) -> Held {
    STATE.with_borrow_mut(|s| find(&mut s.held, ptr, len).clone())
}

/// Removes the buffer of `len` bytes that [`realloc`] made at `ptr` for the result of an import.
/// Traps if the guest does not hold it.
fn take(ptr: u32, len: u32) -> Vec<u8> {
    let h = STATE.with_borrow_mut(|s| core::mem::take(find(&mut s.held, ptr, len)));
    let mut buf = Rc::try_unwrap(h.bytes.expect("a held region")).expect("a buffer that no call borrows");
    buf.truncate(len as usize);
    buf
}

/// Holds `bytes` until the host frees the region of `len` bytes at `start`, and returns the address
/// of a pointer and a length of that region.
fn give(mut bytes: Vec<u8>, start: u32, len: u32) -> u32 {
    let n = bytes.len();
    bytes.reserve_exact(8);
    let at = addr(&bytes) + start;
    bytes.extend_from_slice(&at.to_le_bytes());
    bytes.extend_from_slice(&len.to_le_bytes());
    let pair = addr(&bytes) + n as u32;
    hold(Held { at, len, start, bytes: Some(Rc::new(bytes)) });
    pair
}

/// Runs an export: the member at index `member` of `implementation`.
///
/// `raw` holds the core params as bits, with an `i32` or `f32` in the low 32. The core result is
/// returned in the same way. It is a scalar, the address of the pointer and length of a result in
/// memory, or 0 for a func without a result.
///
/// The guest holds the result in memory until the host frees it.
///
/// If the host refused a write or a read of the implementation, or an import with a result in memory,
/// this returns 0 or an empty result in memory, which the host does not read, whatever the
/// implementation returned. Traps if an argument breaks the ABI, if the implementation fails
/// otherwise, or if its result is [`MAX_LEN`] bytes or more.
pub fn export(implementation: &dyn Implementation, member: u32, raw: &[u64]) -> u64 {
    let interface = implementation.interface();
    let m = interface.members().get(member);
    let params = m.params();
    let mut buffers: [Held; MAX_ARGS] = Default::default();
    let mut ports = Vec::new();
    let (mut i, mut b) = (0, 0);
    for p in params.iter() {
        let ty = interface.at(p.type_());
        let fd = raw[i] as u32;
        match ty.arg_kind() {
            ArgKind::Scalar => {}
            ArgKind::Sink => ports.push(Port::Sink(Fd::new(fd))),
            ArgKind::Source => ports.push(Port::Source(Fd::new(fd))),
            ArgKind::Values => ports.push(Port::Values(FdValues::new(fd, ty.at(ty.node().elem_ty())))),
            ArgKind::Text | ArgKind::Bytes | ArgKind::Value => {
                buffers[b] = borrow(raw[i] as u32, raw[i + 1] as u32);
                b += 1;
            }
        }
        i += super::params(ty).len();
    }
    let fds = ports.iter().map(|p| match p {
        Port::Sink(f) | Port::Source(f) => (address(f), raw_fd(f)),
        Port::Values(f) => (address(f), raw_fd(&f.fd)),
    });
    STATE.with_borrow_mut(|s| (s.fds, s.refused) = (fds.collect(), false));
    let mut args = Vec::with_capacity(params.len() as usize);
    let (mut i, mut b) = (0, 0);
    let mut ports = ports.iter_mut();
    for p in params.iter() {
        let ty = interface.at(p.type_());
        args.push(match ty.arg_kind() {
            ArgKind::Scalar => Arg::Scalar(raw[i]),
            ArgKind::Sink | ArgKind::Values | ArgKind::Source => match ports.next().expect("a port for each sink and source") {
                Port::Sink(f) => Arg::Sink(f),
                Port::Values(f) => Arg::Values(f),
                Port::Source(f) => Arg::Source(f),
            },
            ArgKind::Text | ArgKind::Bytes | ArgKind::Value => {
                b += 1;
                arg(ty, buffers[b - 1].region()).unwrap_or_else(|e| panic!("laze: {e}"))
            }
        });
        i += super::params(ty).len();
    }
    let mut out = Arena::with_max(MAX_LEN - 1);
    let mut call = Call::new(&mut out);
    let r = implementation.call(member, &mut args, &mut call);
    drop(args);
    let refused = STATE.with_borrow_mut(|s| {
        s.fds.clear();
        s.refused
    });
    let r = if refused { 0 } else { r.unwrap_or_else(|e| panic!("laze: {e}")) };
    let Some(t) = m.type_().get() else { return 0 };
    let kind = interface.at(t).arg_kind();
    if refused && kind != ArgKind::Scalar {
        return u64::from(give(Vec::new(), 0, 0));
    }
    if kind == ArgKind::Scalar {
        return r;
    }
    let (start, len) = match kind {
        ArgKind::Value => (0, out.len()),
        _ => {
            let v = View { mem: out.as_bytes(), off: RESERVED };
            (v.u32(0), v.u32(4))
        }
    };
    u64::from(give(out.into_vec(), start, len))
}

fn raw_fd(f: &Fd) -> u32 {
    use std::os::fd::AsRawFd;
    f.file.as_raw_fd() as u32
}

/// The fd of the sink or source `x`. Fails if the host did not open it for the export in progress,
/// since a guest can't make its own.
fn fd_of<T: ?Sized>(x: &T) -> Result<u32, CallError> {
    let at = address(x);
    let fd = STATE.with_borrow(|s| s.fds.iter().find(|&&(a, _)| a == at).map(|&(_, fd)| fd));
    fd.ok_or_else(|| CallError::Failed("a sink or a source that the host did not open for this call".into()))
}

/// An interface that the guest imports. Its members call the wasm imports.
pub struct Import {
    interface: Interface<'static>,
    funcs: &'static [fn(&[u64]) -> u64],
}

impl Import {
    /// An import of `interface`, with a func of `funcs` for each member in order. Each func calls
    /// its wasm import with the core params that it is given, as the bits that [`export`] takes,
    /// and returns the core result. For a result in memory the last param is the address that the
    /// host writes its pointer and length to.
    pub const fn new(interface: Interface<'static>, funcs: &'static [fn(&[u64]) -> u64]) -> Self {
        Import { interface, funcs }
    }
}

impl Implementation for Import {
    fn interface(&self) -> Interface<'_> {
        self.interface
    }

    /// Calls the import of `member`. A value that is not contained is copied first.
    ///
    /// Once the host has refused a sink or a source of the export in progress, it runs no import
    /// and writes no result in memory. The call then fails with [`CallError::Refused`].
    fn call(&self, member: u32, args: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
        let m = self.interface.members().get(member);
        if args.len() != m.params().len() as usize {
            return Err(CallError::Failed("the arguments are not those of the member".into()));
        }
        let mut copies = STATE.with_borrow_mut(|s| core::mem::take(&mut s.copies));
        copies.resize_with(MAX_ARGS, Arena::new);
        let mut raw = [0u64; MAX_PARAMS];
        let mut i = 0;
        let mut spare = copies.iter_mut();
        for (p, a) in m.params().iter().zip(args.iter()) {
            let ty = self.interface.at(p.type_());
            let port = match a {
                Arg::Scalar(x) => Some(Ok(*x)),
                Arg::Sink(x) => Some(fd_of(&**x).map(u64::from)),
                Arg::Values(x) => Some(fd_of(&**x).map(u64::from)),
                Arg::Source(x) => Some(fd_of(&**x).map(u64::from)),
                _ => None,
            };
            if let Some(x) = port {
                raw[i] = x?;
                i += 1;
                continue;
            }
            let copy = spare.next().expect("at most 8 arguments in memory");
            let bytes = lower(ty, a, call.out, copy)?;
            (raw[i], raw[i + 1]) = (u64::from(addr(bytes)), bytes.len() as u64);
            i += 2;
        }
        let result = m.type_().get().map(|t| self.interface.at(t));
        let in_memory = result.is_some_and(|t| t.arg_kind() != ArgKind::Scalar);
        let mut pair = [0u8; 8];
        if in_memory {
            let at = core::ptr::addr_of_mut!(pair) as usize;
            raw[i] = u64::from(u32::try_from(at).expect("laze: a 32-bit address"));
            i += 1;
        }
        let r = (self.funcs[member as usize])(&raw[..i]);
        STATE.with_borrow_mut(|s| s.copies = copies);
        let Some(t) = result.filter(|_| in_memory) else { return Ok(r) };
        // The host writes the pair through its address during the call, or leaves it if it ran no
        // import.
        let word = |i: usize| u32::from_le_bytes([pair[i], pair[i + 1], pair[i + 2], pair[i + 3]]);
        if word(0) == 0 {
            refuse();
            return Err(CallError::Refused);
        }
        let bytes = take(word(0), word(4));
        lift(t, &bytes, call.out)?;
        Ok(0)
    }
}

/// The interfaces of a guest's world. It implements the interface [`info`](super::info) for the
/// guest.
pub struct World {
    /// The interfaces that the guest exports.
    pub exports: &'static [Interface<'static>],
    /// The interfaces that the guest imports.
    pub imports: &'static [Interface<'static>],
}

impl Info for World {
    fn funcs(&self, out: &mut Arena, result: Ref<List<'static, FuncInfo<'static>>>) -> Result<(), CallError> {
        let all = || self.exports.iter().map(|&x| (x, false)).chain(self.imports.iter().map(|&x| (x, true)));
        let funcs = out.alloc_list::<FuncInfo>(all().map(|(x, _)| x.members().len()).sum())?;
        out.at(result).set(funcs);
        let mut k = 0;
        for (x, import) in all() {
            for (j, m) in (0..).zip(x.members().iter()) {
                let name = out.alloc_str(&export_name(x, j))?;
                let mut f = out.at(funcs.at(k));
                f.set_name(name);
                f.set_import(import);
                f.hash().set(m.hash().bytes());
                k += 1;
            }
        }
        Ok(())
    }
}
