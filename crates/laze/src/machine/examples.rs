use crate::common;
use laze::cel::Env;
use laze::machine::{Limits, Spent};
use laze::formats::program::{Builtin, Opcode};
use laze::view::Arena;

const SCHEMA: &str = r#"{"$schema":"laze:schema","$package":"example:case",
    "text":"string",
    "bytes":{"$type":"list","of":"u8"},
    "names":{"$type":"list","of":"string"},
    "person":{"$type":"record","name":"string","nick":{"$type":"option","of":"string"}}
}"#;

fn listing(code: &[u8]) -> String {
    let p = laze::formats::program::Program::open(code, &mut crate::view::Arena::new()).unwrap();
    let words: Vec<u32> = p.funcs().get(0).code().iter().collect();
    let mut out = String::new();
    let mut pc = 0;
    while pc < words.len() {
        let (op, a) = (Opcode::from_disc(words[pc] & 0xff).unwrap(), words[pc] >> 8);
        let mut line = format!("{pc} {}", op.name());
        use Opcode::*;
        match op {
            Ret | AndJoin | OrJoin | None | ChainEnd | NoneFalse | ListNew | ListPush | ListPushOpt | MapPut | MapPutOpt | MapSeal => {}
            Call => line += &format!(" {}", Builtin::from_disc(a).unwrap().name()),
            Eq | Ne | Lt | Le | Gt | Ge | Add | Sub | Mul | Div | Mod | Neg | Not | In => line += &format!(" {a:#04x}"),
            IterNext | IterLists | Sel | Index if a & 1 << 23 != 0 => {
                line += &format!(" {} {}", a & !(1 << 23), if op == IterNext { "pair" } else if op == IterLists { "ne" } else { "opt" })
            }
            _ => line += &format!(" {a}"),
        }
        for w in &words[pc + 1..pc + 1 + super::words(op, words[pc] >> 8).1] {
            line += &format!(", {w}");
        }
        out += &line;
        out.push('\n');
        pc += 1 + super::words(op, words[pc] >> 8).1;
    }
    out
}

fn example(ty: &str, input: &str, expr: &str, code: &str, steps: u64, bytes: u64) {
    let l = common::loader::link(SCHEMA.as_bytes());
    let mut env = Env::new(l);
    env.declare_strings();
    let t = l.get(ty).unwrap();
    let mut a = Arena::new();
    let off = laze::json::decode(l.get(ty).unwrap(), input.as_bytes(), &mut a).unwrap();
    let p = env.compile(t, expr).unwrap();
    let got = listing(&p.code);
    let (_, spent) = env.eval_at(&mut Arena::new(), &p, a.as_bytes(), off, Limits { steps: u64::MAX, bytes: Limits::MAX_BYTES, output: 0, depth: 0 }).unwrap();
    let want: String = code.lines().map(|l| format!("{}\n", l.trim())).collect();
    assert_eq!(got, want, "{expr}");
    assert_eq!(spent, Spent { steps, bytes }, "{expr}");
}

#[test]
fn examples() {
    example(
        "text",
        r#""publishers/1/books/2""#,
        "this.startsWith('publishers/') && this.contains('/books/')",
        "\
            0 load 0
            1 const 0
            2 call startsWith
            3 andLeft 8
            4 load 0
            5 const 1
            6 call contains
            7 andJoin
            8 ret
",
        11,
        0,
    );
    example(
        "bytes",
        "[1,2,3]",
        "this.all(x, x > 0u)",
        "\
            0 load 0
            1 iterInit 1, 13
            3 const 0
            4 store 4
            5 iterNext 1, 12
            7 load 3
            8 const 1
            9 gt 0x33
            10 allJoin 1, 5
            12 load 4
            13 ret
",
        22,
        0,
    );
    example(
        "names",
        r#"["abc","de"]"#,
        "this.map(s, s + s)",
        "\
            0 load 0
            1 iterInit 1, 19
            3 listNew
            4 store 4
            5 iterNext 1, 18
            7 load 4
            8 exitIfError 0, 16
            10 store 4
            11 load 3
            12 load 3
            13 add 0x55
            14 pushAcc 1, 5
            16 store 4
            17 jump 5
            18 load 4
            19 ret
",
        27,
        50,
    );
    example(
        "text",
        r#""a,bb,""#,
        "this.split(',')",
        "\
            0 load 0
            1 const 0
            2 call split
            3 ret
",
        9,
        59,
    );
    example(
        "names",
        r#"["abc","de"]"#,
        "this.join('-')",
        "\
            0 load 0
            1 const 0
            2 call joinSep
            3 ret
",
        8,
        14,
    );
    example(
        "text",
        r#""aaab""#,
        "this.matches('^a+b$')",
        "\
            0 load 0
            1 matches 0
            2 ret
",
        38,
        0,
    );
    example(
        "bytes",
        "[1,2,3]",
        "3u in this",
        "\
            0 const 2
            1 load 0
            2 iterList 1, 15
            4 store 4
            5 iterNext 1, 13
            7 load 4
            8 load 3
            9 eq 0x33
            10 jumpUnlessTrue 5
            11 const 0
            12 jump 16
            13 const 1
            14 jump 16
            15 in 0x63
            16 ret
",
        22,
        0,
    );
    example(
        "bytes",
        "[1,2,3]",
        "this == [1u, 2u, 3u]",
        "\
            0 load 0
            1 listNew
            2 const 2
            3 listPush
            4 const 3
            5 listPush
            6 const 4
            7 listPush
            8 iterLists 1, 21, 22
            11 iterNext 1 pair, 19
            13 load 3
            14 load 5
            15 eq 0x33
            16 jumpUnlessFalse 11
            17 const 0
            18 jump 22
            19 const 1
            20 jump 22
            21 eq 0x66
            22 ret
",
        28,
        32,
    );
    example(
        "text",
        r#""x""#,
        "{'b': this, 'a': 1}",
        "\
            0 mapNew 2
            1 load 0
            2 mapPutAt 1, 0
            4 const 2
            5 mapPutAt 0, 1
            7 ret
",
        6,
        40,
    );
    example(
        "text",
        r#""x""#,
        "{this: 1, 'a': 2}",
        "\
            0 mapNew 0
            1 load 0
            2 const 0
            3 mapPut
            4 const 1
            5 const 2
            6 mapPut
            7 mapSeal
            8 ret
",
        12,
        40,
    );
    example(
        "person",
        r#"{"name":"Ann"}"#,
        "this.nick.orValue(this.name)",
        "\
            0 load 0
            1 sel 0, 3
            3 optOrValue 7
            4 load 0
            5 sel 1, 7
            7 ret
",
        6,
        0,
    );
    example(
        "person",
        r#"{"name":"Ann"}"#,
        "this.name + '!' == 'Ann!'",
        "\
            0 load 0
            1 sel 0, 3
            3 exitIfError 0, 7
            5 const 0
            6 add 0x55
            7 exitIfError 0, 11
            9 const 1
            10 eq 0x55
            11 ret
",
        12,
        12,
    );
    example(
        "bytes",
        "[1,2,3]",
        "this.filter(x, x != 2u)",
        "\
            0 load 0
            1 iterInit 1, 22
            3 listNew
            4 store 4
            5 iterNext 1, 21
            7 load 3
            8 const 0
            9 ne 0x33
            10 branch 5, 19
            12 load 4
            13 exitIfError 0, 19
            15 store 4
            16 load 3
            17 pushAcc 1, 5
            19 store 4
            20 jump 5
            21 load 4
            22 ret
",
        32,
        24,
    );
}
