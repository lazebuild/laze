#[allow(dead_code)]
mod common;

use common::tree::{parse, parse_depth, MAX_DEPTH};

#[test]
fn accepts() {
    for (text, want) in [
        (" {\"a\" : [1, -0.5e+3, true, null]}\r\n\t", r#"{"a":[1,-0.5e+3,true,null]}"#),
        (r#""\u00e9\ud83d\ude00\/""#, "\"\u{e9}\u{1F600}/\""),
        ("\"\\u001f\"", "\"\\u001f\""),
    ] {
        assert_eq!(parse(text.as_bytes()).map(|v| v.to_string()), Ok(want.to_string()), "{text}");
    }
}

#[test]
fn rejects() {
    for text in [
        "",
        "{} {}",
        "{}x",
        "{\"a\":1,\"a\":2}",
        "{\"a\":1,\"\\u0061\":2}",
        "{\"a\":1,}",
        r#""\ud800""#,
        r#""\udc00\ud800\udc00""#,
        r#""\ud800\u0041""#,
        "[1,]",
        "01",
        "1.",
        ".5",
        "1e",
        "+1",
        "\"\t\"",
        "\"\\x\"",
        "\"\\u12\"",
        "\u{feff}{}",
        "\u{a0}{}",
        "nul",
        "NaN",
    ] {
        assert!(parse(text.as_bytes()).is_err(), "{text:?}");
    }
    assert!(parse(b"\"\xff\"").is_err());
}

#[test]
fn depth() {
    let nest = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
    assert!(parse(nest(MAX_DEPTH).as_bytes()).is_ok());
    assert!(parse(nest(MAX_DEPTH + 1).as_bytes()).is_err());
    let objects = |n: usize| format!("{}1{}", r#"{"a":"#.repeat(n), "}".repeat(n));
    assert!(parse(objects(MAX_DEPTH).as_bytes()).is_ok());
    assert!(parse(objects(MAX_DEPTH + 1).as_bytes()).is_err());
    assert!(parse_depth(nest(3).as_bytes(), 3).is_ok());
    assert!(parse_depth(nest(4).as_bytes(), 3).is_err());
}

#[test]
fn equality_ignores_key_order() {
    let a = parse(br#"{"x":1,"y":{"p":[1,2],"q":null}}"#).unwrap();
    let b = parse(br#"{"y":{"q":null,"p":[1,2]},"x":1}"#).unwrap();
    let c = parse(br#"{"y":{"q":null,"p":[2,1]},"x":1}"#).unwrap();
    assert_eq!(a, b);
    assert_ne!(a, c);
}
