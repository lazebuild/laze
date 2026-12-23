use alloc::{vec, vec::Vec};

use super::fault::Fault;
use super::Code;
use super::nodes::{Check, Node, NONE};
use crate::formats::layout::NodeKind as Kind;
use crate::view::{MAX_BYTES, MAX_DEPTH};

const INLINE_CHECKS: usize = 16;

#[derive(Clone, Copy, PartialEq)]
enum State {
    New,
    Visiting,
    Done,
}

pub(super) fn lay_out(nodes: &mut [Node], ends: &[u32]) -> Result<(), Fault> {
    let mut state = vec![State::New; nodes.len()];
    let mut path: Vec<(u32, usize)> = Vec::new();
    for root in 0..nodes.len() as u32 {
        let mut next = Some(root);
        loop {
            if let Some(t) = next {
                match state[t as usize] {
                    State::Visiting => return Err(Fault::at(Code::Cycle, nodes[t as usize].expr)),
                    State::New => {
                        state[t as usize] = State::Visiting;
                        path.push((t, 0));
                    }
                    State::Done => {}
                }
            }
            let Some((t, i)) = path.last_mut() else { break };
            let t = *t as usize;
            next = inline(&nodes[t], *i);
            *i += 1;
            if next.is_some() {
                next = next.filter(|&c| c != NONE);
                continue;
            }
            path.pop();
            if !set_layout(nodes, ends, t) {
                return Err(Fault::at(Code::TooLarge, nodes[t].expr));
            }
            state[t] = State::Done;
        }
    }
    Ok(())
}

fn inline(n: &Node, i: usize) -> Option<u32> {
    match n.kind {
        _ if n.base.is_some() => n.to().filter(|_| i == 0),
        Kind::List if n.len > 0 => (i == 0).then_some(n.elem),
        Kind::Record | Kind::Tuple => n.fields.get(i).map(|f| f.ty),
        Kind::Option | Kind::Variant | Kind::Result => n.cases.get(i).copied(),
        _ => None,
    }
}

fn set_layout(nodes: &mut [Node], ends: &[u32], t: usize) -> bool {
    if let Some(to) = nodes[t].to() {
        let to = &nodes[to as usize];
        let (size, align, height, plain) = (to.size, to.align, to.height, to.plain);
        let n = &mut nodes[t];
        (n.size, n.align, n.height, n.plain) = (size, align, height, plain);
        return true;
    }
    if nodes[t].base.is_some() {
        return true;
    }
    let mut n = nodes[t].clone();
    let mut size = 0;
    (n.align, n.plain) = (1, false);
    match n.kind {
        Kind::Bool => size = 1,
        Kind::S8 | Kind::U8 => (size, n.plain) = (1, true),
        Kind::S16 | Kind::U16 => (size, n.align, n.plain) = (2, 2, true),
        Kind::S32 | Kind::U32 | Kind::F32 => (size, n.align, n.plain) = (4, 4, true),
        Kind::S64 | Kind::U64 | Kind::F64 => (size, n.align, n.plain) = (8, 8, true),
        Kind::Char | Kind::Box => (size, n.align) = (4, 4),
        Kind::String | Kind::Trusted => (size, n.align) = (8, 4),
        Kind::List if n.len > 0 => {
            let e = &nodes[n.elem as usize];
            size = n.len as u64 * e.size as u64;
            (n.align, n.height, n.plain) = (e.align, e.height.saturating_add(1), e.plain);
        }
        Kind::List | Kind::Map => (size, n.align, n.height) = (8, 4, 1),
        Kind::Record | Kind::Tuple => {
            for f in &mut n.fields {
                let x = &nodes[f.ty as usize];
                size = align_to(size, x.align);
                if size + x.size as u64 > MAX_BYTES {
                    return false;
                }
                f.offset = size as u32;
                size += x.size as u64;
                (n.align, n.height) = (n.align.max(x.align), n.height.max(x.height));
            }
            size = align_to(size, n.align);
            n.height = n.height.saturating_add(1);
            n.checks = checks(nodes, ends, &n);
            n.plain = n.checks.is_empty();
        }
        Kind::Flags => {
            size = match n.len {
                0..=8 => 1,
                9..=16 => 2,
                _ => 4,
            };
            (n.align, n.height) = (size as u32, 1);
        }
        Kind::Variant | Kind::Enum | Kind::Option | Kind::Result => {
            let disc: u32 = match if n.kind == Kind::Enum { n.len } else { n.cases.len() as u32 } {
                0..=0x100 => 1,
                0x101..=0x10000 => 2,
                _ => 4,
            };
            let (mut case_size, mut case_align) = (0, 1);
            for c in n.cases.iter().filter(|&&c| c != NONE).map(|&c| &nodes[c as usize]) {
                (case_size, case_align) = (c.size.max(case_size), c.align.max(case_align));
            }
            (n.disc_size, n.payload_offset) = (disc as u8, align_to(disc as u64, case_align) as u32);
            n.align = disc.max(case_align);
            n.height = matches!(n.kind, Kind::Variant | Kind::Result) as u8;
            size = align_to(n.payload_offset as u64 + case_size as u64, n.align);
        }
        Kind::Rule | Kind::Sink | Kind::Source | Kind::Interface | Kind::World => {}
    }
    n.size = size.min(u32::MAX as u64) as u32;
    nodes[t] = n;
    size <= MAX_BYTES
}

