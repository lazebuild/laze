use crate::templates::escape::{Escaped, Fill};
use super::{Slot, Stop};
use crate::heap::Heap;
use crate::view::{Arena, Claimed, Claims};
use alloc::vec::Vec;

pub(crate) type Cell = [u8; 16];

impl Slot {
    #[inline]
    pub(crate) fn load(c: &Cell) -> Slot {
        let (lo, hi) = c.split_at(8);
        let lo = u64::from_le_bytes(lo.try_into().expect("8 bytes"));
        let b = u64::from_le_bytes(hi.try_into().expect("8 bytes"));
        Slot { kind: lo as u8, mark: (lo >> 8) as u8, somes: (lo >> 16) as u16, a: (lo >> 32) as u32, b }
    }

    #[inline]
    pub(crate) fn cell(self) -> Cell {
        let lo = self.kind as u64 | (self.mark as u64) << 8 | (self.somes as u64) << 16 | (self.a as u64) << 32;
        (lo as u128 | (self.b as u128) << 64).to_le_bytes()
    }
}

pub(crate) const STACK: usize = 0;
pub(crate) const OUT: usize = 1;
pub(crate) const REGEX: usize = 2;
pub(crate) const CALLS: usize = 3;
pub(crate) const CHECKS: usize = 4;
pub(crate) const FRAMES: usize = 5;
pub(crate) const REGIONS: usize = 6;

pub(crate) trait Record: Copy {
    const CELLS: usize;

    fn load(c: &[Cell]) -> Self;

    fn store(self, c: &mut [Cell]);
}

#[derive(Clone, Copy, Debug, Default)]
struct Region {
    at: usize,
    cap: usize,
    used: usize,
    /// The cells that the plan needs, which the region always keeps.
    need: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Layout {
    regions: [Region; REGIONS],
    top: usize,
    base: usize,
    end: usize,
    max: usize,
}

pub(crate) struct Memory<'w> {
    arena: &'w mut Arena,
    buf: Vec<u8, Heap>,
    layout: Layout,
    budget: usize,
}

fn cells(n: usize) -> usize {
    n.div_ceil(16)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Plan {
    need: [usize; REGIONS],
    want: [usize; REGIONS],
    needs: usize,
    wants: usize,
}

impl Plan {
    pub(crate) fn new(need: [usize; REGIONS], want: [usize; REGIONS]) -> Plan {
        let need = need.map(cells);
        let want: [usize; REGIONS] = core::array::from_fn(|r| need[r].max(cells(want[r])));
        Plan { need, want, needs: need.iter().sum(), wants: want.iter().sum() }
    }
}

#[inline]
fn cells_of(buf: &mut [u8]) -> &mut [Cell] {
    buf.as_chunks_mut().0
}

impl Drop for Memory<'_> {
    fn drop(&mut self) {
        self.put_back();
    }
}

