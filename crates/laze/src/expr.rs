use crate::formats::meta::{Doc, RuleList, Type, TypeCase};
use crate::view::{Opt, Str};

/// The JSON name of the rest field of a record, which holds the members that have no field of their
/// own.
#[cfg(feature = "runtime")]
pub(crate) const JSON_REST: &str = "...";

macro_rules! each_case {
    ($x:expr, $v:ident => $e:expr, $doc_only:expr, $rule:expr) => {
        match $x.case() {
            TypeCase::Bool($v)
            | TypeCase::S8($v)
            | TypeCase::U8($v)
            | TypeCase::S16($v)
            | TypeCase::U16($v)
            | TypeCase::S32($v)
            | TypeCase::U32($v)
            | TypeCase::S64($v)
            | TypeCase::U64($v)
            | TypeCase::F32($v)
            | TypeCase::F64($v)
            | TypeCase::Char($v)
            | TypeCase::String($v) => $e,
            TypeCase::List($v) => $e,
            TypeCase::Record($v) => $e,
            TypeCase::Tuple($v) => $e,
            TypeCase::Variant($v) => $e,
            TypeCase::Enum($v) => $e,
            TypeCase::Option($v) | TypeCase::Box($v) => $e,
            TypeCase::Result($v) => $e,
            TypeCase::Map($v) => $e,
            TypeCase::Flags($v) => $e,
            TypeCase::Reference($v) => $e,
            TypeCase::Trusted($v) => $doc_only,
            TypeCase::Sink($v) | TypeCase::Source($v) => $doc_only,
            TypeCase::Func($v) => $doc_only,
            TypeCase::Interface($v) => $doc_only,
            TypeCase::World($v) => $doc_only,
            TypeCase::Rule(_) => $rule,
        }
    };
}

impl<'a> Type<'a> {
    /// The `$rules` of the expression.
    pub fn rules(self) -> Option<RuleList<'a>> {
        each_case!(self, v => v.rules().get(), { _ = v; None }, None)
    }

    /// The `name` in the `$json` of the expression.
    pub fn json_name(self) -> Option<Str<'a>> {
        each_case!(self, v => v.json().get()?.name().get(), { _ = v; None }, None)
    }

    /// The `$doc` of the expression.
    pub fn doc(self) -> Option<Str<'a>> {
        self.doc_option()?.get()
    }

    pub(crate) fn doc_option(self) -> Option<Opt<'a, Doc<'a>>> {
        each_case!(self, v => Some(v.doc()), Some(v.doc()), None)
    }
}
