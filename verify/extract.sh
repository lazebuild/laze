#!/bin/bash
# Translates what `roots.rs` calls to Lean, in `Laze/Types.lean` and `Laze/Funs.lean`.
set -euo pipefail
cd "$(dirname "$0")"
out=../target/charon

# `roots.rs` is a module of a copy of the crate, so the crate itself has nothing of the proofs.
mkdir -p $out/copy/crates
rsync -a --delete ../crates/laze $out/copy/crates/
cp ../Cargo.toml ../Cargo.lock $out/copy/
cp roots.rs $out/copy/crates/laze/src/
echo 'mod roots;' >> $out/copy/crates/laze/src/lib.rs

(cd $out/copy/crates/laze && CARGO_TARGET_DIR=../../.. charon cargo --preset=aeneas \
  --start-from crate::roots --dest-file ../../../laze.llbc -- --no-default-features --lib)
aeneas -backend lean -split-files -no-progress-bar -namespace laze -dest $out/Laze $out/laze.llbc

# In the namespace of `NodeKind`, `Result`, `Option` and `Bool` are cases of it. In that of
# `view.read.Str`, `Str` is that type.
python3 - $out/Laze Laze <<'PY'
import re, sys
src, dst = sys.argv[1:]
kind = "formats.layout.NodeKind"
fixes = [
    (f"{kind}.from_disc", f"Result (Option {kind})", f"_root_.Aeneas.Std.Result (_root_.Option {kind})"),
    (f"{kind}.Insts.CoreCmpPartialEqNodeKind.eq", "Result Bool", "_root_.Aeneas.Std.Result _root_.Bool"),
    ("view.read.Str.as_str", "Result Str", "Result _root_.Aeneas.Std.Str"),
]
for name in ["Types", "Funs"]:
    text = open(f"{src}/{name}.lean").read()
    if name == "Funs":
        for fn, old, new in fixes:
            at = re.search(rf"^def {re.escape(fn)}\s", text, re.M).start()
            end = text.index(":= do", at)
            assert text.count(old, at, end) == 1, fn
            text = text[:at] + text[at:end].replace(old, new) + text[end:]
    open(f"{dst}/{name}.lean", "w").write(text)
PY
