use crate::heap;
use crate::link::{bind, check_used, Arg, ArgKind, BindError, Call, CallError, Implementation, Limit, Refused, Sink, Values};
use crate::machine::{self, host::{global, Answer, Gives}, read, Bound, Bundles, Exit, LoadError, Machine, Run, Slot, Start, Stop, VERSION};
use crate::formats::program::{Escaper, Opcode, Program};
use crate::formats::layout::{Member, NodeKind as Kind};
use crate::machine::views::ValueRef;
use crate::view::{self, Arena, View};
use crate::{Budget, Heap, Interface, Limits, Package, Spent, Text, Type, GLOBAL};
use alloc::vec::Vec;
use core::alloc::AllocError;
use core::fmt;

/// The most bytes that a render writes to its sink of output at once.
pub const CHUNK: usize = 16 << 10;

/// The most that define calls may nest, and so the most that
/// [`Limits::depth`](crate::Limits::depth) may be.
pub const MAX_DEPTH: u32 = 256;

/// The most params of a func.
pub const MAX_PARAMS: usize = 16;

pub(crate) const MAX_MEMORIES: usize = 8;

/// An error in a set, or in the arguments of a render.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// Where the error is.
    pub at: At,
    /// What is wrong, for a person to read.
    pub message: Text,
}

/// Where an [`Error`] is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum At {
    /// Nowhere in the set, such as a missing argument.
    None,
    /// A member of an interface of the package, such as `pages.order`, or a param of one, such as
    /// `pages.order.frame`.
    Package(Text),
    /// The whole source of this label.
    Source(Text),
    /// A place in a source.
    Place {
        /// The label of the source.
        label: Text,
        /// The line, from 1.
        line: u32,
        /// The byte of the line, from 1.
        col: u32,
    },
}

impl At {
    pub(super) fn say(&self, f: &mut fmt::Formatter<'_>, what: &dyn fmt::Display) -> fmt::Result {
        match self {
            At::None => {}
            At::Package(at) | At::Source(at) => write!(f, "{at}: ")?,
            At::Place { label, line, col } => write!(f, "{label}:{line}:{col}: ")?,
        }
        what.fmt(f)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.at.say(f, &self.message)
    }
}

impl core::error::Error for Error {}

impl Error {
    /// An error at [`At::None`].
    pub fn plain(message: impl Into<Text>) -> Error {
        Error { at: At::None, message: message.into() }
    }
}

/// Why a render stopped. The caller discards what the render wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderError {
    /// The render went past a limit.
    Limit {
        /// The limit.
        limit: Limit,
        /// Where in the sources it stopped, or [`At::None`] if no define had started.
        at: At,
        /// What the render spent.
        spent: Spent,
    },
    /// An expression has no value to write, a call failed, or an argument is wrong.
    Failed {
        /// What went wrong, and where.
        error: Error,
        /// What the render spent.
        spent: Spent,
    },
    /// The work arena has no room for the render. This says nothing about the values: render again
    /// in an arena with a larger max.
    Arena,
    /// A sink refused a write.
    Refused,
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::Limit { limit, at, .. } => at.say(f, limit),
            RenderError::Failed { error, .. } => error.fmt(f),
            RenderError::Arena => view::ValidateError::Arena.fmt(f),
            RenderError::Refused => f.write_str("refused"),
        }
    }
}

impl core::error::Error for RenderError {}

enum Stopped {
    Limit(Limit, At),
    Failed(Error),
    Arena,
    Refused,
}

impl From<Error> for Stopped {
    fn from(e: Error) -> Stopped {
        Stopped::Failed(e)
    }
}

fn unplaced(s: Stop) -> Stopped {
    match s {
        Stop::Limit(limit) => Stopped::Limit(limit, At::None),
        Stop::Arena => Stopped::Arena,
        _ => unreachable!("a render stops before it runs only at a limit"),
    }
}

/// A loaded template set. Any number of [`Instance`]s share it.
pub struct Set<'b> {
    program: Program<'b>,
    bundles: Bundles<'b>,
    bound: Bound,
    links: Vec<Package<'b>, Heap>,
    /// The offset in `reported` of the report of each hole that can report, by the func and pc of
    /// its `emit`.
    holes: Vec<(u64, u32), Heap>,
    reported: Arena,
}

