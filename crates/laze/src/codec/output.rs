//! The output of an encode, to a `Vec<u8>` or to a [`Sink`].

use alloc::vec::Vec;
use core::alloc::{AllocError, Allocator};

#[cfg(feature = "cbor")]
use super::SHORT;
use super::{Code, Error};
use crate::link::Sink;
use crate::view::{Arena, Lease};
use crate::Heap;

/// The most bytes that an encode writes to a sink at once.
const PIECE: usize = 1 << 12;

pub(crate) trait Output {
    fn put(&mut self, b: &[u8]);
    /// Writes the first `n` bytes of `b`. It is faster than [`Output::put`] of them where they are few
    /// and `b` has more.
    #[cfg(feature = "cbor")]
    #[inline(always)]
    fn put_first(&mut self, b: &[u8], n: usize) {
        self.put(&b[..n]);
    }
    fn written(&self) -> u64;
    fn last_byte(&self) -> Option<u8>;
    /// Calls `f` with `n` bytes of working memory. None if there is no room for them.
    fn scratch<R>(&mut self, n: usize, f: impl FnOnce(&mut [u8]) -> R) -> Option<R>;
}

/// Appends what `emit` writes to `out`. On failure `out` stays as it was.
pub(crate) fn append<A: Allocator>(
    work: &mut Arena,
    out: &mut Vec<u8, A>,
    emit: impl FnOnce(&mut Appended<'_, '_, A>) -> Result<(), Error>,
) -> Result<(), Error> {
    let start = out.len();
    let mut to = Appended { out, start, refused: None, work };
    let r = emit(&mut to);
    let r = to.refused.map_or(r, |at| Err(Error::new(Code::Refused, at as u32)));
    if r.is_err() {
        out.truncate(start);
    }
    r
}

/// Writes what `emit` writes to `sink`, in pieces.
pub(crate) fn write_pieces(
    work: &mut Arena,
    sink: &mut dyn Sink,
    emit: impl FnOnce(&mut Pieces<'_, '_>) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut work = work.lease();
    if !work.grow(PIECE) {
        return Err(Error::new(Code::TooLarge, 0));
    }
    let mut out = Pieces { at: work.lo, flushed: 0, last: None, sink, refused: None, work };
    let r = emit(&mut out);
    out.flush();
    match out.refused {
        Some(at) => Err(Error::new(Code::Refused, at as u32)),
        None => r,
    }
}

/// The first `n` bytes that `emit` writes, on `heap`. Fails if the heap refuses.
pub(crate) fn written_before(
    n: u32,
    heap: Heap,
    emit: impl FnOnce(&mut Pieces<'_, '_>) -> Result<(), Error>,
) -> Result<Vec<u8, Heap>, AllocError> {
    let mut out = Vec::new_in(heap);
    let mut first = |b: &[u8]| {
        let left = n as usize - out.len();
        out.write(&b[..b.len().min(left)])
    };
    // An encode that failed for want of room does not fail here, and writes more than `n` bytes.
    let _ = write_pieces(&mut Arena::new_in(heap)?, &mut first, emit);
    if out.len() == n as usize { Ok(out) } else { Err(AllocError) }
}

/// Output that starts at `start` of `out`. `refused` is where the allocator first refused, and the
/// output is not whole after that.
pub(crate) struct Appended<'o, 'w, A: Allocator> {
    out: &'o mut Vec<u8, A>,
    start: usize,
    refused: Option<u64>,
    work: &'w mut Arena,
}

impl<A: Allocator> Appended<'_, '_, A> {
    #[cold]
    fn grow_and_put(&mut self, b: &[u8]) {
        if self.out.write(b).is_err() && self.refused.is_none() {
            self.refused = Some(self.written());
        }
    }
}

impl<A: Allocator> Output for Appended<'_, '_, A> {
    #[inline(always)]
    fn put(&mut self, b: &[u8]) {
        if b.len() > self.out.capacity() - self.out.len() {
            return self.grow_and_put(b);
        }
        self.out.extend_from_slice(b);
    }

    #[inline(always)]
    #[cfg(feature = "cbor")]
    fn put_first(&mut self, b: &[u8], n: usize) {
        let end = self.out.len() + n;
        if n <= SHORT
            && let Some(block) = b.first_chunk::<SHORT>()
            && SHORT <= self.out.capacity() - self.out.len()
        {
            self.out.extend_from_slice(block);
            self.out.truncate(end);
            return;
        }
        self.put(&b[..n]);
    }

    fn written(&self) -> u64 {
        (self.out.len() - self.start) as u64
    }

    fn last_byte(&self) -> Option<u8> {
        self.out[self.start..].last().copied()
    }

    fn scratch<R>(&mut self, n: usize, f: impl FnOnce(&mut [u8]) -> R) -> Option<R> {
        self.work.grow_free(n).then(|| f(&mut self.work.free_mut()[..n]))
    }
}

/// Output to a sink. After the sink refuses a piece it gets no more, and `refused` holds where that
/// piece started.
pub(crate) struct Pieces<'s, 'w> {
    /// Where the next byte goes in the buffer of the work arena. The piece starts at the start of
    /// the free space.
    at: usize,
    flushed: u64,
    last: Option<u8>,
    sink: &'s mut dyn Sink,
    refused: Option<u64>,
    work: Lease<'w>,
}

impl Pieces<'_, '_> {
    /// Writes bytes that do not fit in the current piece.
    #[cold]
    fn put_cut(&mut self, mut b: &[u8]) {
        let end = self.work.lo + PIECE;
        while !b.is_empty() {
            if self.at == end {
                self.flush();
            }
            let n = b.len().min(end - self.at);
            self.work.buf[self.at..self.at + n].copy_from_slice(&b[..n]);
            (self.at, b) = (self.at + n, &b[n..]);
        }
    }

    fn flush(&mut self) {
        let lo = self.work.lo;
        if self.at > lo {
            self.last = Some(self.work.buf[self.at - 1]);
        }
        if self.at > lo && self.refused.is_none() && self.sink.write(&self.work.buf[lo..self.at]).is_err() {
            self.refused = Some(self.flushed);
        }
        self.flushed += (self.at - lo) as u64;
        self.at = lo;
    }
}

impl Output for Pieces<'_, '_> {
    #[inline(always)]
    fn put(&mut self, b: &[u8]) {
        let at = self.at + b.len();
        if at > self.work.lo + PIECE {
            return self.put_cut(b);
        }
        self.work.buf[self.at..at].copy_from_slice(b);
        self.at = at;
    }

    #[inline(always)]
    #[cfg(feature = "cbor")]
    fn put_first(&mut self, b: &[u8], n: usize) {
        if n <= SHORT
            && let Some(block) = b.first_chunk::<SHORT>()
            && let Some(to) = self.work.buf[self.at..self.work.lo + PIECE].first_chunk_mut()
        {
            *to = *block;
            self.at += n;
            return;
        }
        self.put(&b[..n]);
    }

    fn written(&self) -> u64 {
        self.flushed + (self.at - self.work.lo) as u64
    }

    fn last_byte(&self) -> Option<u8> {
        match self.at > self.work.lo {
            true => Some(self.work.buf[self.at - 1]),
            false => self.last,
        }
    }

    fn scratch<R>(&mut self, n: usize, f: impl FnOnce(&mut [u8]) -> R) -> Option<R> {
        let at = self.work.lo + PIECE;
        self.work.grow(PIECE + n).then(|| f(&mut self.work.buf[at..at + n]))
    }
}
