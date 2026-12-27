//! Template sets, instances and the implementations they call.

use core::array;
use core::mem::MaybeUninit;

use laze::Interface;
use laze::link::{Arg, Call, Implementation, Limit};
use laze::templates::{Export, Instance, InstanceError, MAX_DEPTH, MAX_PARAMS, RenderError, Set};

use super::*;

#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_compile(
    s: *const LazeSchemas,
    place: u32,
    mode: u32,
    sources: *const LazeSource,
    n_sources: usize,
    f: LazeOnDiagnostic,
    ctx: *mut c_void,
    file: *mut LazeBytes,
    e: *mut LazeError,
) -> bool {
    let mode = match mode {
        LAZE_TEXT => Mode::Text,
        LAZE_HTML => Mode::Html,
        m => return call_failed(e, CallError::Failed(format!("a mode of 0 or 1, not {m}").into())),
    };
    let p = match package_at(&unsafe { &*s }.schemas, place) {
        Ok(p) => p,
        Err(c) => return call_failed(e, c),
    };
    let text = |b: LazeBytes| core::str::from_utf8(unsafe { b.get() });
    let sources: Result<Vec<(&str, &str)>, core::str::Utf8Error> =
        unsafe { items(sources, n_sources) }.iter().map(|s| Ok((text(s.label)?, text(s.text)?))).collect();
    let Ok(sources) = sources else {
        return call_failed(e, CallError::Failed("a source that is not UTF-8".into()));
    };
    let diagnostics = &mut |d: &Diagnostic| {
        let (label, line, col, message) = placed(&d.at, &d.message);
        give_diagnostic((f, ctx), d.severity == Severity::Warning, ("template", "", label, line, col, b""), &message)
    };
    match laze::templates::compile(mode, p, &sources, diagnostics) {
        Ok(set) => {
            unsafe { file.write(LazeBytes::give(set)) };
            true
        }
        Err(CompileError::Invalid) => fail(e, "invalid", ("", "", 0, 0, 0, b""), ""),
        Err(CompileError::Refused) => call_failed(e, CallError::Refused),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_generate(
    generator: LazeBytes,
    s: *const LazeSchemas,
    place: u32,
    links: *const LazePair,
    n_links: usize,
    params: *const LazePair,
    n_params: usize,
    code: LazeWrite,
    ctx: *mut c_void,
    path: *mut LazeBytes,
    embed: *mut LazeBytes,
    e: *mut LazeError,
) -> bool {
    let text = |b: LazeBytes| String::from_utf8_lossy(unsafe { b.get() }).into_owned();
    let pairs = |p: *const LazePair, n: usize| unsafe { items(p, n) }.iter().map(|x| (text(x.name), text(x.value))).collect::<Vec<_>>();
    let r = crate::generate(
        unsafe { generator.get() },
        &unsafe { &*s }.schemas,
        place,
        &pairs(links, n_links),
        &pairs(params, n_params),
        &mut Write(code, ctx),
    );
    end(
        r,
        e,
        |g| unsafe {
            path.write(LazeBytes::give(g.path.into_bytes()));
            embed.write(g.embed.map_or(LazeBytes::EMPTY, |x| LazeBytes::give(x.into_bytes())));
        },
        |e, x| template_failed(e, &x),
    )
}

pub const LAZE_SCALAR: u32 = 0;
pub const LAZE_STRING: u32 = 1;
pub const LAZE_LIST_U8: u32 = 2;
pub const LAZE_VALUE: u32 = 3;
pub const LAZE_SINK: u32 = 4;
pub const LAZE_VALUES: u32 = 5;
pub const LAZE_SOURCE: u32 = 6;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LazeArg {
    pub kind: u32,
    pub offset: u32,
    pub bits: u64,
    pub bytes: LazeBytes,
    pub write: Option<LazeWrite>,
    pub put: Option<LazePut>,
    pub read: Option<LazeRead>,
    pub ctx: *mut c_void,
}

impl LazeArg {
    /// A scalar 0, to build other arguments from.
    pub const ZERO: LazeArg =
        LazeArg { kind: LAZE_SCALAR, offset: 0, bits: 0, bytes: LazeBytes::EMPTY, write: None, put: None, read: None, ctx: ptr::null_mut() };
}

pub const LAZE_OK: u32 = 0;
pub const LAZE_FAILED: u32 = 1;
pub const LAZE_TOO_LARGE: u32 = 2;
pub const LAZE_COST_LIMIT: u32 = 3;
pub const LAZE_MEMORY_LIMIT: u32 = 4;
pub const LAZE_BUSY: u32 = 5;
pub const LAZE_REFUSED: u32 = 6;

#[repr(C)]
pub struct LazeCall {
    pub out: *mut LazeArena,
    pub limits: *const LazeLimits,
    pub bits: u64,
    pub spent: LazeSpent,
    pub message: LazeBytes,
}

pub type LazeCallFn = unsafe extern "C" fn(ctx: *mut c_void, member: u32, args: *mut LazeArg, n: usize, call: *mut LazeCall) -> u32;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LazeImplementation {
    pub schemas: *const LazeSchemas,
    pub schema: u32,
    pub interface: u32,
    pub height: u32,
    pub call: LazeCallFn,
    pub ctx: *mut c_void,
}

/// An implementation that the host gives.
struct Host {
    interface: Interface<'static>,
    given: LazeImplementation,
    _schemas: Arc<LazeSchemas>,
}

// SAFETY: laze.h has the host give a ctx that any thread may pass to call.
unsafe impl Send for Host {}
unsafe impl Sync for Host {}

/// A `laze_write` whose `ctx` is a `&mut dyn Sink`.
unsafe extern "C" fn write_sink(ctx: *mut c_void, ptr: *const u8, len: usize) -> bool {
    let sink = unsafe { &mut *ctx.cast::<&mut dyn Sink>() };
    sink.write(unsafe { LazeBytes { ptr, len }.get() }).is_ok()
}

/// A `laze_put` whose `ctx` is a `&mut dyn Values`.
unsafe extern "C" fn put_values(ctx: *mut c_void, memory: LazeBytes, off: u32) -> bool {
    let values = unsafe { &mut *ctx.cast::<&mut dyn Values>() };
    values.put(View { mem: unsafe { memory.get() }, off }).is_ok()
}

/// A `laze_read` whose `ctx` is a `&mut dyn Source`.
unsafe extern "C" fn read_source(ctx: *mut c_void, buf: *mut u8, len: usize) -> isize {
    let source = unsafe { &mut *ctx.cast::<&mut dyn Source>() };
    let buf = if len == 0 { &mut [] } else { unsafe { slice::from_raw_parts_mut(buf, len) } };
    source.read(buf).map_or(-1, |n| n as isize)
}

impl Implementation for Host {
    fn interface(&self) -> Interface<'_> {
        self.interface
    }

    fn height(&self) -> u32 {
        self.given.height
    }

    fn call(&self, member: u32, args: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
        // Clearing all of them would take longer than the call.
        let mut given = [const { MaybeUninit::<LazeArg>::uninit() }; MAX_PARAMS];
        let n = args.len();
        for (to, a) in given[..n].iter_mut().zip(args) {
            to.write(match a {
                Arg::Scalar(bits) => LazeArg { bits: *bits, ..LazeArg::ZERO },
                Arg::Text(s) => LazeArg { kind: LAZE_STRING, bytes: LazeBytes::of(s.as_bytes()), ..LazeArg::ZERO },
                Arg::Bytes(b) => LazeArg { kind: LAZE_LIST_U8, bytes: LazeBytes::of(b), ..LazeArg::ZERO },
                Arg::Value(v) => LazeArg { kind: LAZE_VALUE, offset: v.off, bytes: LazeBytes::of(v.mem), ..LazeArg::ZERO },
                Arg::Sink(s) => LazeArg { kind: LAZE_SINK, write: Some(write_sink), ctx: ptr::from_mut(s).cast(), ..LazeArg::ZERO },
                Arg::Values(s) => LazeArg { kind: LAZE_VALUES, put: Some(put_values), ctx: ptr::from_mut(s).cast(), ..LazeArg::ZERO },
                Arg::Source(s) => LazeArg { kind: LAZE_SOURCE, read: Some(read_source), ctx: ptr::from_mut(s).cast(), ..LazeArg::ZERO },
            });
        }
        let limits = match call.limits {
            Budget::Untrusted => None,
            Budget::Fixed(Limits { steps, bytes, output, depth }) => Some(LazeLimits { steps, bytes, output, depth }),
        };
        let mut c = LazeCall {
            out: call.out,
            limits: limits.as_ref().map_or(ptr::null(), ptr::from_ref),
            bits: 0,
            spent: LazeSpent::default(),
            message: LazeBytes::EMPTY,
        };
        // SAFETY: as laze.h requires, the host's `call` takes its `ctx` and a call, whose args are
        // valid until it returns.
        let status = unsafe { (self.given.call)(self.given.ctx, member, given.as_mut_ptr().cast(), n, &mut c) };
        call.spent = Spent { steps: c.spent.steps, bytes: c.spent.bytes };
        match status {
            LAZE_OK => Ok(c.bits),
            LAZE_FAILED => Err(CallError::Failed(String::from_utf8_lossy(unsafe { c.message.get() }).into_owned().into())),
            LAZE_TOO_LARGE => Err(CallError::Arena),
            LAZE_COST_LIMIT => Err(CallError::Limit(Limit::Cost)),
            LAZE_MEMORY_LIMIT => Err(CallError::Limit(Limit::Memory)),
            LAZE_BUSY => Err(CallError::Busy),
            LAZE_REFUSED => Err(CallError::Refused),
            _ => panic!("laze_implementation: a call that returned {status}"),
        }
    }
}

/// The callbacks of an argument.
enum Port {
    None,
    Write(Write),
    Put(Put),
    Read(Read),
}

/// Runs `f` with the `n` arguments at `args`. Fails if one is not what its kind says.
///
/// # Safety
/// `args` points at `n` arguments, each with the fields of its kind.
unsafe fn with_args<T>(args: *mut LazeArg, n: usize, f: impl FnOnce(&mut [Arg<'_>]) -> T) -> Result<T, CallError> {
    let args = unsafe { items(args, n) };
    if n > MAX_PARAMS {
        return Err(CallError::Failed(format!("{n} arguments, and a func has at most {MAX_PARAMS}").into()));
    }
    let mut ports: [Port; MAX_PARAMS] = array::from_fn(|j| match args.get(j) {
        Some(&LazeArg { kind: LAZE_SINK, write: Some(f), ctx, .. }) => Port::Write(Write(f, ctx)),
        Some(&LazeArg { kind: LAZE_VALUES, put: Some(f), ctx, .. }) => Port::Put(Put(f, ctx)),
        Some(&LazeArg { kind: LAZE_SOURCE, read: Some(f), ctx, .. }) => Port::Read(Read(f, ctx)),
        _ => Port::None,
    });
    let mut each = args.iter().zip(&mut ports).enumerate();
    let mut wrong = None;
    let mut out: [Arg<'_>; MAX_PARAMS] = array::from_fn(|_| match each.next() {
        None => Arg::Scalar(0),
        Some((_, (_, Port::Write(s)))) => Arg::Sink(s),
        Some((_, (_, Port::Put(s)))) => Arg::Values(s),
        Some((_, (_, Port::Read(s)))) => Arg::Source(s),
        Some((j, (a, Port::None))) => {
            let bytes = || unsafe { a.bytes.get() };
            match a.kind {
                LAZE_SCALAR => Arg::Scalar(a.bits),
                LAZE_STRING => Arg::Text(core::str::from_utf8(bytes()).unwrap_or_else(|_| {
                    wrong = Some(format!("argument {} is text that is not UTF-8", j + 1));
                    ""
                })),
                LAZE_LIST_U8 => Arg::Bytes(bytes()),
                LAZE_VALUE => Arg::Value(View { mem: bytes(), off: a.offset }),
                kind => {
                    wrong = Some(format!("argument {} is of kind {kind} without its callback", j + 1));
                    Arg::Scalar(0)
                }
            }
        }
    });
    match wrong {
        Some(w) => Err(CallError::Failed(w.into())),
        None => Ok(f(&mut out[..n])),
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LazeInterfaceRef {
    pub schema: u32,
    pub index: u32,
}

impl LazeInterfaceRef {
    fn of(x: Interface<'_>) -> LazeInterfaceRef {
        LazeInterfaceRef { schema: x.at(0).package().place(), index: x.index() }
    }
}

pub struct LazeSet {
    set: Set<'static>,
    imports: Vec<LazeInterfaceRef>,
    exports: Vec<LazeInterfaceRef>,
    schemas: Arc<LazeSchemas>,
}

pub struct LazeExport {
    // Borrows the instance that holds it.
    export: Export<'static>,
    schemas: *const LazeSchemas,
}

// SAFETY: the list that schemas points at is held by the instance's set, and is Sync.
unsafe impl Send for LazeExport {}
unsafe impl Sync for LazeExport {}

pub struct LazeInstance {
    // Each field borrows from those after it, and fields drop in order.
    exports: Vec<LazeExport>,
    _instance: Arc<Instance<'static>>,
    _hosts: Arc<[Host]>,
    _set: Arc<LazeSet>,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_set_new(file: LazeBytes, s: *const LazeSchemas, e: *mut LazeError) -> *const LazeSet {
    // SAFETY: the set holds the list for as long as it borrows it.
    let schemas = unsafe { &(*s).schemas };
    let packages: Vec<_> = (0..schemas.list().len() as u32).filter_map(|k| schemas.at(k)).collect();
    let set = Set::load(unsafe { file.get() }, &packages);
    let loaded = set.map(|set| {
        let imports = set.imports().map(LazeInterfaceRef::of).collect();
        let exports = set.exports().map(LazeInterfaceRef::of).collect();
        LazeSet { set, imports, exports, schemas: unsafe { hold(s) } }
    });
    handle(loaded.map_err(|x| load_failed(e, &x.0)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_set_free(s: *const LazeSet) {
    unsafe { release(s) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_set_imports(s: *const LazeSet, n: *mut usize) -> *const LazeInterfaceRef {
    let imports = unsafe { &(*s).imports };
    unsafe { n.write(imports.len()) };
    imports.as_ptr()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_set_exports(s: *const LazeSet, n: *mut usize) -> *const LazeInterfaceRef {
    let exports = unsafe { &(*s).exports };
    unsafe { n.write(exports.len()) };
    exports.as_ptr()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_instance_new(
    s: *const LazeSet,
    implementations: *const LazeImplementation,
    n: usize,
    e: *mut LazeError,
) -> *const LazeInstance {
    let hosts: Result<Arc<[Host]>, CallError> = unsafe { items(implementations, n) }
        .iter()
        .map(|given| {
            let p = package_at(unsafe { &(*given.schemas).schemas }, given.schema)?;
            let count = p.linked().layout.interfaces().len();
            if given.interface >= count {
                return Err(CallError::Failed(format!("{} has {count} interfaces, and none at {}", p.linked().package(), given.interface).into()));
            }
            Ok(Host { interface: p.interface_at(given.interface), given: *given, _schemas: unsafe { hold(given.schemas) } })
        })
        .collect();
    let hosts = match hosts {
        Ok(h) => h,
        Err(c) => return handle(Err(call_failed(e, c))),
    };
    let set = unsafe { hold(s) };
    // SAFETY: the instance holds the set and the hosts, for as long as it borrows them.
    let (set_ref, hosts_ref): (&'static LazeSet, &'static [Host]) = unsafe { (&*Arc::as_ptr(&set), &*Arc::as_ptr(&hosts)) };
    let given: Vec<&dyn Implementation> = hosts_ref.iter().map(|h| h as &dyn Implementation).collect();
    let instance = match Instance::new(&set_ref.set, &given) {
        Ok(i) => Arc::new(i),
        Err(InstanceError::Bind(x)) => {
            let pointer = ["", x.interface()].into_iter().chain(x.member()).collect::<Vec<_>>().join("/");
            return handle(Err(fail(e, x.code.name(), (x.package(), "", 0, 0, 0, pointer.as_bytes()), "")));
        }
        Err(InstanceError::Value(name, c)) => {
            let message = if let CallError::Failed(m) = &c { m.as_str() } else { "" };
            return handle(Err(fail(e, c.code(), ("", "", 0, 0, 0, format!("/{}", name.replace('.', "/")).as_bytes()), message)));
        }
        Err(InstanceError::Heap) => return handle(Err(call_failed(e, CallError::Arena))),
    };
    // SAFETY: the exports are dropped before the instance.
    let instance_ref: &'static Instance<'static> = unsafe { &*Arc::as_ptr(&instance) };
    let exports = set_ref.set.exports().filter_map(|x| instance_ref.export(x.name()));
    let exports = exports.map(|export| LazeExport { export, schemas: Arc::as_ptr(&set.schemas) }).collect();
    handle(Ok(LazeInstance { exports, _instance: instance, _hosts: hosts, _set: set }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_instance_free(i: *const LazeInstance) {
    unsafe { release(i) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_instance_export(i: *const LazeInstance, name: LazeBytes) -> *const LazeExport {
    let name = unsafe { name.get() };
    let found = unsafe { &*i }.exports.iter().find(|x| x.export.interface().name().as_bytes() == name);
    found.map_or(ptr::null(), ptr::from_ref)
}

/// The `call` of [`laze_export_implementation`], whose `ctx` is the export.
unsafe extern "C" fn call_export(ctx: *mut c_void, member: u32, args: *mut LazeArg, n: usize, call: *mut LazeCall) -> u32 {
    let (x, c) = unsafe { (&*ctx.cast::<LazeExport>(), &mut *call) };
    let mut inner = Call { limits: unsafe { budget(c.limits) }, ..Call::new(unsafe { &mut *c.out }) };
    let r = unsafe { with_args(args, n, |args| x.export.call(member, args, &mut inner)) }.and_then(|r| r);
    unsafe { spend(&mut c.spent, inner.spent) };
    match r {
        Ok(bits) => {
            c.bits = bits;
            LAZE_OK
        }
        Err(CallError::Failed(m)) => {
            // `out` holds the message, since a failed call has no result.
            if let Ok(m) = inner.out.push_raw(m.as_bytes(), 1).map(|at| &inner.out.as_bytes()[at as usize..]) {
                c.message = LazeBytes::of(m);
            }
            LAZE_FAILED
        }
        Err(CallError::Arena) => LAZE_TOO_LARGE,
        Err(CallError::Limit(Limit::Cost)) => LAZE_COST_LIMIT,
        Err(CallError::Limit(Limit::Memory)) => LAZE_MEMORY_LIMIT,
        Err(CallError::Busy) => LAZE_BUSY,
        Err(CallError::Refused) => LAZE_REFUSED,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_export_implementation(x: *const LazeExport) -> LazeImplementation {
    let export = unsafe { &*x };
    let LazeInterfaceRef { schema, index } = LazeInterfaceRef::of(export.export.interface());
    LazeImplementation {
        schemas: export.schemas,
        schema,
        interface: index,
        height: export.export.height(),
        call: call_export,
        ctx: x.cast_mut().cast(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn laze_render(
    x: *const LazeExport,
    member: u32,
    args: *mut LazeArg,
    n: usize,
    work: *mut LazeArena,
    limits: *const LazeLimits,
    spent: *mut LazeSpent,
    e: *mut LazeError,
) -> bool {
    let limits = unsafe { budget(limits) };
    if let Budget::Fixed(l) = limits
        && l.depth > MAX_DEPTH
    {
        return call_failed(e, CallError::Failed(format!("a depth of {}, over {MAX_DEPTH}", l.depth).into()));
    }
    let r = unsafe { with_args(args, n, |args| (*x).export.render(&mut *work, member, args, limits)) };
    let (cost, ok) = match r {
        Ok(Ok(cost)) => (cost, true),
        Ok(Err(RenderError::Limit { limit, at, spent })) => {
            let (label, line, col, message) = placed(&at, "");
            (spent, fail(e, limit.name(), ("", label, line, col, 0, b""), &message))
        }
        Ok(Err(RenderError::Failed { error, spent })) => (spent, template_failed(e, &error)),
        Ok(Err(RenderError::Arena)) => (Spent::default(), call_failed(e, CallError::Arena)),
        Ok(Err(RenderError::Refused)) => (Spent::default(), call_failed(e, CallError::Refused)),
        Err(c) => (Spent::default(), call_failed(e, c)),
    };
    unsafe { spend(spent, cost) };
    ok
}