impl<'b> Set<'b> {
    /// Loads the `.laze` file of a set. `packages` holds the package of the set and those that it
    /// uses, in any order. Fails if the file does not hold a program of this version, or if a
    /// package is missing.
    ///
    /// The program is trusted. One that `compile` did not write may panic, never stop, or render
    /// anything, so load only files from a source that you trust.
    pub fn load(file: &'b [u8], packages: &[Package<'b>]) -> Result<Set<'b>, LoadError> {
        Set::load_in(file, packages, GLOBAL)
    }

    /// Loads a set as [`Set::load`] does, on `heap`. Also fails if `heap` refuses.
    pub fn load_in(file: &'b [u8], packages: &[Package<'b>], heap: Heap) -> Result<Set<'b>, LoadError> {
        let fail = |message: fmt::Arguments<'_>| LoadError(Text::new_in(message, heap));
        let mut work = Arena::new_in(heap)?;
        let p = crate::formats::program::Program::open(file, &mut work).map_err(|e| match e {
            view::ValidateError::Arena => AllocError.into(),
            view::ValidateError::Invalid(view::Error { code: view::Code::BadHeader, .. }) => {
                fail(format_args!("the file is not a program's .laze file of this laze: {e}"))
            }
            _ => fail(format_args!("the set's program is not valid for version {VERSION}, {e}: compile the set again, with a laze compile or library that writes version {VERSION}")),
        })?;
        if p.version() != VERSION {
            return Err(fail(format_args!(
                "the set's program is of version {}, and this runtime reads version {VERSION}: compile the set again, with a laze compile or library that writes version {VERSION}",
                p.version()
            )));
        }
        let bundles = Bundles::load(packages, heap)?;
        let mut links = heap::list(p.links().len() as usize, heap)?;
        for h in p.links().iter() {
            let i = bundles.schemas.find(h.as_str()).ok_or_else(|| fail(format_args!(
                "the set's program names the package {}, which is not given: give the packages the set was compiled with, or if one changed, compile the set again",
                h.as_str()
            )))?;
            links.push(bundles.schemas.list()[i as usize]);
        }
        let hosts = heap::collect(p.hosts().iter().map(|h| {
            let x = p.imports().get(h.import());
            let i = interface(&links, x.link(), x.interface());
            params(i, i.members().get(h.member())).count() as u32
        }), heap)?;
        let bound = Bound::new(&bundles, p, None, hosts)?;
        let mut reported = Arena::new_in(heap)?;
        let holes = reports(p, &mut reported)?;
        Ok(Set { program: p, bundles, bound, links, holes, reported })
    }

    /// The interfaces that the set imports and uses. [`Instance::new`] takes an implementation of
    /// each.
    pub fn imports(&self) -> impl Iterator<Item = Interface<'b>> + '_ {
        (0..self.program.imports().len()).map(|k| self.import(k))
    }

    /// The interfaces that the set exports.
    pub fn exports(&self) -> impl Iterator<Item = Interface<'b>> + '_ {
        self.first_funcs().map(|(_, i)| i)
    }

    /// Each interface that the set exports, with the index in the program's exports of its first
    /// func. The others follow in the order of its members.
    fn first_funcs(&self) -> impl Iterator<Item = (u32, Interface<'b>)> + '_ {
        let firsts = (0..).zip(self.program.exports().iter()).filter(|(_, e)| e.member() == 0);
        firsts.map(|(k, e)| (k, interface(&self.links, e.link(), e.interface())))
    }

    fn import(&self, k: u32) -> Interface<'b> {
        let i = self.program.imports().get(k);
        interface(&self.links, i.link(), i.interface())
    }
}

fn interface<'b>(links: &[Package<'b>], link: u32, index: u32) -> Interface<'b> {
    let p = links[link as usize - 1];
    Interface { schemas: p.schemas, schema: p.schema, index }
}

/// The types of the params of the member `m` of `i`, without the sinks at the end of a func that
/// renders.
fn params<'b>(i: Interface<'b>, m: Member<'b>) -> impl Iterator<Item = Type<'b>> {
    m.params().iter().map(move |p| i.at(p.type_())).take_while(|t| !matches!(t.arg_kind(), ArgKind::Sink | ArgKind::Values))
}

/// Why [`Instance::new`] failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstanceError {
    /// The implementations do not match the interfaces that the set imports.
    Bind(BindError),
    /// A value member could not be read, or its value is not valid. Holds the name of the member,
    /// such as `site.name`, and the error.
    Value(Text, CallError),
    /// The heap has no room for the instance.
    Heap,
}

impl fmt::Display for InstanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InstanceError::Bind(e) => e.fmt(f),
            InstanceError::Value(name, e) => write!(f, "the value {name}: {e}"),
            InstanceError::Heap => f.write_str("the heap has no room for the instance"),
        }
    }
}

impl core::error::Error for InstanceError {}

impl From<BindError> for InstanceError {
    fn from(e: BindError) -> InstanceError {
        InstanceError::Bind(e)
    }
}

impl From<AllocError> for InstanceError {
    fn from(_: AllocError) -> InstanceError {
        InstanceError::Heap
    }
}

struct Callee<'s> {
    implementation: &'s dyn Implementation,
    member: u32,
    /// Its params, without the sinks at the end of a func that renders.
    params: Vec<Type<'s>, Heap>,
    /// Its result, with its references followed. None for a func that renders.
    result: Option<Type<'s>>,
}

/// A [`Set`] linked to an implementation of each interface that it imports (`spec/interface.md`
/// Instantiate). Any number of threads can render it at once, each with its own work arena.
pub struct Instance<'s> {
    set: &'s Set<'s>,
    callees: Vec<Callee<'s>, Heap>,
    values: Arena,
    slots: Vec<Slot, Heap>,
    height: u32,
}

