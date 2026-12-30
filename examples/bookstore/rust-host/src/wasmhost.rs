use std::cell::Cell;
use std::io::Write as _;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex, TryLockError};

use anyhow::{anyhow, bail, Result};
use laze::formats::layout::NodeKind;
use laze::link::{Arg, ArgKind, Call, CallError, Implementation, Refused, Sink, Source, Values};
use laze::view::{Arena, List, View};
use laze::wasm::info::{FuncInfo, InfoClient, INTERFACE_INFO};
use laze::wasm::{self, ValType};
use laze::{Interface, Type, RESERVED};
use wasmtime::{format_err, Caller, Engine, Extern, Func, FuncType, Linker, Memory, Store, TypedFunc, Val};
use wasmtime_wasi::p1::{self, WasiP1Ctx};
use wasmtime_wasi::WasiCtxBuilder;

const MAX_PARAMS: usize = 17;

const MAX_MEMORIES: usize = 8;

/// The fd of the first sink or source of a call, above every fd of WASI (`spec/abi.md` Sinks and
/// sources).
const FD_BASE: u32 = 1 << 30;

/// The errnos of `wasi_snapshot_preview1` that the host returns.
const EBADF: i32 = 8;
const EIO: i32 = 29;
/// The most bytes that the host reads from a source at once.
const READ_BYTES: usize = 1 << 16;

/// The data of the store of a guest.
struct Ctx {
    wasi: WasiP1Ctx,
    fds: Fds,
}

/// The sinks and sources of the export in progress, which the host serves as fds.
#[derive(Default)]
struct Fds {
    /// The kind of each sink and source, whose fd is `FD_BASE` plus its index. It is empty between
    /// calls.
    kinds: Vec<ArgKind>,
    relay: Option<Relay>,
    /// Whether the caller refused a write or a read. The host then refuses every later one and runs
    /// no import, and the call fails `refused`.
    refused: bool,
    /// A buffer that each write and read reuses.
    bytes: Vec<u8>,
}

/// A request to write to a sink or to read from a source. The thread of the guest sends it to the
/// thread of the caller, which holds the sinks and sources, and gets it back with the answer.
struct Ask {
    port: u32,
    read: bool,
    /// The bytes to write, or the bytes read.
    bytes: Vec<u8>,
    /// Whether the caller took the bytes or gave some.
    ok: bool,
}

/// The two channels of a call with sinks or sources. Neither buffers an [`Ask`].
struct Relay {
    ask: SyncSender<Ask>,
    answer: Receiver<Ask>,
}

impl Relay {
    fn ask(&self, port: u32, read: bool, bytes: Vec<u8>) -> Ask {
        self.ask.send(Ask { port, read, bytes, ok: false }).expect("a caller that waits for its call");
        self.answer.recv().expect("a caller that answers")
    }
}

pub struct Instance {
    state: Mutex<State>,
    info: Arena,
}

struct State {
    store: Store<Ctx>,
    instance: wasmtime::Instance,
    memory: Memory,
    realloc: TypedFunc<(u32, u32, u32, u32), u32>,
    scratch: Arc<Mutex<Scratch>>,
    work: Arena,
    copies: [Arena; MAX_MEMORIES],
    broken: Option<String>,
}

/// The arenas of an import. A call of an import holds them, and so does a call of the guest's
/// `cabi_realloc`, so an import that the guest calls from either fails `busy`.
#[derive(Default)]
struct Scratch {
    out: Arena,
    work: Arena,
    copy: Arena,
}

