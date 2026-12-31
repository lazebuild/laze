#[allow(dead_code)]
mod common;

use std::path::Path;

use common::loader::leak_file;

const HASHES: &[(&str, &str)] = &[
    ("bench/json/schema.json", "sha256:f1dd95993e6672f7f699f538e99b1a605fb2c79743c4f1266bc40fa3ea94d498"),
    ("json/chain/schema.json", "sha256:a8964119fcf841893fa56ba4ae8c2b65342c577d250f48451631890fe3e9d8c5"),
    ("json/depth/schema.json", "sha256:5a40bc27cee4a0dde15cc162eb235995e4ffbf327a59a7c1e605690069c12851"),
    ("json/lexicon/data.json", "sha256:a8d8dc4b6d83b7bdc06ea0748de4c5e66cf12803141d780ba417db90edf98779"),
    ("json/link/api.json", "sha256:36ee313f52fdb51dd425bcf75619fb9a3bd60fddb8a021eb281e4414bc0267b9"),
    ("json/link/base.json", "sha256:31a815718c79aa3b8920e85a295457f2c1cddeccb75e8cda01245a277cac7b01"),
    ("json/link/library.json", "sha256:718d77d2cc8cb9be8e1d6e7d09ddaab0620c77daae8cdd742a7a0b1d18a55ce3"),
    ("json/schema.json", "sha256:c0c0a9c901d4020a28c24480f0db9d015c22476b1c45b52bb5c366200ae0156b"),
    ("template/schemas/chains.json", "sha256:532ccb06d703d749bb8b59537c54366d27492cb240a0b470777951c21fb07140"),
    ("template/schemas/deep.json", "sha256:6aa0a66b87a9ae140b09136fb18ed6275635d677c86f8817e70c4bef0a0250b1"),
    ("template/schemas/entries.json", "sha256:c5a39a1dda97c03e8beb8f4e8282b9da74ce4542987b484f261757b3643a4c1b"),
    ("template/schemas/host.json", "sha256:b2ed2cd0a59035ac4269073d5b6edd30aecb0d79b08044d1bb3108e676dd487d"),
    ("template/schemas/kinds.json", "sha256:7e4e767dc06a162f335d23998a1810fbbe7662ee2a45a27314444333362af6b5"),
    ("template/schemas/money.json", "sha256:acea682a8282ade77b5a06ad1e3c8b6e07131e89794f9de80f1b6793f51d15a8"),
    ("template/schemas/old/money.json", "sha256:7a4d243a75432d359cf03f648c2d1fd985c8e7084e82cef5004addc4b434e8a4"),
    ("template/schemas/old/stock.json", "sha256:13e06b66361c764da808aa6c095913633e4c04e2ebfc210a153b0acda20f5579"),
    ("template/schemas/orders.json", "sha256:3d22344e1a41a145baf231290763d21c0cb92eef51b74c41a41d4106b8572f8a"),
    ("template/schemas/record.json", "sha256:4bc647d7a343b51f254f206768f152c54a61166df96c032f4b237f6cace52697"),
    ("template/schemas/shop.json", "sha256:ca38e429d2fd9152752164cd083fc9d0cda9617875bcf2037efc9a4f3e3efe8c"),
    ("template/schemas/stock.json", "sha256:b901605356cec1403cce1e3d0e673815dd698dab55c931a714f562b305cd3cc7"),
    ("template/schemas/till.json", "sha256:892088037e0f452b4ba90d2df85cfe6e7be676e5e78a624098c64ed40d2d912f"),
];

#[test]
fn conformance_hashes() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance");
    let mut changed = String::new();
    for &(path, want) in HASHES {
        let file = dir.join(path);
        let l = leak_file(&file).unwrap_or_else(|e| panic!("{path}: {e}"));
        if l.linked().hash != want {
            changed += &format!("    ({path:?}, {:?}),\n", l.linked().hash);
        }
    }
    assert!(changed.is_empty(), "changed:\n{changed}");
}
