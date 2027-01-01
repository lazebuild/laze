use laze::html::{Html, HtmlRef, Url, UrlRef};
use laze::link::{Arg, ArgKind, Call, CallError, Implementation};
use laze::templates::Export;
use laze::view::{Arena, Str, View};
use laze::{Interface, Type, RESERVED};

use super::tree::Value;

pub type Answer<'a> = dyn Fn(&str, &mut [Arg<'_>], &mut Call<'_>) -> Result<u64, CallError> + Sync + 'a;

pub struct Host<'a> {
    pub interface: Interface<'a>,
    pub answer: Box<Answer<'a>>,
}

impl Implementation for Host<'_> {
    fn interface(&self) -> Interface<'_> {
        self.interface
    }

    fn call(&self, member: u32, args: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
        (self.answer)(self.interface.members().get(member).name().as_str(), args, call)
    }
}

pub fn give(t: Type<'_>, json: &str, call: &mut Call<'_>) -> Result<u64, CallError> {
    call.out.clear();
    let off = laze::json::decode(t, json.as_bytes(), call.out).map_err(|e| {
        let mut p = Vec::new();
        laze::json::decode_pointer(json.as_bytes(), e, &mut p);
        CallError::Failed(format!("{} at {:?}", e.code, String::from_utf8_lossy(&p)))
    })?;
    assert_eq!(off, RESERVED, "a result at RESERVED");
    let node = t.deref().node();
    if !node.kind().is_scalar() {
        return Ok(0);
    }
    let mut bits = [0; 8];
    bits[..node.size() as usize].copy_from_slice(&call.out.as_bytes()[RESERVED as usize..][..node.size() as usize]);
    Ok(u64::from_le_bytes(bits))
}

/// Makes a value of the trusted type `name` with the constructor that `v` names.
pub fn made(name: &str, v: &Value, out: &mut Arena) {
    let Value::Object(m) = v else { panic!("a constructor: {v:?}") };
    let [(c, Value::String(s))] = m.as_slice() else { panic!("a constructor: {v:?}") };
    out.clear();
    match (c.as_str(), name) {
        ("known", _) => {
            let r = out.alloc::<Str>().unwrap();
            let s = out.alloc_str(s).unwrap();
            out.at(r).set(s);
        }
        ("escape", "html") => {
            let r = out.alloc::<Html>().unwrap();
            let h = HtmlRef::escape(out, s).unwrap();
            out.at(r).set(h);
        }
        ("sanitize", "url") => {
            let r = out.alloc::<Url>().unwrap();
            let u = UrlRef::sanitize(out, s).unwrap();
            out.at(r).set(u);
        }
        _ => panic!("no constructor {c} of {name}"),
    }
}

/// The name of `t`, if it is a trusted type of `laze:html`.
pub fn trusted(t: Type<'_>) -> Option<&str> {
    t.trusted().filter(|&(p, _)| p == laze::html::NAME).map(|(_, n)| n)
}

pub fn hosts(imports: impl Iterator<Item = Interface<'static>>, answers: &Value) -> Vec<&'static dyn Implementation> {
    imports
        .map(|i| {
            let answers = answers.clone();
            let host = Host {
                interface: i,
                answer: Box::new(move |member, _, call| {
                    let key = format!("{}.{member}", i.name());
                    let v = answers.get(&key).ok_or_else(|| CallError::Failed(format!("no answer for {key}")))?;
                    let m = i.members().get(i.member(member).unwrap());
                    let t = i.at(m.type_().get().unwrap());
                    match trusted(t) {
                        Some(k) => {
                            made(k, v, call.out);
                            Ok(0)
                        }
                        None => give(t, &v.to_string(), call),
                    }
                }),
            };
            &*Box::leak(Box::new(host)) as &'static dyn Implementation
        })
        .collect()
}

enum Pending {
    Scalar(u64),
    Text(String),
    Bytes(Vec<u8>),
    Value(u32),
}

pub struct Args {
    pending: Vec<Pending>,
    arena: Arena,
}

impl Args {
    pub fn decode(export: &Export<'_>, member: u32, json: &[Value]) -> Result<Args, String> {
        let i = export.interface();
        let params = i.members().get(member).params();
        let mut arena = Arena::new();
        let mut pending = Vec::new();
        for (j, v) in json.iter().enumerate() {
            if j >= params.len() as usize {
                pending.push(Pending::Scalar(0));
                continue;
            }
            let t = i.at(params.get(j as u32).type_());
            let decode = |arena: &mut Arena| {
                let text = v.to_string();
                laze::json::decode(t, text.as_bytes(), arena).map_err(|e| {
                    let mut p = Vec::new();
                    laze::json::decode_pointer(text.as_bytes(), e, &mut p);
                    format!("argument {}: {} at {:?}", j + 1, e.code, String::from_utf8_lossy(&p))
                })
            };
            pending.push(match (t.arg_kind(), trusted(t), v) {
                (ArgKind::Text, Some(k), Value::Object(m)) => {
                    let k = match m[0].0.as_str() {
                        "escape" => "html",
                        "sanitize" => "url",
                        _ => k,
                    };
                    let mut a = Arena::new();
                    made(k, v, &mut a);
                    Pending::Text(a.get(a.ref_at::<Str>(RESERVED)).as_str().to_string())
                }
                (ArgKind::Text, _, Value::String(s)) => Pending::Text(s.clone()),
                (ArgKind::Bytes, _, Value::Array(xs)) => Pending::Bytes(xs.iter().map(|x| x.as_u64().unwrap() as u8).collect()),
                (ArgKind::Scalar, _, _) => {
                    let mut a = Arena::new();
                    decode(&mut a)?;
                    let n = t.deref().node().size() as usize;
                    let mut bits = [0; 8];
                    bits[..n].copy_from_slice(&a.as_bytes()[RESERVED as usize..][..n]);
                    Pending::Scalar(u64::from_le_bytes(bits))
                }
                _ => Pending::Value(decode(&mut arena)?),
            });
        }
        Ok(Args { pending, arena })
    }

    pub fn get(&self) -> Vec<Arg<'_>> {
        let mem = self.arena.as_bytes();
        self.pending
            .iter()
            .map(|p| match p {
                &Pending::Scalar(bits) => Arg::Scalar(bits),
                Pending::Text(s) => Arg::Text(s),
                Pending::Bytes(b) => Arg::Bytes(b),
                &Pending::Value(off) => Arg::Value(View::new(mem, off)),
            })
            .collect()
    }
}
