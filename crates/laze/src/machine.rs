//! The machine that runs compiled programs (`spec/program.md`): the rules of a schema ([`check`])
//! or a template set ([`templates`](crate::templates)). It reads programs and values in place.
//!
//! The memory of a run is the free space of a work [`Arena`](crate::view::Arena), which may grow up
//! to the arena's max. The values in the arena stay as they were. A run that goes past the steps or
//! bytes of its [`Limits`] ends with a [`Limit`]. Every run reports what it [`Spent`].

mod bundles;
pub mod check;
mod eq;
pub(crate) mod host;
#[cfg(all(test, feature = "compile"))]
mod import;
mod memory;
pub(crate) mod out;
pub(crate) mod read;
pub(crate) mod regex;
mod render;
mod strings;
pub(crate) mod views;

#[cfg(all(test, feature = "compile"))]
mod examples;
#[cfg(all(test, feature = "compile"))]
mod suite;

pub use bundles::LoadError;
pub(crate) use bundles::{Bound, Bundles};
#[cfg(all(test, feature = "compile"))]
pub(crate) use import::{Shape, ANY};
#[cfg(feature = "compile")]
pub(crate) use bundles::Schemas;
#[cfg(feature = "compile")]
pub(crate) use exec::arity;
#[cfg(feature = "compile")]
pub(crate) use read::load_of;
pub(crate) use render::Out;

use crate::link::Limit;
use crate::{Limits, Spent};
use crate::formats::program::Error;
use core::ops::Range;
pub(crate) use memory::{Plan, REGIONS};
use memory::{Cell, Memory, Record, CALLS, CHECKS, FRAMES, OUT, REGEX, STACK};

/// The flag bit of an operand `a`, bit 23.
const FLAG: u32 = 1 << 23;

pub(crate) mod kind {
    pub const EMPTY: u8 = 0;
    pub const BOOL: u8 = 1;
    pub const INT: u8 = 2;
    pub const UINT: u8 = 3;
    pub const DOUBLE: u8 = 4;
    pub const STR: u8 = 5;
    pub const LIST_MEM: u8 = 6;
    pub const LIST_BUILT: u8 = 7;
    pub const MAP_MEM: u8 = 8;
    pub const MAP_BUILT: u8 = 9;
    pub const OBJECT: u8 = 10;
    pub const NONE: u8 = 11;
    pub const ERROR: u8 = 12;
    pub const OPTIONAL: u8 = 13;
}

pub(crate) mod space {
    pub const MEMS: u64 = 10;
    pub const TEXT: u64 = 10;
    pub const INLINE: u64 = 11;
    pub const PROGRAM: u64 = 12;
}

pub(crate) const VERSION: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Slot {
    pub kind: u8,
    pub mark: u8,
    pub somes: u16,
    pub a: u32,
    pub b: u64,
}

pub(crate) const NAN: u64 = 0x7ff8_0000_0000_0000;

impl Slot {
    pub const EMPTY: Slot = Slot { kind: kind::EMPTY, mark: 0, somes: 0, a: 0, b: 0 };
    pub const NONE: Slot = Slot { kind: kind::NONE, mark: 0, somes: 0, a: 0, b: 0 };

    pub fn bool(v: bool) -> Slot {
        Slot { kind: kind::BOOL, b: v as u64, ..Slot::EMPTY }
    }

    pub fn int(v: i64) -> Slot {
        Slot { kind: kind::INT, b: v as u64, ..Slot::EMPTY }
    }

    pub fn uint(v: u64) -> Slot {
        Slot { kind: kind::UINT, b: v, ..Slot::EMPTY }
    }

    pub fn double(v: f64) -> Slot {
        Slot { kind: kind::DOUBLE, b: if v.is_nan() { NAN } else { v.to_bits() }, ..Slot::EMPTY }
    }

    pub fn str(space: u64, off: u32, len: u32) -> Slot {
        Slot { kind: kind::STR, a: len, b: space << 32 | off as u64, ..Slot::EMPTY }
    }

    pub fn error(code: Error) -> Slot {
        Slot { kind: kind::ERROR, mark: code as u8, ..Slot::EMPTY }
    }

    pub fn error_at(code: Error, detail: u16, a: u32, b: u64) -> Slot {
        Slot { kind: kind::ERROR, mark: code as u8, somes: detail, a, b }
    }

    pub fn tag(self) -> u8 {
        match self.kind {
            kind::ERROR => kind::ERROR,
            _ if self.somes > 0 || self.kind == kind::NONE => kind::OPTIONAL,
            k => k,
        }
    }

    pub fn is_error(self) -> bool {
        self.kind == kind::ERROR
    }

    pub fn is(self, v: bool) -> bool {
        self.tag() == kind::BOOL && self.b == v as u64
    }

    pub fn is_none(self) -> bool {
        self.kind == kind::NONE && self.somes == 0
    }

    fn some(self) -> Result<Slot, Stop> {
        Ok(Slot { somes: self.somes.checked_add(1).ok_or(Stop::Limit(Limit::Cost))?, ..self })
    }

    pub fn as_double(self) -> f64 {
        f64::from_bits(self.b)
    }

