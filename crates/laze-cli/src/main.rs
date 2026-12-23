//! The `laze` tool. README.md describes its commands.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::exit;

use laze::formats::meta::{Schema, TYPE_SCHEMA};
use laze::templates::{Diagnostic, Mode};
use laze::view::Arena;
use laze_cli::TemplateSet;

const GEN_USAGE: &str = "usage: laze gen -t <template dir> [-D name=value]... [-use file]... \
                         [-L name=location]... -o <dir> input.json";
const CHECK_USAGE: &str = "usage: laze check [--html] -t <template dir> [-use file]...";
const COMPILE_USAGE: &str = "usage: laze compile [--html] -t <template dir> [-use file]... -o <out>";

fn fail(msg: impl std::fmt::Display) -> ! {
    eprintln!("laze: {msg}");
    exit(1)
}

fn main() {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("gen") => generate(args),
        Some("check") => check(args),
        Some("compile") => compile(args),
        _ => {
            let others = [CHECK_USAGE, COMPILE_USAGE].map(|u| &u[7..]);
            fail(format!("{GEN_USAGE}\n             {}", others.join("\n             ")))
        }
    }
}

fn add(pairs: &mut Vec<(String, String)>, split: Option<(&str, &str)>, usage: &str) {
    match split {
        Some((name, value)) if pairs.iter().all(|(n, _)| n != name) => pairs.push((name.to_string(), value.to_string())),
        _ => fail(usage),
    }
}

fn output(out: &str) -> &Path {
    let path = Path::new(out);
    if !path.file_name().is_some_and(|n| out.ends_with(&*n.to_string_lossy())) {
        fail(format!("-o {out}: not a file name"))
    }
    path
}

fn read_uses<'a>(files: &[String], arena: &'a mut Arena) -> Vec<Schema<'a>> {
    let refs: Vec<_> = files
        .iter()
        .map(|p| {
            let text = fs::read(p).unwrap_or_else(|e| fail(format!("{p}: {e}")));
            let off = laze::json::decode(TYPE_SCHEMA, &text, arena).unwrap_or_else(|e| {
                let mut at = Vec::new();
                laze::json::decode_pointer(&text, e, &mut at);
                fail(format!("{p}: {} at \"#{}\"", e.code.name(), String::from_utf8_lossy(&at)))
            });
            arena.ref_at::<Schema>(off)
        })
        .collect();
    let arena: &'a Arena = arena;
    refs.into_iter().map(|r| arena.get(r)).collect()
}

fn generate(mut args: impl Iterator<Item = String>) {
    let (mut dir, mut out, mut input) = (None, None, None);
    let (mut params, mut files, mut links) = (Vec::new(), Vec::new(), Vec::new());
    while let Some(a) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| fail(GEN_USAGE));
        match a.as_str() {
            "-t" if dir.is_none() => dir = Some(value()),
            "-o" if out.is_none() => out = Some(value()),
            "-D" => add(&mut params, value().split_once('='), GEN_USAGE),
            "-use" => files.push(value()),
            "-L" => add(&mut links, value().split_once('='), GEN_USAGE),
            _ if input.is_none() && !a.starts_with('-') => input = Some(a),
            _ => fail(GEN_USAGE),
        }
    }
    let (Some(dir), Some(out), Some(input)) = (dir, out, input) else { fail(GEN_USAGE) };
    let set = TemplateSet::read(Path::new(&dir)).unwrap_or_else(|e| fail(e));
    let doc = fs::read(&input).unwrap_or_else(|e| fail(format!("{input}: {e}")));
    let generated = set
        .generate((&input, &doc), &read_uses(&files, &mut Arena::new()), &links, &params)
        .unwrap_or_else(|e| fail(e));
    let written: Vec<(PathBuf, &[u8])> = generated.iter().map(|f| (Path::new(&out).join(&f.path), &f.bytes[..])).collect();
    write(&written).unwrap_or_else(|e| fail(e));
}