impl<'s> Instance<'s> {
    /// Links `set` to `implementations`, one for each of [`Set::imports`] in any order. Then reads
    /// and validates each value member that the set uses.
    pub fn new(set: &'s Set<'s>, implementations: &[&'s dyn Implementation]) -> Result<Instance<'s>, InstanceError> {
        Instance::new_in(set, implementations, GLOBAL)
    }

    /// Links `set` as [`Instance::new`] does, on `heap`. Also fails if `heap` refuses.
    pub fn new_in(set: &'s Set<'s>, implementations: &[&'s dyn Implementation], heap: Heap) -> Result<Instance<'s>, InstanceError> {
        let p = set.program;
        let mut bound = heap::list(p.imports().len() as usize, heap)?;
        let mut members = heap::list(p.values().len() as usize, heap)?;
        let mut callees = heap::list(p.hosts().len() as usize, heap)?;
        // Both are in order of import.
        let (mut values, mut hosts) = (p.values().iter().peekable(), p.hosts().iter().peekable());
        for k in 0..p.imports().len() {
            let i = set.import(k);
            let b = bind(i, implementations, heap)?;
            while let Some(v) = values.next_if(|v| v.import() == k) {
                members.push(b.member(v.member())?);
            }
            while let Some(h) = hosts.next_if(|h| h.import() == k) {
                let m = i.members().get(h.member());
                let mut types = heap::list(m.params().len() as usize, heap)?;
                types.extend(params(i, m));
                callees.push(Callee {
                    implementation: b.implementation,
                    member: b.member(h.member())?,
                    params: types,
                    result: m.type_().get().map(|node| i.at(node).deref()),
                });
            }
            bound.push(b);
        }
        check_used(&bound, implementations, heap)?;
        let height = 1 + bound.iter().map(|b| b.implementation.height()).max().unwrap_or(0);
        let (mut kept, mut out, mut work) = (Arena::new_in(heap)?, Arena::new_in(heap)?, Arena::new_in(heap)?);
        let mut at = heap::list(p.values().len() as usize, heap)?;
        for (v, member) in p.values().iter().zip(members) {
            let i = set.import(v.import());
            let m = i.members().get(v.member());
            let fail = |e| InstanceError::Value(Text::new_in(format_args!("{}.{}", i.name(), m.name().as_str()), heap), e);
            let t = i.at(m.type_().get().expect("a value has a type"));
            out.clear();
            let bits = Call::new(&mut out).run(bound[v.import() as usize].implementation, member, &mut []).map_err(fail)?;
            let node = t.deref().node();
            let off = if !node.kind().is_scalar() {
                bits as u32
            } else if read::fits(node, bits) {
                read::store(t, bits, &mut out).map_err(|_| fail(CallError::Arena))?
            } else {
                return Err(fail(CallError::Failed("it is not a value of its type".into())));
            };
            let v = View { mem: out.as_bytes(), off };
            match t.validate(&mut work, v) {
                Ok(_) => {}
                Err(view::ValidateError::Arena) => return Err(fail(CallError::Arena)),
                Err(view::ValidateError::Invalid(e)) => {
                    return Err(fail(CallError::Failed(Text::new_in(format_args!("its value is not valid: {e}"), heap))));
                }
            }
            at.push(t.copy(v, &mut kept).map_err(|_| fail(CallError::Arena))?);
        }
        let run = Run { bundles: &set.bundles, program: p, bound: &set.bound, mem: kept.as_bytes(), args: &[], values: &[], bounds: &[] };
        let mut counters = machine::Counters::unlimited();
        let mut slots = heap::list(at.len(), heap)?;
        slots.extend((p.values().iter().zip(at)).map(|(v, off)| read::read(&run, &mut counters, 0, set.bound.types[v.type_() as usize], off).expect("no limit")));
        Ok(Instance { set, callees, values: kept, slots, height })
    }

    /// The export of the interface `name`, if there is one.
    pub fn export(&self, name: &str) -> Option<Export<'_>> {
        let (first, interface) = self.set.first_funcs().find(|(_, i)| i.name() == name)?;
        Some(Export { instance: self, interface, first })
    }
}

/// Adds to `reported` the `laze:html#report` of each hole whose filter may replace its value, so
/// that a render does not build any. Returns the [`Set::holes`].
fn reports(p: Program<'_>, reported: &mut Arena) -> Result<Vec<(u64, u32), Heap>, AllocError> {
    let heap = reported.heap();
    let mut labels = heap::list(p.sources().len() as usize, heap)?;
    for s in p.sources().iter() {
        labels.push(reported.alloc_str(s.label().as_str()).map_err(|_| AllocError)?);
    }
    let mut holes = Vec::new_in(heap);
    for (k, f) in p.funcs().iter().enumerate() {
        let (code, spans) = (f.code(), f.spans());
        let mut pc = 0;
        while pc < code.len() {
            let (op, a) = (Opcode::from_disc(code.get(pc) & 0xff).expect("an opcode"), code.get(pc) >> 8);
            let filter = match (op, Escaper::from_disc(a)) {
                (Opcode::Emit, Some(Escaper::Url)) => Some(crate::html::Filter::Url),
                (Opcode::Emit, Some(Escaper::ResourceComponent)) => Some(crate::html::Filter::ResourceComponent),
                _ => None,
            };
            if let Some(filter) = filter {
                let j = last(spans.len() / 2, |j| spans.get(2 * j) <= pc);
                let (source, line, col) = source_at(p, spans.get(2 * j + 1));
                let r = reported.alloc::<crate::html::Report>().map_err(|_| AllocError)?;
                let off = r.off();
                let mut r = reported.at(r);
                r.set_label(labels[source as usize]);
                r.set_line(line);
                r.set_col(col);
                r.set_filter(filter);
                heap::extend(&mut holes, [((k as u64) << 32 | pc as u64, off)])?;
            }
            pc += 1 + machine::words(op, a).1 as u32;
        }
    }
    Ok(holes)
}

/// An interface that an [`Instance`] exports. It is an [`Implementation`] of the interface, so
/// another set can import it.
pub struct Export<'i> {
    instance: &'i Instance<'i>,
    interface: Interface<'i>,
    /// The index in the program's exports of the interface's first func.
    first: u32,
}

impl<'i> Export<'i> {
    /// The func `name` of the interface, if there is one.
    pub fn func(&self, name: &str) -> Option<Func<'_>> {
        Some(Func { export: self, member: self.interface.member(name)? })
    }

    /// Renders the func at index `member`, as [`Func::render`] does.
    pub fn render(&self, work: &mut Arena, member: u32, args: &mut [Arg<'_>], limits: Budget) -> Result<Spent, RenderError> {
        let mut m = Machine::new(work);
        let r = self.run(&mut m, member, args, limits);
        let spent = m.spent();
        match r {
            Ok(()) => Ok(spent),
            Err(Stopped::Limit(limit, at)) => Err(RenderError::Limit { limit, at, spent }),
            Err(Stopped::Failed(error)) => Err(RenderError::Failed { error, spent }),
            Err(Stopped::Arena) => Err(RenderError::Arena),
            Err(Stopped::Refused) => Err(RenderError::Refused),
        }
    }

    fn run(&self, m: &mut Machine<'_>, member: u32, args: &mut [Arg<'_>], limits: Budget) -> Result<(), Stopped> {
        let (set, i, heap) = (self.instance.set, self.interface, m.memory.heap());
        let p = set.program;
        let fail = |message: fmt::Arguments<'_>| Error::plain(Text::new_in(message, heap));
        if member >= i.members().len() {
            return Err(fail(format_args!("{} has no func {member}", i.name())).into());
        }
        let e = p.exports().get(self.first + member);
        let m_ = i.members().get(e.member());
        let name = m_.name().as_str();
        let params = m_.params();
        let all = params.len() as usize;
        if args.len() != all {
            let s = if all == 1 { "" } else { "s" };
            return Err(fail(format_args!("{}.{name} takes {all} argument{s}, not {}", i.name(), args.len())).into());
        }
        let what = |j: u32| fmt::from_fn(move |f| write!(f, "{}.{name}'s argument {}", i.name(), params.get(j).name().as_str()));
        let n = p.funcs().get(e.func()).params() as usize;
        let (args, sinks) = args.split_at_mut(n);
        let (sink, reports) = match sinks {
            [Arg::Sink(out)] => (&mut **out as &mut dyn Sink, None),
            [Arg::Sink(out), Arg::Values(reports)] => (&mut **out as &mut dyn Sink, Some(&mut **reports as &mut dyn Values)),
            _ => {
                let j = n + usize::from(matches!(sinks[0], Arg::Sink(_)));
                return Err(fail(format_args!("{} is not of its type", what(j as u32))).into());
            }
        };
        m.start(&set.bound.sizes, n).map_err(unplaced)?;
        let mut mems: [&[u8]; MAX_MEMORIES + 1] = [&[]; MAX_MEMORIES + 1];
        let mut used = 0;
        let most = match limits {
            Budget::Untrusted => Limits::MAX_BYTES,
            Budget::Fixed(l) => l.bytes.min(Limits::MAX_BYTES),
        };
        let mut size = 0u64;
        let mut counted = 0u64;
        let mut count = |n: u64| {
            counted += n;
            if counted > most { Err(Stopped::Limit(Limit::Memory, At::None)) } else { Ok(()) }
        };
        for (j, (a, param)) in args.iter().zip(params.iter()).enumerate() {
            let t = i.at(param.type_());
            let wrong = || fail(format_args!("{} is not of its type", what(j as u32)));
            count(8)?;
            let (n, span) = match (a, t.arg_kind()) {
                (Arg::Scalar(_), ArgKind::Scalar) => (0, 0),
                (Arg::Text(x), ArgKind::Text) => (x.len() as u64, x.len() as u64),
                (Arg::Bytes(b), ArgKind::Bytes) => (b.len() as u64, b.len() as u64),
                (Arg::Value(v), ArgKind::Value) => {
                    m.validate(t, v.mem, v.off).map_err(unplaced)?.map_err(|e| fail(format_args!("{}: {e}", what(j as u32))))?
                }
                _ => return Err(wrong().into()),
            };
            size += 8 + n;
            count(span)?;
            if !matches!(a, Arg::Scalar(_)) {
                mems[used] = match *a {
                    Arg::Text(x) => x.as_bytes(),
                    Arg::Bytes(b) => b,
                    Arg::Value(v) => v.mem,
                    _ => unreachable!("an argument in memory"),
                };
                used += 1;
            }
        }
        let limits = match limits {
            Budget::Untrusted => Limits::untrusted(size),
            Budget::Fixed(l) => l,
        };
        assert!(limits.depth <= MAX_DEPTH, "a depth limit of at most {MAX_DEPTH}");
        m.limit(limits);
        let inst = self.instance;
        let run = Run { bundles: &set.bundles, program: p, bound: &set.bound, mem: inst.values.as_bytes(), args: &mems[..used], values: &inst.slots, bounds: &[] };
        let mut k = 0u8;
        for (j, (a, param)) in args.iter().zip(params.iter()).enumerate() {
            let t = i.at(param.type_());
            let g = global(&set.bundles, t);
            m.counters.steps(1).and_then(|()| m.counters.alloc(8)).map_err(unplaced)?;
            let s = match *a {
                Arg::Scalar(bits) => {
                    read::scalar(&set.bundles, set.bundles.deref(g), bits).ok_or_else(|| fail(format_args!("{} is not a value of its type", what(j as u32))))?
                }
                Arg::Text(x) => {
                    k += 1;
                    let n = x.len();
                    m.counters.read_bytes(n as u64).and_then(|()| m.counters.alloc(n as u64)).map_err(unplaced)?;
                    Slot::str(k as u64, 0, n as u32)
                }
                Arg::Bytes(b) => {
                    k += 1;
                    let e = set.bundles.elem(set.bundles.deref(g));
                    Slot { kind: machine::kind::LIST_MEM, mark: k << 1, a: b.len() as u32, b: (e as u64) << 32, ..Slot::EMPTY }
                }
                Arg::Value(v) => {
                    k += 1;
                    read::read(&run, &mut m.counters, k, g, v.off).map_err(unplaced)?
                }
                Arg::Sink(_) | Arg::Values(_) | Arg::Source(_) => unreachable!("a sink after the values"),
            };
            m.push_arg(s).map_err(unplaced)?;
        }
        if limits.depth == 0 {
            return Err(Error::plain("define calls nest more than 0 deep").into());
        }
        let mut o = machine::Out {
            sink,
            reports,
            holes: &set.holes,
            reported: set.reported.as_bytes(),
            output: limits.output.into(),
            depth: limits.depth,
            written: 0,
            held: 0,
        };
        let members = Members { callees: &inst.callees };
        let mut calls = match inst.callees.is_empty() {
            true => None,
            false => Some(m.memory.take_calls().map_err(unplaced)?),
        };
        let results = used as u8 + 1;
        let mut start = Start::Func(e.func(), 0);
        let r = loop {
            let ms = with(mems, used, calls.as_ref().map_or(&[], |c| c[2].as_bytes()));
            let (func, offset, args, stream) = match m.render(&Run { args: &ms[..=used], ..run }, start, &mut o) {
                Ok(Exit::Done(_)) => break Ok(()),
                Ok(Exit::Host) => (m.paused.host, m.paused.offset, m.paused.args(), m.paused.stream),
                Ok(Exit::Violation { .. }) => unreachable!("a violation outside a check"),
                Err(e) => break Err(e),
            };
            let calls = calls.as_mut().expect("a set that calls has the arenas of calls");
            for j in [0, 1, 3] {
                calls[j].clear();
            }
            m.memory.trim(&mut calls[1..]);
            let [out, written, kept, collected] = &mut calls[..] else { unreachable!("four arenas") };
            written.set_max(m.memory.left().saturating_sub(kept.len()));
            let stream = stream && o.held == 0 && inst.callees[func as usize].result.is_none();
            if stream && let Err(e) = m.flush(&mut o, true) {
                break Err(e);
            }
            let ms = with(mems, used, kept.as_bytes());
            let now = Run { args: &ms[..=used], ..run };
            let (off, valid) = match members.call(m, &now, (func, offset), args, [out, written, collected], &mut o, stream) {
                Ok(Answer::Slot(s)) => match m.memory.share(kept.len() as usize) {
                    Ok(()) => {
                        start = Start::Resume(s);
                        continue;
                    }
                    Err(e) => break Err(e),
                },
                Ok(Answer::Memory(off, valid)) => (off, valid),
                Err(e) => break Err(e),
            };
            let ty = inst.callees[func as usize].result.expect("a result in memory");
            kept.set_max(m.memory.left().saturating_sub(out.len()));
            let Ok(off) = ty.append(out.as_bytes(), off, kept) else {
                break Err(Stop::Arena);
            };
            if let Err(e) = m.memory.share(kept.len() as usize) {
                break Err(e);
            }
            let ms = with(mems, used, kept.as_bytes());
            let now = Run { args: &ms[..=used], ..run };
            match m.give_result(&now, (func, offset), results, ty, off, valid) {
                Ok(s) => start = Start::Resume(s),
                Err(e) => break Err(e),
            }
        };
        if let Some(calls) = calls {
            m.memory.put_calls(calls);
        }
        r.map_err(|s| self.stopped(m, s))
    }

    fn stopped(&self, m: &Machine<'_>, s: Stop) -> Stopped {
        let p = self.instance.set.program;
        let place = |at| {
            let (source, line, col) = source_at(p, at);
            At::Place { label: Text::new_in(p.sources().get(source).label().as_str(), m.memory.heap()), line, col }
        };
        let (at, message) = match s {
            Stop::Limit(limit) => return Stopped::Limit(limit, place(m.stopped_at(p))),
            Stop::Arena => return Stopped::Arena,
            Stop::Refused => return Stopped::Refused,
            Stop::Render(message) => (m.stopped_at(p), message),
            Stop::At(at, message) => (at, message),
            Stop::Call { func, offset, code, message } => {
                let h = p.hosts().get(func);
                let i = self.instance.set.import(h.import());
                let member = i.members().get(h.member()).name();
                (offset, Text::new_in(format_args!("{code}: {}.{}: {message}", i.name(), member.as_str()), m.memory.heap()))
            }
            #[cfg(all(test, feature = "compile"))]
            Stop::Host { .. } => unreachable!("a set calls members"),
        };
        Stopped::Failed(Error { at: place(at), message })
    }
}

/// A func of an [`Export`].
#[derive(Clone, Copy)]
pub struct Func<'e> {
    export: &'e Export<'e>,
    member: u32,
}

