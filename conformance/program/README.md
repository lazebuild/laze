# Program suite

Cases for `spec/program.md`. Compiled programs run from their bytes, so a runtime's machine is
tested apart from any compiler. The reference compiler writes this suite from the `rules` and
`template` suites, and rewrites it when the program's `version` changes. Each `*.json` in this
directory is named for the file it comes from, and is

```json
{ "bundles": [ ... ], "cases": [ ... ] }
```

A bundle is `{"hash", "imports", "file"}`: a schema's hash, the indexes of the bundles it imports,
which come before it, and its `.laze` file in hex (`spec/bundle.md`). A runtime loads each bundle
with its imports.

| Case | Check |
| --- | --- |
| `{"bundle", "type", "arena", "root", "violations", "error"?, "steps", "bytes"}` | checking the value of the declaration `type` of `bundle` at `root` in `arena` with the bundle's own program reports `violations`, then `error`, and spends `steps` and, at most in any one rule, `bytes` |
| `{"name", "file", "error"?}` | loading `file`, a compiled schema's `.laze` file in hex, fails with `error`, `{"code": "bad_header"}`, or passes the header check when the case has no `error` |

`violations` and `error` are as the `rules` suite gives them. A check runs with the limits for
untrusted values (`spec/rules.md` Cost).

| File | Covers |
| --- | --- |
| `chains.json`, `drawing.json`, `employee.json`, `maps.json`, `record.json`, `rules.json`, `user.json` | the cases of the `rules` file of the same name |
| `file.json` | the header of a compiled schema's `.laze` file: a wrong magic, a wrong version, a file shorter than 8 bytes and a program's file, and a compiled schema whose boxes are null |
| `template.json` | the cases of `conformance/template` whose set compiles, rendered from the set's program |

`template.json` is `{"bundles", "sets", "cases"}`:

- `bundles` holds the bundles of the sets' schemas, each after its imports.
- `sets` holds each set as `{"name", "program", "bundles"}`. `program` is the set's `.laze` file in
  hex, and holds only its program. `bundles` are the indexes of the bundles of its package and the
  packages it uses.
- `cases` holds a case per render, with the fields `set`, `func`, `args`, `answers`, `limits`,
  `output`, `filtered`, `error`, `steps` and `bytes` as `conformance/template` gives them. `limits`
  gives all four limits where the case sets any.

A runtime loads each set with its bundles, and links it to an implementation of each interface
it imports, which gives the case's answer for each member.

## Runner

In Rust, `crates/laze/src/machine/suite.rs` runs the cases, and `crates/laze/tests/meta.rs`, `template_bundle.rs` and `template_suite.rs` write the files they come from.
