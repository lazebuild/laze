mod counting;
#[allow(dead_code)]
#[path = "../tests/common/loader.rs"]
mod loader;
#[path = "../tests/common/tree.rs"]
mod tree;

use std::fmt::Write as _;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use counting::ALLOCS;
use laze::json::{decode, decode_from, encode};
use laze::Type;
use tree::Value;
use laze::view::{Arena, View};

struct Case<'m> {
    ty: Type<'m>,
    json: Vec<u8>,
}

struct Workload<'m> {
    name: String,
    decode: Vec<Case<'m>>,
    encode: bool,
}

struct Doc {
    linked: laze::Package<'static>,
}

impl Doc {
    fn new(text: &[u8]) -> Doc {
        Doc { linked: loader::link(text) }
    }

    fn case(&self, ty: &str, json: Vec<u8>) -> Case<'_> {
        let t = self.linked.get(ty).unwrap_or_else(|| panic!("no type {ty}"));
        Case { ty: t, json }
    }
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_else(|| panic!("no string {key}"))
}

fn decode_once(c: &Case<'_>, a: &mut Arena) -> u32 {
    decode(c.ty, &c.json, a).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&c.json)))
}

struct Stat {
    ns: f64,
    mbs: f64,
    allocs: f64,
}

fn measure(bytes: usize, budget: Duration, mut f: impl FnMut()) -> Stat {
    let warm = Instant::now();
    while warm.elapsed() < budget / 10 {
        f();
    }
    let a0 = ALLOCS.get();
    let t0 = Instant::now();
    let mut n = 0u64;
    while n < 5 || t0.elapsed() < budget {
        f();
        n += 1;
    }
    let ns = t0.elapsed().as_nanos() as f64 / n as f64;
    let allocs = (ALLOCS.get() - a0) as f64 / n as f64;
    Stat { ns, mbs: bytes as f64 / ns * 1e3, allocs }
}

/// Measures a workload: its bytes, a decode from memory, a decode from a source and an encode.
fn run(w: &Workload<'_>, budget: Duration) -> (usize, Stat, Stat, Option<Stat>) {
    let bytes: usize = w.decode.iter().map(|c| c.json.len()).sum();
    let (mut a, mut work) = (Arena::new(), Arena::new());
    let dec = measure(bytes, budget, || {
        for c in &w.decode {
            a.clear();
            black_box(decode(c.ty, &c.json, &mut a).unwrap());
        }
    });
    let from = measure(bytes, budget, || {
        for c in &w.decode {
            a.clear();
            black_box(decode_from(&mut work, c.ty, &mut &c.json[..], &mut a).unwrap());
        }
    });
    if !w.encode {
        return (bytes, dec, from, None);
    }
    let mut out = Vec::with_capacity(bytes);
    let canonical = w.name != "schema.json#schema";
    let decoded: Vec<(Arena, u32)> = w
        .decode
        .iter()
        .map(|c| {
            let mut a = Arena::new();
            let off = decode_once(c, &mut a);
            out.clear();
            encode(&mut work, c.ty, View { mem: a.as_bytes(), off }, &mut out).unwrap();
            assert!(!canonical || out == c.json, "{}: encodes as {}", w.name, String::from_utf8_lossy(&out));
            (a, off)
        })
        .collect();
    let enc = measure(bytes, budget, || {
        for (c, (a, off)) in w.decode.iter().zip(&decoded) {
            out.clear();
            encode(&mut work, c.ty, View { mem: a.as_bytes(), off: *off }, &mut out).unwrap();
            black_box(&out);
        }
    });
    (bytes, dec, from, Some(enc))
}

fn main() {
    let filter: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("--")).collect();
    let budget = Duration::from_millis(500);

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/bench/json");
    let index = tree::parse(&read(&dir.join("workloads.json"))).unwrap();
    let index = index.as_array().unwrap();
    let mut paths: Vec<PathBuf> =
        index.iter().filter(|w| w.get("schema").is_some()).map(|w| dir.join(str_of(w, "schema"))).collect();
    paths.sort();
    paths.dedup();
    let docs: Vec<Doc> = paths.iter().map(|p| Doc::new(&read(p))).collect();
    let values: Vec<(Value, Vec<Doc>)> = index
        .iter()
        .filter(|w| w.get("values").is_some())
        .map(|w| {
            let v = tree::parse(&read(&dir.join(str_of(w, "values")))).unwrap();
            let docs = v
                .get("schemas")
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .map(|d| Doc::new(d.as_str().unwrap().as_bytes()))
                .collect();
            (v, docs)
        })
        .collect();

    let mut corpora = values.iter();
    let workloads: Vec<Workload<'_>> = index
        .iter()
        .map(|w| {
            let decode = match w.get("schema") {
                Some(_) => {
                    let doc = &docs[paths.binary_search(&dir.join(str_of(w, "schema"))).unwrap()];
                    vec![doc.case(str_of(w, "type"), read(&dir.join(str_of(w, "input"))))]
                }
                None => {
                    let (v, docs) = corpora.next().unwrap();
                    v.get("values")
                        .and_then(Value::as_array)
                        .unwrap()
                        .iter()
                        .map(|c| {
                            let doc = &docs[c.get("schema").and_then(Value::as_u64).unwrap() as usize];
                            doc.case(str_of(c, "type"), str_of(c, "input").as_bytes().to_vec())
                        })
                        .collect()
                }
            };
            let encode = w.get("decodeOnly").and_then(Value::as_bool) != Some(true);
            Workload { name: str_of(w, "name").to_string(), decode, encode }
        })
        .collect();

    let mut table = String::from(
        "| workload | bytes | decode ns/op | MB/s | allocs/op | encode ns/op | MB/s | allocs/op | from a source ns/op |\n\
         | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n",
    );
    for w in workloads.iter().filter(|w| filter.is_empty() || filter.iter().any(|f| w.name.contains(f.as_str()))) {
        let (bytes, d, f, e) = run(w, budget);
        let _ = write!(
            table,
            "| {} ({}) | {bytes} | {:.0} | {:.0} | {:.1} |",
            w.name,
            w.decode.len(),
            d.ns,
            d.mbs,
            d.allocs
        );
        let _ = match e {
            Some(e) => writeln!(table, " {:.0} | {:.0} | {:.1} | {:.0} |", e.ns, e.mbs, e.allocs, f.ns),
            None => writeln!(table, " - | - | - | {:.0} |", f.ns),
        };
    }
    print!("{table}");
}