impl Func<'_> {
    /// Renders the func within `limits`, and returns what the render spent.
    ///
    /// `args` holds an argument for each param, and each value is validated. The last arguments are
    /// the sinks: an [`Arg::Sink`] for the output, and in HTML mode an [`Arg::Values`] for the
    /// reports, each a [`Report`](crate::html::Report). The output arrives in writes of at most
    /// [`CHUNK`] bytes. If the render fails, discard what it wrote.
    ///
    /// `work` provides the memory of the render and of the calls that it makes. Together they hold
    /// at most the arena's max, in buffers that take at most a few times as much. The values in
    /// `work` stay as they were.
    ///
    /// Keep one work arena for each thread. Once it has grown to the size that a render needs, such
    /// a render allocates only for an error, or to shrink a buffer that is far too large.
    ///
    /// # Panics
    ///
    /// If the depth of `limits` is more than [`MAX_DEPTH`]. A panic of an implementation or of a
    /// sink passes through, and leaves `work` usable.
    pub fn render(&self, work: &mut Arena, args: &mut [Arg<'_>], limits: Budget) -> Result<Spent, RenderError> {
        self.export.render(work, self.member, args, limits)
    }
}

impl Implementation for Export<'_> {
    fn interface(&self) -> Interface<'_> {
        self.interface
    }

    fn height(&self) -> u32 {
        self.instance.height
    }

    /// Renders the func `member`, with the free space of `call.out` as the work arena.
    fn call(&self, member: u32, args: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
        let heap = call.out.heap();
        let mut m = Machine::new(call.out);
        let r = self.run(&mut m, member, args, call.limits);
        call.spent = m.spent();
        match r {
            Ok(()) => Ok(0),
            Err(Stopped::Limit(limit, _)) => Err(CallError::Limit(limit)),
            Err(Stopped::Failed(error)) => Err(CallError::Failed(Text::new_in(error, heap))),
            Err(Stopped::Arena) => Err(CallError::Arena),
            Err(Stopped::Refused) => Err(CallError::Refused),
        }
    }
}

