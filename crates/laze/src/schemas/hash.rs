use alloc::{format, string::String, vec::Vec};

use super::nodes::parts;
use crate::formats::meta::{self, Doc, Schema};
use super::sha::sha256;
use crate::view::{Arena, Elem, Opt, View};
use crate::RESERVED;

pub(crate) fn document_hash<'a>(doc: &[u8; 32], imports: impl Iterator<Item = &'a str>) -> String {
    let mut lines = format!("sha256:{META_SCHEMA_SHA256}\nsha256:{}\n", hex(doc));
    for hash in imports {
        lines.push_str(hash);
        lines.push('\n');
    }
    format!("sha256:{}", hex(&sha256(lines.as_bytes())))
}

pub(super) fn document_sha(mut bytes: Vec<u8>) -> [u8; 32] {
    let root = Schema(View { mem: &bytes, off: RESERVED });
    let mut docs = Vec::new();
    let mut stack: Vec<meta::Type<'_>> = root.declarations().iter().map(|d| d.value()).collect();
    while let Some(t) = stack.pop() {
        docs.extend(t.doc_option().filter(|d| d.get().is_some()).map(|d| d.0.off as usize));
        stack.extend(parts(t).into_iter().map(|p| p.te));
    }
    if docs.is_empty() {
        return sha256(&bytes);
    }
    for d in docs {
        bytes[d..][..Opt::<Doc<'_>>::SIZE as usize].fill(0);
    }
    let mut a = Arena::new();
    meta::TYPE_SCHEMA.copy(View { mem: &bytes, off: RESERVED }, &mut a).expect("a document fits an arena");
    sha256(a.as_bytes())
}

const META_SCHEMA_SHA256: &str = "8baf5f8852d209ed2f7c482cbd0f21a4d3fcfc33b14bc58682775128af554aa1";

pub(super) fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(2 * b.len());
    for x in b {
        s.extend([x >> 4, x & 15].map(|d| char::from(b"0123456789abcdef"[d as usize])));
    }
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn meta_schema_sha256() {
        let doc = crate::formats::meta::PACKAGE.linked().schema;
        let mut a = crate::view::Arena::new();
        crate::formats::meta::TYPE_SCHEMA.copy(doc.0, &mut a).unwrap();
        assert_eq!(super::hex(&super::document_sha(a.as_bytes().to_vec())), super::META_SCHEMA_SHA256);
    }
}
