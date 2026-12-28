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
use laze::cbor::{self, EncodeOptions, Form};
use laze::json;
use laze::Type;
use tree::Value;
use laze::view::{Arena, View};

#[derive(Clone, Copy)]
enum Codec {
    Json,
    Cbor(EncodeOptions),
}

const CODECS: [(&str, Codec); 3] = [
    ("JSON", Codec::Json),
    ("CBOR map", Codec::Cbor(EncodeOptions::new())),
    ("CBOR array", Codec::Cbor(EncodeOptions::new().form(Form::Array))),
];

impl Codec {
    fn decode(self, ty: Type<'_>, data: &[u8], a: &mut Arena) -> u32 {
        let r = match self {
            Codec::Json => json::decode(ty, data, a),
            Codec::Cbor(_) => cbor::decode(ty, data, a),
        };
        r.unwrap_or_else(|e| panic!("{e}: {}", data.escape_ascii()))
    }

    fn decode_from(self, work: &mut Arena, ty: Type<'_>, mut data: &[u8], a: &mut Arena) -> u32 {
        let r = match self {
            Codec::Json => json::decode_from(work, ty, &mut data, a),
            Codec::Cbor(_) => cbor::decode_from(work, ty, &mut data, a),
        };
        r.unwrap()
    }

    fn encode(self, work: &mut Arena, ty: Type<'_>, v: View<'_>, out: &mut Vec<u8>) {
        match self {
            Codec::Json => json::encode(work, ty, v, out).unwrap(),
            Codec::Cbor(options) => options.encode(work, ty, v, out).unwrap(),
        }
    }
}

struct Case<'m> {
    ty: Type<'m>,
    json: Vec<u8>,
}

struct Workload<'m> {
    name: String,
    cases: Vec<Case<'m>>,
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

/// Measures the values of a workload in a codec, and writes a row of the table.
fn run(w: &Workload<'_>, name: &str, codec: Codec, budget: Duration, table: &mut String) {
    let (mut a, mut work, mut out) = (Arena::new(), Arena::new(), Vec::new());
    let values: Vec<(Arena, u32)> = w
        .cases
        .iter()
        .map(|c| {
            let mut a = Arena::new();
            let off = Codec::Json.decode(c.ty, &c.json, &mut a);
            (a, off)
        })
        .collect();
    let each = || w.cases.iter().zip(&values).map(|(c, (a, off))| (c.ty, View { mem: a.as_bytes(), off: *off }));
    let data: Vec<Vec<u8>> = match codec {
        Codec::Json => w.cases.iter().map(|c| c.json.clone()).collect(),
        Codec::Cbor(_) => each()
            .map(|(ty, v)| {
                let mut out = Vec::new();
                codec.encode(&mut work, ty, v, &mut out);
                out
            })
            .collect(),
    };
    let bytes = data.iter().map(Vec::len).sum();
    let dec = measure(bytes, budget, || {
        for (c, data) in w.cases.iter().zip(&data) {
            a.clear();
            black_box(codec.decode(c.ty, data, &mut a));
        }
    });
    let from = measure(bytes, budget, || {
        for (c, data) in w.cases.iter().zip(&data) {
            a.clear();
            black_box(codec.decode_from(&mut work, c.ty, data, &mut a));
        }
    });
    let _ = write!(
        table,
        "| {} ({}) | {name} | {bytes} | {:.0} | {:.0} | {:.1} | {:.0} |",
        w.name,
        w.cases.len(),
        dec.ns,
        dec.mbs,
        dec.allocs,
        from.ns
    );
    if !w.encode {
        let _ = writeln!(table, " - | - | - |");
        return;
    }
    for ((ty, v), data) in each().zip(&data) {
        out.clear();
        codec.encode(&mut work, ty, v, &mut out);
        // The document of this one has white space.
        assert!(out == *data || w.name == "schema.json#schema", "{}: encodes as {}", w.name, out.escape_ascii());
    }
    let enc = measure(bytes, budget, || {
        for (ty, v) in each() {
            out.clear();
            codec.encode(&mut work, ty, v, &mut out);
            black_box(&out);
        }
    });
    let _ = writeln!(table, " {:.0} | {:.0} | {:.1} |", enc.ns, enc.mbs, enc.allocs);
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
            let cases = match w.get("schema") {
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
            Workload { name: str_of(w, "name").to_string(), cases, encode }
        })
        .collect();

    let mut table = String::from(
        "| workload | codec | bytes | decode ns/op | MB/s | allocs/op | from a source ns/op | encode ns/op | MB/s | allocs/op |\n\
         | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n",
    );
    for w in workloads.iter().filter(|w| filter.is_empty() || filter.iter().any(|f| w.name.contains(f.as_str()))) {
        // A workload that JSON only decodes is another one with its members in another order.
        for (name, codec) in CODECS.iter().take(if w.encode { 3 } else { 1 }) {
            run(w, name, *codec, budget, &mut table);
        }
    }
    print!("{table}");
}
