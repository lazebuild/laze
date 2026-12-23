<div align="center">

<img src="https://laze.build/laze.svg" alt="Laze" width="96">

# The laze tool

**Generates code from schemas, and compiles templates.**

[Website](https://laze.build) · [Get started](https://github.com/lazebuild/laze#get-started) · [Library](https://crates.io/crates/lazebuild) · [Templates](https://github.com/lazebuild/laze/blob/main/crates/laze/docs/template.md)

</div>

`cargo install lazebuild-cli@0.1.0-rc.1` installs the command `laze`. It has a subcommand for each job, and prints
its usage without one:

```sh
laze gen -t <template dir> [-D name=value]... [-use file]... [-L name=location]... -o <dir> input.json
laze check [--html] -t <template dir> [-use file]...
laze compile [--html] -t <template dir> [-use file]... -o <out>
```

Give a flag once, or where it may repeat, once per name or file. `laze check` and `laze compile` read
a set in text mode, or with `--html` in HTML mode. `laze gen` reads its generator in text mode.

The library half of this crate is what the commands do without the argument parsing and file I/O.
`laze-lib` builds it into `liblazec.wasm` (`tools/wasm.sh`), whose `templates.generate` laze-go and laze-es run.

## laze gen

`laze gen` runs a generator over a build: the package of `input.json` and each package it uses,
through any number of others. A generator is a template set whose world imports `input`, and
exports `generator`, of the package `laze:generator` (`src/generator.json`). It runs once for each
package. The templates are the language of laze `spec/template.md`, rendered by `laze::templates`.
Each runtime's package holds the template set for its language in `templates/<language>/`.

- `-t dir`: the template set. `dir/package.json` is the document of its package, and each `.tmpl`
  file of `dir` is a source labelled with its name.
- `-use file`: the document of a package the input or the set uses. Its `$package` names it. A
  name without a version, such as `example:api`, takes the highest version given.
- `-L name=location`: where the generated code of the package `name` is, such as a Rust path
  (`crate::api`) or a Go import path. The run does not write that package, unless it is the input,
  whose code a generator may name after its location, as laze-go's does. A name with a version,
  such as `example:api@2.1.0`, is that version alone. One without is each version that no other `-L`
  names. `templates/rust` names a package's file without its version, so a build that uses two
  versions of one needs a `-L` for one of them. A built-in package that the input uses needs one.
- `-D name=value`: the value of `name` of the set's interface `params`, which its world may import.
  Each value of it is a `string`, such as `pkg` in `laze gen -D pkg=basecase`.
- `-o dir`: the directory each package's files go in, at the paths the generator gives. It and the
  directories under it are made if they don't exist.

`-D` and `-L` split at the first `=`.

The set's package and the input are each built (`laze::schemas::build`) with every `-use` document
and `laze:generator`'s, and the set's package with the input too. `laze:schema`, `laze:layout`,
`laze:program`, `laze:bundle` and `laze:html` are part of every build. A run writes no code for
those or `laze:generator`. The input is compiled as it is given, against the packages it uses, so a built-in
package's own document generates its own views.

A run writes nothing until every package is rendered and the place of each file it writes is known
to be a file's, and not that of another file of the run. Two packages of one path are an error.
Each file is written beside its place, then renamed to it, a package's `.laze` file before its
code. If a file can't be renamed, those renamed before it are removed, so that older code fails to
build instead of reading another package's file. A file that is a symbolic link is written to the
file that the link names, and an existing file keeps its permissions. Errors are printed as `laze: message`, with
`file:line:col` for an error in the set, `package.json:` for one in the set's package, and the
input's file name for an error in a package.

A render takes at most 2^30 steps, 2^28 bytes, 2^28 bytes of output and depth 64 (laze
`spec/template.md` Limits). Its bytes count every value it builds and are never freed, so they
bound how much a set writes. `templates/rust` spends about 14 bytes for each byte it writes, so it
writes views of up to about 19 MB, from a schema of about 7,000 records of ten fields. Past that the
render stops with `memory_limit`. A value that an HTML filter replaces fails the run.

### What a generator reads

`input` holds values, which the set reads in place:

- `schema`: the package's document, a `schema.json` `schema`.
- `layout`: its layout, a `layout.json` `layout`.
- `location`: where its code goes, as `-L` gives it, or empty without a `-L` for the package.
- `nodes`: per layout node, what the layout doesn't hold: its path from its declaration, the names
  of its fields, cases or flags, its docs, whether it is a map's entry, the end of its chain of
  aliases and refinements (`end`), whether it is a declared list, option, box or map that its
  elements lead back to (`loops`), and for an import stub, the name of the declaration it stands
  for (`target`). `doc` is the `$doc` of the node's own type
  expression. `docs[j]` is the `$doc` of the type expression of `names[j]`, a record's field, a
  tuple's item or a variant's or result's case with a payload. Each is empty where there is none.
- `links`: each package it uses, with its alias, package name, hash and `link`, the place `-L`
  gives, or empty for a package the run writes. An import stub's `from` is an index here.
- `embed`: the package's hash. A set that reads it has the package's `.laze` file written.
- `inline`: the package's hash, and its `.laze` file in base64, for code that holds the file as text.
- `worlds`: each world the package declares, with the interfaces it imports and exports (laze
  `spec/abi.md`). Each interface has its `schema`, 0 for the package and else 1 plus an index of
  `links`, its `name` and its wasm `module` name. Each member has its `name`, its wasm `field`
  name, its core `params` and `result`, and whether its result is in `memory`.

`generator` has two funcs without params: `path`, the file of the package's code, relative to `-o`,
and `main`, its text. A path is names separated by `/`, none of them `.` or `..`, so a run writes
only under `-o`. `laze gen` implements no interface but `input` and `params`, so it refuses a
set whose world imports another.

### The `.laze` file

For a set that reads `input.embed`, `laze gen` also writes the package's `.laze` file (laze
`spec/bundle.md`): one arena holding its document, its layout and its program, the rules resolve
compiled. It goes beside the package's code, named as the code's path up to its first `.`, then
`.laze` (`views.laze` for `views.rs`). The code may not have that name.

