//! The input of a decode, from memory or from a [`Source`].

use super::{Code, Error, NONE};
use crate::link::Source;
use crate::view::{Arena, Lease};

/// The size at which the window of a decode from a source starts. It grows only to hold what the
/// decoder reads again.
pub(crate) const WINDOW: usize = 1 << 14;

/// The input of a decode. A position is a byte offset in the whole input.
pub(crate) trait Input {
    /// What has been read, from `at` on.
    fn from(&self, at: u32) -> &[u8];
    /// Whether all of the input has been read, or reading failed.
    fn ended(&self) -> bool;
    /// Reads more of the input, and keeps what it has from `keep` on. Returns false once the input
    /// has ended.
    fn fill(&mut self, keep: u32) -> bool;
    /// Why reading failed. It takes the place of any other error of the decode.
    fn failed(&self) -> Option<Error>;
}

/// Input in memory.
pub(crate) struct Whole<'t>(pub(crate) &'t [u8]);

impl Input for Whole<'_> {
    #[inline(always)]
    fn from(&self, at: u32) -> &[u8] {
        &self.0[at as usize..]
    }

    #[inline(always)]
    fn ended(&self) -> bool {
        true
    }

    #[inline(always)]
    fn fill(&mut self, _: u32) -> bool {
        false
    }

    #[inline(always)]
    fn failed(&self) -> Option<Error> {
        None
    }
}

/// Input from a source. The window holds the input from `base` to `base + len`, at the start of the
/// free space of the work arena.
pub(crate) struct Streamed<'d> {
    source: &'d mut dyn Source,
    work: Lease<'d>,
    base: u32,
    len: u32,
    /// Added to a position, wrapping, this is an index in the buffer of the work arena.
    shift: usize,
    /// The index in the buffer of the work arena where the window ends.
    stop: usize,
    end: bool,
    fail: Option<Error>,
}

impl<'d> Streamed<'d> {
    pub(crate) fn new(source: &'d mut dyn Source, work: &'d mut Arena) -> Streamed<'d> {
        let mut work = work.lease();
        work.grow(WINDOW);
        let lo = work.lo;
        Streamed { source, work, base: 0, len: 0, shift: lo, stop: lo, end: false, fail: None }
    }

    #[cold]
    fn fail(&mut self, e: Error) -> bool {
        (self.fail, self.end) = (Some(e), true);
        false
    }
}

impl Input for Streamed<'_> {
    #[inline(always)]
    fn from(&self, at: u32) -> &[u8] {
        &self.work.buf[(at as usize).wrapping_add(self.shift)..self.stop]
    }

    #[inline(always)]
    fn ended(&self) -> bool {
        self.end
    }

    /// Moves what the window keeps to its start only when the window is full, and doubles the
    /// window when that fills more than half of it. So each byte moves a bounded number of times,
    /// even if each read is short.
    fn fill(&mut self, keep: u32) -> bool {
        if self.end {
            return false;
        }
        let (lo, cap) = (self.work.lo, self.work.hi - self.work.lo);
        if self.len as usize == cap {
            let drop = keep - self.base;
            self.work.buf.copy_within(lo + drop as usize..lo + self.len as usize, lo);
            (self.base, self.len) = (keep, self.len - drop);
            (self.shift, self.stop) = (lo.wrapping_sub(keep as usize), lo + self.len as usize);
            if self.len as usize > cap / 2 {
                self.work.grow(cap + 1);
            }
        }
        let at = self.base + self.len;
        let room = (u32::MAX - at) as usize;
        let buf = &mut self.work.buf[lo + self.len as usize..self.work.hi];
        let n = buf.len().min(room);
        if n == 0 {
            return self.fail(Error::new(Code::TooLarge, at));
        }
        match self.source.read(&mut buf[..n]) {
            Ok(0) => {
                self.end = true;
                false
            }
            Ok(k) => {
                assert!(k <= n, "a source reads at most what fits");
                self.len += k as u32;
                self.stop = lo + self.len as usize;
                true
            }
            Err(_) => self.fail(Error::new(Code::Refused, at)),
        }
    }

    #[inline(always)]
    fn failed(&self) -> Option<Error> {
        self.fail
    }
}

/// The input of a decode, and the position in it.
pub(crate) struct Reader<I> {
    pub input: I,
    pub pos: u32,
    /// The start of the object or map of a tagged variant, which the decoder reads again once it
    /// finds the tag, or `NONE`.
    pub look: u32,
    /// The start of a key that the window must keep, or `NONE`.
    key: u32,
}

/// A key or a name that was read. Its bytes are in the input, or at the end of the arena's values if
/// they are not in one piece there.
#[derive(Clone, Copy)]
pub(crate) struct Text {
    joined: bool,
    start: u32,
    len: u32,
}

impl Text {
    /// The last `len` bytes of the arena's values, from `start` on.
    pub fn joined(start: u32, len: u32) -> Text {
        Text { joined: true, start, len }
    }
}

impl<I: Input> Reader<I> {
    pub fn new(mut input: I) -> Reader<I> {
        input.fill(0);
        Reader { input, pos: 0, look: NONE, key: NONE }
    }

    #[inline(always)]
    pub fn from(&self, at: u32) -> &[u8] {
        self.input.from(at)
    }

    /// Reads more of the input, and keeps it from the least of `from`, `look` and `key` on. Returns
    /// false at the end of the input, or if reading failed.
    #[inline(always)]
    pub fn fill(&mut self, from: u32) -> bool {
        self.input.fill(from.min(self.look).min(self.key))
    }

    /// A text in the input. The window keeps its bytes until [`Reader::keep`] or [`Reader::drop`].
    #[inline(always)]
    pub fn text(&mut self, start: u32, len: u32) -> Text {
        self.key = start;
        Text { joined: false, start, len }
    }

    #[inline(always)]
    pub fn bytes<'a>(&'a self, arena: &'a Arena, t: Text) -> &'a [u8] {
        let from = if t.joined { &arena.as_bytes()[t.start as usize..] } else { self.from(t.start) };
        &from[..t.len as usize]
    }

    /// Ends the use of a text.
    #[inline(always)]
    pub fn drop(&mut self, arena: &mut Arena, t: Text) {
        self.key = NONE;
        if t.joined {
            arena.truncate(t.start);
        }
    }

    /// Ends the use of a text, and returns the string of it that the arena keeps.
    pub fn keep(&mut self, arena: &mut Arena, t: Text, at: u32) -> Result<u64, Error> {
        self.key = NONE;
        let start = match t.joined || t.len == 0 {
            true => t.start,
            false => arena.push_raw(&self.input.from(t.start)[..t.len as usize], 1).map_err(|_| Error::new(Code::TooLarge, at))?,
        };
        Ok(region(start, t.len))
    }
}

/// The pointer and the length of `len` bytes at `start` of an arena. The pointer to none is 1.
#[inline(always)]
pub(crate) fn region(start: u32, len: u32) -> u64 {
    (if len == 0 { 1 } else { start }) as u64 | (len as u64) << 32
}

/// Gives pieces of the sizes in turn, and refuses the read after the last of them.
#[cfg(all(test, feature = "compile"))]
pub(crate) struct Pieces<'a, S> {
    pub data: &'a [u8],
    pub sizes: S,
}

#[cfg(all(test, feature = "compile"))]
impl<S: Iterator<Item = usize>> Source for Pieces<'_, S> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, crate::link::Refused> {
        let n = self.sizes.next().ok_or(crate::link::Refused)?.min(buf.len());
        self.data.read(&mut buf[..n])
    }
}
