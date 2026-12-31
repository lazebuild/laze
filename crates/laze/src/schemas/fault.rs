use alloc::{format, string::String, string::ToString, vec::Vec};

use super::nodes::{parts, PartKey};
use super::Code;
use crate::formats::meta::{Schema, Type};

#[derive(Debug)]
pub(crate) struct Fault {
    pub code: Code,
    pub expr: u32,
    pub path: String,
    pub message: String,
}

impl Fault {
    pub fn new(code: Code, te: Type<'_>, path: &str) -> Fault {
        Fault { code, expr: te.0.off(), path: path.into(), message: String::new() }
    }

    pub fn at(code: Code, expr: u32) -> Fault {
        Fault { code, expr, path: String::new(), message: String::new() }
    }

    pub fn because(self, message: impl ToString) -> Fault {
        Fault { message: message.to_string(), ..self }
    }

    pub fn pointer(&self, doc: Schema<'_>) -> String {
        if self.expr == 0 {
            return self.path.clone();
        }
        let mut seen: Vec<(Type<'_>, usize, PartKey<'_>)> = Vec::new();
        seen.extend(doc.declarations().iter().map(|d| (d.value(), usize::MAX, PartKey::Name(d.key().as_str()))));
        let mut at = 0;
        while seen[at].0 .0.off() != self.expr {
            seen.extend(parts(seen[at].0).into_iter().map(|p| (p.te, at, p.key)));
            at += 1;
        }
        let mut path = Vec::new();
        while let Some((_, holder, key)) = seen.get(at) {
            path.push(match *key {
                PartKey::Key(k) => format!("/{k}"),
                PartKey::Item(i) => format!("/items/{i}"),
                PartKey::Name(n) => key_path(n),
                PartKey::Param(n) => format!("/params{}", key_path(n)),
            });
            at = *holder;
        }
        path.iter().rev().map(String::as_str).chain([self.path.as_str()]).collect()
    }
}

pub(super) fn key_path(key: &str) -> String {
    format!("/{}", key.replace('~', "~0").replace('/', "~1"))
}