fn with<'m>(mut mems: [&'m [u8]; MAX_MEMORIES + 1], at: usize, results: &'m [u8]) -> [&'m [u8]; MAX_MEMORIES + 1] {
    mems[at] = results;
    mems
}

struct Members<'c, 's> {
    callees: &'c [Callee<'s>],
}

impl Members<'_, '_> {
    /// Calls the member `func`. If it renders, its reports go to the sink of this render, and so
    /// does its output if `stream` is true. Otherwise the output goes to `calls[2]` and becomes a
    /// value.
    #[allow(clippy::too_many_arguments)]
    fn call(&self, m: &mut Machine<'_>, run: &Run, (func, offset): (u32, u32), args: core::ops::Range<usize>, calls: [&mut Arena; 3], o: &mut machine::Out<'_>, stream: bool) -> Result<Answer, Stop> {
        let (c, heap) = (&self.callees[func as usize], m.memory.heap());
        m.charge_args(run, args.clone(), &c.params)?;
        let gives = match (c.result, stream) {
            (Some(t), _) => Gives::Result(t),
            (None, true) => Gives::Nothing,
            (None, false) => Gives::Output,
        };
        let fail = |code, message| Stop::Call { func, offset, code, message };
        let mut through = Through { sink: &mut *o.sink, left: o.output - o.written, over: false, refused: false };
        let mut collect = Collect { left: 0, over: false };
        let mut passed = o.reports.as_deref_mut().map(|values| Passed { values, refused: false });
        let r = m.call_member(run, (func, offset), args, gives, calls, |list, calls, (steps, bytes), spent| {
            let [out, written, collected] = calls;
            let mut at = [Pending::Scalar(0); MAX_PARAMS];
            for (j, (v, &t)) in list.iter().zip(&c.params).enumerate() {
                at[j] = pending(v, t, written).map_err(|e| match e {
                    Bad::Arg(code, m) => fail(code, Text::new_in(format_args!("argument {}: {m}", j + 1), heap)),
                    Bad::Arena => Stop::Arena,
                })?;
            }
            out.set_max(written.room());
            collect.left = bytes;
            let mut argv = [const { Arg::Scalar(0) }; MAX_PARAMS + 2];
            let n = c.params.len();
            for (j, (p, &t)) in at.iter().zip(&c.params).enumerate().take(n) {
                argv[j] = match *p {
                    Pending::Scalar(bits) => Arg::Scalar(bits),
                    Pending::Text(s) => Arg::Text(s),
                    Pending::Written(off, len) => {
                        let s = &written.as_bytes()[off as usize..][..len as usize];
                        match t.arg_kind() {
                            ArgKind::Bytes => Arg::Bytes(s),
                            _ => Arg::Text(core::str::from_utf8(s).expect("text it wrote")),
                        }
                    }
                    Pending::Bytes(b) => Arg::Bytes(b),
                    Pending::Object(v) => Arg::Value(v),
                    Pending::Value(off) => Arg::Value(View { mem: written.as_bytes(), off }),
                };
            }
            let mut end = n;
            let mut into = (&mut **collected, &mut collect);
            if c.result.is_none() {
                argv[n] = match stream {
                    true => Arg::Sink(&mut through),
                    false => Arg::Sink(&mut into),
                };
                end += 1;
                if let Some(passed) = &mut passed {
                    argv[n + 1] = Arg::Values(passed);
                    end += 1;
                }
            }
            // The sink limits the output.
            let limits = Budget::Fixed(Limits { steps, bytes, output: u32::MAX, depth: 64 });
            let mut call = Call { limits, ..Call::new(out) };
            let r = call.run(c.implementation, c.member, &mut argv[..end]);
            *spent = call.spent;
            // A refused write ends the render, even if the func ignored it.
            if through.over {
                return Err(Stop::At(offset, Text::new_in(format_args!("the output is larger than {} bytes", o.output), heap)));
            }
            if collect.over {
                return Err(Stop::Limit(Limit::Memory));
            }
            if through.refused || passed.is_some_and(|p| p.refused) {
                return Err(Stop::Refused);
            }
            match r {
                Ok(bits) => Ok(bits),
                Err(CallError::Limit(l)) => Err(Stop::Limit(l)),
                Err(CallError::Arena) => Err(Stop::Arena),
                Err(CallError::Failed(message)) => Err(fail("call_failed", message)),
                Err(CallError::Busy) => Err(fail("busy", "the implementation is in another call".into())),
                Err(CallError::Refused) => Err(fail("refused", "a sink or a source refused".into())),
            }
        });
        o.written = o.output - through.left;
        r
    }
}

