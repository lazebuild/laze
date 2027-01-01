//! Reads bookstore requests from stdin as JSON lines, sends each to every wasm guest named on the
//! command line, and prints the results as JSON. The host has the books. A guest reads them through
//! the interface `shelf`.

mod wasmhost;

use std::io::BufRead;

use anyhow::{anyhow, Result};
use bookstore::{BookRef, BookstoreClient, GetBookRequestRef, Shelf, INTERFACE_BOOKSTORE, TYPE_GET_BOOK_REQUEST, TYPE_GET_BOOK_RESULT};
use laze::{json, Budget};
use laze::link::{Call, CallError, Implementation, Refused};
use laze::values::{CheckError, Rules};
use laze::view::{Arena, Family, Opt, Ref, View};

fn main() -> Result<()> {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        return Err(anyhow!("usage: rust-host guest.wasm... < requests.jsonl"));
    }
    let engine = wasmtime::Engine::default();
    let shelf = shelf();
    let mut guests = Vec::new();
    for p in &paths {
        let name = std::path::Path::new(p).file_name().unwrap().to_string_lossy().into_owned();
        guests.push((name, instantiate(&engine, p, shelf)?));
    }
    let exports = guests.iter().map(|(_, g)| g.export(INTERFACE_BOOKSTORE)).collect::<Result<Vec<_>>>()?;
    let clients = exports.iter().map(|e| BookstoreClient::new(e)).collect::<Result<Vec<_>, _>>()?;
    let rules = Rules::new(TYPE_GET_BOOK_REQUEST)?;
    let mut work = Arena::with_max(1 << 20);
    let mut out = Arena::new();

    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let mut a = Arena::new();
        let off =
            json::decode(TYPE_GET_BOOK_REQUEST, line.as_bytes(), &mut a).map_err(|e| anyhow!("{line}: {}", e.code.name()))?;
        let checked = rules.check(&mut work, View::new(a.as_bytes(), off), &mut |v| {
            println!("{line} -> {}", v.message());
            Err(Refused)
        }, Budget::Untrusted);
        match checked {
            Err(e @ CheckError::Limit { .. }) => {
                println!("{line} -> {e}");
                continue;
            }
            Err(CheckError::Refused) => continue,
            Err(e) => return Err(anyhow!("{line}: {e:?}")),
            Ok(_) => {}
        }
        let req: GetBookRequestRef = a.ref_at(off);
        let req = a.get(req);
        for ((name, _), client) in guests.iter().zip(&clients) {
            let mut call = Call::new(&mut out);
            let res = client.get_book(req, &mut call).map_err(|e| anyhow!("{name}: {e}"))?;
            let mut text = Vec::new();
            json::encode(&mut work, TYPE_GET_BOOK_RESULT, res.0, &mut text).map_err(|e| anyhow!("{}", e.code.name()))?;
            println!("{line} -> {name}: {}", String::from_utf8(text)?);
        }
    }
    Ok(())
}

fn instantiate(engine: &wasmtime::Engine, path: &str, shelf: &'static dyn Implementation) -> Result<wasmhost::Instance> {
    let wasm = std::fs::read(path).map_err(|e| anyhow!("{path}: {e}"))?;
    wasmhost::Instance::instantiate(engine, &wasm, &[shelf]).map_err(|e| anyhow!("{path}: {e}"))
}

struct Books {
    arena: Arena,
    books: Vec<BookRef>,
}

impl Shelf for Books {
    fn find(&self, path: &str, out: &mut Arena, result: Ref<Opt<'static, bookstore::Book<'static>>>) -> Result<(), CallError> {
        if let Some(b) = self.books.iter().map(|&b| self.arena.get(b)).find(|b| b.path().as_str() == path) {
            let found = out.at(result).insert().0.off();
            out.copy_at(found, b)?;
        }
        Ok(())
    }
}

fn shelf() -> &'static dyn Implementation {
    let mut a = Arena::new();
    let b: BookRef = a.alloc().unwrap();
    let path = a.alloc_str("publishers/lazebuild/books/good-omens").unwrap();
    let isbn = a.alloc_strs(&["978-0060853983"]).unwrap();
    let authors = a.alloc_list::<bookstore::Author>(2).unwrap();
    for (i, (given, family)) in (0..).zip([("Terry", "Pratchett"), ("Neil", "Gaiman")]) {
        let (given, family) = (a.alloc_str(given).unwrap(), a.alloc_str(family).unwrap());
        let mut au = a.at(authors.at(i));
        au.set_given_name(given);
        au.set_family_name(family);
    }
    let mut book = a.at(b);
    book.set_path(path);
    book.set_isbn(isbn);
    book.set_price(1099);
    book.set_published(true);
    book.set_edition(1);
    book.set_author(authors);
    let books: &'static Books = Box::leak(Box::new(Books { arena: a, books: vec![b] }));
    Box::leak(Box::new(bookstore::implement_shelf(books)))
}

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../../../crates/laze/tests/common/tree.rs"]
mod tree;

#[cfg(test)]
mod tests;