impl Instance {
    pub fn instantiate(engine: &Engine, wasm: &[u8], imports: &[&'static dyn Implementation]) -> Result<Instance> {
        let module = wasmtime::Module::new(engine, wasm)?;
        for i in module.imports().filter(|i| i.module() != "wasi_snapshot_preview1") {
            let Some(x) = imports.iter().map(|m| m.interface()).find(|&x| wasm::module_name(x) == i.module()) else {
                bail!("missing_interface: {}", i.module());
            };
            if !x.members().iter().any(|m| wasm::field_name(m.name().as_str()) == i.name()) {
                bail!("missing_func: {}#{}", i.module(), i.name());
            }
        }
        let mut linker = Linker::new(engine);
        p1::add_to_linker_sync(&mut linker, |cx: &mut Ctx| &mut cx.wasi)?;
        linker.allow_shadowing(true);
        linker.func_wrap("wasi_snapshot_preview1", "fd_write", fd_write)?;
        linker.func_wrap("wasi_snapshot_preview1", "fd_read", fd_read)?;
        let scratch = Arc::new(Mutex::new(Scratch::default()));
        for &host in imports {
            let x = host.interface();
            let module_name = wasm::module_name(x);
            for (j, m) in (0..).zip(x.members().iter()) {
                let ty = import_type(engine, x, j);
                let field = wasm::field_name(m.name().as_str());
                let scratch = scratch.clone();
                linker.func_new(&module_name, &field, ty, move |caller, params, results| {
                    let mut scratch = scratch.try_lock().map_err(|_| CallError::Busy)?;
                    serve(host, j, &mut scratch, caller, params, results)
                })?;
            }
        }
        let wasi = WasiCtxBuilder::new().inherit_stderr().build_p1();
        let mut store = Store::new(engine, Ctx { wasi, fds: Fds::default() });
        let instance = linker.instantiate(&mut store, &module)?;
        if let Some(init) = instance.get_func(&mut store, "_initialize") {
            init.typed::<(), ()>(&store)?.call(&mut store, ())?;
        }
        let memory = instance.get_memory(&mut store, "memory").ok_or_else(|| anyhow!("the guest exports no memory"))?;
        let realloc = instance.get_typed_func(&mut store, "cabi_realloc")?;
        if instance.get_func(&mut store, &wasm::export_name(INTERFACE_INFO, 0)).is_none() {
            bail!("missing_info");
        }
        let mut state = State { store, instance, memory, realloc, scratch, work: Arena::new(), copies: Default::default(), broken: None };
        let funcs = vec![state.func(INTERFACE_INFO, 0)?];
        let mut guest = Instance { state: Mutex::new(state), info: Arena::new() };
        let mut info = Arena::new();
        {
            let export = Export { instance: &guest, interface: INTERFACE_INFO, funcs };
            let client = InfoClient::new(&export)?;
            client.funcs(&mut Call::new(&mut info))?;
        }
        guest.info = info;
        for &host in imports {
            let x = host.interface();
            for (j, m) in (0..).zip(x.members().iter()) {
                let name = wasm::export_name(x, j);
                if let Some(f) = guest.funcs().iter().find(|f| f.import() && f.name().as_str() == name)
                    && f.hash().bytes() != m.hash().bytes()
                {
                    bail!("incompatible_func: {name}");
                }
            }
        }
        Ok(guest)
    }

    fn funcs(&self) -> List<'_, FuncInfo<'_>> {
        self.info.get(self.info.ref_at::<List<FuncInfo>>(RESERVED))
    }

    pub fn export<'a>(&'a self, interface: Interface<'a>) -> Result<Export<'a>> {
        let mut funcs = Vec::new();
        let mut s = self.state.lock().expect("an instance that did not panic");
        for (j, m) in (0..).zip(interface.members().iter()) {
            let name = wasm::export_name(interface, j);
            let f = self.funcs().iter().find(|f| !f.import() && f.name().as_str() == name);
            let f = f.ok_or_else(|| anyhow!("missing_func: {name}"))?;
            if f.hash().bytes() != m.hash().bytes() {
                bail!("incompatible_func: {name}");
            }
            funcs.push(s.func(interface, j)?);
        }
        Ok(Export { instance: self, interface, funcs })
    }
}

pub struct Export<'a> {
    instance: &'a Instance,
    interface: Interface<'a>,
    funcs: Vec<Func>,
}