/// The output sink of a func that a hole calls. It writes to the output of the render, within the
/// bytes that are left.
struct Through<'s> {
    sink: &'s mut dyn Sink,
    left: u64,
    over: bool,
    refused: bool,
}

impl Sink for Through<'_> {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Refused> {
        let n = bytes.len() as u64;
        if n > self.left {
            self.over = true;
            return Err(Refused);
        }
        self.sink.write(bytes).inspect_err(|_| self.refused = true)?;
        self.left -= n;
        Ok(())
    }
}

/// The report sink of a func that the render calls.
struct Passed<'s> {
    values: &'s mut dyn Values,
    refused: bool,
}

impl Values for Passed<'_> {
    fn put(&mut self, v: View<'_>) -> Result<(), Refused> {
        self.values.put(v).inspect_err(|_| self.refused = true)
    }
}

/// The output sink of a func that is called as a value. It gathers the text in an arena, within the
/// bytes that are left.
struct Collect {
    left: u64,
    over: bool,
}

impl Sink for (&mut Arena, &mut Collect) {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Refused> {
        let (arena, c) = self;
        let n = bytes.len() as u64;
        if n > c.left || arena.push_raw(bytes, 1).is_err() {
            c.over = true;
            return Err(Refused);
        }
        c.left -= n;
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Pending<'v> {
    Scalar(u64),
    Text(&'v str),
    Written(u32, u32),
    Bytes(&'v [u8]),
    Object(View<'v>),
    Value(u32),
}

/// Why an argument could not be passed: it is not of the type of its param, or the arena has no
/// room for it.
enum Bad {
    Arg(&'static str, Text),
    Arena,
}

impl From<(&'static str, Text)> for Bad {
    fn from((code, message): (&'static str, Text)) -> Bad {
        Bad::Arg(code, message)
    }
}

impl From<view::Error> for Bad {
    fn from(_: view::Error) -> Bad {
        Bad::Arena
    }
}

fn pending<'v>(v: ValueRef<'v>, t: Type<'_>, written: &mut Arena) -> Result<Pending<'v>, Bad> {
    let d = t.deref();
    let node = d.node();
    Ok(match t.arg_kind() {
        ArgKind::Sink | ArgKind::Values | ArgKind::Source => unreachable!("a template set calls no func with a sink or a source"),
        ArgKind::Scalar => Pending::Scalar(scalar_bits(v, d, written.heap())?),
        ArgKind::Text => {
            let ValueRef::String(s) = v else { unreachable!("a checked argument") };
            match s.borrowed() {
                Some(s) => Pending::Text(s),
                None => {
                    let s = s.as_str();
                    Pending::Written(written.push_raw(s.as_bytes(), 1)?, s.len() as u32)
                }
            }
        }
        ArgKind::Bytes => {
            let ValueRef::List(l) = v else { unreachable!("a checked argument") };
            if let Some(e) = l.elements(d.at(node.elem_ty())) {
                return Ok(Pending::Bytes(&e.mem[e.off as usize..][..l.len()]));
            }
            let at = written.alloc_raw(l.len() as u32, 1)?;
            for (j, x) in l.iter().enumerate() {
                let b = scalar_bits(x, d.at(node.elem_ty()).deref(), written.heap())?;
                written.as_bytes_mut()[at as usize + j] = b as u8;
            }
            Pending::Written(at, l.len() as u32)
        }
        ArgKind::Value => {
            let in_place = match v {
                ValueRef::Object(o) if same(o.ty(), d) => Some(o.view()),
                ValueRef::List(l) => l.value_of(d),
                ValueRef::Map(m) => m.value_of(d),
                _ => None,
            };
            match in_place {
                Some(v) => Pending::Object(v),
                None => Pending::Value(encode(v, d, written)?),
            }
        }
    })
}

fn same(a: Type<'_>, b: Type<'_>) -> bool {
    let (a, b) = (a.deref(), b.deref());
    a.linked().layout.hashes().get(a.index).bytes() == b.linked().layout.hashes().get(b.index).bytes()
}

fn scalar_bits(v: ValueRef<'_>, t: Type<'_>, heap: Heap) -> Result<u64, (&'static str, Text)> {
    let node = t.node();
    let range = |v: &dyn fmt::Display| ("argument_range", Text::new_in(format_args!("{v} is not a {}", node.kind().name()), heap));
    let bits = |v: i128, lo: i128, hi: i128| if (lo..=hi).contains(&v) { Ok(v as u64) } else { Err(range(&v)) };
    Ok(match (node.kind(), v) {
        (Kind::Bool, ValueRef::Bool(b)) => b as u64,
        (Kind::S8, ValueRef::Int(i)) => bits(i.into(), i8::MIN.into(), i8::MAX.into())?,
        (Kind::S16, ValueRef::Int(i)) => bits(i.into(), i16::MIN.into(), i16::MAX.into())?,
        (Kind::S32, ValueRef::Int(i)) => bits(i.into(), i32::MIN.into(), i32::MAX.into())?,
        (Kind::S64, ValueRef::Int(i)) => i as u64,
        (Kind::U8, ValueRef::Uint(u)) => bits(u.into(), 0, u8::MAX.into())?,
        (Kind::U16, ValueRef::Uint(u)) => bits(u.into(), 0, u16::MAX.into())?,
        (Kind::U32, ValueRef::Uint(u)) => bits(u.into(), 0, u32::MAX.into())?,
        (Kind::U64, ValueRef::Uint(u)) => u,
        (Kind::F32, ValueRef::Double(x)) => (x as f32).to_bits() as u64,
        (Kind::F64, ValueRef::Double(x)) => x.to_bits(),
        (Kind::Char, ValueRef::String(s)) => {
            let mut cs = s.as_str().chars();
            match (cs.next(), cs.next()) {
                (Some(c), None) => c as u64,
                _ => return Err(range(&format_args!("{:?}", s.as_str()))),
            }
        }
        (Kind::Enum, ValueRef::String(s)) => {
            t.names().position(|n| n == s.as_str()).ok_or_else(|| range(&format_args!("{:?}", s.as_str())))? as u64
        }
        (Kind::Flags, ValueRef::Object(o)) => o.view().uint(0, node.size()),
        _ => unreachable!("a checked argument"),
    })
}

/// A list or map that [`encode`] is writing: the type, size and place of its elements, and the next
/// item.
#[derive(Clone, Copy)]
struct Open<'v, 't> {
    v: ValueRef<'v>,
    elem: Type<'t>,
    size: u32,
    at: u32,
    next: usize,
}

fn encode(v: ValueRef<'_>, t: Type<'_>, arena: &mut Arena) -> Result<u32, Bad> {
    let node = t.deref().node();
    let root = arena.alloc_raw(node.size(), node.align() as u32)?;
    let mut open = [None; view::MAX_DEPTH as usize];
    let mut depth = 0;
    let mut next = Some((v, t, root));
    loop {
        let (v, t, off) = match next.take() {
            Some(item) => item,
            None if depth == 0 => return Ok(root),
            None => {
                let o: &mut Open = open[depth - 1].as_mut().expect("an open list or map");
                let Open { elem, at, next: j, .. } = *o;
                next = match o.v {
                    ValueRef::List(l) => l.get(j).map(|x| (x, elem, at + j as u32 * o.size)),
                    ValueRef::Map(m) => m.entry(j / 2).map(|(key, value)| {
                        let f = elem.node().fields().get((j % 2) as u32);
                        (if j % 2 == 0 { key } else { value }, elem.at(f.type_()), at + (j / 2) as u32 * o.size + f.offset())
                    }),
                    _ => unreachable!("a list or map"),
                };
                o.next += 1;
                if next.is_none() {
                    depth -= 1;
                }
                continue;
            }
        };
        let d = t.deref();
        let n = d.node();
        let mut place = view::Place { arena: &mut *arena, off };
        let items = match (n.kind(), v) {
            (k, v) if k.is_scalar() && k != Kind::Flags => {
                let b = scalar_bits(v, d, place.arena.heap())?.to_le_bytes();
                (0..n.size()).for_each(|j| place.put_u8(j, b[j as usize]));
                None
            }
            (k, ValueRef::String(s)) if k.is_text() => {
                let s = place.arena.alloc_str(s.as_str())?;
                place.put_str(0, s);
                None
            }
            (Kind::Option, ValueRef::Optional(o)) => {
                place.put_case(n.size(), n.disc_size(), o.get().is_some() as u32);
                next = o.get().map(|x| (x, d.at(n.elem_ty()), off + n.payload_offset()));
                None
            }
            (Kind::Option, x) => {
                place.put_case(n.size(), n.disc_size(), 1);
                next = Some((x, d.at(n.elem_ty()), off + n.payload_offset()));
                None
            }
            (Kind::Box, x) => {
                let e = d.at(n.elem_ty()).deref().node();
                let at = place.arena.alloc_raw(e.size(), e.align() as u32)?;
                place.put_u32(0, at);
                next = Some((x, d.at(n.elem_ty()), at));
                None
            }
            (Kind::List, ValueRef::List(l)) => {
                let e = d.at(n.elem_ty());
                let en = e.deref().node();
                if n.len() > 0 && l.len() != n.len() as usize {
                    return Err(Bad::Arg("argument_range", Text::new_in(format_args!("a list of {} is not a list of {}", l.len(), n.len()), arena.heap())));
                }
                let at = match n.len() {
                    0 => {
                        let at = place.arena.alloc_elems(l.len() as u32, en.size(), en.align() as u32)?;
                        place.put_u32(0, at);
                        place.put_u32(4, l.len() as u32);
                        at
                    }
                    _ => off,
                };
                match l.elements(e) {
                    Some(src) => copy_elements(arena, e, src, at, l.len() as u32)?,
                    None => Some(at),
                }
            }
            (Kind::Map, ValueRef::Map(m)) => {
                let e = d.at(n.elem_ty());
                let en = e.deref().node();
                let at = place.arena.alloc_elems(m.len() as u32, en.size(), en.align() as u32)?;
                place.put_u32(0, at);
                place.put_u32(4, m.len() as u32);
                match m.entries(e) {
                    Some(src) => copy_elements(arena, e, src, at, m.len() as u32)?,
                    None => Some(at),
                }
            }
            (_, ValueRef::Object(o)) if same(o.ty(), d) => {
                place.copy(d, o.view())?;
                None
            }
            _ => return Err(Bad::Arg("argument_range", Text::new_in(format_args!("a value is not of type {}", n.kind().name()), arena.heap()))),
        };
        if let Some(at) = items {
            let elem = d.at(n.elem_ty()).deref();
            *open.get_mut(depth).ok_or_else(|| Bad::Arg("argument_range", "a value nests too deep".into()))? = Some(Open { v, elem, size: elem.node().size(), at, next: 0 });
            depth += 1;
        }
    }
}

fn copy_elements(arena: &mut Arena, t: Type<'_>, src: View<'_>, at: u32, n: u32) -> Result<Option<u32>, view::Error> {
    let size = t.deref().node().size();
    for j in 0..n {
        view::Place { arena: &mut *arena, off: at + j * size }.copy(t, View { mem: src.mem, off: src.off + j * size })?;
    }
    Ok(None)
}

/// The index of the source that holds the position `at`, and the line and column there.
fn source_at(p: Program<'_>, at: u32) -> (u32, u32, u32) {
    let sources = p.sources();
    let k = last(sources.len(), |k| sources.get(k).start() <= at);
    let s = sources.get(k);
    let off = at - s.start();
    let lines = s.lines();
    let line = last(lines.len(), |i| lines.get(i) <= off);
    (k, line + 1, off - lines.get(line) + 1)
}

pub(crate) fn last(n: u32, at_most: impl Fn(u32) -> bool) -> u32 {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        match at_most(mid) {
            true => lo = mid + 1,
            false => hi = mid,
        }
    }
    lo.checked_sub(1).expect("a first that holds")
}
