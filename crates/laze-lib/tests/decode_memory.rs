use laze::formats::meta::{SchemaRef, TYPE_SCHEMA};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use laze::link::{Call, CallError, Refused, Source};
use laze::view::{Arena, List};
use laze::RESERVED;
use laze_lib::Lib;
use laze_lib::api::*;

struct Peak;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Peak {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let now = NOW.fetch_add(l.size(), Ordering::Relaxed) + l.size();
        PEAK.fetch_max(now, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        NOW.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static ALLOC: Peak = Peak;

/// A source of one number that never ends.
struct Endless;

impl Source for Endless {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Refused> {
        buf.fill(b'1');
        Ok(buf.len())
    }
}

/// The max of the caller's arena bounds the memory of a short text with a huge value, and of a
/// source with an endless token.
#[test]
fn a_decode_takes_memory_by_the_max() {
    const MAX: u32 = 1 << 20;
    let doc = br#"{"$schema":"laze:schema","$package":"example:case","rs":{"$type":"list","of":"r"},"r":{"$type":"record","f":{"$type":"option","of":{"$type":"list","of":"u64","len":2047}}}}"#;
    let mut a = Arena::new();
    let doc = laze::json::decode(TYPE_SCHEMA, doc, &mut a).map(|off| -> SchemaRef { a.ref_at(off) }).unwrap();
    let built = laze::schemas::build(&[a.get(doc)], &[], &mut |e| panic!("{e}")).unwrap();
    let rs = built.schemas().get("example:case#rs").unwrap().index();
    let mut a = Arena::new();
    let r = a.alloc::<List<Linked>>().unwrap();
    let l = a.alloc_list::<Linked>(1).unwrap();
    let file = a.alloc_slice(&built.compiled()[0].file).unwrap();
    a.at(l.at(0)).set_file(file);
    a.at(r).set(l);
    let mut t = Arena::new();
    let tr = t.alloc::<TypeRef>().unwrap();
    t.at(tr).set_index(rs);
    let x = implement_json(&Lib);
    let c = JsonClient::new(&x).unwrap();
    let peak = |decode: &dyn Fn(&mut Call<'_>) -> Result<(), CallError>| {
        let mut out = Arena::new();
        let before = NOW.load(Ordering::Relaxed);
        PEAK.store(before, Ordering::Relaxed);
        decode(&mut Call::new(&mut out)).unwrap();
        let peak = PEAK.load(Ordering::Relaxed) - before;
        assert_eq!(out.get(out.ref_at::<DecodeResult>(RESERVED)).get().unwrap_err().code().as_str(), "too_large");
        peak
    };
    let list = format!("[{}]", vec!["{}"; 16000].join(","));
    let value = peak(&|call| c.decode(a.get(r), t.get(tr), list.as_bytes(), RESERVED, MAX, call).map(drop));
    let token = peak(&|call| c.decode_from(a.get(r), t.get(tr), &mut Endless, RESERVED, MAX, call).map(drop));
    assert!(value.max(token) < 3 * MAX as usize, "{value} bytes for a value and {token} for a token");
}
