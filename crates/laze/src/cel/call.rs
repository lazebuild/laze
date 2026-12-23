use crate::cel::ast::Lit;
use crate::cel::parse::{lex, Tok};
use crate::formats::meta::Kind;
use alloc::{string::String, vec::Vec};

pub(crate) fn is_camel_case(n: &str) -> bool {
    let b = n.as_bytes();
    b.first().is_some_and(u8::is_ascii_lowercase)
        && b.iter().all(u8::is_ascii_alphanumeric)
        && !b.windows(2).any(|w| w[0].is_ascii_uppercase() && w[1].is_ascii_uppercase())
}

pub(crate) type Call<'s> = (Option<String>, String, Vec<Vec<(Tok, &'s str)>>);

pub(crate) fn parse_call(src: &str) -> Option<Call<'_>> {
    let mut toks = Vec::new();
    let mut end = 0;
    for t in lex(src).ok()? {
        if !src.as_bytes()[end..t.start as usize].iter().all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0c)) {
            return None;
        }
        end = t.end as usize;
        toks.push((t.tok, &src[t.start as usize..end]));
    }
    let mut it = toks.into_iter().peekable();
    let ident = |t: Option<(Tok, &str)>| match t {
        Some((Tok::Ident(n), _)) if is_camel_case(&n) => Some(n),
        _ => None,
    };
    let mut name = ident(it.next())?;
    let mut alias = None;
    if it.next_if(|t| t.0 == Tok::Punct(".")).is_some() {
        alias = Some(core::mem::replace(&mut name, ident(it.next())?));
    }
    let mut args = Vec::new();
    if it.next_if(|t| t.0 == Tok::Punct("(")).is_some() {
        if it.peek().is_some_and(|t| t.0 == Tok::Punct(")")) {
            return None;
        }
        let mut arg = Vec::new();
        loop {
            match it.next() {
                Some((Tok::Punct(","), _)) => args.push(core::mem::take(&mut arg)),
                Some((Tok::Punct(")"), _)) => break args.push(arg),
                Some((Tok::Eof, _)) | None => return None,
                Some(t) => arg.push(t),
            }
        }
    }
    match it.next() {
        Some((Tok::Eof, _)) => Some((alias, name, args)),
        _ => None,
    }
}

pub(crate) fn arg_value(kind: Kind, arg: &[(Tok, &str)]) -> Option<Lit> {
    let (neg, lit) = match arg {
        [(Tok::Punct("-"), _), lit] => (true, lit),
        [lit] => (false, lit),
        _ => return None,
    };
    let int = |text: &str| {
        let t = text.trim_end_matches(['u', 'U']);
        let i = match t.strip_prefix("0x") {
            Some(h) => u64::from_str_radix(h, 16).ok()?,
            None => t.parse().ok()?,
        } as i128;
        Some(if neg { -i } else { i })
    };
    match (kind, lit) {
        (Kind::Bool, (Tok::True | Tok::False, _)) if !neg => Some(Lit::Bool(lit.0 == Tok::True)),
        (Kind::String, (Tok::Str(s), _)) if !neg => Some(Lit::String(s.clone())),
        (Kind::F32 | Kind::F64, (Tok::Int | Tok::Float, text)) => {
            let x = match lit.0 {
                Tok::Float => text.parse::<f64>().ok().map(|x| if neg { -x } else { x })?,
                _ => i64::try_from(int(text)?).ok()? as f64,
            };
            let x = if kind == Kind::F32 { x as f32 as f64 } else { x };
            x.is_finite().then_some(Lit::Double(x))
        }
        (_, (Tok::Int | Tok::Uint, text)) => {
            let (lo, hi): (i128, i128) = match kind {
                Kind::S8 => (i8::MIN.into(), i8::MAX.into()),
                Kind::S16 => (i16::MIN.into(), i16::MAX.into()),
                Kind::S32 => (i32::MIN.into(), i32::MAX.into()),
                Kind::S64 => (i64::MIN.into(), i64::MAX.into()),
                Kind::U8 => (0, u8::MAX.into()),
                Kind::U16 => (0, u16::MAX.into()),
                Kind::U32 => (0, u32::MAX.into()),
                Kind::U64 => (0, u64::MAX.into()),
                _ => return None,
            };
            let i = int(text).filter(|i| (lo..=hi).contains(i))?;
            Some(if lo < 0 { Lit::Int(i as i64) } else { Lit::Uint(i as u64) })
        }
        _ => None,
    }
}
