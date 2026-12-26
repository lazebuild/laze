#[path = "../../laze/benches/counting.rs"]
mod counting;

use counting::ALLOCS;
use laze::html::{Html, HtmlRef};
use laze::link::{Call, CallError};
use laze::view::{Arena, List, Ref, Str, View};
use laze_gencheck::catalog::{implement_catalog, Book, Catalog, CatalogClient, Format, TYPE_BOOK};
use laze_gencheck::trusted::{implement_store, Query, QueryRef, Store, StoreClient};

struct Shop;

impl Catalog for Shop {
    fn find(&self, title: &str, out: &mut Arena, result: Ref<Book<'static>>) -> Result<(), CallError> {
        if title != "Dune" {
            return Err(CallError::Failed("no such book".into()));
        }
        let title = out.alloc_str(title)?;
        let mut b = out.at(result);
        b.set_title(title);
        b.set_price(9);
        Ok(())
    }

    fn count(&self, format: Format, shelf: u32, in_stock: bool) -> Result<u32, CallError> {
        Ok(u32::from(format == Format::Paper && shelf & 1 == 1 && in_stock))
    }

    fn price(&self, book: Book<'_>) -> Result<u64, CallError> {
        Ok(u64::from(book.price()) * 100)
    }

    fn blurb(&self, _: Book<'_>, html: Html<'_>, out: &mut Arena, result: Ref<Html<'static>>) -> Result<(), CallError> {
        let html = HtmlRef::known_to_satisfy_contract(out.alloc_str(html.as_str())?);
        out.at(result).set(html);
        Ok(())
    }

    fn cover(&self, data: &[u8], out: &mut Arena, result: Ref<List<'static, u8>>) -> Result<(), CallError> {
        let data = out.alloc_slice(data)?;
        out.at(result).set(data);
        Ok(())
    }

    fn title(&self, book: Book<'_>, out: &mut Arena, result: Ref<Str<'static>>) -> Result<(), CallError> {
        let title = out.alloc_str(book.title().as_str())?;
        out.at(result).set(title);
        Ok(())
    }

    fn restock(&self) -> Result<(), CallError> {
        Ok(())
    }

    fn name(&self, out: &mut Arena, result: Ref<Str<'static>>) -> Result<(), CallError> {
        let name = out.alloc_str("Books")?;
        out.at(result).set(name);
        Ok(())
    }
}

#[test]
fn client_calls_host_code() {
    let shop = Shop;
    let implementation = implement_catalog(&shop);
    let client = CatalogClient::new(&implementation).unwrap();
    let (mut out, mut held) = (Arena::new(), Arena::new());
    let mut call = Call::new(&mut out);

    let found = client.find("Dune", &mut call).unwrap();
    let book = held.copy(call.out.get(found)).unwrap();
    let book = held.get(book);
    assert_eq!((book.title().as_str(), book.price()), ("Dune", 9));
    assert_eq!(client.price(book, &mut call), Ok(900));
    let title = client.title(book, &mut call).unwrap();
    let html = Html::known_to_satisfy_contract("<i>Dune</i>");
    let blurb = client.blurb(book, html, &mut call).unwrap();
    assert_eq!(client.count(Format::Paper, 1, true, &mut call), Ok(1));
    assert_eq!(client.count(Format::Ebook, 1, true, &mut call), Ok(0));
    let cover = client.cover(&[1, 2], &mut call).unwrap();
    assert_eq!(client.restock(&mut call), Ok(()));
    let name = client.name(&mut call).unwrap();
    let len = call.out.len();
    assert_eq!(client.find("Emma", &mut call).unwrap_err().code(), "call_failed");
    assert_eq!(call.out.len(), len);
    // The arena holds the results of all the calls.
    assert_eq!(call.out.get(found).title(), "Dune");
    assert_eq!(call.out.get(title), "Dune");
    assert_eq!(call.out.get(blurb), html);
    assert_eq!(call.out.get(cover).bytes(), [1, 2]);
    assert_eq!(call.out.get(name), "Books");

    let bad = Book(laze::view::View { mem: &[0xff; 16], off: 0 });
    assert_eq!(client.price(bad, &mut call).unwrap_err().code(), "call_failed");
    assert!(TYPE_BOOK.validate(&mut Arena::new(), View { mem: held.as_bytes(), off: book.0.off }).is_ok());
}

impl Store for Shop {
    fn saved(&self, query: Query<'_>, out: &mut Arena, result: Ref<Query<'static>>) -> Result<(), CallError> {
        let query = QueryRef::known_to_satisfy_contract(out.alloc_str(query.as_str())?);
        out.at(result).set(query);
        Ok(())
    }
}

#[test]
fn a_package_declares_a_trusted_type() {
    let implementation = implement_store(&Shop);
    let client = StoreClient::new(&implementation).unwrap();
    let (mut out, mut held) = (Arena::new(), Arena::new());
    let mut call = Call::new(&mut out);
    let query = Query::known_to_satisfy_contract("SELECT 1");
    let saved = client.saved(query, &mut call).unwrap();
    let copy = held.copy(out.get(saved)).unwrap();
    assert_eq!(held.get(copy), query);
}

#[test]
fn warm_call_allocates_nothing() {
    let shop = Shop;
    let implementation = implement_catalog(&shop);
    let client = CatalogClient::new(&implementation).unwrap();
    let (mut out, mut held) = (Arena::new(), Arena::new());
    let mut call = Call::new(&mut out);
    let book = client.find("Dune", &mut call).unwrap();
    let book = held.copy(call.out.get(book)).unwrap();
    let book = held.get(book);
    let html = Html::known_to_satisfy_contract("<i>Dune</i>");
    let mut pass = || {
        call.out.clear();
        client.find("Dune", &mut call).unwrap();
        client.price(book, &mut call).unwrap();
        client.title(book, &mut call).unwrap();
        client.blurb(book, html, &mut call).unwrap();
        client.count(Format::Paper, 1, true, &mut call).unwrap();
        client.cover(&[1, 2], &mut call).unwrap();
        client.name(&mut call).unwrap();
    };
    pass();
    let before = ALLOCS.get();
    pass();
    assert_eq!(ALLOCS.get() - before, 0);
}
