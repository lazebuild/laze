//! Checks a value against the rules of its type and of the types inside it (`spec/rules.md`
//! Checking, `spec/program.md` Checks).

use super::memory::{Cell, Record, CHECKS, REGIONS};
use super::bundles::Callee;
use super::{read, Bound, Bundles, Exit, Limit, LoadError, Machine, Plan, Run, Sizes, Start, Stop};
use crate::{Budget, Limits, Spent};
use crate::json::{itoa, key_text};
use crate::formats::meta::TypeCase;
use crate::formats::program::CheckRule;
use crate::link::Refused;
use crate::view::{self, Arena, KeyKind, KeyRef, View};
use crate::Type;
use alloc::{string::String, vec::Vec};
use core::fmt;

/// A rule that a value breaks, as [`Rules::check`] gives it to its sink.
///
/// It borrows the check in progress, so read the path before the sink returns. The rule and the
/// message live as long as the schemas.
#[derive(Clone, Copy)]
pub struct Violation<'a, 's> {
    /// Whether the rule failed to evaluate, instead of being false. [`Violation::message`] is still
    /// the message of the rule, where the specification has `eval_error` (`spec/rules.md`
    /// Checking).
    pub eval_error: bool,
    rule: CheckRule<'s>,
    rules: &'a Rules<'s>,
    frames: &'a [Cell],
    mem: &'a [u8],
}

impl<'s> Violation<'_, 's> {
    /// The id of the rule.
    pub fn rule(&self) -> &'s str {
        self.rule.id().as_str()
    }

    /// The message of the rule, or its id if it has none.
    pub fn message(&self) -> &'s str {
        self.rule.message().as_str()
    }

    /// The RFC 6901 pointer of the value in the JSON of the checked value, such as
    /// `/manager/tags/1` (`spec/rules.md` Paths). [`Violation::append_path`] writes it to a buffer
    /// that you reuse.
    pub fn path(&self) -> String {
        let mut out = String::new();
        self.append_path(&mut out);
        out
    }

    /// Appends [`Violation::path`] to `out`.
    pub fn append_path(&self, out: &mut String) {
        write_path(&self.rules.bundles, self.frames, self.mem, out).expect("a String takes any text");
    }
}

impl fmt::Display for Violation<'_, '_> {
    /// Writes `path: rule: message`, without `path: ` for the checked value itself, and with `
    /// (eval_error)` after a rule that failed to evaluate.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.path();
        if !path.is_empty() {
            write!(f, "{path}: ")?;
        }
        write!(f, "{}: {}", self.rule(), self.message())?;
        if self.eval_error {
            f.write_str(" (eval_error)")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Violation<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Violation")
            .field("path", &self.path())
            .field("rule", &self.rule())
            .field("message", &self.message())
            .field("eval_error", &self.eval_error)
            .finish()
    }
}

/// Why a check ended before running every rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckError {
    /// The bytes are not a valid value of the root type. No rule ran.
    Invalid(view::Error),
    /// The check went past a limit. The sink received the violations found before.
    Limit {
        /// The limit.
        limit: Limit,
        /// The RFC 6901 pointer of the value whose rule was running.
        path: String,
        /// What the check spent.
        spent: Spent,
    },
    /// The work arena has no room for the check. This says nothing about the value: check it again
    /// in an arena with a larger max.
    Arena,
    /// The sink refused a violation. The rules after it did not run.
    Refused,
}

impl CheckError {
    /// The name of the error in the specification: a validation code such as `out_of_bounds`,
    /// `cost_limit`, `memory_limit`, `too_large` for [`CheckError::Arena`], or `refused`.
    pub fn code(&self) -> &'static str {
        match self {
            CheckError::Invalid(e) => e.code.name(),
            CheckError::Limit { limit, .. } => limit.name(),
            CheckError::Arena => view::Code::TooLarge.name(),
            CheckError::Refused => "refused",
        }
    }
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CheckError::Invalid(e) => write!(f, "{e}"),
            CheckError::Limit { limit, path, .. } => write!(f, "{limit} at {path:?}"),
            CheckError::Arena => view::ValidateError::Arena.fmt(f),
            CheckError::Refused => f.write_str("a violation was refused"),
        }
    }
}

