//! The values that pass between a host and an expression. A host gives a [`Value`], and reads a
//! [`ValueRef`]. A host function writes its result to an [`Out`].

use crate::Type;
use alloc::borrow::Cow;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::vec;
use core::fmt;

pub use crate::machine::out::Out;
pub use crate::machine::views::{ListRef, ValueRef};

/// Why a host function failed, as a message for a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostError(pub String);

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::error::Error for HostError {}

/// The value of a variable of an expression.
pub enum Value<'a> {
    Bool(bool),
    /// A signed integer of any size.
    Int(i64),
    String(Cow<'a, str>),
    List(Vec<Value<'a>>),
    /// The entries of a map, in any order. A key may not repeat.
    Map(Vec<(Value<'a>, Value<'a>)>),
    Optional(Option<Box<Value<'a>>>),
    /// The value of a schema type at an offset in the memory of the evaluation (`spec/template.md`
    /// Types).
    Memory(Type<'a>, u32),
}

impl Drop for Value<'_> {
    fn drop(&mut self) {
        let mut left = Vec::new();
        self.take(&mut left);
        while let Some(mut v) = left.pop() {
            v.take(&mut left);
        }
    }
}

impl Clone for Value<'_> {
    fn clone(&self) -> Self {
        enum Task<'v, 'a> {
            Copy(&'v Value<'a>),
            List(usize),
            Map(usize),
            Optional,
        }
        let mut work = vec![Task::Copy(self)];
        let mut done: Vec<Value> = Vec::new();
        while let Some(t) = work.pop() {
            let v = match t {
                Task::Copy(Value::List(vs)) => {
                    work.push(Task::List(vs.len()));
                    work.extend(vs.iter().rev().map(Task::Copy));
                    continue;
                }
                Task::Copy(Value::Map(es)) => {
                    work.push(Task::Map(es.len()));
                    work.extend(es.iter().rev().flat_map(|(k, v)| [Task::Copy(v), Task::Copy(k)]));
                    continue;
                }
                Task::Copy(Value::Optional(Some(v))) => {
                    work.extend([Task::Optional, Task::Copy(v)]);
                    continue;
                }
                Task::Copy(v) => match v {
                    &Value::Bool(b) => Value::Bool(b),
                    &Value::Int(i) => Value::Int(i),
                    Value::String(s) => Value::String(s.clone()),
                    &Value::Memory(t, off) => Value::Memory(t, off),
                    Value::Optional(None) => Value::Optional(None),
                    Value::List(_) | Value::Map(_) | Value::Optional(Some(_)) => unreachable!("copied above"),
                },
                Task::List(n) => Value::List(done.split_off(done.len() - n)),
                Task::Map(n) => {
                    let mut kvs = done.split_off(done.len() - 2 * n).into_iter();
                    Value::Map(core::iter::from_fn(|| Some((kvs.next()?, kvs.next()?))).collect())
                }
                Task::Optional => Value::Optional(Some(Box::new(done.pop().expect("a copy")))),
            };
            done.push(v);
        }
        done.pop().expect("the copy")
    }
}

impl<'a> Value<'a> {
    fn take(&mut self, left: &mut Vec<Value<'a>>) {
        let nests = |v: &Value| matches!(v, Value::List(_) | Value::Map(_) | Value::Optional(Some(_)));
        match self {
            Value::Optional(v) => left.extend(v.take().map(|v| *v).filter(nests)),
            Value::List(vs) => left.extend(vs.drain(..).filter(nests)),
            Value::Map(es) => left.extend(es.drain(..).flat_map(|(k, v)| [k, v]).filter(nests)),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clone_deep() {
        let mut v = Value::Int(7);
        for i in 0..1 << 18 {
            v = match i % 3 {
                0 => Value::List(vec![Value::Bool(false), v]),
                1 => Value::Map(vec![(Value::Bool(true), v)]),
                _ => Value::Optional(Some(Box::new(v))),
            };
        }
        let c = v.clone();
        drop(v);
        let (mut at, mut depth) = (&c, 0);
        loop {
            at = match at {
                Value::List(vs) if matches!(vs[0], Value::Bool(false)) => &vs[1],
                Value::Map(es) if matches!(es[0].0, Value::Bool(true)) => &es[0].1,
                Value::Optional(Some(v)) => v,
                Value::Int(7) => break,
                _ => panic!("a different value at depth {depth}"),
            };
            depth += 1;
        }
        assert_eq!(depth, 1 << 18);
    }
}
