//! Reads heads, strings and what is read past.

use crate::codec::input::{Input, Reader};
use crate::codec::{is_utf8, Code, Error, NONE};
use crate::view::{MAX_BYTES, MAX_DEPTH};

pub(super) const UINT: u8 = 0;
pub(super) const NINT: u8 = 1;
pub(super) const BYTES: u8 = 2;
pub(super) const TEXT: u8 = 3;
pub(super) const ARRAY: u8 = 4;
pub(super) const MAP: u8 = 5;
const TAG: u8 = 6;

pub(super) const FALSE: u8 = 0xf4;
pub(super) const TRUE: u8 = 0xf5;
pub(super) const NULL: u8 = 0xf6;
pub(super) const UNDEFINED: u8 = 0xf7;
pub(super) const F16: u8 = 0xf9;
pub(super) const F32: u8 = 0xfa;
pub(super) const F64: u8 = 0xfb;
const BREAK: u8 = 0xff;

/// The head of an item: its first byte, and the number that it gives.
#[derive(Clone, Copy)]
pub(super) struct Head {
    pub b: u8,
    pub n: u64,
}

impl Head {
    #[inline(always)]
    pub fn major(self) -> u8 {
        self.b >> 5
    }

    #[inline(always)]
    pub fn is_null(self) -> bool {
        matches!(self.b, NULL | UNDEFINED)
    }

    #[inline(always)]
    pub fn indefinite(self) -> bool {
        self.b & 31 == 31
    }

    /// The items or members of an array or map, or `NONE` if its length is indefinite. No input holds
    /// more than 2^32 - 2 of them.
    #[inline(always)]
    pub fn left(self) -> u32 {
        if self.indefinite() { NONE } else { self.n.min(NONE as u64 - 1) as u32 }
    }
}

/// The head at the start of `w`, and its length. None if it is malformed or cut short.
#[inline(always)]
pub(super) fn head_of(w: &[u8]) -> Option<(Head, u32)> {
    let b = *w.first()?;
    let low = b & 31;
    if low < 24 {
        return Some((Head { b, n: low as u64 }, 1));
    }
    if low > 27 {
        return (low == 31 && matches!(b >> 5, BYTES..=MAP)).then_some((Head { b, n: 0 }, 1));
    }
    let size = 1 << (low - 24);
    let n = match w.first_chunk::<9>() {
        Some([_, n @ ..]) => u64::from_be_bytes(*n) >> (64 - 8 * size),
        None => w.get(1..1 + size)?.iter().fold(0, |n, &b| n << 8 | b as u64),
    };
    let simple = b == 0xf8 && n < 32;
    (!simple).then_some((Head { b, n }, 1 + size as u32))
}

/// The length `n` of the string at `at`. Fails if it is more than a string may have.
#[inline(always)]
pub(super) fn length(n: u64, at: u32) -> Result<u32, Error> {
    if n > MAX_BYTES { Err(Error::new(Code::TooLarge, at)) } else { Ok(n as u32) }
}

/// Whether `a` starts with the first `n` bytes of `b`.
#[inline(always)]
fn same_first(a: &[u8], b: &[u8], n: usize) -> bool {
    match (a.first_chunk(), b.first_chunk()) {
        (Some(a), Some(b)) if matches!(n, 1..=16) => (u128::from_le_bytes(*a) ^ u128::from_le_bytes(*b)) << (128 - 8 * n) == 0,
        _ => a.starts_with(&b[..n]),
    }
}

impl<I: Input> Reader<I> {
    /// Reads the head at the position.
    #[cfg_attr(not(target_family = "wasm"), inline(always))]
    pub(super) fn head(&mut self) -> Result<Head, Error> {
        match head_of(self.from(self.pos)) {
            Some((h, len)) => {
                self.pos += len;
                Ok(h)
            }
            None => self.cut_head(),
        }
    }

    /// Reads the head at the position, which the window may have cut.
    #[cold]
    fn cut_head(&mut self) -> Result<Head, Error> {
        while self.from(self.pos).len() < 9 && self.fill(self.pos) {
            if let Some((h, len)) = head_of(self.from(self.pos)) {
                self.pos += len;
                return Ok(h);
            }
        }
        Err(Error::new(Code::Syntax, self.pos))
    }

    /// Reads past the first `n` bytes of `name` if the item at the position is the text string of them.
    /// Returns false for a name that takes a longer head or that the window cuts, though it may match.
    #[inline(always)]
    pub(super) fn take_name(&mut self, name: &[u8], n: u32) -> bool {
        let w = self.from(self.pos);
        let is = n < 24 && w.first() == Some(&(TEXT << 5 | n as u8)) && same_first(&w[1..], name, n as usize);
        if is {
            self.pos += 1 + n;
        }
        is
    }

    /// Whether an array or map has another item or member. Takes it from the `left` that it has, or
    /// reads the break of one of indefinite length.
    #[inline(always)]
    pub(super) fn more(&mut self, left: &mut u32) -> Result<bool, Error> {
        match *left {
            NONE => self.more_to_break(),
            0 => Ok(false),
            _ => {
                *left -= 1;
                Ok(true)
            }
        }
    }

