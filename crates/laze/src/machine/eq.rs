use super::read::{find, item, key, num_cmp, read_bits, text, value};
use super::{kind, Frame, Machine, Run, Slot, Stop, FRAMES, MAX_COMPARE_DEPTH};
use crate::formats::layout::NodeKind as Kind;
use crate::formats::program::Error;
use crate::view::View;
use core::cmp::Ordering;

enum Cmp {
    Equal(bool),
    Enter(Frame),
}

enum Next {
    Done,
    Unequal,
    Pair(Slot, Slot),
}

impl Machine<'_> {
    pub(super) fn eq(&mut self, run: &Run, x: Slot, y: Slot) -> Result<Slot, Stop> {
        self.memory.truncate_records::<Frame>(FRAMES, 0);
        let mut pair = Some((x, y));
        loop {
            if let Some((x, y)) = pair {
                let n = self.memory.records::<Frame>(FRAMES);
                match self.compare(run, x, y)? {
                    Cmp::Equal(true) => {}
                    Cmp::Equal(false) => return Ok(Slot::bool(false)),
                    Cmp::Enter(f) if n < MAX_COMPARE_DEPTH => self.memory.push_record(FRAMES, f)?,
                    Cmp::Enter(_) => {
                        let seq = (0..n).rev().find(|&i| matches!(self.memory.record(FRAMES, i), Frame::Seq { .. }));
                        match seq {
                            Some(i) => self.memory.truncate_records::<Frame>(FRAMES, i + 1),
                            None => return Ok(Slot::error(Error::CompareDepth)),
                        }
                    }
                }
            }
            let Some(last) = self.memory.records::<Frame>(FRAMES).checked_sub(1) else {
                return Ok(Slot::bool(true));
            };
            pair = match self.next(run, last)? {
                Next::Pair(x, y) => Some((x, y)),
                Next::Unequal => return Ok(Slot::bool(false)),
                Next::Done => {
                    self.memory.truncate_records::<Frame>(FRAMES, last);
                    None
                }
            };
        }
    }

    fn next(&mut self, run: &Run, last: usize) -> Result<Next, Stop> {
        let pair = match self.memory.record(FRAMES, last) {
            Frame::Seq { x, i, .. } if i == x.a => return Ok(Next::Done),
            Frame::Seq { x, y, i } => {
                self.memory.set_record(FRAMES, last, Frame::Seq { x, y, i: i + 1 });
                self.counters.steps(1)?;
                let cells = self.memory.cells();
                if matches!(x.kind, kind::LIST_MEM | kind::LIST_BUILT) {
                    (item(run, &mut self.counters, cells, x, i)?, item(run, &mut self.counters, cells, y, i)?)
                } else {
                    let k = key(run, cells, x, i);
                    if k.tag() == kind::STR {
                        self.counters.read_bytes(k.a as u64)?;
                    }
                    let Some(j) = find(run, cells, y, k) else { return Ok(Next::Unequal) };
                    (value(run, &mut self.counters, cells, x, i)?, value(run, &mut self.counters, cells, y, j)?)
                }
            }
            Frame::Obj { t, a, b, ma, mb, i } => {
                let (bs, node) = (run.bundles, run.bundles.node(t));
                let field = match node.kind() {
                    Kind::Record | Kind::Tuple => (i < node.fields()).then(|| bs.field(t, i)),
                    _ if i == 0 => bs.case(t, super::read::disc(node, run.mem(ma), a)).map(|ct| (ct, node.payload_offset())),
                    _ => None,
                };
                let Some((ft, o)) = field else { return Ok(Next::Done) };
                self.memory.set_record(FRAMES, last, Frame::Obj { t, a, b, ma, mb, i: i + 1 });
                self.counters.steps(1)?;
                (
                    read_bits(run, &mut self.counters, ma, ft, a + o)?,
                    read_bits(run, &mut self.counters, mb, ft, b + o)?,
                )
            }
            Frame::Walk { .. } | Frame::Json { .. } => {
                unreachable!("another walk's frame in an equality walk")
            }
        };
        Ok(Next::Pair(pair.0, pair.1))
    }

    fn compare(&mut self, run: &Run, mut x: Slot, mut y: Slot) -> Result<Cmp, Stop> {
        let k = x.somes.min(y.somes);
        (x.somes, y.somes) = (x.somes - k, y.somes - k);
        if x.somes > 0 || y.somes > 0 {
            return Ok(Cmp::Equal(false));
        }
        if x.is_none() || y.is_none() {
            return Ok(Cmp::Equal(x.is_none() && y.is_none()));
        }
        use kind::*;
        let eq = match (x.kind, y.kind) {
            (BOOL, BOOL) => x.b == y.b,
            (STR, STR) => {
                self.counters.read_bytes(x.a as u64 + y.a as u64)?;
                let (mut bx, mut by) = ([0; 4], [0; 4]);
                text(run, self.memory.bytes(), &x, &mut bx) == text(run, self.memory.bytes(), &y, &mut by)
            }
            (INT | UINT | DOUBLE, INT | UINT | DOUBLE) => num_cmp(x, y) == Some(Ordering::Equal),
            (LIST_MEM | LIST_BUILT, LIST_MEM | LIST_BUILT) | (MAP_MEM | MAP_BUILT, MAP_MEM | MAP_BUILT) => {
                if x.a != y.a || x.a == 0 {
                    x.a == y.a
                } else {
                    return Ok(Cmp::Enter(Frame::Seq { x, y, i: 0 }));
                }
            }
            (OBJECT, OBJECT) if x.a == y.a => {
                let (t, a, b, ma, mb) = (x.a, x.b as u32, y.b as u32, x.mem(), y.mem());
                let node = run.bundles.node(t);
                match node.kind() {
                    Kind::Flags => {
                        let flags = |m, off| View { mem: run.mem(m), off }.uint(0, node.size());
                        flags(ma, a) == flags(mb, b)
                    }
                    Kind::Variant | Kind::Result => {
                        let d = super::read::disc(node, run.mem(ma), a);
                        if d != super::read::disc(node, run.mem(mb), b) {
                            false
                        } else if run.bundles.case(t, d).is_some() {
                            return Ok(Cmp::Enter(Frame::Obj { t, a, b, ma, mb, i: 0 }));
                        } else {
                            true
                        }
                    }
                    _ if node.fields() == 0 => true,
                    _ => return Ok(Cmp::Enter(Frame::Obj { t, a, b, ma, mb, i: 0 })),
                }
            }
            _ => false,
        };
        Ok(Cmp::Equal(eq))
    }
}