impl<'w> Memory<'w> {
    pub(crate) fn new(arena: &'w mut Arena) -> Memory<'w> {
        let (lo, hi) = (arena.len() as usize, arena.hi());
        let base = cells(lo);
        let end = (hi / 16).max(base);
        let region = Region { at: end, cap: 0, used: 0, need: 0 };
        let budget = lo + arena.room() as usize;
        let layout = Layout { regions: [region; REGIONS], top: 16 * base, base, end, max: budget / 16 };
        Memory { buf: arena.take(), arena, layout, budget }
    }

    /// Puts the buffer back in the arena.
    fn put_back(&mut self) {
        let (hi, none) = (self.arena.hi(), Vec::new_in(self.heap()));
        self.arena.give_back(core::mem::replace(&mut self.buf, none), hi);
    }

    pub(crate) fn heap(&self) -> Heap {
        *self.buf.allocator()
    }

    pub(crate) fn take_calls(&mut self) -> Result<Vec<Arena, Heap>, Stop> {
        self.arena.take_calls().map_err(|_| Stop::Arena)
    }

    pub(crate) fn put_calls(&mut self, calls: Vec<Arena, Heap>) {
        self.arena.put_calls(calls);
    }

    pub(crate) fn left(&self) -> u32 {
        u32::try_from(self.budget.saturating_sub(16 * self.layout.held())).expect("the arena's max bounds the budget")
    }

    pub(crate) fn share(&mut self, n: usize) -> Result<(), Stop> {
        let max = self.budget.saturating_sub(n) / 16;
        if self.layout.end > max {
            let held = self.layout.held();
            if held > max {
                return Err(Stop::Arena);
            }
            self.layout.end = held + (max - held) / 2;
            let caps = self.layout.packed();
            self.layout.place(cells_of(&mut self.buf), caps);
        }
        self.layout.max = max;
        Ok(())
    }

    pub(crate) fn trim(&mut self, calls: &mut [Arena]) {
        let spare = (self.buf.capacity() + calls.iter().map(Arena::capacity).sum::<usize>()).saturating_sub(self.budget / 16);
        if spare == 0 || spare <= 2 * (16 * self.layout.held() + calls.iter().map(|a| a.len() as usize).sum::<usize>()) {
            return;
        }
        self.layout.end = self.layout.held();
        let caps = self.layout.packed();
        self.layout.place(cells_of(&mut self.buf), caps);
        self.put_back();
        self.arena.shrink(16 * self.layout.end);
        self.buf = self.arena.take();
        calls.iter_mut().for_each(|a| a.shrink(a.len() as usize));
    }

    #[inline]
    pub(crate) fn cells(&self) -> &[Cell] {
        self.buf.as_chunks().0
    }

    #[inline]
    pub(crate) fn cells_mut(&mut self) -> &mut [Cell] {
        cells_of(&mut self.buf)
    }

    #[inline]
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.buf
    }