    fn more_to_break(&mut self) -> Result<bool, Error> {
        if self.from(self.pos).is_empty() && !self.fill(self.pos) {
            return Err(Error::new(Code::Syntax, self.pos));
        }
        let ends = self.from(self.pos)[0] == BREAK;
        self.pos += ends as u32;
        Ok(!ends)
    }

    /// Calls `run` with the length of each run of bytes of the string `h`, whose head is at `at`. The
    /// runs are its chunks, or all of it. `run` moves the position past them.
    #[cfg_attr(not(target_family = "wasm"), inline(always))]
    pub(super) fn runs(&mut self, h: Head, at: u32, mut run: impl FnMut(&mut Self, u32) -> Result<(), Error>) -> Result<(), Error> {
        if !h.indefinite() {
            return run(self, length(h.n, at)?);
        }
        let of_string = |e| Error { offset: at, ..e };
        let mut size = 0u64;
        while self.more_to_break().map_err(of_string)? {
            let c = self.head().map_err(of_string)?;
            if c.major() != h.major() || c.indefinite() {
                return Err(Error::new(Code::Syntax, at));
            }
            size = size.saturating_add(c.n);
            length(size, at)?;
            run(self, c.n as u32)?;
        }
        Ok(())
    }

    /// Reads until the window holds the `n` bytes at the position, of the string at `at`. Returns them,
    /// which are UTF-8 if the string is `text`.
    #[cfg_attr(not(target_family = "wasm"), inline(always))]
    pub(super) fn run(&mut self, n: u32, text: bool, at: u32) -> Result<&[u8], Error> {
        while self.from(self.pos).len() < n as usize {
            if !self.fill(self.pos) {
                return Err(Error::new(Code::Syntax, at));
            }
        }
        let w = self.from(self.pos);
        if text && !is_utf8(w, n as usize) { Err(Error::new(Code::BadUtf8, at)) } else { Ok(&w[..n as usize]) }
    }
}

/// An array or map that is read past. A map of `n` members has `2 * n` items.
#[derive(Clone, Copy, Default)]
pub(super) struct Open {
    pub map: bool,
    /// Where the key of the member starts whose value is due, or `NONE` if the key is not a text, an
    /// integer or a bool.
    pub key: u32,
    /// The items read.
    pub count: u32,
    /// The items to read, or `u64::MAX` if the length is indefinite.
    left: u64,
}

impl Open {
    /// Whether the key of the next item was read.
    pub fn at_value(&self) -> bool {
        self.map && self.count % 2 == 1
    }
}

/// The arrays and maps that are open while items are read past.
pub(super) struct Past {
    pub open: [Open; MAX_DEPTH as usize],
    pub depth: usize,
    /// The number of levels that the first item is in.
    level: u32,
    /// Whether the next item has a tag.
    tagged: bool,
}

impl Past {
    pub fn new() -> Past {
        Past { open: [Open::default(); MAX_DEPTH as usize], depth: 0, level: 0, tagged: false }
    }

    /// Reads past the item at the position, which is in `level` levels.
    pub fn skip<I: Input>(&mut self, src: &mut Reader<I>, level: u32) -> Result<(), Error> {
        self.level = level;
        loop {
            self.step(src, true)?;
            if self.depth == 0 && !self.tagged {
                return Ok(());
            }
        }
    }

    /// Reads past the string, the scalar, the tag, the break or the head of an array or map at the
    /// position. Text must be UTF-8 if `utf8`.
    pub fn step<I: Input>(&mut self, src: &mut Reader<I>, utf8: bool) -> Result<(), Error> {
        let mut top = self.depth.checked_sub(1).map(|i| &mut self.open[i]);
        if let Some(o) = &top
            && o.left == u64::MAX
            && !self.tagged
            && !o.at_value()
            && !src.more_to_break()?
        {
            self.depth -= 1;
            self.end_item();
            return Ok(());
        }
        let at = src.pos;
        let h = src.head()?;
        let tagged = core::mem::replace(&mut self.tagged, h.major() == TAG);
        if self.tagged {
            return Ok(());
        }
        if let Some(o) = &mut top
            && !o.at_value()
        {
            o.key = if !tagged && matches!(h.major(), UINT | NINT | TEXT) | matches!(h.b, FALSE | TRUE) { at } else { NONE };
        }
        match h.major() {
            BYTES | TEXT => src.runs(h, at, |src, n| {
                src.run(n, utf8 && h.major() == TEXT, at)?;
                src.pos += n;
                Ok(())
            })?,
            ARRAY | MAP => {
                if self.level + self.depth as u32 >= MAX_DEPTH {
                    return Err(Error::new(Code::DepthLimit, at));
                }
                let map = h.major() == MAP;
                let left = if h.indefinite() { u64::MAX } else { (h.left() as u64) << map as u32 };
                self.open[self.depth] = Open { map, left, ..Default::default() };
                self.depth += 1;
                if left > 0 {
                    return Ok(());
                }
                self.depth -= 1;
            }
            _ => {}
        }
        self.end_item();
        Ok(())
    }

    /// Counts an item that has been read, and closes each array and map that it ends.
    fn end_item(&mut self) {
        while let Some(i) = self.depth.checked_sub(1) {
            let o = &mut self.open[i];
            o.count += 1;
            if o.left != u64::MAX {
                o.left -= 1;
            }
            if o.left > 0 {
                return;
            }
            self.depth -= 1;
        }
    }
}
