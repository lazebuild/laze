use crate::cel::infer::{Class, Infer, Type, TypeId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum StdFn {
    Cond,
    And,
    Or,
    Not,
    NotStrictlyFalse,
    Eq,
    Ne,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Neg,
    Lt,
    Le,
    Gt,
    Ge,
    Index,
    OptIndex,
    In,
    Size,
    Bool,
    Int,
    Uint,
    Double,
    String,
    Contains,
    StartsWith,
    EndsWith,
    Matches,
    OptOf,
    OptOfNonZero,
    OptNone,
    Value,
    HasValue,
    OptOr,
    OptOrValue,
    CharAt,
    IndexOf,
    LastIndexOf,
    LowerAscii,
    UpperAscii,
    Trim,
    Replace,
    Split,
    Substring,
    Join,
    Quote,
}

impl StdFn {
    pub(crate) fn find(strings: bool, name: &str) -> Option<StdFn> {
        FUNCTIONS.iter().find(|f| (strings || !f.strings) && f.name == name).map(|f| f.id)
    }

    pub(crate) fn name(self) -> &'static str {
        FUNCTIONS[self as usize].name
    }

    /// The overloads. At most one matches arguments whose classes are known.
    pub(crate) fn overloads(self) -> &'static [Overload] {
        FUNCTIONS[self as usize].overloads
    }
}

pub(crate) struct Overload {
    pub(crate) method: bool,
    pub(crate) params: &'static [TypePattern],
    pub(crate) result: TypePattern,
}

#[derive(Clone, Copy)]
pub(crate) enum TypePattern {
    Bool,
    Int,
    Uint,
    Double,
    String,
    A,
    B,
    List,
    Strings,
    Map,
    OptA,
    OptB,
    OptList,
    OptMap,
}

impl TypePattern {
    /// Whether a value of type `t` may match by its class. An option matches by the class of its
    /// payload, and a list of strings by that of its element. A `Var` may match any pattern, and
    /// `any` and `?` match only `A` and `B`.
    pub(crate) fn admits(self, infer: &Infer<'_>, t: TypeId) -> bool {
        let c = infer.types.class(infer.head(t));
        let part = |want: Class| match infer.get(t) {
            Type::Option(p) | Type::List(p) => {
                let c = infer.types.class(infer.head(p));
                c == Class::Var || c == want
            }
            _ => false,
        };
        c == Class::Var
            || match self {
                TypePattern::A | TypePattern::B => true,
                TypePattern::Bool => c == Class::Bool,
                TypePattern::Int => c == Class::Int,
                TypePattern::Uint => c == Class::Uint,
                TypePattern::Double => c == Class::Double,
                TypePattern::String => c == Class::String,
                TypePattern::List => c == Class::List,
                TypePattern::Strings => c == Class::List && part(Class::String),
                TypePattern::Map => c == Class::Map,
                TypePattern::OptA | TypePattern::OptB => c == Class::Option,
                TypePattern::OptList => c == Class::Option && part(Class::List),
                TypePattern::OptMap => c == Class::Option && part(Class::Map),
            }
    }
}

struct Function {
    id: StdFn,
    name: &'static str,
    strings: bool,
    overloads: &'static [Overload],
}

const fn std(id: StdFn, name: &'static str, overloads: &'static [Overload]) -> Function {
    Function { id, name, strings: false, overloads }
}

const fn ext(id: StdFn, name: &'static str, overloads: &'static [Overload]) -> Function {
    Function { id, name, strings: true, overloads }
}

const fn f(params: &'static [TypePattern], result: TypePattern) -> Overload {
    Overload { method: false, params, result }
}

const fn m(params: &'static [TypePattern], result: TypePattern) -> Overload {
    Overload { method: true, params, result }
}