    #[inline]
    pub(crate) fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.buf
    }

    #[inline]
    pub(crate) fn top(&self) -> usize {
        self.layout.top
    }

    #[inline]
    fn floor(&self) -> usize {
        16 * self.layout.regions[0].at
    }

    pub(crate) fn clear(&mut self) {
        self.layout.top = 16 * self.layout.base;
    }

    #[cold]
    fn fit(&mut self, want: [usize; REGIONS], need: [usize; REGIONS], free: usize) -> Result<(), Stop> {
        let (caps, end) = self.layout.plan(want, need, free)?;
        self.reach(end)?;
        self.layout.place(cells_of(&mut self.buf), caps);
        Ok(())
    }

    fn reach(&mut self, end: usize) -> Result<(), Stop> {
        if end <= self.layout.end {
            return Ok(());
        }
        self.put_back();
        let r = self.layout.reach(self.arena, end);
        self.buf = self.arena.take();
        r
    }

    #[inline]
    pub(crate) fn free(&mut self, n: usize) -> Result<(), Stop> {
        if self.layout.top + n <= self.floor() {
            return Ok(());
        }
        let caps = self.layout.regions.map(|r| r.cap);
        self.fit(caps, self.layout.packed(), n)
    }

    #[inline]
    pub(crate) fn split_free(&mut self, n: usize) -> (&[u8], &mut [u8]) {
        let top = self.layout.top;
        assert!(top + n <= self.floor(), "free bytes made");
        let (built, rest) = self.bytes_mut().split_at_mut(top);
        (built, &mut rest[..n])
    }

    #[inline]
    pub(crate) fn commit(&mut self, n: usize) {
        assert!(self.layout.top + n <= self.floor(), "bytes written in free space");
        self.layout.top += n;
    }

    pub(crate) fn block(&mut self, n: usize) -> Result<usize, Stop> {
        let at = cells(self.layout.top);
        self.free(16 * (at + n) - self.layout.top)?;
        self.cells_mut()[at..at + n].fill([0; 16]);
        self.layout.top = 16 * (at + n);
        Ok(at)
    }

    #[inline]
    pub(crate) fn slot(&self, i: usize) -> Slot {
        Slot::load(&self.cells()[i])
    }

    #[inline]
    pub(crate) fn set_slot(&mut self, i: usize, s: Slot) {
        self.cells_mut()[i] = s.cell();
    }

    #[inline]
    pub(crate) fn at(&self, r: usize) -> (usize, usize) {
        let g = self.layout.regions[r];
        (g.at, g.cap)
    }

    #[inline]
    pub(crate) fn used(&self, r: usize) -> usize {
        self.layout.regions[r].used
    }

    #[inline]
    pub(crate) fn set_used(&mut self, r: usize, n: usize) {
        let g = &mut self.layout.regions[r];
        assert!(n <= 16 * g.cap, "data within its region");
        g.used = n;
    }

    #[inline]
    pub(crate) fn region(&self, r: usize) -> &[u8] {
        let g = self.layout.regions[r];
        self.cells()[g.at..g.at + g.cap].as_flattened()
    }

    #[inline]
    pub(crate) fn region_mut(&mut self, r: usize) -> &mut [u8] {
        let g = self.layout.regions[r];
        self.cells_mut()[g.at..g.at + g.cap].as_flattened_mut()
    }

    #[inline]
    pub(crate) fn records<T: Record>(&self, r: usize) -> usize {
        self.layout.regions[r].used / (16 * T::CELLS)
    }

    #[inline]
    pub(crate) fn record_cells(&self, r: usize) -> &[Cell] {
        let g = self.layout.regions[r];
        &self.cells()[g.at..g.at + g.used / 16]
    }

    #[inline]
    pub(crate) fn record<T: Record>(&self, r: usize, i: usize) -> T {
        T::load(&self.record_cells(r)[i * T::CELLS..][..T::CELLS])
    }

    #[inline]
    pub(crate) fn set_record<T: Record>(&mut self, r: usize, i: usize, v: T) {
        let g = self.layout.regions[r];
        assert!((i + 1) * 16 * T::CELLS <= g.used, "a record in use");
        v.store(&mut self.cells_mut()[g.at + i * T::CELLS..][..T::CELLS]);
    }

    #[inline]
    pub(crate) fn push_record<T: Record>(&mut self, r: usize, v: T) -> Result<(), Stop> {
        self.room(r, 16 * T::CELLS, 0)?;
        self.push_reserved(r, v);
        Ok(())
    }

    /// Pushes a record in a region whose plan has room for every record.
    #[inline]
    pub(crate) fn push_reserved<T: Record>(&mut self, r: usize, v: T) {
        let n = self.records::<T>(r);
        self.set_used(r, 16 * T::CELLS * (n + 1));
        self.set_record(r, n, v);
    }

    #[inline]
    pub(crate) fn truncate_records<T: Record>(&mut self, r: usize, n: usize) {
        let used = self.layout.regions[r].used.min(16 * T::CELLS * n);
        self.set_used(r, used);
    }

    #[inline]
    pub(crate) fn split(&mut self, r: usize) -> (&[u8], &mut [u8]) {
        let (top, g) = (self.layout.top, self.layout.regions[r]);
        let (built, rest) = self.bytes_mut().split_at_mut(top);
        (built, &mut rest[16 * g.at - top..16 * (g.at + g.cap) - top])
    }

    #[inline]
    pub(crate) fn room(&mut self, r: usize, n: usize, free: usize) -> Result<(), Stop> {
        let g = self.layout.regions[r];
        if g.used + n <= 16 * g.cap && self.layout.top + free <= self.floor() {
            return Ok(());
        }
        let (mut want, mut need) = (self.layout.regions.map(|r| r.cap), self.layout.packed());
        need[r] = cells(g.used + n);
        if need[r] > g.cap {
            want[r] = need[r].max(2 * g.cap);
            let least = cells(self.layout.top + free) + need.iter().sum::<usize>();
            need[r] += self.layout.max.saturating_sub(least) / 2;
        }
        self.fit(want, need, free)
    }

    pub(crate) fn lay_out(&mut self, plan: &Plan) -> Result<(), Stop> {
        debug_assert!(self.layout.regions.iter().all(|r| r.cap == 0), "a memory is laid out once");
        let below = cells(self.layout.top);
        let (caps, n) = match () {
            _ if below + plan.wants <= self.layout.max => (&plan.want, plan.wants),
            _ if below + plan.needs <= self.layout.max => (&plan.need, plan.needs),
            _ => return Err(Stop::Arena),
        };
        self.reach(below + n)?;
        let mut at = self.layout.end;
        for ((r, &cap), &need) in self.layout.regions.iter_mut().zip(caps).zip(&plan.need).rev() {
            at -= cap;
            *r = Region { at, cap, used: 0, need };
        }
        Ok(())
    }

    pub(crate) fn claims(&mut self) -> Claims<&mut Memory<'w>> {
        let at = self.layout.top.next_multiple_of(8);
        let room = self.floor() - at;
        Claims { mem: self, at, room }
    }

    pub(crate) fn lend(&mut self) -> (&[Cell], &[Cell], Above<'_>) {
        let (base, floor) = (cells(self.layout.top), self.layout.regions[0].at);
        let (cells, tail) = self.buf.split_at_mut(self.arena.hi());
        let (built, rest) = cells_of(cells)[..self.layout.regions[FRAMES].at].split_at_mut(base);
        let (free, regions) = rest.split_at_mut(floor - base);
        let (built, regions, tail, arena) = (&*built, &*regions, &*tail, &*self.arena);
        let layout = self.layout.clone();
        let above = Above { free, built, regions, tail, arena, grown: None, layout, base, top: 0 };
        (built, regions, above)
    }

    pub(crate) fn adopt(&mut self, grown: Option<Arena>, layout: Layout) {
        if let Some(mut a) = grown {
            let hi = a.hi();
            self.arena.give_back(a.take(), hi);
            self.buf = self.arena.take();
        }
        self.layout = layout;
    }
}