impl Implementation for Export<'_> {
    fn interface(&self) -> Interface<'_> {
        self.interface
    }

    fn height(&self) -> u32 {
        1
    }

    fn call(&self, member: u32, args: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
        let mut s = match self.instance.state.try_lock() {
            Ok(s) => s,
            Err(TryLockError::WouldBlock) => return Err(CallError::Busy),
            Err(TryLockError::Poisoned(_)) => return Err(CallError::Failed("the instance panicked".into())),
        };
        if let Some(why) = &s.broken {
            return Err(CallError::Failed(format!("the instance is broken: {why}")));
        }
        s.call(self.interface, member, self.funcs[member as usize], args, call)
    }
}

impl State {
    fn func(&mut self, x: Interface<'_>, member: u32) -> Result<Func> {
        let name = wasm::export_name(x, member);
        let func = self.instance.get_func(&mut self.store, &name).ok_or_else(|| anyhow!("missing_func: {name}"))?;
        let (params, result, _) = signature(x, member);
        if !func.ty(&self.store).matches(&FuncType::new(self.store.engine(), params, result)) {
            bail!("incompatible_func: {name}");
        }
        Ok(func)
    }

    /// Frees the `len` bytes at `ptr` that the guest holds for the host, which are an argument or a
    /// result (`spec/abi.md` Call).
    fn free(&mut self, ptr: u32, len: u32) -> Result<(), CallError> {
        let _busy = self.scratch.lock().expect("an instance that did not panic");
        match self.realloc.call(&mut self.store, (ptr, len, 1, 0)) {
            Ok(_) => Ok(()),
            Err(e) => Err(broke(&mut self.broken, format!("{e:#}"))),
        }
    }