    pub fn code(self) -> Error {
        Error::from_disc(self.mark as u32).expect("an error code")
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Words<'a>(&'a [[u8; 4]]);

impl<'a> Words<'a> {
    pub fn new(words: crate::view::List<'a, u32>) -> Words<'a> {
        let ptr = words.0.u32(0) as usize;
        Words(words.0.mem[ptr..][..4 * words.len() as usize].as_chunks().0)
    }

    /// The code of `f` and all that follows it in the program. A program is trusted, so nothing
    /// checks the length of a func.
    #[inline]
    pub fn code(f: crate::formats::program::Function<'a>) -> Words<'a> {
        let code = f.code();
        let ptr = code.0.u32(0) as usize;
        debug_assert!(ptr.is_multiple_of(4), "a list of u32 is aligned to 4");
        Words(&code.0.mem.as_chunks().0[ptr / 4..])
    }

    #[cfg(test)]
    pub fn of(bytes: &'a [u8]) -> Words<'a> {
        Words(bytes.as_chunks().0)
    }

    #[inline]
    pub fn at(self, i: usize) -> u32 {
        u32::from_le_bytes(self.0[i])
    }

    pub fn len(self) -> usize {
        self.0.len()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sizes {
    pub stack: u32,
    pub locals: u32,
    pub regex: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Counters {
    limits: Limits,
    steps: u64,
    bytes: u64,
    most: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    Limit(Limit),
    Arena,
    #[cfg(all(test, feature = "compile"))]
    Host { func: u32, offset: u32, message: alloc::string::String },
    Call { func: u32, offset: u32, code: &'static str, message: alloc::string::String },
    Render(alloc::string::String),
    At(u32, alloc::string::String),
    Refused,
}

#[cfg(all(test, feature = "compile"))]
pub(crate) trait Calls {
    fn host(&mut self, m: &mut Machine<'_>, run: &Run, func: u32, offset: u32, args: Range<usize>) -> Result<Slot, Stop>;
}

#[derive(Clone, Copy)]
pub(crate) enum Start {
    Func(u32, usize),
    Resume(Slot),
    /// Continues after a violation, which leaves no value.
    Continue,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Paused {
    func: u32,
    base: usize,
    sp: usize,
    pc: usize,
    pub host: u32,
    pub offset: u32,
    args: usize,
    /// Whether a func that renders may write to the output of the render, because the call is the
    /// whole of a hole.
    pub stream: bool,
}

impl Paused {
    pub(crate) fn args(&self) -> Range<usize> {
        self.sp..self.sp + self.args
    }
}

pub(crate) enum Exit {
    /// The func returned. Only the tests read its result.
    Done(#[cfg_attr(not(all(test, feature = "compile")), expect(dead_code))] Slot),
    Host,
    /// The value breaks rule `rule` of the program of the innermost frame. `error` is true if the
    /// rule failed to evaluate.
    Violation { rule: u32, error: bool },
}

#[cfg(all(test, feature = "compile"))]
pub(crate) struct NoCalls;

#[cfg(all(test, feature = "compile"))]
impl Calls for NoCalls {
    fn host(&mut self, _: &mut Machine<'_>, _: &Run, _: u32, _: u32, _: Range<usize>) -> Result<Slot, Stop> {
        unreachable!("a call of an undeclared function")
    }
}

/// The most lists, maps, objects and optionals that may nest in each other in a comparison, or in a
/// value that a host gives.
pub const MAX_COMPARE_DEPTH: usize = 512;

#[derive(Clone, Copy)]
pub(crate) struct Run<'a> {
    pub bundles: &'a Bundles<'a>,
    pub program: crate::formats::program::Program<'a>,
    pub bound: &'a Bound,
    pub mem: &'a [u8],
    pub args: &'a [&'a [u8]],
    pub values: &'a [Slot],
    /// The bound program of each schema of `bundles`, for the code of a check to call. Empty for
    /// any other run.
    pub bounds: &'a [Bound],
}

impl<'a> Run<'a> {
    /// This run with the program of schema `k`.
    #[inline]
    fn of(self, k: u32) -> Run<'a> {
        Run { program: self.bundles.schemas.linked(k).program, bound: &self.bounds[k as usize], ..self }
    }
}

impl<'a> Run<'a> {
    #[inline(always)]
    pub(crate) fn mem(&self, i: u8) -> &'a [u8] {
        match i {
            0 => self.mem,
            i => self.args[i as usize - 1],
        }
    }
}

pub(crate) const HEADER: u8 = 0x20;

impl Slot {
    #[inline(always)]
    pub(crate) fn mem(self) -> u8 {
        (self.mark >> 1) & 15
    }
}

pub(crate) fn words(op: crate::formats::program::Opcode, a: u32) -> (bool, usize, bool) {
    use crate::formats::program::Opcode::*;
    match op {
        Check | Each => (false, 1, false),
        CheckCase => (false, (a & !FLAG) as usize, false),
        Jump | JumpUnlessTrue | JumpUnlessFalse | AndLeft | OrLeft | OptOr | OptOrValue | Test => (true, 0, false),
        Branch => (true, 1, true),
        Sel | Index | IterInit | IterNext | IterList | AllJoin | ExistsJoin | PushAcc | ExitIfError | ForNext => (false, 1, true),
        IterLists => (false, 2, true),
        MapPutAt | CallHost | CallDefine => (false, 1, false),
        _ => (false, 0, false),
    }
}

pub(crate) struct Machine<'w> {
    pub(crate) memory: Memory<'w>,
    at: (u32, u32),
    pub(crate) paused: Paused,
    pub(crate) counters: Counters,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Frame {
    Seq { x: Slot, y: Slot, i: u32 },
    Obj { t: u32, a: u32, b: u32, ma: u8, mb: u8, i: u32 },
    Walk { s: Slot, i: u64 },
    Json { s: Slot, i: u32 },
}

impl Record for Frame {
    const CELLS: usize = 3;

    #[inline]
    fn load(c: &[Cell]) -> Frame {
        let u32_at = |c: &Cell, at: usize| u32::from_le_bytes(c[at..at + 4].try_into().unwrap());
        let (t, i) = (u32_at(&c[2], 4), u64::from_le_bytes(c[2][8..].try_into().unwrap()));
        match c[2][0] {
            0 => Frame::Seq { x: Slot::load(&c[0]), y: Slot::load(&c[1]), i: i as u32 },
            1 => Frame::Obj { t, a: u32_at(&c[1], 0), b: u32_at(&c[1], 4), ma: c[1][8], mb: c[1][9], i: i as u32 },
            2 => Frame::Walk { s: Slot::load(&c[0]), i },
            _ => Frame::Json { s: Slot::load(&c[0]), i: i as u32 },
        }
    }

    #[inline]
    fn store(self, c: &mut [Cell]) {
        let (tag, t, i) = match self {
            Frame::Seq { x, y, i } => {
                (c[0], c[1]) = (x.cell(), y.cell());
                (0, 0, i as u64)
            }
            Frame::Obj { t, a, b, ma, mb, i } => {
                c[1][..4].copy_from_slice(&a.to_le_bytes());
                c[1][4..8].copy_from_slice(&b.to_le_bytes());
                (c[1][8], c[1][9]) = (ma, mb);
                (1, t, i as u64)
            }
            Frame::Walk { s, i } => {
                c[0] = s.cell();
                (2, 0, i)
            }
            Frame::Json { s, i } => {
                c[0] = s.cell();
                (3, 0, i as u64)
            }
        };
        c[2][0] = tag;
        c[2][4..8].copy_from_slice(&t.to_le_bytes());
        c[2][8..].copy_from_slice(&i.to_le_bytes());
    }
}

impl<'w> Machine<'w> {
    pub(crate) fn new(work: &'w mut crate::view::Arena) -> Machine<'w> {
        Machine { memory: Memory::new(work), at: (0, 0), paused: Paused::default(), counters: Counters::unlimited() }
    }

    pub(crate) fn spent(&self) -> Spent {
        let c = &self.counters;
        Spent { steps: c.steps, bytes: c.bytes.max(c.most) }
    }

    pub(crate) fn plan(sizes: &Sizes, args: usize, mut need: [usize; REGIONS], want: [usize; REGIONS]) -> Plan {
        need[STACK] = 16 * (args + (sizes.stack + sizes.locals) as usize);
        need[REGEX] = regex::scratch(sizes.regex as usize);
        Plan::new(need, want)
    }

    pub(crate) fn ready(&mut self, plan: &Plan, limits: Limits) -> Result<(), Stop> {
        self.limit(limits);
        self.memory.lay_out(plan)?;
        self.memory.set_used(REGEX, 16 * self.memory.at(REGEX).1);
        Ok(())
    }

    pub(crate) fn limit(&mut self, limits: Limits) {
        let limits = Limits { bytes: limits.bytes.min(Limits::MAX_BYTES), ..limits };
        self.counters = Counters { limits, steps: 0, bytes: 0, most: 0 };
    }

    #[inline]
    fn get(&self, i: usize) -> Slot {
        debug_assert!(16 * i < self.memory.used(STACK), "a slot in use");
        self.memory.slot(self.memory.at(STACK).0 + i)
    }

    #[inline]
    fn set(&mut self, i: usize, s: Slot) {
        debug_assert!(16 * i < self.memory.used(STACK), "a slot in use");
        self.memory.set_slot(self.memory.at(STACK).0 + i, s);
    }

    #[inline]
    fn len(&self) -> usize {
        self.memory.used(STACK) / 16
    }

    fn resize(&mut self, n: usize) -> Result<(), Stop> {
        let len = self.len();
        if n > len {
            self.memory.room(STACK, 16 * (n - len), 0)?;
            let at = self.memory.at(STACK).0;
            self.memory.cells_mut()[at + len..at + n].fill([0; 16]);
        }
        self.memory.set_used(STACK, 16 * n);
        Ok(())
    }

    #[inline]
    pub(crate) fn push_arg(&mut self, s: Slot) -> Result<(), Stop> {
        let n = self.len();
        self.memory.room(STACK, 16, 0)?;
        self.memory.set_used(STACK, 16 * (n + 1));
        self.set(n, s);
        Ok(())
    }

    #[cfg(all(test, feature = "compile"))]
    pub(crate) fn push_value(&mut self, run: &Run, t: u32, off: u32) -> Result<(), Stop> {
        let s = read::read(run, &mut self.counters, 0, t, off)?;
        self.push_arg(s)
    }

    pub(crate) fn reset(&mut self) {
        self.memory.clear();
        let c = &mut self.counters;
        (c.most, c.bytes) = (c.most.max(c.bytes), 0);
    }
}

#[cfg(all(test, feature = "compile"))]
pub(crate) fn view<'v>(run: Run<'v>, work: &'v crate::view::Arena, s: Slot) -> crate::machine::views::ValueRef<'v> {
    views::ValueRef::of(views::At { run, cells: work.buffer().as_chunks().0 }, s)
}

impl Counters {
    pub(crate) fn steps(&mut self, n: u64) -> Result<(), Stop> {
        match self.steps.checked_add(n) {
            Some(s) if s <= self.limits.steps => {
                self.steps = s;
                Ok(())
            }
            _ => {
                self.steps = self.limits.steps;
                Err(Stop::Limit(Limit::Cost))
            }
        }
    }

    pub(crate) fn read_bytes(&mut self, n: u64) -> Result<(), Stop> {
        self.steps(n.div_ceil(8))
    }

    pub(crate) fn unlimited() -> Counters {
        Counters { limits: Limits { steps: u64::MAX, bytes: u64::MAX, output: u32::MAX, depth: u32::MAX }, steps: 0, bytes: 0, most: 0 }
    }

    pub(crate) fn left(&self) -> (u64, u64) {
        (self.limits.steps - self.steps, self.limits.bytes - self.bytes)
    }

    pub(crate) fn alloc(&mut self, n: u64) -> Result<(), Stop> {
        match self.bytes.checked_add(n) {
            Some(b) if b <= self.limits.bytes => {
                self.bytes = b;
                Ok(())
            }
            _ => Err(Stop::Limit(Limit::Memory)),
        }
    }

    fn out(&mut self, len: u64) -> Result<(), Stop> {
        self.read_bytes(len)?;
        self.alloc(8 + len)
    }
}

mod exec {
    use super::read::{find, item, items, load, next, read, text, value};
    use super::*;
    use crate::formats::layout::NodeKind as Kind;
    use crate::formats::program::{Builtin, Load, Opcode, Select};
    use core::cmp::Ordering;

    enum Step {
        Found(Slot),
        Absent,
        Fail(Slot),
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Get,
        IfPresent,
    }

    fn open(v: Slot) -> Option<Slot> {
        match v.kind {
            _ if v.mark & 1 != 0 || v.is_error() => Some(v),
            _ if v.is_none() => None,
            _ if v.somes > 0 => Some(Slot { somes: v.somes - 1, mark: v.mark | 1, ..v }),
            _ => Some(v),
        }
    }

    fn settle(step: Step, mark: u8) -> (Slot, bool) {
        match step {
            Step::Found(f) => (Slot { mark: f.mark & (0x1e | HEADER) | mark, ..f }, false),
            Step::Absent => (Slot::NONE, true),
            Step::Fail(e) => (e, true),
        }
    }

    fn join(x: Slot, y: Slot, or: bool) -> Slot {
        if x.is(or) || y.is(or) {
            return Slot::bool(or);
        }
        [x, y].into_iter().find(|v| v.is_error()).unwrap_or(Slot::bool(!or))
    }

    pub(crate) fn arity(b: Builtin) -> usize {
        use Builtin::*;
        match b {
            Size | ToInt | ToUint | ToDouble | ToBool | ToString | OptOf | OptOfNonZero | HasValue | Value
            | LowerAscii | UpperAscii | Trim | Join | Quote => 1,
            Contains | StartsWith | EndsWith | CharAt | IndexOf | LastIndexOf | Split | Substring | JoinSep => 2,
            IndexOfFrom | LastIndexOfFrom | Replace | SplitN | SubstringRange => 3,
            ReplaceN => 4,
        }
    }

    impl Machine<'_> {
        #[cfg(all(test, feature = "compile"))]
        pub(crate) fn run(&mut self, run: &Run, func: u32, calls: &mut dyn Calls) -> Result<Slot, Stop> {
            let params = run.program.funcs().get(func).params() as usize;
            let base = self.len().checked_sub(params).expect("an argument for each param");
            let mut start = Start::Func(func, base);
            let r = loop {
                match self.exec(run, start, None) {
                    Ok(Exit::Done(s)) => break Ok(s),
                    Ok(Exit::Host) => match calls.host(self, run, self.paused.host, self.paused.offset, self.paused.args()) {
                        Ok(s) => start = Start::Resume(s),
                        Err(e) => break Err(e),
                    },
                    Ok(Exit::Violation { .. }) => unreachable!("a violation outside a check"),
                    Err(e) => break Err(e),
                }
            };
            self.memory.set_used(STACK, 16 * base);
            r
        }

        pub(crate) fn render(&mut self, run: &Run, start: Start, out: &mut Out) -> Result<Exit, Stop> {
            self.exec(run, start, Some(out))
        }

        pub(super) fn exec(&mut self, run: &Run, start: Start, mut out: Option<&mut Out>) -> Result<Exit, Stop> {
            let mut run = *run;
            if let Some(last) = self.memory.records::<check::Frame>(CHECKS).checked_sub(1) {
                run = run.of(self.memory.record::<check::Frame>(CHECKS, last).k);
            }
            let mut funcs = run.program.funcs();
            let (mut func, mut base, mut sp, mut pc) = match start {
                Start::Func(func, base) => {
                    let f = funcs.get(func);
                    self.resize(base + (f.locals() + f.stack()) as usize)?;
                    (func, base, base + f.locals() as usize, 0)
                }
                Start::Resume(s) => {
                    let p = self.paused;
                    self.set(p.sp, s);
                    (p.func, p.base, p.sp + 1, p.pc)
                }
                Start::Continue => {
                    let p = self.paused;
                    (p.func, p.base, p.sp, p.pc)
                }
            };
            let mut code = Words::code(funcs.get(func));
            loop {
                let w = code.at(pc);
                let a = w >> 8;
                let op = Opcode::from_disc(w & 0xff).expect("an opcode");
                self.at = (func, pc as u32);
                if w & 0xff < Opcode::Rule as u32 {
                    self.counters.steps(1)?;
                }
                pc += 1;
                match op {
                    Opcode::Ret => {
                        let Some(last) = self.memory.records::<check::Frame>(CHECKS).checked_sub(1) else {
                            return Ok(Exit::Done(self.get(sp - 1)));
                        };
                        let f: check::Frame = self.memory.record(CHECKS, last);
                        self.memory.truncate_records::<check::Frame>(CHECKS, last);
                        let r = self.get(sp - 1);
                        (func, pc, base, sp) = (f.func, f.pc as usize, f.base as usize, f.sp as usize);
                        code = Words::code(funcs.get(func));
                        self.reset();
                        if !r.is(true) {
                            self.counters.read_bytes(check::path_bytes(run.bundles, self.memory.record_cells(CHECKS), run.mem))?;
                            self.paused = Paused { func, base, sp, pc, ..Paused::default() };
                            return Ok(Exit::Violation { rule: f.next, error: r.is_error() });
                        }
                    }
                    Opcode::Jump => pc = a as usize,
                    Opcode::JumpUnlessTrue | Opcode::JumpUnlessFalse => {
                        sp -= 1;
                        if !self.get(sp).is(op == Opcode::JumpUnlessTrue) {
                            pc = a as usize;
                        }
                    }
                    Opcode::Branch => {
                        let le = code.at(pc) as usize;
                        pc += 1;
                        let c = self.get(sp - 1);
                        if c.is(true) {
                            sp -= 1;
                        } else if c.is(false) {
                            sp -= 1;
                            pc = a as usize;
                        } else {
                            pc = le;
                        }
                    }
                    Opcode::AndLeft | Opcode::OrLeft => {
                        if self.get(sp - 1).is(op == Opcode::OrLeft) {
                            pc = a as usize;
                        }
                    }
                    Opcode::AndJoin | Opcode::OrJoin => {
                        sp -= 1;
                        self.set(sp - 1, join(self.get(sp - 1), self.get(sp), op == Opcode::OrJoin));
                    }
                    Opcode::OptOr | Opcode::OptOrValue => {
                        let t = self.get(sp - 1);
                        if t.is_none() {
                            sp -= 1;
                        } else {
                            if !t.is_error() {
                                self.set(sp - 1, Slot { somes: t.somes - (op == Opcode::OptOrValue) as u16, ..t });
                            }
                            pc = a as usize;
                        }
                    }
                    Opcode::Load => {
                        self.set(sp, self.get(base + a as usize));
                        sp += 1;
                    }
                    Opcode::Store => {
                        sp -= 1;
                        self.set(base + a as usize, self.get(sp));
                    }
                    Opcode::Const => {
                        self.set(sp, run.bound.consts[a as usize]);
                        sp += 1;
                    }
                    Opcode::None => {
                        self.set(sp, Slot::NONE);
                        sp += 1;
                    }
                    Opcode::Sel => {
                        let l = code.at(pc) as usize;
                        pc += 1;
                        let s = run.program.selects().get(a & !FLAG);
                        let opt = a & FLAG != 0;
                        let (r, exits) = match open(self.get(sp - 1)) {
                            Some(v) => {
                                let mode = if opt || v.mark & 1 != 0 { Mode::IfPresent } else { Mode::Get };
                                settle(self.select(&run, v, s, mode)?, v.mark & 1 | opt as u8)
                            }
                            None => (Slot::NONE, true),
                        };
                        self.set(sp - 1, r);
                        if exits {
                            pc = l;
                        }
                    }
                    Opcode::Index => {
                        let l = code.at(pc) as usize;
                        pc += 1;
                        let opt = a & FLAG != 0;
                        sp -= 1;
                        let (v, k) = (self.get(sp - 1), self.get(sp));
                        let (r, exits) = match (k.is_error(), open(v)) {
                            (true, _) => (k, true),
                            (_, Some(v)) if v.is_error() => (v, true),
                            (_, Some(v)) => {
                                let mode = if opt || v.mark & 1 != 0 { Mode::IfPresent } else { Mode::Get };
                                settle(self.index(&run, v, k, mode)?, v.mark & 1 | opt as u8)
                            }
                            (_, None) => (Slot::NONE, true),
                        };
                        self.set(sp - 1, r);
                        if exits {
                            pc = l;
                        }
                    }
                    Opcode::HasSel => {
                        let s = run.program.selects().get(a);
                        let r = match open(self.get(sp - 1)) {
                            Some(v) => self.has_sel(&run, v, s)?,
                            None => Slot::bool(false),
                        };
                        self.set(sp - 1, r);
                    }
                    Opcode::ChainEnd => {
                        let v = self.get(sp - 1);
                        if v.mark & 1 != 0 {
                            self.set(sp - 1, Slot { mark: v.mark & !1, ..v }.some()?);
                        }
                    }
                    Opcode::NoneFalse => {
                        if self.get(sp - 1).is_none() {
                            self.set(sp - 1, Slot::bool(false));
                        }
                    }
                    Opcode::Eq
                    | Opcode::Ne
                    | Opcode::Lt
                    | Opcode::Le
                    | Opcode::Gt
                    | Opcode::Ge
                    | Opcode::Add
                    | Opcode::Sub
                    | Opcode::Mul
                    | Opcode::Div
                    | Opcode::Mod
                    | Opcode::In => {
                        sp -= 1;
                        let (x, y) = (self.get(sp - 1), self.get(sp));
                        let k = (a & 0xf) as u8;
                        let typed = a & 0xff == k as u32 * 0x11 && x.kind == k && y.kind == k && x.somes | y.somes == 0;
                        let r = match typed.then(|| Self::typed(op, k, x, y)).flatten() {
                            Some(r) => r,
                            None => {
                                hinted(op, a, x);
                                hinted(op, a >> 4, y);
                                match (x.is_error(), y.is_error()) {
                                    (true, _) => x,
                                    (_, true) => y,
                                    _ => self.binary(&run, op, x, y)?,
                                }
                            }
                        };
                        self.set(sp - 1, r);
                    }
                    Opcode::Neg | Opcode::Not => {
                        let x = self.get(sp - 1);
                        hinted(op, a, x);
                        self.set(sp - 1, match (op, x.tag()) {
                            (_, kind::ERROR) => x,
                            (Opcode::Neg, kind::INT) => match (x.b as i64).checked_neg() {
                                Some(i) => Slot::int(i),
                                None => Slot::error(Error::IntOverflow),
                            },
                            (Opcode::Neg, kind::DOUBLE) => Slot::double(-x.as_double()),
                            _ => Slot::bool(x.b == 0),
                        });
                    }
                    Opcode::IterInit => {
                        let l = code.at(pc) as usize;
                        pc += 1;
                        let v = self.get(sp - 1);
                        if v.is_error() {
                            pc = l;
                        } else {
                            sp -= 1;
                            self.start_loop(&run, base + a as usize, v);
                        }
                    }
                    Opcode::IterNext => {
                        let l = code.at(pc) as usize;
                        pc += 1;
                        let r = base + (a & !FLAG) as usize;
                        let at = self.get(r + 1);
                        if at.b == at.a as u64 {
                            pc = l;
                        } else {
                            self.set_next(&run, r + 2, r, at.b as u32)?;
                            if a & FLAG != 0 {
                                self.set_next(&run, r + 4, r + 3, at.b as u32)?;
                            }
                            self.set(r + 1, Slot { b: at.b + 1, ..at });
                        }
                    }
                    Opcode::IterList => {
                        let l = code.at(pc) as usize;
                        pc += 1;
                        let (x, list) = (self.get(sp - 2), self.get(sp - 1));
                        if is_list(list) && !x.is_error() {
                            sp -= 1;
                            self.start_loop(&run, base + a as usize, list);
                        } else {
                            pc = l;
                        }
                    }
                    Opcode::IterLists => {
                        let (lgen, lend) = (code.at(pc) as usize, code.at(pc + 1) as usize);
                        pc += 2;
                        let r = base + (a & !FLAG) as usize;
                        let (x, y) = (self.get(sp - 2), self.get(sp - 1));
                        if !is_list(x) || !is_list(y) {
                            pc = lgen;
                        } else if x.a != y.a {
                            sp -= 1;
                            self.set(sp - 1, Slot::bool(a & FLAG != 0));
                            pc = lend;
                        } else {
                            sp -= 2;
                            self.start_loop(&run, r, x);
                            self.set(r + 3, items(&run, y));
                        }
                    }
                    Opcode::AllJoin | Opcode::ExistsJoin => {
                        let l = code.at(pc) as usize;
                        pc += 1;
                        let or = op == Opcode::ExistsJoin;
                        let acc = base + a as usize + 3;
                        sp -= 1;
                        self.set(acc, join(self.get(acc), self.get(sp), or));
                        if !self.get(acc).is(or) {
                            pc = l;
                        }
                    }
                    Opcode::PushAcc => {
                        let l = code.at(pc) as usize;
                        sp -= 1;
                        let r = base + a as usize;
                        let (acc, e) = (self.get(r + 3), self.get(sp));
                        if !acc.is_error() {
                            let v = if e.is_error() { e } else { self.push(acc, &[e])? };
                            self.set(r + 3, v);
                        }
                        pc = l;
                    }
                    Opcode::ListNew => {
                        self.counters.alloc(8)?;
                        let l = self.block(kind::LIST_BUILT, 0, 0, 1)?;
                        self.set(sp, l);
                        sp += 1;
                    }
                    Opcode::ListPush | Opcode::ListPushOpt => {
                        sp -= 1;
                        let (list, e) = (self.get(sp - 1), self.get(sp));
                        let r = match (list.is_error(), e.tag()) {
                            (true, _) => list,
                            (_, kind::ERROR) => e,
                            _ if op == Opcode::ListPush => self.push(list, &[e])?,
                            _ if e.is_none() => list,
                            _ => self.push(list, &[Slot { somes: e.somes - 1, ..e }])?,
                        };
                        self.set(sp - 1, r);
                    }
                    Opcode::MapNew => {
                        self.counters.alloc(8 + 16 * a as u64)?;
                        let m = self.block(kind::MAP_BUILT, a, a, 2)?;
                        self.set(sp, m);
                        sp += 1;
                    }
                    Opcode::MapPut | Opcode::MapPutOpt => {
                        sp -= 2;
                        let (m, k, v) = (self.get(sp - 1), self.get(sp), self.get(sp + 1));
                        let r = match [m, k, v].into_iter().find(|s| s.is_error()) {
                            Some(e) => e,
                            None if op == Opcode::MapPut => self.push(m, &[k, v])?,
                            None if v.is_none() => self.push(m, &[Slot { mark: REMOVE, ..k }, Slot::EMPTY])?,
                            None => self.push(m, &[k, Slot { somes: v.somes - 1, ..v }])?,
                        };
                        self.set(sp - 1, r);
                    }
                    Opcode::MapPutAt => {
                        let key = run.bound.consts[code.at(pc) as usize];
                        pc += 1;
                        sp -= 1;
                        let (m, v) = (self.get(sp - 1), self.get(sp));
                        if m.is_error() {
                        } else if v.is_error() {
                            self.set(sp - 1, v);
                        } else {
                            let at = m.b as usize + 1 + 2 * a as usize;
                            self.memory.set_slot(at, key);
                            self.memory.set_slot(at + 1, v);
                        }
                    }
                    Opcode::MapSeal => {
                        let m = self.get(sp - 1);
                        if !m.is_error() {
                            let r = self.seal(&run, m)?;
                            self.set(sp - 1, r);
                        }
                    }
                    Opcode::Call => {
                        let b = Builtin::from_disc(a & 0xff).expect("a builtin");
                        let n = arity(b);
                        let mut args = [Slot::EMPTY; 4];
                        for (i, a) in args[..n].iter_mut().enumerate() {
                            *a = self.get(sp - n + i);
                        }
                        sp -= n - 1;
                        let r = match args[..n].iter().find(|s| s.is_error()) {
                            Some(e) => *e,
                            None => {
                                hinted(Opcode::Call, a >> 8, args[0]);
                                self.call(&run, b, &args[..n])?
                            }
                        };
                        self.set(sp - 1, r);
                    }
                    Opcode::Matches => {
                        let s = self.get(sp - 1);
                        let r = match s.tag() {
                            kind::ERROR => s,
                            _ => {
                                let re = match a & FLAG {
                                    0 => a as usize,
                                    _ => self.get(base + (a & !FLAG) as usize).b as usize,
                                };
                                let r = run.program.regexes().get(re as u32);
                                let re = regex::Regex { start: r.start(), code: Words::new(r.code()), ranges: Words::new(r.ranges()) };
                                self.counters.steps((s.a as u64 + 1) * re.insts() as u64)?;
                                let mut buf = [0; 4];
                                let (built, scratch) = self.memory.split(REGEX);
                                let t = core::str::from_utf8(text(&run, built, &s, &mut buf)).expect("a string is UTF-8");
                                Slot::bool(re.is_match(t, scratch))
                            }
                        };
                        self.set(sp - 1, r);
                    }
                    Opcode::CallHost => {
                        let offset = code.at(pc);
                        pc += 1;
                        let host = a & !FLAG;
                        let n = run.bound.hosts[host as usize] as usize;
                        let args = sp - n..sp;
                        sp -= n;
                        match args.clone().map(|i| self.get(i)).find(|s| s.is_error()) {
                            Some(e) => {
                                self.set(sp, e);
                                sp += 1;
                            }
                            None => {
                                self.paused = Paused { func, base, sp, pc, host, offset, args: n, stream: a & FLAG != 0 };
                                return Ok(Exit::Host);
                            }
                        }
                    }
                    Opcode::CallDefine => {
                        let at = code.at(pc);
                        pc += 1;
                        let (callee, stream) = (a & !FLAG, a & FLAG != 0);
                        let f = funcs.get(callee);
                        let n = f.params() as usize;
                        let args = sp - n..sp;
                        if let Some(e) = args.clone().map(|i| self.get(i)).find(|s| s.is_error()) {
                            sp -= n;
                            self.set(sp, e);
                            sp += 1;
                            continue;
                        }
                        let o = out.as_deref_mut().expect("a define call in a render");
                        if self.memory.records::<render::Call>(CALLS) as u32 + 1 >= o.depth {
                            return Err(Stop::At(at, alloc::format!("define calls nest more than {} deep", o.depth)));
                        }
                        let mark = match stream {
                            true => render::STREAMED,
                            false => {
                                o.held += 1;
                                self.memory.used(OUT) as u32
                            }
                        };
                        self.memory.push_record(CALLS, render::Call { func, pc: pc as u32, base: base as u32, sp: (sp - n) as u32, mark })?;
                        (func, base, pc) = (callee, sp - n, 0);
                        code = Words::code(f);
                        let end = base + (f.locals() + f.stack()) as usize;
                        if self.len() < end {
                            self.resize(end)?;
                        }
                        sp = base + f.locals() as usize;
                    }
                    Opcode::ExitIfError => {
                        let l = code.at(pc) as usize;
                        pc += 1;
                        let v = self.get(sp - 1);
                        if v.is_error() || a & FLAG != 0 && v.mark & 1 == 0 && v.is_none() {
                            sp -= (a & !FLAG) as usize;
                            self.set(sp - 1, v);
                            pc = l;
                        }
                    }
                    Opcode::Text => {
                        let o = out.as_deref_mut().expect("text in a render");
                        self.text_op(&run, o, a)?;
                    }
                    Opcode::Emit => {
                        sp -= 1;
                        let o = out.as_deref_mut().expect("emit in a render");
                        let esc = crate::formats::program::Escaper::from_disc(a).expect("an escaper");
                        self.emit(&run, o, esc, self.get(sp))?;
                    }
                    Opcode::Test => {
                        sp -= 1;
                        let c = self.get(sp);
                        if c.is_error() {
                            return Err(Stop::Render(self.error_text(&run, c)));
                        }
                        if c.is(false) {
                            pc = a as usize;
                        }
                    }
                    Opcode::Bind => {
                        sp -= 1;
                        let v = self.get(sp);
                        if v.is_error() {
                            return Err(Stop::Render(self.error_text(&run, v)));
                        }
                        self.set(base + a as usize, v);
                    }
                    Opcode::Value => {
                        self.set(sp, run.values[a as usize]);
                        sp += 1;
                    }
                    Opcode::ForInit => {
                        sp -= 1;
                        let l = self.get(sp);
                        if l.is_error() {
                            return Err(Stop::Render(self.error_text(&run, l)));
                        }
                        self.start_loop(&run, base + a as usize, l);
                    }
                    Opcode::ForNext => {
                        let body = code.at(pc) as usize;
                        pc += 1;
                        let r = base + (a & !FLAG) as usize;
                        let at = self.get(r + 1);
                        if at.b < at.a as u64 {
                            self.set_next(&run, r + 2, r, at.b as u32)?;
                            if a & FLAG != 0 {
                                self.set(r + 3, Slot::int(at.b as i64));
                            }
                            self.set(r + 1, Slot { b: at.b + 1, ..at });
                            pc = body;
                        }
                    }
                    Opcode::Rule => {
                        let last = self.memory.records::<check::Frame>(CHECKS) - 1;
                        let top: check::Frame = self.memory.record(CHECKS, last);
                        if !top.read {
                            let v = read(&run, &mut self.counters, 0, top.node, top.off)?;
                            self.set(base, v);
                            self.memory.set_record(CHECKS, last, check::Frame { read: true, ..top });
                        }
                        let this = self.get(base);
                        let rule = run.bound.rules[a as usize];
                        let call = check::Frame {
                            func,
                            pc: pc as u32,
                            base: base as u32,
                            sp: sp as u32,
                            k: top.k,
                            node: 0,
                            off: 0,
                            step: check::RULE,
                            at: 0,
                            next: a,
                            read: false,
                        };
                        self.memory.push_reserved(CHECKS, call);
                        (func, base, pc) = (rule.func, sp, 0);
                        let f = funcs.get(func);
                        code = Words::code(f);
                        let end = base + (f.locals() + f.stack()) as usize;
                        if self.len() < end {
                            self.resize(end)?;
                        }
                        self.set(base, this);
                        for (i, &c) in run.bound.args[rule.args as usize..][..rule.n as usize].iter().enumerate() {
                            self.set(base + 1 + i, c);
                        }
                        sp = base + f.locals() as usize;
                    }
                    Opcode::CheckEnd => {
                        let last = self.memory.records::<check::Frame>(CHECKS) - 1;
                        let f: check::Frame = self.memory.record(CHECKS, last);
                        if last == 0 {
                            self.memory.truncate_records::<check::Frame>(CHECKS, last);
                            return Ok(Exit::Done(Slot::EMPTY));
                        }
                        let mut caller: check::Frame = self.memory.record(CHECKS, last - 1);
                        if caller.k != f.k {
                            run = run.of(caller.k);
                            funcs = run.program.funcs();
                        }
                        (func, pc, base, sp) = (f.func, f.pc as usize, f.base as usize, f.sp as usize);
                        code = Words::code(funcs.get(func));
                        let w = code.at(pc);
                        if w & 0xff == Opcode::Each as u32 {
                            let callee = run.bound.checks[(w >> 8) as usize];
                            if let Some((off, step)) = caller.next_element(&run, code.at(pc + 1), callee.size) {
                                // The next element takes the frame of the last, whose stack has room
                                // for the same func.
                                self.memory.set_record(CHECKS, last - 1, caller);
                                let frame = check::Frame { k: callee.k, node: callee.node, off, step, at: off, next: 0, read: false, ..f };
                                self.memory.set_record(CHECKS, last, frame);
                                if callee.k != caller.k {
                                    run = run.of(callee.k);
                                    funcs = run.program.funcs();
                                }
                                (func, base, pc) = (callee.func, sp, 0);
                                let f = funcs.get(func);
                                code = Words::code(f);
                                sp = base + f.locals() as usize;
                                continue;
                            }
                            pc += 2;
                        }
                        self.memory.truncate_records::<check::Frame>(CHECKS, last);
                    }
                    Opcode::Check | Opcode::CheckCase | Opcode::Each => {
                        let last = self.memory.records::<check::Frame>(CHECKS) - 1;
                        let mut top: check::Frame = self.memory.record(CHECKS, last);
                        let ty = run.bundles.node(top.node);
                        let (mem, start) = (run.mem, pc - 1);
                        let (c, off, step, resume, tail) = match op {
                            Opcode::Check => {
                                let w = code.at(pc);
                                pc += 1;
                                let j = w >> 2;
                                match w & 3 {
                                    0 => (a, top.off + ty.field(j).offset, check::FIELD | j, pc, None),
                                    1 => (a, top.off + ty.field(j).offset, check::INDEX | j, pc, None),
                                    2 if read::disc(ty, mem, top.off) != 1 => continue,
                                    2 => (a, top.off + ty.payload_offset(), check::SAME, pc, Some(1)),
                                    _ => (a, crate::view::View { mem, off: top.off }.u32(0), check::SAME, pc, Some(0)),
                                }
                            }
                            Opcode::CheckCase => {
                                let n = (a & !FLAG) as usize;
                                let i = read::disc(ty, mem, top.off) as usize;
                                let w = if i < n { code.at(pc + i) } else { 0 };
                                pc += n;
                                if w == 0 {
                                    continue;
                                }
                                let step = if a & FLAG != 0 { check::SAME } else { check::CASE | i as u32 };
                                (w - 1, top.off + ty.payload_offset(), step, pc, None)
                            }
                            _ => {
                                let w = code.at(pc);
                                pc += 1;
                                let size = run.bound.checks[a as usize].size;
                                let Some((off, step)) = top.next_element(&run, w, size) else { continue };
                                self.memory.set_record(CHECKS, last, top);
                                (a, off, step, start, None)
                            }
                        };
                        let callee = run.bound.checks[c as usize];
                        let (k, node) = (callee.k, callee.node);
                        let mut this = None;
                        if let Some(less) = tail {
                            if top.read {
                                let v = self.get(base);
                                this = Some(Slot { somes: v.somes - less, ..v });
                            }
                            self.memory.set_record(CHECKS, last, check::Frame { k, node, off, ..top });
                        } else {
                            let (resume, from, to) = (resume as u32, base as u32, sp as u32);
                            let frame = check::Frame { func, pc: resume, base: from, sp: to, k, node, off, step, at: off, next: 0, read: false };
                            self.memory.push_reserved(CHECKS, frame);
                            base = sp;
                        }
                        if k != top.k {
                            run = run.of(k);
                            funcs = run.program.funcs();
                        }
                        func = callee.func;
                        let f = funcs.get(func);
                        code = Words::code(f);
                        pc = 0;
                        let end = base + (f.locals() + f.stack()) as usize;
                        if self.len() < end {
                            self.resize(end)?;
                        }
                        sp = base + f.locals() as usize;
                        if let Some(v) = this {
                            self.set(base, v);
                        }
                    }
                    Opcode::End => {
                        let o = out.as_deref_mut().expect("end in a render");
                        let Some(last) = self.memory.records::<render::Call>(CALLS).checked_sub(1) else {
                            self.cut(o, true)?;
                            return Ok(Exit::Done(Slot::EMPTY));
                        };
                        let c: render::Call = self.memory.record(CALLS, last);
                        self.memory.truncate_records::<render::Call>(CALLS, last);
                        let s = match c.mark {
                            render::STREAMED => Slot::str(space::TEXT, 0, 0),
                            mark => {
                                o.held -= 1;
                                self.counters.alloc(8)?;
                                let (mark, n) = (mark as usize, self.memory.used(OUT) - mark as usize);
                                self.memory.free(n)?;
                                let (start, from) = (self.memory.top(), 16 * self.memory.at(OUT).0 + mark);
                                self.memory.bytes_mut().copy_within(from..from + n, start);
                                self.memory.commit(n);
                                self.memory.set_used(OUT, mark);
                                Slot::str(space::TEXT, start as u32, n as u32)
                            }
                        };
                        (func, base, sp, pc) = (c.func, c.base as usize, c.sp as usize, c.pc as usize);
                        code = Words::code(funcs.get(func));
                        self.set(sp, s);
                        sp += 1;
                    }
                }
            }
        }

        fn start_loop(&mut self, run: &Run, r: usize, v: Slot) {
            self.set(r, items(run, v));
            self.set(r + 1, Slot { a: v.a, ..Slot::int(0) });
        }

        #[inline(always)]
        fn set_next(&mut self, run: &Run, at: usize, from: usize, i: u32) -> Result<(), Stop> {
            let items = self.get(from);
            let v = next(run, &mut self.counters, self.memory.cells(), items, i)?;
            self.set(at, v);
            Ok(())
        }

        fn select(&mut self, run: &Run, v: Slot, s: Select<'_>, mode: Mode) -> Result<Step, Stop> {
            if v.is_error() {
                return Ok(Step::Fail(v));
            }
            if v.tag() == kind::OBJECT {
                let word = s.load();
                return match Load::from_disc(word & 0xff).expect("a load") {
                    Load::None => self.field(run, v, s.field(), mode),
                    how => {
                        let t = match how {
                            Load::General | Load::Object | Load::List | Load::Map => run.bound.types[(word >> 8) as usize],
                            _ => 0,
                        };
                        Ok(Step::Found(load(run, &mut self.counters, v.mem(), how, t, (v.b as u32) + s.offset())?))
                    }
                };
            }
            self.index(run, v, run.bound.consts[s.name() as usize], mode)
        }

        fn index(&mut self, run: &Run, v: Slot, k: Slot, mode: Mode) -> Result<Step, Stop> {
            if is_list(v) {
                let i = k.b as i64;
                return Ok(if i >= 0 && (i as u64) < v.a as u64 {
                    Step::Found(item(run, &mut self.counters, self.memory.cells(), v, i as u32)?)
                } else if mode == Mode::Get {
                    Step::Fail(Slot::error_at(Error::IndexOutOfBounds, 0, 0, i as u64))
                } else {
                    Step::Absent
                });
            }
            if k.tag() == kind::STR {
                self.counters.read_bytes(k.a as u64)?;
            }
            Ok(match find(run, self.memory.cells(), v, k) {
                Some(i) => Step::Found(value(run, &mut self.counters, self.memory.cells(), v, i)?),
                None if mode == Mode::Get => Step::Fail(Slot::error_at(Error::NoSuchKey, k.kind as u16, k.a, k.b)),
                None => Step::Absent,
            })
        }

        fn has_sel(&mut self, run: &Run, v: Slot, s: Select<'_>) -> Result<Slot, Stop> {
            if v.is_error() {
                return Ok(v);
            }
            if v.tag() == kind::OBJECT {
                let node = run.bundles.node(v.a);
                let set = !matches!(node.kind(), Kind::Variant | Kind::Result) || read::disc(node, run.mem(v.mem()), v.b as u32) == s.field();
                return Ok(Slot::bool(set));
            }
            let name = run.bound.consts[s.name() as usize];
            self.counters.read_bytes(name.a as u64)?;
            Ok(Slot::bool(find(run, self.memory.cells(), v, name).is_some()))
        }

        fn field(&mut self, run: &Run, v: Slot, i: u32, mode: Mode) -> Result<Step, Stop> {
            let (t, off, m) = (v.a, v.b as u32, v.mem());
            let b = run.bundles;
            let node = b.node(t);
            Ok(match node.kind() {
                Kind::Record => {
                    let (ft, fo) = b.field(t, i);
                    Step::Found(read(run, &mut self.counters, m, ft, off + fo)?)
                }
                Kind::Variant | Kind::Result => {
                    let d = read::disc(node, run.mem(m), off);
                    if d != i {
                        match mode {
                            Mode::Get => Step::Fail(Slot::error_at(Error::CaseUnset, 0, i, (t as u64) << 32 | d as u64)),
                            Mode::IfPresent => Step::Absent,
                        }
                    } else {
                        let ct = b.case(t, i).expect("a selected case has a payload");
                        Step::Found(read(run, &mut self.counters, m, ct, off + node.payload_offset())?)
                    }
                }
                Kind::Flags => {
                    let bits = crate::view::View { mem: run.mem(m), off }.uint(0, node.size());
                    Step::Found(Slot::bool(bits & 1 << i != 0))
                }
                k => unreachable!("a field of a {k:?}"),
            })
        }

        fn typed(op: Opcode, k: u8, x: Slot, y: Slot) -> Option<Slot> {
            use kind::*;
            let (a, b) = (x.b, y.b);
            let int = |r: Option<i64>| r.map_or(Slot::error(Error::IntOverflow), Slot::int);
            let uint = |r: Option<u64>| r.map_or(Slot::error(Error::UintOverflow), Slot::uint);
            let o = match (op, k) {
                (Opcode::Add, INT) => return Some(int((a as i64).checked_add(b as i64))),
                (Opcode::Sub, INT) => return Some(int((a as i64).checked_sub(b as i64))),
                (Opcode::Mul, INT) => return Some(int((a as i64).checked_mul(b as i64))),
                (Opcode::Add, UINT) => return Some(uint(a.checked_add(b))),
                (Opcode::Sub, UINT) => return Some(uint(a.checked_sub(b))),
                (Opcode::Mul, UINT) => return Some(uint(a.checked_mul(b))),
                (Opcode::Add, DOUBLE) => return Some(Slot::double(x.as_double() + y.as_double())),
                (Opcode::Sub, DOUBLE) => return Some(Slot::double(x.as_double() - y.as_double())),
                (Opcode::Mul, DOUBLE) => return Some(Slot::double(x.as_double() * y.as_double())),
                (Opcode::Add | Opcode::Sub | Opcode::Mul | Opcode::Div | Opcode::Mod | Opcode::In, _) => return None,
                (_, BOOL | UINT) => a.partial_cmp(&b),
                (_, INT) => (a as i64).partial_cmp(&(b as i64)),
                (_, DOUBLE) => x.as_double().partial_cmp(&y.as_double()),
                _ => return None,
            };
            Some(Slot::bool(match op {
                Opcode::Eq => o == Some(Ordering::Equal),
                Opcode::Ne => o != Some(Ordering::Equal),
                Opcode::Lt => o.is_some_and(Ordering::is_lt),
                Opcode::Le => o.is_some_and(Ordering::is_le),
                Opcode::Gt => o.is_some_and(Ordering::is_gt),
                _ => o.is_some_and(Ordering::is_ge),
            }))
        }

        #[inline(never)]
        fn binary(&mut self, run: &Run, op: Opcode, x: Slot, y: Slot) -> Result<Slot, Stop> {
            use kind::*;
            Ok(match (op, x.tag(), y.tag()) {
                (Opcode::Eq | Opcode::Ne, STR, STR) => {
                    self.counters.read_bytes(x.a as u64 + y.a as u64)?;
                    let (mut bx, mut by) = ([0; 4], [0; 4]);
                    let eq = text(run, self.memory.bytes(), &x, &mut bx) == text(run, self.memory.bytes(), &y, &mut by);
                    Slot::bool(eq == (op == Opcode::Eq))
                }
                (Opcode::Eq, _, _) => self.eq(run, x, y)?,
                (Opcode::Ne, _, _) => Slot::bool(!self.eq(run, x, y)?.is(true)),
                (Opcode::Lt | Opcode::Le | Opcode::Gt | Opcode::Ge, _, _) => {
                    let o = match (x.tag(), y.tag()) {
                        (BOOL, BOOL) => Some(x.b.cmp(&y.b)),
                        (STR, STR) => {
                            self.counters.read_bytes(x.a as u64 + y.a as u64)?;
                            let (mut bx, mut by) = ([0; 4], [0; 4]);
                            Some(text(run, self.memory.bytes(), &x, &mut bx).cmp(text(run, self.memory.bytes(), &y, &mut by)))
                        }
                        _ => read::num_cmp(x, y),
                    };
                    Slot::bool(o.is_some_and(|o| match op {
                        Opcode::Lt => o.is_lt(),
                        Opcode::Le => o.is_le(),
                        Opcode::Gt => o.is_gt(),
                        _ => o.is_ge(),
                    }))
                }
                (Opcode::Add, STR, STR) => {
                    let len = x.a as u64 + y.a as u64;
                    self.counters.read_bytes(len)?;
                    self.counters.read_bytes(len)?;
                    self.counters.alloc(8 + len)?;
                    self.string(len as usize, |built, to| {
                        let (mut bx, mut by) = ([0; 4], [0; 4]);
                        let (l, r) = to.split_at_mut(x.a as usize);
                        l.copy_from_slice(text(run, built, &x, &mut bx));
                        r.copy_from_slice(text(run, built, &y, &mut by));
                    })?
                }
                (Opcode::Add, LIST_MEM | LIST_BUILT, LIST_MEM | LIST_BUILT) => {
                    if x.a == 0 {
                        return Ok(y);
                    }
                    if y.a == 0 {
                        return Ok(x);
                    }
                    let n = x.a as u64 + y.a as u64;
                    self.counters.steps(n)?;
                    self.counters.alloc(8 + 8 * n)?;
                    let l = self.block(LIST_BUILT, n as u32, n as u32, 1)?;
                    let mut at = l.b as usize + 1;
                    for list in [x, y] {
                        for i in 0..list.a {
                            let e = item(run, &mut self.counters, self.memory.cells(), list, i)?;
                            self.memory.set_slot(at, e);
                            at += 1;
                        }
                    }
                    l
                }
                (Opcode::In, _, LIST_MEM | LIST_BUILT) => {
                    for i in 0..y.a {
                        self.counters.steps(1)?;
                        let e = item(run, &mut self.counters, self.memory.cells(), y, i)?;
                        if self.eq(run, x, e)?.is(true) {
                            return Ok(Slot::bool(true));
                        }
                    }
                    Slot::bool(false)
                }
                (Opcode::In, _, MAP_MEM | MAP_BUILT) => {
                    if x.tag() == STR {
                        self.counters.read_bytes(x.a as u64)?;
                    }
                    Slot::bool(find(run, self.memory.cells(), y, x).is_some())
                }
                (_, INT, INT) => {
                    let (a, b) = (x.b as i64, y.b as i64);
                    let r = match op {
                        Opcode::Add => a.checked_add(b),
                        Opcode::Sub => a.checked_sub(b),
                        Opcode::Mul => a.checked_mul(b),
                        Opcode::Div if b == 0 => return Ok(Slot::error(Error::DivisionByZero)),
                        Opcode::Mod if b == 0 => return Ok(Slot::error(Error::ModulusByZero)),
                        Opcode::Div => a.checked_div(b),
                        _ => a.checked_rem(b),
                    };
                    r.map_or(Slot::error(Error::IntOverflow), Slot::int)
                }
                (_, UINT, UINT) => {
                    let (a, b) = (x.b, y.b);
                    let r = match op {
                        Opcode::Add => a.checked_add(b),
                        Opcode::Sub => a.checked_sub(b),
                        Opcode::Mul => a.checked_mul(b),
                        Opcode::Div if b == 0 => return Ok(Slot::error(Error::DivisionByZero)),
                        Opcode::Mod if b == 0 => return Ok(Slot::error(Error::ModulusByZero)),
                        Opcode::Div => Some(a / b),
                        _ => Some(a % b),
                    };
                    r.map_or(Slot::error(Error::UintOverflow), Slot::uint)
                }
                (_, DOUBLE, DOUBLE) => {
                    let (a, b) = (x.as_double(), y.as_double());
                    Slot::double(match op {
                        Opcode::Add => a + b,
                        Opcode::Sub => a - b,
                        Opcode::Mul => a * b,
                        _ => a / b,
                    })
                }
                (op, x, y) => unreachable!("{op} of values of kinds {x} and {y}"),
            })
        }

        pub(super) fn block(&mut self, kind: u8, used: u32, cap: u32, width: usize) -> Result<Slot, Stop> {
            let h = self.memory.block(1 + width * cap as usize)?;
            self.memory.set_slot(h, Slot { a: used, b: cap as u64, ..Slot::EMPTY });
            Ok(Slot { kind, a: used, b: h as u64, ..Slot::EMPTY })
        }

        pub(super) fn push(&mut self, l: Slot, e: &[Slot]) -> Result<Slot, Stop> {
            self.counters.alloc(8 * e.len() as u64)?;
            let width = e.len();
            let h = l.b as usize;
            let head = self.memory.slot(h);
            let (used, mut cap) = (head.a, head.b as u32);
            let end = h + 1 + width * cap as usize;
            if l.a == used && (used < cap || 16 * end == self.memory.top()) {
                if used == cap {
                    let grown = (2 * cap).max(4);
                    self.memory.block(width * (grown - cap) as usize)?;
                    cap = grown;
                }
                let at = h + 1 + width * used as usize;
                for (i, &s) in e.iter().enumerate() {
                    self.memory.set_slot(at + i, s);
                }
                self.memory.set_slot(h, Slot { a: used + 1, b: cap as u64, ..Slot::EMPTY });
                return Ok(Slot { a: l.a + 1, ..l });
            }
            let n = l.a as usize;
            let copy = self.block(l.kind, l.a + 1, (2 * (l.a + 1)).max(4), width)?;
            let at = copy.b as usize + 1;
            self.memory.cells_mut().copy_within(h + 1..h + 1 + width * n, at);
            for (i, &s) in e.iter().enumerate() {
                self.memory.set_slot(at + width * n + i, s);
            }
            Ok(copy)
        }

        #[inline(never)]
        fn seal(&mut self, run: &Run, m: Slot) -> Result<Slot, Stop> {
            let n = m.a as usize;
            self.counters.steps(n as u64)?;
            let at = m.b as usize + 1;
            let keys: u64 =
                (0..n).map(|i| self.memory.slot(at + 2 * i)).filter(|k| k.tag() == kind::STR).map(|k| k.a as u64).sum();
            self.counters.read_bytes(keys)?;
            self.sort_entries(run, at, n)?;
            let mut kept = 0;
            for i in 0..n {
                let k = self.memory.slot(at + 2 * i);
                if i + 1 < n && read::key_order(run, self.memory.bytes(), k, self.memory.slot(at + 2 * i + 2)).is_eq() {
                    continue;
                }
                if k.mark != REMOVE {
                    self.memory.cells_mut().copy_within(at + 2 * i..at + 2 * i + 2, at + 2 * kept);
                    kept += 1;
                }
            }
            let head = self.memory.slot(at - 1);
            self.memory.set_slot(at - 1, Slot { a: kept as u32, ..head });
            Ok(Slot { a: kept as u32, ..m })
        }
    }

    const REMOVE: u8 = 0x40;

    #[inline(always)]
    fn fits(code: u32, s: Slot) -> bool {
        use kind::*;
        match (code, s.tag()) {
            (0, _) | (_, ERROR) => true,
            (1, t) => t == BOOL,
            (2, t) => t == INT,
            (3, t) => t == UINT,
            (4, t) => t == DOUBLE,
            (5, t) => t == STR,
            (6, t) => matches!(t, LIST_MEM | LIST_BUILT),
            (7, t) => matches!(t, MAP_MEM | MAP_BUILT),
            _ => false,
        }
    }

    #[inline(always)]
    fn hinted(op: Opcode, hint: u32, s: Slot) {
        if !fits(hint & 15, s) {
            unhinted(op, hint & 15, s);
        }
    }

    #[cold]
    #[inline(never)]
    fn unhinted(op: Opcode, code: u32, s: Slot) -> ! {
        panic!("{op}'s operand {s:?} is not of its hinted kind {code}");
    }

    fn is_list(s: Slot) -> bool {
        matches!(s.tag(), kind::LIST_MEM | kind::LIST_BUILT)
    }
}

#[cfg(all(test, feature = "compile"))]
mod tests {
    use super::host::Refused;
    use super::ANY;
    use super::*;
    use crate::counting::ALLOCS;
    use crate::formats::program::Opcode;
    use crate::value::{Value, ValueRef};
    use crate::Budget;
    use crate::cel::lower::Builder;
    use crate::cel::scope::Fields;
    use crate::cel::infer::{Type, TypeId, Types};
    use crate::cel::Env;
    use crate::view::Arena;

    fn fitted<'w>(bound: &Bound, limits: Limits, work: &'w mut Arena) -> Machine<'w> {
        let mut m = Machine::new(work);
        m.ready(&Machine::plan(&bound.sizes, 1, [0; REGIONS], [0; REGIONS]), limits).unwrap();
        m
    }

    #[test]
    fn host_result_grows_once() {
        let mut env = Env::new(crate::formats::meta::PACKAGE);
        env.declare("f", &[], TypeId::STRING).unwrap();
        let p = env.compile_with("f()", &[]).unwrap();
        let text = "x".repeat(1 << 20);
        let limits = Limits { steps: u64::MAX, bytes: Limits::MAX_BYTES, output: 0, depth: 0 };
        let mut grew = 0;
        let mut work = Arena::new();
        let v = env.eval_with(&mut work, &p, &[], &[], limits, &mut |_, _, out| {
            let before = ALLOCS.with(|n| n.get());
            out.value(text.as_str());
            grew = ALLOCS.with(|n| n.get()) - before;
            Ok(())
        });
        assert!(matches!(v, Ok((ValueRef::String(s), _)) if s.as_str() == text));
        assert_eq!(grew, 1);
    }

    #[test]
    #[should_panic(expected = "not of its hinted kind 5")]
    fn wrong_hint_asserts() {
        let l = crate::schemas::leak_link(br#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#);
        let env = Env::new(l);
        let mut types = Types::default();
        let p = env.scope.check(&mut types, "1 + 1", &[], &mut Fields::default()).unwrap();
        let mut b = Builder::new(&env.scope, None);
        let f = b.lower(&types, &p, &[]).unwrap().0;
        b.funcs[f as usize].code[2] = Opcode::Add as u32 | 0x52 << 8;
        let (code, bound) = env.bind(b).unwrap();
        let run = Run { bundles: &env.bundles, program: crate::cel::program_of(&code), bound: &bound, mem: &[], args: &[], values: &[], bounds: &[] };
        let limits = Limits { steps: u64::MAX, bytes: 1 << 20, output: 0, depth: 0 };
        let _ = fitted(&bound, limits, &mut Arena::new()).run(&run, f, &mut NoCalls);
    }
    #[test]
    fn bytes_limit_ceiling() {
        assert_eq!(Limits::untrusted(1 << 10).bytes, (1 << 20) + (1 << 14));
        assert_eq!(Limits::untrusted(1 << 24).bytes, Limits::MAX_BYTES);
        assert_eq!(Limits::untrusted(u64::MAX), Limits { steps: u64::MAX, bytes: Limits::MAX_BYTES, output: 1 << 24, depth: 64 });
        let mut work = Arena::new();
        let mut m = Machine::new(&mut work);
        m.ready(&Machine::plan(&Sizes::default(), 0, [0; REGIONS], [0; REGIONS]), Limits { steps: 0, bytes: u64::MAX, output: 0, depth: 0 }).unwrap();
        assert_eq!(m.counters.limits.bytes, Limits::MAX_BYTES);
    }
    #[test]
    fn import_bounds_optionals() {
        let l = crate::schemas::leak_link(br#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#);
        let env = Env::new(l);
        let (code, bound) = env.bind(Builder::new(&env.scope, None)).unwrap();
        let run = Run { bundles: &env.bundles, program: crate::cel::program_of(&code), bound: &bound, mem: &[], args: &[], values: &[], bounds: &[] };
        let limits = Limits { steps: u64::MAX, bytes: Limits::MAX_BYTES, output: 0, depth: 0 };
        let mut work = Arena::new();
        let mut m = fitted(&bound, limits, &mut work);
        let mut v = Value::Int(1);
        for _ in 0..u16::MAX {
            v = Value::Optional(Some(Box::new(v)));
        }
        assert_eq!(m.import(&run, 0, &v, &[], ANY).unwrap().unwrap().somes, u16::MAX);
        let v = Value::Optional(Some(Box::new(v)));
        assert_eq!(m.import(&run, 0, &v, &[], ANY), Err(Stop::Limit(Limit::Cost)));
    }
    #[test]
    fn import_reserves_what_it_paid() {
        let l = crate::schemas::leak_link(br#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#);
        let env = Env::new(l);
        let (code, bound) = env.bind(Builder::new(&env.scope, None)).unwrap();
        let run = Run { bundles: &env.bundles, program: crate::cel::program_of(&code), bound: &bound, mem: &[], args: &[], values: &[], bounds: &[] };
        let limits = Limits { steps: u64::MAX, bytes: 1 << 10, output: 0, depth: 0 };
        let mut work = Arena::new();
        let mut m = fitted(&bound, limits, &mut work);
        let empty = m.memory.top();
        let v = Value::List(alloc::vec![Value::Int(1); 1 << 16]);
        assert_eq!(m.import(&run, 0, &v, &[], ANY).err(), Some(Stop::Limit(Limit::Memory)));
        assert_eq!(m.counters.bytes, 1 << 10);
        assert_eq!(m.memory.top(), empty);
    }

    fn nested(types: &mut Types, n: usize, mut v: Value<'static>, mut t: TypeId) -> (Value<'static>, TypeId) {
        for _ in 0..n {
            v = Value::List(alloc::vec![v]);
            t = types.add(Type::List(t)).unwrap();
        }
        (v, t)
    }

    #[test]
    fn import_depth() {
        let l = crate::schemas::leak_link(br#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#);
        let env = Env::new(l);
        let (code, bound) = env.bind(Builder::new(&env.scope, None)).unwrap();
        let run = Run { bundles: &env.bundles, program: crate::cel::program_of(&code), bound: &bound, mem: &[], args: &[], values: &[], bounds: &[] };
        let limits = Limits { steps: u64::MAX, bytes: 1 << 20, output: 0, depth: 0 };
        let mut v = Value::Bool(true);
        for d in (0..MAX_COMPARE_DEPTH as i64).rev() {
            v = match d % 2 {
                0 => Value::List(alloc::vec![Value::Int(d), v, Value::Int(d)]),
                _ => Value::Map(alloc::vec![(Value::Int(d), v), (Value::Int(d + 1), Value::Int(d))]),
            };
        }
        let mut work = Arena::new();
        let mut m = fitted(&bound, limits, &mut work);
        let s = m.import(&run, 0, &v, &[], ANY).unwrap().unwrap();
        assert_eq!(m.counters.steps, 1 + (3 + 4) * MAX_COMPARE_DEPTH as u64 / 2);
        drop(m);
        let mut at = view(run, &work, s);
        for d in 0..MAX_COMPARE_DEPTH as i64 {
            let int = |v: Option<ValueRef>| matches!(v, Some(ValueRef::Int(i)) if i == d);
            at = match at {
                ValueRef::List(l) => {
                    assert!(l.len() == 3 && int(l.get(0)) && int(l.get(2)), "depth {d}");
                    l.get(1).unwrap()
                }
                ValueRef::Map(m) => {
                    assert!(m.len() == 2 && int(m.entry(1).map(|e| e.1)), "depth {d}");
                    let (k, v) = m.entry(0).unwrap();
                    assert!(int(Some(k)), "depth {d}");
                    v
                }
                v => panic!("{v:?} at depth {d}"),
            };
        }
        assert!(matches!(at, ValueRef::Bool(true)));

        let v = Value::List(alloc::vec![v]);
        let mut work = Arena::new();
        let mut m = fitted(&bound, limits, &mut work);
        assert_eq!(m.import(&run, 0, &v, &[], ANY).unwrap(), Err(Refused::Depth));
    }

    #[cfg(feature = "std")]
    #[test]
    fn host_argument_walk_allocates_nothing() {
        let l = crate::schemas::leak_link(br#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#);
        let env = Env::new(l);
        let row = Value::List(alloc::vec![Value::Int(1); 256]);
        let wide = Value::List(alloc::vec![row; 256]);
        let mut types = Types::default();
        let rows = types.add(Type::List(TypeId::S64)).unwrap();
        let rows = types.add(Type::List(rows)).unwrap();
        let (v, _) = nested(&mut types, crate::cel::infer::MAX_TYPE_LEVELS as usize - 3, wide, rows);
        let b = Builder::new(&env.scope, None);
        let (code, bound) = env.bind(b).unwrap();
        let run = Run { bundles: &env.bundles, program: crate::cel::program_of(&code), bound: &bound, mem: &[], args: &[], values: &[], bounds: &[] };
        let limits = Limits { steps: u64::MAX, bytes: 1 << 24, output: 0, depth: 0 };
        let mut work = Arena::new();
        let mut m = fitted(&bound, limits, &mut work);
        let s = m.import(&run, 0, &v, &[], ANY).unwrap().unwrap();
        m.walk(&run, s).unwrap();
        let before = ALLOCS.with(|n| n.get());
        assert!(before > 0, "the import's allocations were counted");
        m.walk(&run, s).unwrap();
        assert_eq!(ALLOCS.with(|n| n.get()), before);
    }

    #[cfg(feature = "std")]
    #[test]
    fn warm_render_allocates_nothing() {
        use crate::common::sets::{self, main_with, package};
        use crate::link::Arg;
        let case = r#"{"$schema":"laze:schema","$package":"example:case","t":"s64"}"#;
        let l = package(case, r#""strs":{"$type":"list","of":"string"}"#, &[], &main_with(&[("s", "string"), ("xs", "strs")], "html.html"));
        let src = "{% define li(x: string) %}<li>{{ x }}</li>{% end %}\
            {% define main %}<ul>{% for x in xs %}{{ li(x) }}{% end %}</ul>{{ s }}{% end %}";
        let export = sets::instance(sets::set(l, &[("main.tmpl", src)]).unwrap(), &[]).export("page").unwrap();
        let items: Vec<String> = (0..100).map(|i| alloc::format!("\"<{i}>\"")).collect();
        let mut a = Arena::new();
        let off = crate::json::decode(l.get("strs").unwrap(), alloc::format!("[{}]", items.join(",")).as_bytes(), &mut a).unwrap();
        let mut work = Arena::new();
        let mut n = 0;
        let mut count = |b: &[u8]| -> Result<(), crate::link::Refused> {
            n += b.len();
            Ok(())
        };
        let mut reports = |_: crate::view::View<'_>| -> Result<(), crate::link::Refused> { Ok(()) };
        let value = Arg::Value(crate::view::View { mem: a.as_bytes(), off });
        let mut args = [Arg::Text("a & b"), value, Arg::Sink(&mut count), Arg::Values(&mut reports)];
        export.func("main").unwrap().render(&mut work, &mut args, Budget::Untrusted).unwrap();
        let before = ALLOCS.with(|n| n.get());
        export.func("main").unwrap().render(&mut work, &mut args, Budget::Untrusted).unwrap();
        assert_eq!(ALLOCS.with(|n| n.get()), before);
        assert!(n > 0);
    }

    #[cfg(feature = "std")]
    #[test]
    fn warm_calls_allocate_nothing() {
        use crate::common::given::Host;
        use crate::common::sets::{self, packages};
        use crate::link::{Arg, Implementation};
        let ui = r#"{"$schema":"laze:schema","$package":"example:ui","$use":{"html":"laze:html"},"strs":{"$type":"list","of":"string"},
            "ui":{"$type":"interface","row":{"$type":"func","params":{"x":"string","out":{"$type":"sink","of":"html.html"},"reports":{"$type":"sink","of":"html.report"}}}},
            "web":{"$type":"world","exports":["ui"]}}"#;
        let page = r#"{"$schema":"laze:schema","$package":"example:page","$use":{"u":"example:ui","html":"laze:html"},
            "t":{"$type":"interface","first":{"$type":"func","params":{"xs":"u.strs"},"result":"string"},
                "count":{"$type":"func","params":{"xs":"u.strs"},"result":"s64"},
                "echo":{"$type":"func","params":{"xs":"u.strs"},"result":"u.strs"}},
            "page":{"$type":"interface","main":{"$type":"func","params":{"xs":"u.strs","out":{"$type":"sink","of":"html.html"},"reports":{"$type":"sink","of":"html.report"}}}},
            "web":{"$type":"world","imports":["t","u.ui"],"exports":["page"]}}"#;
        let ls = packages(&[page, ui]);
        let (page, ui) = (ls[0], ls[1]);
        let strs = ui.get("strs").unwrap();
        let work = std::sync::Mutex::new(Arena::new());
        let host: &'static Host = Box::leak(Box::new(Host {
            interface: page.interface("t").unwrap(),
            answer: Box::new(move |name, args, call| {
                let xs = args[0].value(strs, &mut work.lock().unwrap())?;
                let list: crate::view::List<'_, crate::view::Str<'_>> = crate::view::Elem::of(xs);
                match name {
                    "first" => {
                        let r = call.out.alloc::<crate::view::Str>()?;
                        let s = call.out.alloc_str(list.get(0).as_str())?;
                        call.out.at(r).set(s);
                        Ok(0)
                    }
                    "count" => Ok(list.len() as u64),
                    _ => {
                        call.out.clear();
                        strs.copy(xs, call.out).unwrap();
                        Ok(0)
                    }
                }
            }),
        }));
        let row = sets::instance(sets::set(ui, &[("ui.tmpl", "{% define row %}<td>{{ x }}</td>{% end %}")]).unwrap(), &[]);
        let row: &'static dyn Implementation = Box::leak(Box::new(row.export("ui").unwrap()));
        let src = "{% define main %}{{ t.first(xs) }}{{ t.count(xs) }}{% for x in t.echo(xs) %}{{ u.ui.row(x) }}{% end %}{% end %}";
        let export = sets::instance(sets::set(page, &[("main.tmpl", src)]).unwrap(), &[host, row]).export("page").unwrap();
        let items: Vec<String> = (0..100).map(|i| alloc::format!("\"{i:03}\"")).collect();
        let mut a = Arena::new();
        let off = crate::json::decode(strs, alloc::format!("[{}]", items.join(",")).as_bytes(), &mut a).unwrap();
        let value = Arg::Value(crate::view::View { mem: a.as_bytes(), off });
        let out = crate::common::sets::render(&export, "main", &[crate::common::sets::copy(&value)], Budget::Untrusted).unwrap().0;
        assert!(out.starts_with("000100<td>000</td><td>001</td>"), "{out}");
        let mut work = Arena::new();
        let mut n = 0;
        let mut count = |b: &[u8]| -> Result<(), crate::link::Refused> {
            n += b.len();
            Ok(())
        };
        let mut reports = |_: crate::view::View<'_>| -> Result<(), crate::link::Refused> { Ok(()) };
        let mut args = [value, Arg::Sink(&mut count), Arg::Values(&mut reports)];
        export.func("main").unwrap().render(&mut work, &mut args, Budget::Untrusted).unwrap();
        let before = ALLOCS.with(|n| n.get());
        export.func("main").unwrap().render(&mut work, &mut args, Budget::Untrusted).unwrap();
        assert_eq!(ALLOCS.with(|n| n.get()), before);
        assert_eq!(n, 2 * out.len());
    }
}