impl Claimed for Memory<'_> {
    fn bytes(&mut self) -> &mut [u8] {
        self.bytes_mut()
    }

    fn grow(&mut self, at: usize, n: usize) -> Option<usize> {
        debug_assert!(at >= self.layout.top, "claims in free space");
        let caps = self.layout.regions.map(|r| r.cap);
        self.fit(caps, self.layout.packed(), at - self.layout.top + n).ok()?;
        Some(self.floor() - at)
    }
}

pub(crate) struct Above<'c> {
    free: &'c mut [Cell],
    built: &'c [Cell],
    regions: &'c [Cell],
    tail: &'c [u8],
    arena: &'c Arena,
    grown: Option<Arena>,
    layout: Layout,
    base: usize,
    top: usize,
}

impl Above<'_> {
    fn space(&self) -> &[Cell] {
        match &self.grown {
            Some(arena) => &arena.buffer().as_chunks().0[self.base..self.layout.regions[0].at],
            None => self.free,
        }
    }

    fn space_mut(&mut self) -> &mut [Cell] {
        match &mut self.grown {
            Some(arena) => &mut cells_of(arena.buffer_mut())[self.base..self.layout.regions[0].at],
            None => self.free,
        }
    }

    fn room(&mut self, n: usize) -> Result<(), Stop> {
        if cells(self.top + n) <= self.layout.regions[0].at - self.base {
            return Ok(());
        }
        self.grow(16 * cells(self.top + n))
    }

    #[cold]
    fn grow(&mut self, n: usize) -> Result<(), Stop> {
        let caps = self.layout.regions.map(|r| r.cap);
        let need = self.layout.packed();
        let free = 16 * self.base - self.layout.top + n;
        let arena = match &mut self.grown {
            Some(arena) => arena,
            None => {
                let end = self.layout.plan(caps, need, free)?.1.max(self.layout.end);
                let kept = [self.built, &*self.free, self.regions].map(|c| c.as_flattened());
                let a = self.arena.rebuilt(&kept, 16 * end - self.arena.len() as usize, self.tail).ok_or(Stop::Arena)?;
                self.grown.insert(a)
            }
        };
        self.layout.fit(arena, caps, need, free)
    }

    pub(crate) fn string(&mut self, s: Escaped<'_>, n: usize) -> Result<usize, Stop> {
        self.room(n)?;
        let at = self.top;
        s.write(&mut Fill { to: &mut self.space_mut().as_flattened_mut()[at..at + n], n: 0 });
        self.top += n;
        Ok(16 * self.base + at)
    }

    pub(crate) fn claims(&mut self) -> Claims<&mut Self> {
        let at = self.top.next_multiple_of(8);
        let room = (16 * self.space().len()).saturating_sub(at);
        Claims { mem: self, at, room }
    }

    pub(crate) fn finish(self) -> (Option<Arena>, Layout) {
        (self.grown, Layout { top: 16 * self.base + self.top, ..self.layout })
    }
}