    /// Calls `func`, the export of `member` of `x`. If the member has sinks or sources, the guest
    /// runs on another thread while this one serves its writes and reads, because the sinks and
    /// sources of the caller may not leave this thread.
    fn call(
        &mut self,
        x: Interface<'_>,
        member: u32,
        func: Func,
        args: &mut [Arg<'_>],
        call: &mut Call<'_>,
    ) -> Result<u64, CallError> {
        let m = x.members().get(member);
        if args.len() != m.params().len() as usize {
            return Err(CallError::Failed("the arguments are not those of the member".into()));
        }
        self.store.data_mut().fds.refused = false;
        let mut params = [const { Val::I32(0) }; MAX_PARAMS];
        let mut n = 0;
        let mut lowered = [(0, &[][..]); MAX_MEMORIES];
        let mut given = [(0, 0); MAX_MEMORIES];
        let mut copies = (0..).zip(&mut self.copies);
        let mut k = 0;
        let mut ports = Vec::new();
        for (j, (p, a)) in m.params().iter().zip(args.iter()).enumerate() {
            let ty = x.at(p.type_());
            match (a, ty.arg_kind()) {
                (&Arg::Scalar(bits), ArgKind::Scalar) => {
                    params[n] = scalar(ty, bits)?;
                    n += 1;
                }
                (Arg::Sink(_), ArgKind::Sink) | (Arg::Values(_), ArgKind::Values) | (Arg::Source(_), ArgKind::Source) => {
                    params[n] = Val::I32((FD_BASE + ports.len() as u32) as i32);
                    n += 1;
                    ports.push((j, ty.arg_kind(), ty.at(ty.node().elem_ty())));
                }
                _ => {
                    let (i, copy) = copies.next().expect("at most 8 arguments in memory");
                    lowered[i] = (n, wasm::lower(ty, a, &mut self.work, copy)?);
                    (n, k) = (n + 2, i + 1);
                }
            }
        }
        for (j, &(i, bytes)) in lowered[..k].iter().enumerate() {
            let len = bytes.len() as u32;
            let _busy = self.scratch.lock().expect("an instance that did not panic");
            let ptr = match self.realloc.call(&mut self.store, (0, 0, 1, len)) {
                Ok(ptr) => ptr,
                Err(e) => return Err(broke(&mut self.broken, format!("{e:#}"))),
            };
            let mem = self.memory.data_mut(&mut self.store);
            if let Err(CallError::Failed(e)) = wasm::region(mem, ptr, len) {
                return Err(broke(&mut self.broken, e));
            }
            mem[ptr as usize..][..len as usize].copy_from_slice(bytes);
            (params[i], params[i + 1]) = (Val::I32(ptr as i32), Val::I32(len as i32));
            given[j] = (ptr, len);
        }
        let result = m.type_().get().map(|t| x.at(t));
        let params = &params[..n];
        let r = if ports.is_empty() { self.run(func, params, result) } else { self.relay(func, params, result, args, &ports) };
        let r = r.and_then(|r| self.finish(r, result, call.out));
        if self.broken.is_none() {
            for &(ptr, len) in &given[..k] {
                self.free(ptr, len)?;
            }
        }
        r
    }

    /// Runs `func` with `params`, and returns its core result, or a 0 if it has none.
    fn run(&mut self, func: Func, params: &[Val], result: Option<Type<'_>>) -> Result<Val, CallError> {
        let mut results = [Val::I32(0)];
        match func.call(&mut self.store, params, &mut results[..usize::from(result.is_some())]) {
            Ok(()) => Ok(results[0]),
            Err(e) => Err(broke(&mut self.broken, format!("{e:#}"))),
        }
    }

    /// Runs [`State::run`] on another thread, and serves the sinks and sources of `args` on this one.
    /// Their fds are open until `func` returns.
    fn relay(
        &mut self,
        func: Func,
        params: &[Val],
        result: Option<Type<'_>>,
        args: &mut [Arg<'_>],
        ports: &[(usize, ArgKind, Type<'_>)],
    ) -> Result<Val, CallError> {
        let (ask, asked) = sync_channel(0);
        let (answer, answered) = sync_channel(0);
        let fds = &mut self.store.data_mut().fds;
        fds.kinds = ports.iter().map(|p| p.1).collect();
        fds.relay = Some(Relay { ask, answer: answered });
        let (r, wrong) = std::thread::scope(|scope| {
            let guest = scope.spawn(|| {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.run(func, params, result)));
                let fds = &mut self.store.data_mut().fds;
                (fds.relay, fds.kinds) = (None, Vec::new());
                r.unwrap_or_else(|p| std::panic::resume_unwind(p))
            });
            let wrong = serve_ports(&asked, &answer, args, ports);
            (guest.join().unwrap_or_else(|p| std::panic::resume_unwind(p)), wrong)
        });
        match wrong {
            Some(e) => Err(broke(&mut self.broken, e)),
            None => r,
        }
    }

    /// Lifts the core result `r` of a call into `out`. If the caller refused a write or a read, the
    /// call fails `refused` and the result is not read.
    fn finish(&mut self, r: Val, result: Option<Type<'_>>, out: &mut Arena) -> Result<u64, CallError> {
        let refused = self.store.data().fds.refused;
        let Some(t) = result else { return if refused { Err(CallError::Refused) } else { Ok(0) } };
        if t.arg_kind() == ArgKind::Scalar {
            return if refused { Err(CallError::Refused) } else { Ok(bits(&r)) };
        }
        let Val::I32(at) = r else { unreachable!("a func whose type wasmtime checked") };
        let mem = self.memory.data(&self.store);
        let (ptr, len) = match wasm::pair(mem, at as u32) {
            Ok(b) => ((b.as_ptr() as usize - mem.as_ptr() as usize) as u32, b.len() as u32),
            Err(CallError::Failed(e)) => return Err(broke(&mut self.broken, e)),
            Err(e) => return Err(e),
        };
        let lifted = if refused { Err(CallError::Refused) } else { wasm::lift(t, &mem[ptr as usize..][..len as usize], out) };
        if let Err(CallError::Failed(e)) = lifted {
            return Err(broke(&mut self.broken, e));
        }
        self.free(ptr, len)?;
        lifted?;
        if t.arg_kind() == ArgKind::Value
            && let Err(e) = t.validate(&mut self.work, View { mem: out.as_bytes(), off: RESERVED })
        {
            return Err(broke(&mut self.broken, format!("the result is not valid: {e}")));
        }
        Ok(0)
    }
}

/// Serves the requests of a guest until it returns. `ports` holds the index in `args`, the kind and
/// the element type of each sink and source. Returns how the guest broke the ABI, if it wrote an
/// invalid value or only a part of one.
fn serve_ports(asked: &Receiver<Ask>, answer: &SyncSender<Ask>, args: &mut [Arg<'_>], ports: &[(usize, ArgKind, Type<'_>)]) -> Option<String> {
    let mut partial: Vec<Vec<u8>> = vec![Vec::new(); ports.len()];
    let mut work = Arena::new();
    let mut wrong = None;
    while let Ok(mut a) = asked.recv() {
        let (j, _, ty) = ports[a.port as usize];
        a.ok = match (&mut args[j], a.read) {
            (Arg::Sink(s), false) => s.write(&a.bytes).is_ok(),
            (Arg::Source(s), true) => match s.read(&mut a.bytes) {
                Ok(n) => {
                    a.bytes.truncate(n);
                    true
                }
                Err(Refused) => false,
            },
            (Arg::Values(v), false) => {
                let p = &mut partial[a.port as usize];
                p.extend_from_slice(&a.bytes);
                match put(&mut **v, ty, p, &mut work) {
                    Ok(r) => r.is_ok(),
                    Err(e) => {
                        wrong.get_or_insert(e);
                        false
                    }
                }
            }
            _ => unreachable!("an ask that the fd's kind allows"),
        };
        if answer.send(a).is_err() {
            break;
        }
    }
    if partial.iter().any(|p| !p.is_empty()) {
        wrong.get_or_insert_with(|| "a sink of values ends inside a value".into());
    }
    wrong
}

/// Moves each whole value at the start of `bytes` to `values`. Each is a contained value of `ty`
/// with its length in the reserved bytes 0 to 3 (`spec/abi.md` Sinks and sources).
fn put(values: &mut dyn Values, ty: Type<'_>, bytes: &mut Vec<u8>, work: &mut Arena) -> Result<Result<(), Refused>, String> {
    let mut at = 0;
    while let Some(head) = bytes[at..].first_chunk() {
        let len = u32::from_le_bytes(*head);
        if !(RESERVED..wasm::MAX_LEN).contains(&len) {
            return Err(format!("a value of {len} bytes"));
        }
        let Some(value) = bytes.get_mut(at..at + len as usize) else { break };
        value[..4].fill(0);
        match wasm::validate_contained(ty, work, View { mem: value, off: RESERVED }) {
            Ok(true) => {}
            Ok(false) => return Err("a value that is not contained".into()),
            Err(e) => return Err(format!("a value that is not valid: {e}")),
        }
        if values.put(View { mem: value, off: RESERVED }).is_err() {
            bytes.clear();
            return Ok(Err(Refused));
        }
        at += len as usize;
    }
    bytes.drain(..at);
    Ok(Ok(()))
}

/// Writes to a sink of the export in progress. This func replaces the `fd_write` of WASI and cannot
/// call it, so it also serves stdio: it drops what the guest writes to fd 1, and copies fd 2 to the
/// stderr of the host.
fn fd_write(mut caller: Caller<'_, Ctx>, fd: i32, iovs: i32, n: i32, written: i32) -> wasmtime::Result<i32> {
    let memory = guest_memory(&mut caller)?;
    let (mem, cx) = memory.data_and_store_mut(&mut caller);
    let fds = &mut cx.fds;
    let mut bytes = std::mem::take(&mut fds.bytes);
    bytes.clear();
    for at in iovecs(mem, iovs, n)? {
        let b = wasm::pair(mem, at)?;
        // Buffers can overlap, so their total can be larger than the memory of the guest.
        if bytes.len() + b.len() >= wasm::MAX_LEN as usize {
            return Err(CallError::Failed("a write of 2^28 bytes or more".into()).into());
        }
        bytes.extend_from_slice(b);
    }
    let total = bytes.len() as u32;
    let errno = match (fd as u32).checked_sub(FD_BASE) {
        None if fd == 1 => 0,
        None if fd == 2 => std::io::stderr().write_all(&bytes).map_or(EIO, |()| 0),
        None => EBADF,
        Some(port) if !matches!(fds.kinds.get(port as usize), Some(ArgKind::Sink | ArgKind::Values)) => EBADF,
        Some(_) if fds.refused => EIO,
        Some(port) => {
            let a = fds.relay.as_ref().expect("a relay for a call with fds").ask(port, false, bytes);
            (bytes, fds.refused) = (a.bytes, !a.ok);
            if a.ok { 0 } else { EIO }
        }
    };
    fds.bytes = bytes;
    if errno == 0 {
        wasm::region(mem, written as u32, 4)?;
        mem[written as usize..][..4].copy_from_slice(&total.to_le_bytes());
    }
    Ok(errno)
}

/// The addresses of the `n` pairs of a pointer and a length at `iovs`.
fn iovecs(mem: &[u8], iovs: i32, n: i32) -> Result<impl Iterator<Item = u32> + Clone + use<>, CallError> {
    let (at, n) = (iovs as u32, n as u32);
    wasm::region(mem, at, n.saturating_mul(8))?;
    Ok((0..n).map(move |k| at + 8 * k))
}

/// Reads a source of the export in progress. This func replaces the `fd_read` of WASI as
/// [`fd_write`] does. Fd 0 is at its end.
fn fd_read(mut caller: Caller<'_, Ctx>, fd: i32, iovs: i32, n: i32, read: i32) -> wasmtime::Result<i32> {
    let memory = guest_memory(&mut caller)?;
    let (mem, cx) = memory.data_and_store_mut(&mut caller);
    let fds = &mut cx.fds;
    let port = match (fd as u32).checked_sub(FD_BASE) {
        None if fd == 0 => None,
        None => return Ok(EBADF),
        Some(port) if fds.kinds.get(port as usize) != Some(&ArgKind::Source) => return Ok(EBADF),
        Some(_) if fds.refused => return Ok(EIO),
        Some(port) => Some(port),
    };
    let mut total = 0u32;
    let iovecs = iovecs(mem, iovs, n)?;
    let mut want = 0;
    for at in iovecs.clone() {
        want += wasm::pair(mem, at)?.len();
    }
    if let (Some(port), true) = (port, want > 0) {
        let mut bytes = std::mem::take(&mut fds.bytes);
        bytes.resize(want.min(READ_BYTES), 0);
        let a = fds.relay.as_ref().expect("a relay for a call with fds").ask(port, true, bytes);
        if !a.ok {
            fds.refused = true;
            return Ok(EIO);
        }
        for at in iovecs {
            let len = wasm::pair(mem, at)?.len();
            let ptr = u32::from_le_bytes(mem[at as usize..][..4].try_into()?) as usize;
            let take = len.min(a.bytes.len() - total as usize);
            mem[ptr..][..take].copy_from_slice(&a.bytes[total as usize..][..take]);
            total += take as u32;
        }
        fds.bytes = a.bytes;
    }
    wasm::region(mem, read as u32, 4)?;
    mem[read as usize..][..4].copy_from_slice(&total.to_le_bytes());
    Ok(0)
}

fn guest_memory(caller: &mut Caller<'_, Ctx>) -> wasmtime::Result<Memory> {
    caller.get_export("memory").and_then(Extern::into_memory).ok_or_else(|| format_err!("the guest exports no memory"))
}

fn broke(broken: &mut Option<String>, why: String) -> CallError {
    *broken = Some(why.clone());
    CallError::Failed(why)
}

/// A sink or a source that the guest passed on to an import. Its writes and reads go to the caller
/// of the export.
struct Relayed<'r> {
    relay: &'r Relay,
    port: u32,
    bytes: Vec<u8>,
    refused: &'r Cell<bool>,
}