impl core::error::Error for CheckError {}

/// The kinds of step from one frame to the next, in bits 29 to 31 of [`Frame::step`]. Bits 0 to 28
/// hold the index of the field, tuple item, case or element.
pub(crate) const SAME: u32 = 0;
pub(crate) const FIELD: u32 = 1 << 29;
pub(crate) const INDEX: u32 = 2 << 29;
pub(crate) const CASE: u32 = 3 << 29;
pub(crate) const KEY: u32 = 4 << 29;
/// The step to a rule, whose frame has no value of its own.
pub(crate) const RULE: u32 = 5 << 29;
const KIND: u32 = 7 << 29;

/// A frame of a check (`spec/program.md` Checks): where its caller continues, its program, and its
/// value with the step to it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub(crate) func: u32,
    pub(crate) pc: u32,
    pub(crate) base: u32,
    pub(crate) sp: u32,
    /// The schema whose program runs in the frame.
    pub(crate) k: u32,
    /// The data node and offset of the value. The payload of an option or the target of a box
    /// replaces them.
    pub(crate) node: u32,
    pub(crate) off: u32,
    pub(crate) step: u32,
    /// The offset that the frame started with, where a step by key reads the key.
    pub(crate) at: u32,
    /// The next element or entry that `each` checks, or the rule in the frame of a rule.
    pub(crate) next: u32,
    /// Whether local 0 already holds the value.
    pub(crate) read: bool,
}

impl Frame {
    /// Goes on to the next element or entry of the list or map in the frame, whose elements take
    /// `size` bytes. Returns its offset, and the step to it that the word `w` of `each` names.
    #[inline]
    pub(crate) fn next_element(&mut self, run: &Run, w: u32, size: u32) -> Option<(u32, u32)> {
        let (ptr, n) = read::span(run.bundles.node(self.node), run.mem, self.off);
        let i = self.next;
        if i == n {
            return None;
        }
        self.next += 1;
        Some((ptr + i * size, [INDEX | i, KEY, SAME][w as usize]))
    }
}

impl Record for Frame {
    const CELLS: usize = 3;

    #[inline]
    fn load(c: &[Cell]) -> Frame {
        let w = |i: usize| u32::from_le_bytes(c[i / 4][4 * (i % 4)..][..4].try_into().unwrap());
        Frame { func: w(0), pc: w(1), base: w(2), sp: w(3), k: w(4), node: w(5), off: w(6), step: w(7), at: w(8), next: w(9), read: w(10) != 0 }
    }

    #[inline]
    fn store(self, c: &mut [Cell]) {
        let words = [self.func, self.pc, self.base, self.sp, self.k, self.node, self.off, self.step, self.at, self.next, self.read as u32];
        for (i, v) in words.into_iter().enumerate() {
            c[i / 4][4 * (i % 4)..][..4].copy_from_slice(&v.to_le_bytes());
        }
    }
}

/// The most frames of a check: two for each level of a value, since a map's entry has a frame but
/// is not a level, one for the root and one for a rule.
const MAX_FRAMES: usize = 2 * view::MAX_DEPTH as usize + 2;

fn frames(cells: &[Cell]) -> impl Iterator<Item = Frame> + '_ {
    cells.as_chunks::<{ Frame::CELLS }>().0.iter().map(|c| Frame::load(c))
}

fn escape(out: &mut impl fmt::Write, name: &str) -> fmt::Result {
    for c in name.chars() {
        match c {
            '~' => out.write_str("~0")?,
            '/' => out.write_str("~1")?,
            c => out.write_char(c)?,
        }
    }
    Ok(())
}

fn write_path(b: &Bundles<'_>, cells: &[Cell], mem: &[u8], out: &mut impl fmt::Write) -> fmt::Result {
    let mut above = None;
    for f in frames(cells) {
        if let Some(token) = token(b, above, f, mem, &mut [0; 21]) {
            out.write_char('/')?;
            escape(out, core::str::from_utf8(token).expect("a name, or a key that validated"))?;
        }
        above = Some(f);
    }
    Ok(())
}

