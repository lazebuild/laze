//! Decodes a user from JSON, checks it, and encodes a reply. It is the program of laze's README.

#[allow(dead_code)]
mod hello;

use std::error::Error;

use hello::{Reply, UserRef, TYPE_REPLY, TYPE_USER};
use laze::values::Rules;
use laze::view::Arena;
use laze::{json, Budget};

fn main() -> Result<(), Box<dyn Error>> {
    let rules = Rules::new(TYPE_USER)?;
    let reply = greet(&rules, br#"{"name": "Ada"}"#)?;
    println!("{reply}"); // {"greeting":"Hello, Ada"}
    Ok(())
}

fn greet(rules: &Rules, request: &[u8]) -> Result<String, Box<dyn Error>> {
    // A server keeps these for each thread.
    let (mut input, mut out, mut work) = (Arena::new(), Arena::new(), Arena::new());

    // Decode the JSON into an arena.
    let offset = json::decode(TYPE_USER, request, &mut input)?;
    let user: UserRef = input.ref_at(offset);
    let user = input.get(user);

    // Check the rules of the schema.
    let mut broken = None;
    rules.check(&mut work, user.0, &mut |violation| {
        broken = Some(format!("{}: {}", violation.path(), violation.message()));
        Ok(())
    }, Budget::Untrusted)?;
    if let Some(message) = broken {
        return Err(message.into());
    }

    // Build the reply. Allocate what a field points to, then set the field.
    let reply = out.alloc::<Reply>()?;
    let greeting = out.alloc_str(&format!("Hello, {}", user.name()))?;
    out.at(reply).set_greeting(greeting);

    let mut text = Vec::new();
    json::encode(&mut work, TYPE_REPLY, out.get(reply).0, &mut text)?;
    Ok(String::from_utf8(text)?)
}

#[test]
fn greets() {
    let rules = Rules::new(TYPE_USER).unwrap();
    assert_eq!(greet(&rules, br#"{"name": "Ada"}"#).unwrap(), r#"{"greeting":"Hello, Ada"}"#);
    assert_eq!(greet(&rules, br#"{"name": ""}"#).unwrap_err().to_string(), "/name: value is required");
}