impl Relayed<'_> {
    fn ask(&mut self, read: bool) -> Result<(), Refused> {
        let a = self.relay.ask(self.port, read, std::mem::take(&mut self.bytes));
        self.bytes = a.bytes;
        if !a.ok {
            self.refused.set(true);
            return Err(Refused);
        }
        Ok(())
    }
}

impl Sink for Relayed<'_> {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Refused> {
        self.bytes.clear();
        self.bytes.extend_from_slice(bytes);
        self.ask(false)
    }
}

impl Source for Relayed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused> {
        self.bytes.resize(buf.len().min(READ_BYTES), 0);
        self.ask(true)?;
        let n = self.bytes.len();
        buf[..n].copy_from_slice(&self.bytes);
        Ok(n)
    }
}

/// A sink of values that the guest passed on to an import.
struct RelayedValues<'r> {
    to: Relayed<'r>,
    ty: Type<'r>,
    copy: Arena,
}

impl Values for RelayedValues<'_> {
    fn put(&mut self, v: View<'_>) -> Result<(), Refused> {
        self.copy.clear();
        self.ty.copy(v, &mut self.copy).map_err(|_| Refused)?;
        let len = self.copy.len();
        self.copy.as_bytes_mut()[..4].copy_from_slice(&len.to_le_bytes());
        self.to.write(self.copy.as_bytes())
    }
}

