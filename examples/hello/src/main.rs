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
    // A server keeps these for each thread, and clears `arena` for each request.
    let mut arena = Arena::new(); // the request and its reply
    let mut work = Arena::new(); // scratch space for the check and the encoder

    // Decode the JSON into the arena.
    let offset = json::decode(TYPE_USER, request, &mut arena)?;
    let user: UserRef = arena.ref_at(offset);

    // Check the rules of the schema.
    let mut broken = None;
    rules.check(&mut work, arena.get(user).0, &mut |violation| {
        broken = Some(format!("{}: {}", violation.path(), violation.message()));
        Ok(())
    }, Budget::Untrusted)?;
    if let Some(message) = broken {
        return Err(message.into());
    }

    // Build the reply. Allocate what a field points to, then set the field.
    let reply = arena.alloc::<Reply>()?;
    let greeting = format!("Hello, {}", arena.get(user).name());
    let greeting = arena.alloc_str(&greeting)?;
    arena.at(reply).set_greeting(greeting);

    let mut text = Vec::new();
    json::encode(&mut work, TYPE_REPLY, arena.get(reply).0, &mut text)?;
    Ok(String::from_utf8(text)?)
}

#[test]
fn greets() {
    let rules = Rules::new(TYPE_USER).unwrap();
    assert_eq!(greet(&rules, br#"{"name": "Ada"}"#).unwrap(), r#"{"greeting":"Hello, Ada"}"#);
    assert_eq!(greet(&rules, br#"{"name": ""}"#).unwrap_err().to_string(), "/name: value is required");
}