## laze check

`laze check -t dir` parses and type-checks any template set, a generator's or an application's,
without rendering it. `-use file` gives the document of a package the set's package uses. The
tool itself has the built-in packages, which a generator's package uses. It prints each error as
`file:line:col: message`, or for a set without errors each warning as
`file:line:col: warning: message`, to stderr, and exits 1 if there was an error. It compiles the
set as `laze compile` does, and writes nothing.

The set's package is built with every `-use` document, and each package it reaches compiles once
however many aliases name it. A build reaches at most 4096 packages. `laze gen` and
`laze compile` build a set's package the same way.

- A source that doesn't parse has one error, and then the set isn't type-checked.
- A type error stops the check of the define it's in, so each has at most one.
- A set without errors has a warning for each param of a define, `let` and loop variable no
  expression reads, but one named `_`, and for each define that isn't an export and that no other
  define calls. A loop that needs only its index is `{% for i, _ in l %}`.

## laze compile

`laze compile -t dir -o pages.laze` compiles any template set to its `.laze` file, the one
`laze::templates::Set::load` takes.
After an edit to a template, compile the set again and load the new file. Nothing is generated or
rebuilt.

`-use` and the schemas the tool has are as for `laze check`, and so are the errors and warnings it
prints. A set with an error exits 1 and writes nothing. laze-go's `laze compile` writes the same
bytes.

## Golden tests

Each `templates/<set>/testdata/<name>.json` is an input the set renders to
`testdata/<name>.golden`, the code `laze gen` writes for the input's package. A schema the input
uses or names is read from `testdata/schemas/`, by its `$package`, and its code is at
`crate::<the file's name up to its first .>`. `cargo test -p lazebuild-cli --test golden` compares them, and
`LAZE_UPDATE=1 cargo test -p lazebuild-cli --test golden` rewrites them and removes goldens with no
input.