enum Port<'r> {
    Bytes(Relayed<'r>),
    Values(RelayedValues<'r>),
}

/// Runs an import: `member` of `host`. The guest may pass only the sinks and sources of the export
/// in progress. Once the caller has refused a write or a read, this runs nothing and writes no
/// result.
fn serve(
    host: &dyn Implementation,
    member: u32,
    scratch: &mut Scratch,
    mut caller: Caller<'_, Ctx>,
    params: &[Val],
    results: &mut [Val],
) -> wasmtime::Result<()> {
    let x = host.interface();
    let m = x.members().get(member);
    let result = m.type_().get().map(|t| x.at(t));
    if let (Some(r), Some(t)) = (results.first_mut(), result) {
        *r = val(wasm::result(t), 0);
    }
    if caller.data().fds.refused {
        return Ok(());
    }
    let memory = guest_memory(&mut caller)?;
    let Scratch { out, work, copy } = scratch;
    let fds = &mut caller.data_mut().fds;
    let relay = fds.relay.take();
    let refused = Cell::new(false);
    let mut ports = Vec::new();
    let mut i = 0;
    for p in m.params().iter() {
        let ty = x.at(p.type_());
        let kind = ty.arg_kind();
        if matches!(kind, ArgKind::Sink | ArgKind::Values | ArgKind::Source) {
            let port = (bits(&params[i]) as u32).wrapping_sub(FD_BASE);
            let (Some(relay), Some(&k)) = (&relay, fds.kinds.get(port as usize)) else {
                return Err(CallError::Failed("an fd that the host did not open for the call".into()).into());
            };
            if k != kind {
                return Err(CallError::Failed("an fd of another kind".into()).into());
            }
            let to = Relayed { relay, port, bytes: Vec::new(), refused: &refused };
            ports.push(match kind {
                ArgKind::Values => Port::Values(RelayedValues { to, ty: ty.at(ty.node().elem_ty()), copy: Arena::with_max(wasm::MAX_LEN - 1) }),
                _ => Port::Bytes(to),
            });
        }
        i += wasm::params(ty).len();
    }
    let mem = memory.data(&caller);
    let mut args = [const { Arg::Scalar(0) }; MAX_PARAMS - 1];
    let mut ports = ports.iter_mut();
    let mut i = 0;
    for (a, p) in args.iter_mut().zip(m.params().iter()) {
        let ty = x.at(p.type_());
        *a = match ty.arg_kind() {
            ArgKind::Scalar => Arg::Scalar(bits(&params[i])),
            ArgKind::Sink | ArgKind::Values | ArgKind::Source => match (ports.next().expect("a port for each sink and source"), ty.arg_kind()) {
                (Port::Bytes(r), ArgKind::Sink) => Arg::Sink(r),
                (Port::Bytes(r), _) => Arg::Source(r),
                (Port::Values(r), _) => Arg::Values(r),
            },
            _ => wasm::arg(ty, wasm::region(mem, bits(&params[i]) as u32, bits(&params[i + 1]) as u32)?)?,
        };
        i += wasm::params(ty).len();
    }
    out.clear();
    let r = host.call(member, &mut args[..m.params().len() as usize], &mut Call::new(out));
    let fds = &mut caller.data_mut().fds;
    (fds.relay, fds.refused) = (relay, refused.get());
    let r = match r {
        Err(CallError::Refused) if refused.get() => return Ok(()),
        r => r?,
    };
    let Some(t) = result else { return Ok(()) };
    if t.arg_kind() == ArgKind::Scalar {
        results[0] = scalar(t, r)?;
        return Ok(());
    }
    let result = wasm::read_result(t, out)?;
    let bytes = wasm::lower(t, &result, work, copy)?;
    let realloc = caller.get_export("cabi_realloc").and_then(Extern::into_func).ok_or_else(|| format_err!("no cabi_realloc"))?;
    let ptr = realloc.typed::<(u32, u32, u32, u32), u32>(&caller)?.call(&mut caller, (0, 0, 1, bytes.len() as u32))?;
    let mem = memory.data_mut(&mut caller);
    wasm::region(mem, ptr, bytes.len() as u32)?;
    mem[ptr as usize..][..bytes.len()].copy_from_slice(bytes);
    let at = bits(&params[i]) as u32;
    wasm::region(mem, at, 8)?;
    mem[at as usize..][..4].copy_from_slice(&ptr.to_le_bytes());
    mem[at as usize + 4..][..4].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    Ok(())
}

fn import_type(engine: &Engine, x: Interface<'_>, member: u32) -> FuncType {
    let (mut params, mut result, in_memory) = signature(x, member);
    if in_memory {
        params.extend(result.take());
    }
    FuncType::new(engine, params, result)
}

fn signature(x: Interface<'_>, member: u32) -> (Vec<wasmtime::ValType>, Option<wasmtime::ValType>, bool) {
    let m = x.members().get(member);
    let params = m.params().iter().flat_map(|p| wasm::params(x.at(p.type_()))).map(|&t| core(t)).collect();
    let result = m.type_().get().map(|t| x.at(t));
    (params, result.map(|t| core(wasm::result(t))), result.is_some_and(|t| t.arg_kind() != ArgKind::Scalar))
}

fn core(t: ValType) -> wasmtime::ValType {
    match t {
        ValType::I32 => wasmtime::ValType::I32,
        ValType::I64 => wasmtime::ValType::I64,
        ValType::F32 => wasmtime::ValType::F32,
        ValType::F64 => wasmtime::ValType::F64,
    }
}

/// The scalar `bits` of type `ty` as a core value, to which an integer narrower than 32 bits is
/// extended (`spec/abi.md` Signature). Fails if the bits are not a value of a `bool`, a `char` or an
/// enum, on which a guest traps.
fn scalar(ty: Type<'_>, bits: u64) -> Result<Val, CallError> {
    let node = ty.deref().node();
    let (fits, core) = match node.kind() {
        NodeKind::Bool => (bits < 2, bits),
        NodeKind::Char => (u32::try_from(bits).is_ok_and(|c| char::from_u32(c).is_some()), bits),
        NodeKind::Enum => (bits < u64::from(node.len()), bits),
        NodeKind::S8 => (true, bits as i8 as u64),
        NodeKind::U8 => (true, bits as u8 as u64),
        NodeKind::S16 => (true, bits as i16 as u64),
        NodeKind::U16 => (true, bits as u16 as u64),
        _ => (true, bits),
    };
    if !fits {
        return Err(CallError::Failed(format!("{bits:#x} is not a value of its type")));
    }
    Ok(val(wasm::params(ty)[0], core))
}

fn val(t: ValType, bits: u64) -> Val {
    match t {
        ValType::I32 => Val::I32(bits as u32 as i32),
        ValType::I64 => Val::I64(bits as i64),
        ValType::F32 => Val::F32(bits as u32),
        ValType::F64 => Val::F64(bits),
    }
}

fn bits(v: &Val) -> u64 {
    match *v {
        Val::I32(x) => u64::from(x as u32),
        Val::I64(x) => x as u64,
        Val::F32(x) => u64::from(x),
        Val::F64(x) => x,
        _ => unreachable!("a func whose type is of numbers"),
    }
}
