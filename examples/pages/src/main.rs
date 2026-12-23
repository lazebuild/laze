//! Renders a reply as a web page, with the template `templates/home.tmpl`.

#[allow(dead_code)]
mod hello;
#[allow(dead_code)]
mod pages;

use std::error::Error;

use hello::Reply;
use laze::html::Report;
use laze::link::Call;
use laze::templates::{Instance, Set};
use laze::view::{Arena, View};
use pages::PagesClient;

/// The compiled templates, which `laze compile` writes.
static FILE: &[u8] = include_bytes!("../pages.laze");

fn main() -> Result<(), Box<dyn Error>> {
    print!("{}", render("Hello, <Ada>")?); // <h1>Hello, &lt;Ada&gt;</h1>
    Ok(())
}

fn render(greeting: &str) -> Result<String, Box<dyn Error>> {
    // Once, for each version of the templates.
    let set = Set::load(FILE, &[pages::PACKAGE])?;
    let instance = Instance::new(&set, &[])?;
    let export = instance.export("pages").expect("an export of the set's world");
    let pages = PagesClient::new(&export)?;

    // For each request.
    let (mut input, mut out) = (Arena::new(), Arena::new());
    let reply = input.alloc::<Reply>()?;
    let greeting = input.alloc_str(greeting)?;
    input.at(reply).set_greeting(greeting);

    let mut page = Vec::new();
    let mut reports = |v: View| {
        eprintln!("{}", Report(v));
        Ok(())
    };
    pages.home(input.get(reply), &mut page, &mut reports, &mut Call::new(&mut out))?;
    Ok(String::from_utf8(page)?)
}

#[test]
fn escapes() {
    assert_eq!(render("Hello, <Ada>").unwrap(), "<h1>Hello, &lt;Ada&gt;</h1>\n");
}