fn checks(nodes: &[Node], ends: &[u32], n: &Node) -> Vec<Check> {
    let mut out = Vec::new();
    for f in &n.fields {
        let ty = ends[f.ty as usize];
        let x = &nodes[ty as usize];
        let inline = x.base.is_none() && matches!(x.kind, Kind::Record | Kind::Tuple) && x.checks.len() <= INLINE_CHECKS;
        if inline {
            out.extend(x.checks.iter().map(|c| Check { offset: f.offset + c.offset, levels: c.levels.saturating_add(1), ..*c }));
        } else if !x.plain {
            out.push(Check { offset: f.offset, ty, levels: 0, kind: x.kind });
        }
    }
    out
}

fn align_to(n: u64, align: u32) -> u64 {
    let mask = align as u64 - 1;
    (n + mask) & !mask
}

pub(super) fn check_inhabited(nodes: &mut [Node]) -> Result<(), Fault> {
    let mut need = vec![0; nodes.len()];
    let mut holders: Vec<Vec<u32>> = vec![Vec::new(); nodes.len()];
    let mut found: Vec<Vec<u32>> = vec![Vec::new(); MAX_DEPTH as usize + 1];
    let mut entries = vec![false; nodes.len()];
    for (n, t) in nodes.iter().zip(0u32..) {
        let mut hold = |of: &[u32], count| {
            need[t as usize] = count;
            of.iter().for_each(|&c| holders[c as usize].push(t));
        };
        match n.kind {
            _ if n.to().is_some() => hold(n.to().as_slice(), 1),
            _ if n.base.is_some() => found[n.depth as usize].push(t),
            Kind::Box => hold(&[n.elem], 1),
            Kind::List if n.len > 0 => hold(&[n.elem], 1),
            Kind::Record | Kind::Tuple => hold(&n.fields.iter().map(|f| f.ty).collect::<Vec<_>>(), n.fields.len()),
            Kind::Variant | Kind::Result if !n.cases.contains(&NONE) => hold(&n.cases, 1),
            Kind::List | Kind::Map | Kind::Variant | Kind::Result | Kind::Flags => found[1].push(t),
            _ => found[0].push(t),
        }
        if n.kind == Kind::Map && n.base.is_none() {
            entries[n.elem as usize] = true;
        }
    }
    let mut inhabited = vec![false; nodes.len()];
    for depth in 0..found.len() {
        while let Some(t) = found[depth].pop() {
            inhabited[t as usize] = true;
            nodes[t as usize].depth = depth as u8;
            for &h in &holders[t as usize] {
                let need = &mut need[h as usize];
                if *need == 0 {
                    continue;
                }
                *need -= 1;
                let level = nodes[h as usize].base.is_none() && !entries[h as usize];
                if let (0, Some(at)) = (*need, found.get_mut(depth + level as usize)) {
                    at.push(h);
                }
            }
        }
    }
    match inhabited.iter().position(|i| !i) {
        Some(t) => Err(Fault::at(Code::Uninhabited, nodes[t].expr)),
        None => Ok(()),
    }
}