const FUNCTIONS: [Function; StdFn::Quote as usize + 1] = {
    use TypePattern::*;
    const EQUALITY: &[Overload] = &[f(&[A, A], Bool)];
    const PRODUCT: &[Overload] = &[f(&[Double, Double], Double), f(&[Int, Int], Int), f(&[Uint, Uint], Uint)];
    const ORDER: &[Overload] = &[
        f(&[Bool, Bool], Bool),
        f(&[Int, Int], Bool),
        f(&[Int, Double], Bool),
        f(&[Int, Uint], Bool),
        f(&[Uint, Uint], Bool),
        f(&[Uint, Double], Bool),
        f(&[Uint, Int], Bool),
        f(&[Double, Double], Bool),
        f(&[Double, Int], Bool),
        f(&[Double, Uint], Bool),
        f(&[String, String], Bool),
    ];
    const SEARCH: &[Overload] = &[m(&[String, String], Bool)];
    const OPTIONAL: &[Overload] = &[f(&[A], OptA)];
    const FIND: &[Overload] = &[m(&[String, String], Int), m(&[String, String, Int], Int)];
    const TEXT: &[Overload] = &[m(&[String], String)];
    [
        std(StdFn::Cond, "_?_:_", &[f(&[Bool, A, A], A)]),
        std(StdFn::And, "_&&_", &[]),
        std(StdFn::Or, "_||_", &[]),
        std(StdFn::Not, "!_", &[f(&[Bool], Bool)]),
        std(StdFn::NotStrictlyFalse, "@not_strictly_false", &[f(&[Bool], Bool)]),
        std(StdFn::Eq, "_==_", EQUALITY),
        std(StdFn::Ne, "_!=_", EQUALITY),
        std(
            StdFn::Add,
            "_+_",
            &[
                f(&[Double, Double], Double),
                f(&[Int, Int], Int),
                f(&[List, List], List),
                f(&[String, String], String),
                f(&[Uint, Uint], Uint),
            ],
        ),
        std(
            StdFn::Sub,
            "_-_",
            &[
                f(&[Double, Double], Double),
                f(&[Int, Int], Int),
                f(&[Uint, Uint], Uint),
            ],
        ),
        std(StdFn::Mul, "_*_", PRODUCT),
        std(StdFn::Div, "_/_", PRODUCT),
        std(StdFn::Mod, "_%_", &[f(&[Int, Int], Int), f(&[Uint, Uint], Uint)]),
        std(StdFn::Neg, "-_", &[f(&[Double], Double), f(&[Int], Int)]),
        std(StdFn::Lt, "_<_", ORDER),
        std(StdFn::Le, "_<=_", ORDER),
        std(StdFn::Gt, "_>_", ORDER),
        std(StdFn::Ge, "_>=_", ORDER),
        std(
            StdFn::Index,
            "_[_]",
            &[f(&[List, Int], A), f(&[Map, A], B), f(&[OptList, Int], OptA), f(&[OptMap, A], OptB)],
        ),
        std(
            StdFn::OptIndex,
            "_[?_]",
            &[f(&[List, Int], OptA), f(&[OptList, Int], OptA), f(&[Map, A], OptB), f(&[OptMap, A], OptB)],
        ),
        std(StdFn::In, "@in", &[f(&[A, List], Bool), f(&[A, Map], Bool)]),
        std(
            StdFn::Size,
            "size",
            &[
                f(&[List], Int),
                m(&[List], Int),
                f(&[Map], Int),
                m(&[Map], Int),
                f(&[String], Int),
                m(&[String], Int),
            ],
        ),
        std(StdFn::Bool, "bool", &[f(&[String], Bool)]),
        std(
            StdFn::Int,
            "int",
            &[
                f(&[Int], Int),
                f(&[Double], Int),
                f(&[String], Int),
                f(&[Uint], Int),
            ],
        ),
        std(StdFn::Uint, "uint", &[f(&[Uint], Uint), f(&[Double], Uint), f(&[Int], Uint), f(&[String], Uint)]),
        std(
            StdFn::Double,
            "double",
            &[f(&[Double], Double), f(&[Int], Double), f(&[String], Double), f(&[Uint], Double)],
        ),
        std(
            StdFn::String,
            "string",
            &[
                f(&[String], String),
                f(&[Double], String),
                f(&[Int], String),
                f(&[Uint], String),
            ],
        ),
        std(StdFn::Contains, "contains", SEARCH),
        std(StdFn::StartsWith, "startsWith", SEARCH),
        std(StdFn::EndsWith, "endsWith", SEARCH),
        std(StdFn::Matches, "matches", &[f(&[String, String], Bool), m(&[String, String], Bool)]),
        std(StdFn::OptOf, "optional.of", OPTIONAL),
        std(StdFn::OptOfNonZero, "optional.ofNonZeroValue", OPTIONAL),
        std(StdFn::OptNone, "optional.none", &[f(&[], OptA)]),
        std(StdFn::Value, "value", &[m(&[OptA], A)]),
        std(StdFn::HasValue, "hasValue", &[m(&[OptA], Bool)]),
        std(StdFn::OptOr, "or", &[m(&[OptA, OptA], OptA)]),
        std(StdFn::OptOrValue, "orValue", &[m(&[OptA, A], A)]),
        ext(StdFn::CharAt, "charAt", &[m(&[String, Int], String)]),
        ext(StdFn::IndexOf, "indexOf", FIND),
        ext(StdFn::LastIndexOf, "lastIndexOf", FIND),
        ext(StdFn::LowerAscii, "lowerAscii", TEXT),
        ext(StdFn::UpperAscii, "upperAscii", TEXT),
        ext(StdFn::Trim, "trim", TEXT),
        ext(
            StdFn::Replace,
            "replace",
            &[m(&[String, String, String], String), m(&[String, String, String, Int], String)],
        ),
        ext(StdFn::Split, "split", &[m(&[String, String], Strings), m(&[String, String, Int], Strings)]),
        ext(StdFn::Substring, "substring", &[m(&[String, Int], String), m(&[String, Int, Int], String)]),
        ext(StdFn::Join, "join", &[m(&[Strings], String), m(&[Strings, String], String)]),
        ext(StdFn::Quote, "strings.quote", &[f(&[String], String)]),
    ]
};

const _: () = {
    let mut i = 0;
    while i < FUNCTIONS.len() {
        assert!(FUNCTIONS[i].id as usize == i);
        i += 1;
    }
};
