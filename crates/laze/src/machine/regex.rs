use super::Words;

#[cfg(feature = "compile")]
pub const FAIL: u32 = 0;
pub const MATCH: u32 = 1;
pub const ALT: u32 = 2;
pub const EMPTY: u32 = 3;
pub const NOP: u32 = 4;
pub const RUNE: u32 = 5;

pub const EMPTY_BEGIN_LINE: u8 = 1;
pub const EMPTY_END_LINE: u8 = 2;
pub const EMPTY_BEGIN_TEXT: u8 = 4;
pub const EMPTY_END_TEXT: u8 = 8;
pub const EMPTY_WORD_BOUNDARY: u8 = 16;
pub const EMPTY_NO_WORD_BOUNDARY: u8 = 32;

#[derive(Clone, Copy)]
pub struct Regex<'a> {
    pub start: u32,
    pub code: Words<'a>,
    pub ranges: Words<'a>,
}

pub fn scratch(insts: usize) -> usize {
    4 * 4 * insts
}

type Word = [u8; 4];

struct Work<'m> {
    marks: &'m mut [Word],
    stack: &'m mut [Word],
    pos: u32,
}

impl Work<'_> {
    #[inline(always)]
    fn reach(&mut self, pc: u32) -> bool {
        let m = &mut self.marks[pc as usize];
        let new = u32::from_le_bytes(*m) != self.pos;
        *m = self.pos.to_le_bytes();
        new
    }
}

struct Threads<'m> {
    pcs: &'m mut [Word],
    len: usize,
}

impl Regex<'_> {
    pub fn insts(self) -> usize {
        self.code.len() / 2
    }

    pub fn is_match(self, s: &str, m: &mut [u8]) -> bool {
        let n = self.insts();
        let (words, _) = m[..scratch(n)].as_chunks_mut();
        let (marks, rest) = words.split_at_mut(n);
        let (a, rest) = rest.split_at_mut(n);
        let (b, stack) = rest.split_at_mut(n);
        marks.fill([0; 4]);
        let mut w = Work { marks, stack, pos: 1 };
        let (mut now, mut next) = (Threads { pcs: a, len: 0 }, Threads { pcs: b, len: 0 });
        let mut first = self.start;
        for _ in 0..n {
            match self.code.at(2 * first as usize) {
                w0 if w0 & 7 == NOP => first = w0 >> 16,
                _ => break,
            }
        }
        let first = (self.code.at(2 * first as usize) & 7 == RUNE).then(|| self.code.at(2 * first as usize + 1));
        let mut chars = s.chars();
        let (mut prev, mut cur) = (-1, chars.next());
        loop {
            if let (0, Some(set)) = (now.len, first) {
                let mut moved = false;
                while let Some(c) = cur.filter(|&c| !self.has(set, c as u32)) {
                    (prev, cur, moved) = (c as i32, chars.next(), true);
                }
                w.pos += moved as u32;
            }
            let ctx = empty_context(prev, cur.map_or(-1, |c| c as i32));
            if self.add(&mut now, self.start, ctx, &mut w) {
                return true;
            }
            let Some(c) = cur else { return false };
            let after = chars.next();
            let ctx = empty_context(c as i32, after.map_or(-1, |c| c as i32));
            w.pos += 1;
            next.len = 0;
            for pc in &now.pcs[..now.len] {
                let pc = u32::from_le_bytes(*pc) as usize;
                if self.has(self.code.at(2 * pc + 1), c as u32) && self.add(&mut next, self.code.at(2 * pc) >> 16, ctx, &mut w) {
                    return true;
                }
            }
            core::mem::swap(&mut now, &mut next);
            (prev, cur) = (c as i32, after);
        }
    }

    #[inline(always)]
    fn add(self, list: &mut Threads, pc: u32, ctx: u8, w: &mut Work) -> bool {
        if !w.reach(pc) {
            return false;
        }
        let (mut pc, mut top) = (pc, 0);
        loop {
            let w0 = self.code.at(2 * pc as usize);
            let out = w0 >> 16;
            let go = match w0 & 7 {
                RUNE => {
                    list.pcs[list.len] = pc.to_le_bytes();
                    list.len += 1;
                    false
                }
                MATCH => return true,
                ALT => {
                    let other = self.code.at(2 * pc as usize + 1);
                    if w.reach(other) {
                        w.stack[top] = other.to_le_bytes();
                        top += 1;
                    }
                    w.reach(out)
                }
                NOP => w.reach(out),
                EMPTY => (w0 >> 4) as u8 & 0x3f & !ctx == 0 && w.reach(out),
                _ => false,
            };
            if go {
                pc = out;
            } else if top > 0 {
                top -= 1;
                pc = u32::from_le_bytes(w.stack[top]);
            } else {
                return false;
            }
        }
    }

    #[inline(always)]
    fn has(self, at: u32, r: u32) -> bool {
        let at = at as usize;
        let n = self.ranges.at(at) as usize;
        if n == 1 {
            return self.ranges.at(at + 1) <= r && r <= self.ranges.at(at + 2);
        }
        if r < 128 {
            return n > 0 && self.ranges.at(at + 1 + r as usize / 32) >> (r % 32) & 1 != 0;
        }
        let (mut lo, mut hi) = (0, n);
        while lo < hi {
            let m = (lo + hi) / 2;
            if self.ranges.at(at + 6 + 2 * m) < r {
                lo = m + 1;
            } else {
                hi = m;
            }
        }
        lo < n && self.ranges.at(at + 5 + 2 * lo) <= r
    }
}

fn empty_context(r1: i32, r2: i32) -> u8 {
    let mut op = EMPTY_NO_WORD_BOUNDARY;
    let mut boundary = 0;
    if is_word_char(r1) {
        boundary = 1;
    } else if r1 == '\n' as i32 {
        op |= EMPTY_BEGIN_LINE;
    } else if r1 < 0 {
        op |= EMPTY_BEGIN_TEXT | EMPTY_BEGIN_LINE;
    }
    if is_word_char(r2) {
        boundary ^= 1;
    } else if r2 == '\n' as i32 {
        op |= EMPTY_END_LINE;
    } else if r2 < 0 {
        op |= EMPTY_END_TEXT | EMPTY_END_LINE;
    }
    if boundary != 0 {
        op ^= EMPTY_WORD_BOUNDARY | EMPTY_NO_WORD_BOUNDARY;
    }
    op
}

fn is_word_char(r: i32) -> bool {
    u8::try_from(r).is_ok_and(|b| b.is_ascii_alphanumeric() || b == b'_')
}
