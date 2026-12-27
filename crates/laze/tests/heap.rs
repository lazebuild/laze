//! With a heap of its own, the runtime takes nothing from the global one, and memory that the heap
//! refuses is an error.

#[allow(dead_code)]
mod common;
#[path = "../benches/counting.rs"]
mod counting;

use std::alloc::{AllocError, Allocator, Layout, System};
use std::cell::Cell;
use std::ptr::NonNull;

use common::{schemas, sets};
use counting::ALLOCS;
use laze::link::{Arg, Call, CallError, Implementation, Refused};
use laze::templates::{Instance, Mode, RenderError, Set};
use laze::values::Rules;
use laze::view::{Arena, Str, View};
use laze::{Budget, Heap, Interface, Package, Schemas, Text};

thread_local! {
    /// The allocations that are left before [`Limited`] refuses.
    static LEFT: Cell<u64> = const { Cell::new(u64::MAX) };
}

struct Limited;

// SAFETY: every block is one of `System`.
unsafe impl Allocator for Limited {
    fn allocate(&self, l: Layout) -> Result<NonNull<[u8]>, AllocError> {
        LEFT.set(LEFT.get().checked_sub(1).ok_or(AllocError)?);
        System.allocate(l)
    }

    unsafe fn deallocate(&self, p: NonNull<u8>, l: Layout) {
        unsafe { System.deallocate(p, l) }
    }
}

const HEAP: Heap = &Limited;

const SHELF: &str = r#"{"$schema":"laze:schema","$package":"example:case",
  "book":{"$type":"record","title":{"$type":"string","$rules":[{"id":"titled","expression":"this != ''","message":"a book needs a title"}]},"year":"u16"},
  "shelf":{"$type":"record","books":{"$type":"list","of":"book"},"places":{"$type":"map","key":"string","value":"string"}}}"#;

const DECLS: &str = r#""catalogueOfEveryBookOnTheShelvesOfThisOldLibrary":{"$type":"interface",
  "name":"string",
  "note":{"$type":"func","params":{"title":"string"},"result":"string"}}"#;

const CATALOGUE: &str = "catalogueOfEveryBookOnTheShelvesOfThisOldLibrary";

const PAGE: &str = "{% define main %}<h1>{{ catalogueOfEveryBookOnTheShelvesOfThisOldLibrary.name }}</h1>
{% for b in shelf.books %}<p title=\"{{ b.title + ', a book' }}\">{{ b.title }} {{ b.year }} {{ catalogueOfEveryBookOnTheShelvesOfThisOldLibrary.note(b.title) }}</p>
{% end %}{{ shelf.places['a key that no shelf of any library has ever had'] }}{% end %}";

const JSON: &str = r#"{"books":[{"title":"Dune","year":1965},{"title":"","year":1970}],"places":{"a key that no shelf of any library has ever had":"here"}}"#;