impl Claimed for Above<'_> {
    fn bytes(&mut self) -> &mut [u8] {
        self.space_mut().as_flattened_mut()
    }

    fn grow(&mut self, at: usize, n: usize) -> Option<usize> {
        self.room(at + n - self.top).ok()?;
        Some(16 * self.space().len() - at)
    }
}

impl Layout {
    fn packed(&self) -> [usize; REGIONS] {
        self.regions.map(|r| cells(r.used).max(r.need))
    }

    fn held(&self) -> usize {
        cells(self.top) + self.packed().iter().sum::<usize>()
    }

    fn plan(&self, want: [usize; REGIONS], need: [usize; REGIONS], free: usize) -> Result<([usize; REGIONS], usize), Stop> {
        let below = self::cells(self.top + free);
        let caps = match below + want.iter().sum::<usize>() {
            n if n <= self.max => want,
            _ if below + need.iter().sum::<usize>() <= self.max => need,
            _ => return Err(Stop::Arena),
        };
        Ok((caps, below + caps.iter().sum::<usize>()))
    }

    #[cold]
    fn fit(&mut self, arena: &mut Arena, want: [usize; REGIONS], need: [usize; REGIONS], free: usize) -> Result<(), Stop> {
        let (caps, end) = self.plan(want, need, free)?;
        self.reach(arena, end)?;
        self.place(cells_of(arena.buffer_mut()), caps);
        Ok(())
    }

    fn reach(&mut self, arena: &mut Arena, end: usize) -> Result<(), Stop> {
        if end > self.end {
            if !arena.grow_free(16 * end - arena.len() as usize) {
                return Err(Stop::Arena);
            }
            self.end = (arena.hi() / 16).min(self.max);
        }
        Ok(())
    }

    fn place(&mut self, cells: &mut [Cell], caps: [usize; REGIONS]) {
        let mut to = [0; REGIONS];
        let mut at = self.end;
        for r in (0..REGIONS).rev() {
            at -= caps[r];
            to[r] = at;
        }
        assert!(16 * at >= self.top, "the regions above the built values");
        let moves = |r: usize| (self.regions[r].at..self.regions[r].at + self::cells(self.regions[r].used), to[r]);
        for r in (0..REGIONS).rev().filter(|&r| to[r] > self.regions[r].at) {
            let (from, to) = moves(r);
            cells.copy_within(from, to);
        }
        for r in (0..REGIONS).filter(|&r| to[r] < self.regions[r].at) {
            let (from, to) = moves(r);
            cells.copy_within(from, to);
        }
        for r in 0..REGIONS {
            self.regions[r] = Region { at: to[r], cap: caps[r], ..self.regions[r] };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_near_the_max_moves_few_times() {
        let mut work = Arena::with_max(1 << 20);
        let mut m = Memory::new(&mut work);
        m.lay_out(&Plan::new([16; REGIONS], [0; REGIONS])).unwrap();
        let (mut moves, mut at) = (0, m.at(OUT));
        while m.room(OUT, 16, 0).is_ok() {
            m.set_used(OUT, m.used(OUT) + 16);
            moves += (m.at(OUT) != at) as u32;
            at = m.at(OUT);
        }
        assert!(m.used(OUT) > (1 << 20) - 256, "{} bytes", m.used(OUT));
        assert!(moves < 40, "{moves} moves");
    }
}