fn write(files: &[(PathBuf, &[u8])]) -> io::Result<()> {
    let failed = |path: &Path, e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", path.display()));
    let mut moves: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (path, _) in files {
        let to = match fs::canonicalize(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && fs::symlink_metadata(path).is_err() => path.clone(),
            Ok(to) if to.is_dir() => return Err(failed(path, io::ErrorKind::IsADirectory.into())),
            to => to.map_err(|e| failed(path, e))?,
        };
        if moves.iter().any(|(_, other)| *other == to) {
            return Err(failed(path, io::Error::other("is the place of another file")));
        }
        let name = to.file_name().expect("a file's name").to_string_lossy();
        moves.push((to.with_file_name(format!(".{name}.{}.tmp", std::process::id())), to));
    }
    let run = || {
        for ((temp, to), (path, bytes)) in moves.iter().zip(files) {
            fs::create_dir_all(to.parent().unwrap_or(Path::new(""))).map_err(|e| failed(path, e))?;
            fs::write(temp, bytes).map_err(|e| failed(path, e))?;
            if let Ok(old) = fs::metadata(to) {
                fs::set_permissions(temp, old.permissions()).map_err(|e| failed(path, e))?;
            }
        }
        for (i, ((temp, to), (path, _))) in moves.iter().zip(files).enumerate() {
            fs::rename(temp, to).map_err(|e| {
                for (_, renamed) in &moves[..i] {
                    let _ = fs::remove_file(renamed);
                }
                failed(path, e)
            })?;
        }
        Ok(())
    };
    let done = run();
    if done.is_err() {
        for (temp, _) in &moves {
            let _ = fs::remove_file(temp);
        }
    }
    done
}

fn check(mut args: impl Iterator<Item = String>) {
    let (mut mode, mut dir, mut files) = (Mode::Text, None, Vec::new());
    while let Some(a) = args.next() {
        if a == "--html" && mode == Mode::Text {
            mode = Mode::Html;
            continue;
        }
        let value = args.next().unwrap_or_else(|| fail(CHECK_USAGE));
        match a.as_str() {
            "-t" if dir.is_none() => dir = Some(value),
            "-use" => files.push(value),
            _ => fail(CHECK_USAGE),
        }
    }
    let Some(dir) = dir else { fail(CHECK_USAGE) };
    let set = TemplateSet::read(Path::new(&dir)).unwrap_or_else(|e| fail(e));
    compiled(&set, mode, &files);
}

fn compile(mut args: impl Iterator<Item = String>) {
    let (mut mode, mut dir, mut files, mut out) = (Mode::Text, None, Vec::new(), None);
    while let Some(a) = args.next() {
        if a == "--html" && mode == Mode::Text {
            mode = Mode::Html;
            continue;
        }
        let value = args.next().unwrap_or_else(|| fail(COMPILE_USAGE));
        match a.as_str() {
            "-t" if dir.is_none() => dir = Some(value),
            "-use" => files.push(value),
            "-o" if out.is_none() => out = Some(value),
            _ => fail(COMPILE_USAGE),
        }
    }
    let (Some(dir), Some(out)) = (dir, out) else { fail(COMPILE_USAGE) };
    let out = output(&out);
    let set = TemplateSet::read(Path::new(&dir)).unwrap_or_else(|e| fail(e));
    let file = compiled(&set, mode, &files);
    write(&[(out.to_path_buf(), &file)]).unwrap_or_else(|e| fail(e));
}

/// Compiles `set`, and prints each error and warning to stderr. Exits if the set does not compile.
fn compiled(set: &TemplateSet, mode: Mode, files: &[String]) -> Vec<u8> {
    let print = &mut |d: &Diagnostic| {
        eprintln!("{d}");
        Ok(())
    };
    set.compile(mode, &read_uses(files, &mut Arena::new()), print).unwrap_or_else(|_| exit(1))
}

