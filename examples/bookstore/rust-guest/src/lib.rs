//! A guest of the world `guest`. It serves `bookstore` from the books of the host's `shelf`, and
//! denies access to the books of a restricted publisher.

use std::sync::LazyLock;

use bookstore::{Book, Code, GetBookRequest, GetBookResult, ShelfClient};
use laze::link::{Call, CallError};
use laze::view::{Arena, Family, Ref};

bookstore::export_guest!(Store);

static SHELF: LazyLock<ShelfClient<'static>> =
    LazyLock::new(|| ShelfClient::new(&IMPORT_SHELF).expect("the shelf that the world imports"));

struct Store;

impl bookstore::Bookstore for Store {
    fn get_book(&self, request: GetBookRequest<'_>, out: &mut Arena, result: Ref<GetBookResult<'static>>) -> Result<(), CallError> {
        let path = request.path().as_str();
        if path.starts_with("publishers/restricted/") {
            return fail(out, result, Code::PermissionDenied, &format!("no access to {path}"));
        }
        let mut arena = Arena::new();
        let mut call = Call::new(&mut arena);
        match SHELF.find(path, &mut call)?.get() {
            Some(book) => {
                let ok = out.at(result).set_ok().0.off();
                Ok(out.copy_at(ok, book)?)
            }
            None => fail(out, result, Code::NotFound, &format!("{path} not found")),
        }
    }
}

fn fail(out: &mut Arena, result: Ref<GetBookResult<'static>>, code: Code, message: &str) -> Result<(), CallError> {
    let message = out.alloc_str(message)?;
    let mut r = out.at(result);
    let mut e = r.set_error();
    e.set_code(code);
    e.set_message(message);
    Ok(())
}