struct Catalogue(Interface<'static>);

impl Implementation for Catalogue {
    fn interface(&self) -> Interface<'_> {
        self.0
    }

    fn call(&self, member: u32, args: &mut [Arg<'_>], call: &mut Call<'_>) -> Result<u64, CallError> {
        let text = if member == 0 { "The catalogue" } else { args[0].text()? };
        let heap = call.out.heap();
        if text == "Ulysses" {
            return Err(CallError::Failed(Text::new_in(format_args!("no note for {text}, which this library has never held"), heap)));
        }
        let r = call.out.alloc::<Str>()?;
        let s = call.out.alloc_str(text)?;
        call.out.at(r).set(s);
        Ok(r.off().into())
    }
}

struct Library {
    package: Package<'static>,
    all: Vec<Package<'static>>,
    file: Vec<u8>,
    catalogue: Catalogue,
}

fn library() -> Library {
    let page = sets::main_with(&[("shelf", "c.shelf")], "html.html");
    let package = sets::package(SHELF, DECLS, &[CATALOGUE], &page);
    let file = sets::compile(Mode::Html, package, &[("page.tmpl", PAGE)]).unwrap();
    let mut all = Vec::new();
    schemas::add(package, &mut all);
    Library { package, all, file, catalogue: Catalogue(package.interface(CATALOGUE).unwrap()) }
}

/// Why a [`Library::request`] failed.
#[derive(Debug)]
enum Failure {
    Heap,
    Json,
    Render(RenderError),
}

fn refused<E>(_: E) -> Failure {
    Failure::Heap
}

impl Library {
    /// Loads everything on [`HEAP`]. Then decodes `json`, checks it, encodes it and renders it.
    /// Returns the violations, and the length of the page.
    fn request(&self, json: &str) -> Result<(u32, usize), Failure> {
        let schemas = Schemas::new_in(self.package.import(0).schemas(), HEAP).map_err(refused)?;
        let shelf = schemas.get("example:case#shelf").unwrap();
        let rules = Rules::new_in(shelf, HEAP).map_err(refused)?;
        let set = Set::load_in(&self.file, &self.all, HEAP).map_err(refused)?;
        let page = Instance::new_in(&set, &[&self.catalogue], HEAP).map_err(refused)?;
        let page = page.export("page").unwrap();

        let mut arena = Arena::new_in(HEAP).map_err(refused)?;
        let off = laze::json::decode(shelf, json.as_bytes(), &mut arena).map_err(|e| {
            let at = Text::new_in(laze::json::decode_pointer(json.as_bytes(), e), HEAP);
            if at.as_str() == "/books/0/year" { Failure::Json } else { Failure::Heap }
        })?;
        let mut work = Arena::new_in(HEAP).map_err(refused)?;
        let value = View { mem: arena.as_bytes(), off };
        let mut found = 0;
        rules.check(&mut work, value, &mut |v| {
            found += Text::new_in(v, HEAP).contains("a book needs a title") as u32;
            Ok(())
        }, Budget::Untrusted).map_err(refused)?;
        let mut text = Vec::new_in(HEAP);
        laze::json::encode(&mut work, shelf, value, &mut text).map_err(refused)?;

        let mut size = 0;
        let mut out = |b: &[u8]| -> Result<(), Refused> {
            size += b.len();
            Ok(())
        };
        let mut reports = |_: View<'_>| -> Result<(), Refused> { Ok(()) };
        let mut args = [Arg::Value(value), Arg::Sink(&mut out), Arg::Values(&mut reports)];
        page.func("main").unwrap().render(&mut work, &mut args, Budget::Untrusted).map_err(Failure::Render)?;
        Ok((found, size))
    }
}

/// Runs `f`, and checks that it takes nothing from the global heap.
fn apart<T>(f: impl FnOnce() -> T) -> T {
    let before = ALLOCS.get();
    let r = f();
    assert_eq!(ALLOCS.get(), before);
    r
}

#[test]
fn a_request_stays_on_its_heap() {
    let library = library();
    let (found, size) = apart(|| library.request(JSON)).unwrap();
    assert_eq!(found, 1);
    assert!(size > 100, "{size} bytes");
}

#[test]
fn errors_stay_on_their_heap() {
    let library = library();
    let missing = apart(|| library.request(r#"{"books":[],"places":{}}"#)).unwrap_err();
    let Failure::Render(missing) = missing else { panic!("{missing:?}") };
    assert!(missing.to_string().contains("a key that no shelf of any library has ever had"), "{missing}");
    let failed = apart(|| library.request(r#"{"books":[{"title":"Ulysses","year":1922}],"places":{}}"#)).unwrap_err();
    let Failure::Render(failed) = failed else { panic!("{failed:?}") };
    assert!(failed.to_string().contains("no note for Ulysses, which this library has never held"), "{failed}");
    let range = apart(|| library.request(r#"{"books":[{"title":"Dune","year":-1}],"places":{}}"#));
    assert!(matches!(range, Err(Failure::Json)), "{range:?}");

    let set = Set::load_in(&library.file, &library.all, HEAP).unwrap();
    let unlinked = apart(|| Instance::new_in(&set, &[], HEAP).map(drop)).unwrap_err();
    assert!(unlinked.to_string().contains(CATALOGUE), "{unlinked}");
    let unloaded = apart(|| Set::load_in(b"not a program's file at all", &library.all, HEAP).map(drop)).unwrap_err();
    assert!(unloaded.to_string().contains("laze"), "{unloaded}");
}

#[test]
fn a_heap_that_refuses_is_an_error() {
    let library = library();
    let failed = (0..).take_while(|&n| {
        LEFT.set(n);
        let r = library.request(JSON);
        LEFT.set(u64::MAX);
        match r {
            Ok(_) => false,
            Err(Failure::Heap | Failure::Render(RenderError::Arena | RenderError::Failed { .. })) => true,
            Err(e) => panic!("{n} allocations: {e:?}"),
        }
    });
    let n = failed.count();
    assert!(n > 20, "{n} allocations");
}
