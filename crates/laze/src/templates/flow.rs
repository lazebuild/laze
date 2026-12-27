use alloc::{format, string::String, vec::Vec};
use alloc::collections::BTreeMap;

use super::html::{Hole, State};
use super::parse::Node;
use crate::formats::program::Escaper;

type Fail = (u32, String);

pub(super) struct Flow {
    state: State,
    open: Vec<Open>,
    loops: BTreeMap<usize, (State, usize)>,
}

enum Open {
    If {
        at: u32,
        arm: u32,
        start: State,
        joined: Option<State>,
        otherwise: bool,
    },
    For {
        at: u32,
        node: usize,
        start: State,
    },
}

impl Flow {
    pub fn new() -> Flow {
        Flow { state: State::fragment(), open: Vec::new(), loops: BTreeMap::new() }
    }

    pub fn enter(&mut self, i: usize, node: &Node) -> Result<usize, Fail> {
        match node {
            Node::Text(t) => self.state.text(&t.text).map_err(|(n, m)| (t.at(n), m))?,
            Node::Expr(e) => self.state.no_hole().map_or(Ok(()), |m| Err((e.at, m)))?,
            Node::Let { .. } => {}
            Node::If(cond) => {
                self.opens(cond.at)?;
                let start = self.state.clone();
                self.open.push(Open::If { at: cond.at, arm: cond.at, start, joined: None, otherwise: false });
            }
            Node::Elif(_, cond) => self.next_arm(Some(cond.at))?,
            Node::Else(_) => self.next_arm(None)?,
            Node::For { list, .. } => {
                self.opens(list.at)?;
                #[cfg(test)]
                if super::html::fuzz::uncached() {
                    self.loops.clear();
                }
                if let Some((start, end)) = self.loops.get(&i).filter(|(start, _)| start.same(&self.state)) {
                    let mut joined = start.clone();
                    joined.join(&self.state).map_err(|m| (list.at, m))?;
                    self.state = joined;
                    if self.state == *start {
                        return Ok(*end);
                    }
                }
                self.open.push(Open::For { at: list.at, node: i, start: self.state.clone() });
            }
            Node::End => return self.end(i),
        }
        Ok(i + 1)
    }

    fn next_arm(&mut self, cond: Option<u32>) -> Result<(), Fail> {
        let Some(Open::If { at, arm, start, joined, otherwise }) = self.open.last_mut() else {
            unreachable!("an arm outside an if")
        };
        end_arm(joined, start, &self.state, *arm)?;
        self.state = start.clone();
        (*arm, *otherwise) = (cond.unwrap_or(*at), cond.is_none());
        Ok(())
    }

    fn end(&mut self, i: usize) -> Result<usize, Fail> {
        match self.open.pop().expect("a block to end") {
            Open::If { at, arm, start, mut joined, otherwise } => {
                end_arm(&mut joined, &start, &self.state, arm)?;
                if !otherwise {
                    end_arm(&mut joined, &start, &start, at)?;
                }
                self.state = joined.expect("the state of an arm");
            }
            Open::For { at, node, start } => {
                ends(&start, &self.state, at)?;
                let mut joined = start.clone();
                joined.join(&self.state).map_err(|m| (at, m))?;
                let settled = joined == start;
                self.state = joined.clone();
                if !settled {
                    self.open.push(Open::For { at, node, start: joined });
                    return Ok(node + 1);
                }
                self.loops.insert(node, (joined, i + 1));
            }
        }
        Ok(i + 1)
    }

    pub fn hole(&mut self, at: u32, h: Hole) -> Result<Escaper, Fail> {
        let escaper = self.state.hole(h).ok_or_else(|| (at, self.state.needs()))?;
        #[cfg(test)]
        super::html::fuzz::seen(at, &self.state, escaper);
        self.state.filled(escaper);
        Ok(escaper)
    }

    fn opens(&self, at: u32) -> Result<(), Fail> {
        self.state.no_block().map_or(Ok(()), |m| Err((at, m)))
    }

    pub fn finish(&self, at: u32) -> Result<(), Fail> {
        ends(&State::fragment(), &self.state, at)
    }
}

fn end_arm(joined: &mut Option<State>, start: &State, end: &State, at: u32) -> Result<(), Fail> {
    ends(start, end, at)?;
    match joined {
        Some(joined) => joined.join(end).map_err(|m| (at, m)),
        None => {
            *joined = Some(end.clone());
            Ok(())
        }
    }
}

fn ends(start: &State, end: &State, at: u32) -> Result<(), Fail> {
    if start.same(end) {
        return Ok(());
    }
    let (e, s) = (end.name(), start.name());
    let m = if e == s { format!("{e} of another tag") } else { format!("{e}, not {s}") };
    Err((at, format!("this block ends in {m}")))
}