/// The bytes of the path of the innermost frame before escaping. A violation costs a step for each
/// (`spec/rules.md` Cost).
pub(crate) fn path_bytes(b: &Bundles<'_>, cells: &[Cell], mem: &[u8]) -> u64 {
    let (mut above, mut n) = (None, 0);
    for f in frames(cells) {
        n += token(b, above, f, mem, &mut [0; 21]).map_or(0, |t| 1 + t.len() as u64);
        above = Some(f);
    }
    n
}

fn token<'x>(b: &Bundles<'x>, above: Option<Frame>, f: Frame, mem: &'x [u8], buf: &'x mut [u8; 21]) -> Option<&'x [u8]> {
    let j = f.step & !KIND;
    let of = || b.schemas.type_of(above.expect("a step below the root").node);
    match f.step & KIND {
        _ if above.is_some_and(|a| a.step & KIND == KEY) => None,
        FIELD => Some(field_json(of(), j)).filter(|&name| name != crate::expr::JSON_REST.as_bytes()),
        INDEX => Some(itoa(buf, false, j as u64)),
        CASE => Some(case_json(of(), j)),
        KEY => Some(key_text(key(b, b.elem(above.expect("a key below its map").node), mem, f.at), buf)),
        _ => None,
    }
}

fn key<'x>(b: &Bundles<'_>, e: u32, mem: &'x [u8], off: u32) -> KeyRef<'x> {
    let unbox = |mut t: u32, mut off: u32| {
        t = b.deref(t);
        while b.node(t).kind() == crate::formats::layout::NodeKind::Box {
            (t, off) = (b.elem(t), view::View { mem, off }.u32(0));
        }
        (t, off)
    };
    let (r, off) = unbox(e, off);
    let (k, o) = b.field(r, 0);
    let (k, off) = unbox(k, off + o);
    KeyKind::of(b.node(k).kind()).read(mem, &mem[off as usize..])
}

fn field_json<'s>(s: Type<'s>, i: u32) -> &'s [u8] {
    let Some(TypeCase::Record(r)) = s.expr().map(|x| x.case()) else { panic!("a record without its expression") };
    let f = r.fields().get(i);
    f.type_().json_name().unwrap_or(f.name()).bytes()
}

fn case_json<'s>(s: Type<'s>, i: u32) -> &'s [u8] {
    match s.expr().map(|x| x.case()) {
        Some(TypeCase::Variant(v)) => {
            let c = v.cases().get(i);
            c.type_().get().and_then(|t| t.json_name()).unwrap_or(c.name()).bytes()
        }
        _ => [&b"ok"[..], b"error"][i as usize],
    }
}

/// The rules of a type and of the types inside it, ready to run. Threads can share it.
pub struct Rules<'s> {
    bundles: Bundles<'s>,
    bound: Vec<Bound>,
    ty: Type<'s>,
    root: Option<Callee>,
    plan: Plan,
}

impl<'s> Rules<'s> {
    /// Loads the rules of `ty` from its schema and all that the schema imports. Fails if the
    /// program of one of them has another version, such as in a file that an older `laze gen`
    /// wrote.
    pub fn new(ty: Type<'s>) -> Result<Rules<'s>, LoadError> {
        let bundles = Bundles::load(&[ty.package()])?;
        let bound: Vec<Bound> =
            (0..bundles.schemas.list().len() as u32).map(|k| Bound::new(&bundles, bundles.schemas.linked(k).program, Some(k), Vec::new())).collect();
        let mut sizes = Sizes::default();
        for b in &bound {
            let s = &b.sizes;
            sizes = Sizes { stack: sizes.stack.max(s.stack), locals: sizes.locals.max(s.locals), regex: sizes.regex.max(s.regex) };
        }
        let chain = core::iter::successors(Some(bundles.schemas.id(ty)), |&g| bundles.base_of(g));
        let root = chain.into_iter().find_map(|g| {
            let func = bundles.check(g)?;
            let node = bundles.deref(g);
            Some(Callee { k: bundles.schemas.owner(g), func, node, size: bundles.node(node).size() })
        });
        let mut need = [0; REGIONS];
        need[CHECKS] = 16 * Frame::CELLS * MAX_FRAMES;
        let plan = Machine::plan(&sizes, 0, need, [0; REGIONS]);
        Ok(Rules { bundles, bound, ty, root, plan })
    }

    /// Validates the value at `v`, then runs its rules within `limits`. Gives each violation to
    /// `violations` in order (`spec/rules.md` Checking), and returns what the check spent.
    ///
    /// `work` provides the memory of the check, and its values stay as they were. Keep one work
    /// arena for each thread. Once it has grown to the size that a value needs, a check of such a
    /// value allocates nothing unless it goes past a limit.
    ///
    /// ```
    /// # use laze::Budget;
    /// # use laze::values::{CheckError, Rules};
    /// # use laze::view::{Arena, View};
    /// fn report(rules: &Rules<'_>, work: &mut Arena, v: View<'_>) -> Result<Vec<String>, CheckError> {
    ///     let mut found = Vec::new();
    ///     rules.check(work, v, &mut |v| {
    ///         found.push(format!("{}: {}", v.path(), v.message()));
    ///         Ok(())
    ///     }, Budget::Untrusted)?;
    ///     Ok(found)
    /// }
    /// ```
    pub fn check(
        &self,
        work: &mut Arena,
        v: View<'_>,
        violations: &mut dyn FnMut(Violation<'_, 's>) -> Result<(), Refused>,
        limits: Budget,
    ) -> Result<Spent, CheckError> {
        let n = match self.ty.validate(work, v) {
            Ok(n) => n,
            Err(view::ValidateError::Invalid(e)) => return Err(CheckError::Invalid(e)),
            Err(view::ValidateError::Arena) => return Err(CheckError::Arena),
        };
        self.violations(work, v, n, violations, limits)
    }

    /// Runs the rules as [`Rules::check`] does, for a value that has already validated with size
    /// `n`. It never fails with [`CheckError::Invalid`].
    pub fn violations(
        &self,
        work: &mut Arena,
        v: View<'_>,
        n: u64,
        violations: &mut dyn FnMut(Violation<'_, 's>) -> Result<(), Refused>,
        limits: Budget,
    ) -> Result<Spent, CheckError> {
        let View { mem, off } = v;
        let limits = match limits {
            Budget::Untrusted => Limits::untrusted(n),
            Budget::Fixed(l) => l,
        };
        let mut m = Machine::new(work);
        m.ready(&self.plan, limits).map_err(|_| CheckError::Arena)?;
        let Some(root) = self.root else { return Ok(m.spent()) };
        match self.run(&mut m, root, mem, off, violations) {
            Ok(()) => Ok(m.spent()),
            Err(Stop::Limit(limit)) => {
                let mut path = String::new();
                write_path(&self.bundles, m.memory.record_cells(CHECKS), mem, &mut path).expect("a String takes any text");
                Err(CheckError::Limit { limit, path, spent: m.spent() })
            }
            Err(Stop::Arena) => Err(CheckError::Arena),
            Err(Stop::Refused) => Err(CheckError::Refused),
            Err(_) => unreachable!("a check calls no host and renders nothing"),
        }
    }

    fn run(
        &self,
        m: &mut Machine<'_>,
        root: Callee,
        mem: &[u8],
        off: u32,
        f: &mut dyn FnMut(Violation<'_, 's>) -> Result<(), Refused>,
    ) -> Result<(), Stop> {
        let k = root.k as usize;
        let program = self.bundles.schemas.linked(k as u32).program;
        let run = Run { bundles: &self.bundles, program, bound: &self.bound[k], mem, args: &[], values: &[], bounds: &self.bound };
        let frame = Frame { func: 0, pc: 0, base: 0, sp: 0, k: root.k, node: root.node, off, step: SAME, at: off, next: 0, read: false };
        m.memory.push_reserved(CHECKS, frame);
        let mut start = Start::Func(root.func, 0);
        loop {
            match m.exec(&run, start, None)? {
                Exit::Done(_) => return Ok(()),
                Exit::Violation { rule, error } => {
                    let frames = m.memory.record_cells(CHECKS);
                    let k = Frame::load(frames.rchunks(Frame::CELLS).next().expect("a frame")).k;
                    let rule = self.bundles.schemas.linked(k).program.rules().get(rule);
                    f(Violation { eval_error: error, rule, rules: self, frames, mem }).map_err(|Refused| Stop::Refused)?;
                    start = Start::Continue;
                }
                Exit::Host => unreachable!("a check calls no host"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(doc: &str, name: &str, json: &str) -> (Rules<'static>, Arena, u32) {
        let l = crate::schemas::leak_link(doc.as_bytes());
        let t = l.get(name).unwrap();
        let mut a = Arena::new();
        let off = crate::json::decode(t, json.as_bytes(), &mut a).unwrap();
        (Rules::new(t).unwrap(), a, off)
    }

    fn check(r: &Rules<'_>, work: &mut Arena, mem: &[u8], off: u32, max: usize) -> (Vec<String>, Result<Spent, CheckError>) {
        let mut vs = Vec::new();
        let res = r.check(work, View { mem, off }, &mut |v| {
            vs.push(v.to_string());
            if vs.len() == max { Err(Refused) } else { Ok(()) }
        }, Budget::Untrusted);
        (vs, res)
    }

    #[test]
    fn reuse_after_refusal() {
        let (r, a, off) = compile(
            r#"{"$schema":"laze:schema","$package":"example:case","user":{"$type":"record",
            "name":{"$type":"string","$rules":[{"id":"name.min_len","expression":"size(this) >= 1"}]},
            "password":"string","confirmPassword":"string",
            "$rules":[{"id":"password.confirmation","expression":"this.password == this.confirmPassword"}]}}"#,
            "user",
            r#"{"name":"","password":"x","confirmPassword":""}"#,
        );
        let full = check(&r, &mut Arena::new(), a.as_bytes(), off, usize::MAX);
        assert_eq!(full.0, ["password.confirmation: password.confirmation", "/name: name.min_len: name.min_len"]);
        let mut work = Arena::new();
        let (vs, first) = check(&r, &mut work, a.as_bytes(), off, 1);
        assert_eq!(vs, ["password.confirmation: password.confirmation"]);
        assert_eq!(first, Err(CheckError::Refused));
        assert_eq!(check(&r, &mut work, a.as_bytes(), off, usize::MAX), full);
    }

    #[test]
    fn long_paths_spend_the_budget() {
        let key = "/".repeat(1 << 16);
        let json = format!(r#"{{"{key}":[{}0]}}"#, "0,".repeat(4095));
        let (r, a, off) = compile(
            r#"{"$schema":"laze:schema","$package":"example:case","m":{"$type":"map","key":"string",
            "value":{"$type":"list","of":{"$type":"u8","$rules":[{"id":"r","expression":"this > 0u"}]}}}}"#,
            "m",
            &json,
        );
        let (vs, res) = check(&r, &mut Arena::new(), a.as_bytes(), off, usize::MAX);
        let Err(CheckError::Limit { limit: Limit::Cost, path, spent }) = res else { panic!("{res:?}") };
        assert_eq!(path.len(), 2 * key.len() + "//".len() + vs.len().to_string().len());
        assert!(vs.len() > 80 && vs.len() as u64 * (key.len() as u64 / 8) < spent.steps, "{} violations", vs.len());
    }

    #[test]
    fn matches_pays_its_work() {
        let (r, a, off) = compile(
            r#"{"$schema":"laze:schema","$package":"example:case","s":{"$type":"string",
            "$rules":[{"id":"r","expression":"this.matches('[a-z]{1,1000}@')"}]}}"#,
            "s",
            &format!(r#""{}""#, "a".repeat(100_000)),
        );
        let (vs, res) = check(&r, &mut Arena::new(), a.as_bytes(), off, usize::MAX);
        let Err(CheckError::Limit { limit: Limit::Cost, spent, .. }) = res else { panic!("{res:?}") };
        assert!(vs.is_empty());
        assert!(spent.steps < 1 << 23, "{spent:?}");
    }

    #[test]
    fn small_value_in_large_arena() {
        let l = crate::schemas::leak_link(
            br#"{"$schema":"laze:schema","$package":"example:case","user":{"$type":"record","name":"string"}}"#);
        let t = l.get("user").unwrap();
        let mut a = Arena::new();
        a.alloc_raw(1 << 20, 8).unwrap();
        let off = crate::json::decode(t, br#"{"name":"ada"}"#, &mut a).unwrap();
        let r = Rules::new(t).unwrap();
        check(&r, &mut Arena::with_max(1 << 13), a.as_bytes(), off, usize::MAX).1.unwrap();
    }
}
