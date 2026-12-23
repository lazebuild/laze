use crate::cel::lower::Builder;
use crate::machine::{kind, VERSION};
use crate::formats::bundle::Compiled;
use crate::formats::program;
use crate::view::{Arena, Error};
use crate::RESERVED;
use alloc::vec::Vec;

impl Builder<'_, '_> {
    /// Appends the program to `schema`, the file of the schema whose rules it holds, or makes a
    /// file of its own. None if the program does not fit.
    pub(crate) fn finish(&self, schema: Option<&[u8]>) -> Option<Vec<u8>> {
        if self.full() {
            return None;
        }
        let mut a = Arena::from_vec(schema.map_or(crate::PROGRAM_HEADER.to_vec(), <[u8]>::to_vec));
        self.write(&mut a, schema.is_some()).ok()?;
        Some(a.into_vec())
    }

    fn write(&self, a: &mut Arena, appended: bool) -> Result<(), Error> {
        let r = a.alloc::<program::Program>()?;
        match appended {
            true => {
                let schema = a.ref_at::<Compiled>(RESERVED);
                a.at(schema).set_program(r);
            }
            false => assert_eq!(r.off(), RESERVED),
        }
        a.at(r).set_version(VERSION);
        let links = a.alloc_strs(&self.links)?;
        a.at(r).set_links(links);
        let types = a.alloc_list::<program::TypeRef>(self.types.len() as u32)?;
        for (i, &(link, node)) in self.types.iter().enumerate() {
            let mut t = a.at(types.at(i as u32));
            t.set_link(link);
            t.set_node(node);
        }
        a.at(r).set_types(types);
        let nodes = a.alloc_list::<program::Node>(self.nodes.len() as u32)?;
        for (i, n) in self.nodes.iter().enumerate() {
            let mut x = a.at(nodes.at(i as u32));
            x.set_names(n.names);
            x.check().set(n.check);
        }
        a.at(r).set_nodes(nodes);
        let checks = a.alloc_list::<program::TypeRef>(self.checks.len() as u32)?;
        for (i, &(link, node)) in self.checks.iter().enumerate() {
            let mut t = a.at(checks.at(i as u32));
            t.set_link(link);
            t.set_node(node);
        }
        a.at(r).set_checks(checks);
        let rules = a.alloc_list::<program::CheckRule>(self.rules.len() as u32)?;
        for (i, rule) in self.rules.iter().enumerate() {
            let (id, message, args) = (a.alloc_str(rule.id.as_str())?, a.alloc_str(rule.message.as_str())?, a.alloc_slice(&rule.args)?);
            let mut x = a.at(rules.at(i as u32));
            x.set_id(id);
            x.set_message(message);
            x.set_func(rule.func);
            x.set_args(args);
        }
        a.at(r).set_rules(rules);
        let funcs = a.alloc_list::<program::Function>(self.funcs.len() as u32)?;
        for (i, f) in self.funcs.iter().enumerate() {
            let (code, spans) = (a.alloc_slice(&f.code)?, a.alloc_slice(&f.spans)?);
            let mut x = a.at(funcs.at(i as u32));
            x.set_params(f.params);
            x.set_locals(f.locals);
            x.set_stack(f.stack);
            x.set_code(code);
            x.set_spans(spans);
        }
        a.at(r).set_funcs(funcs);
        let consts = a.alloc_list::<program::Constant>(self.consts.len() as u32)?;
        for (i, c) in self.consts.iter().enumerate() {
            let at = consts.at(i as u32);
            match c.kind {
                kind::BOOL => a.at(at).set_bool(c.b != 0),
                kind::INT => a.at(at).set_int(c.b as i64),
                kind::UINT => a.at(at).set_uint(c.b),
                kind::DOUBLE => a.at(at).set_double(c.as_double()),
                kind::STR => {
                    let off = c.b as u32 as usize;
                    let s = a.alloc_str(core::str::from_utf8(&self.text[off..off + c.a as usize]).expect("constants are UTF-8"))?;
                    a.at(at).set_string(s);
                }
                k => unreachable!("constant of kind {k}"),
            }
        }
        a.at(r).set_consts(consts);
        let selects = a.alloc_list::<program::Select>(self.selects.len() as u32)?;
        for (i, s) in self.selects.iter().enumerate() {
            let mut x = a.at(selects.at(i as u32));
            x.set_field(s.field);
            x.set_name(s.name);
            x.set_offset(s.offset);
            x.set_load(s.load);
        }
        a.at(r).set_selects(selects);
        let regexes = a.alloc_list::<program::Regex>(self.regexes.len() as u32)?;
        for (i, re) in self.regexes.iter().enumerate() {
            let (code, ranges) = (a.alloc_slice(&re.code)?, a.alloc_slice(&re.ranges)?);
            let mut x = a.at(regexes.at(i as u32));
            x.set_start(re.start);
            x.set_code(code);
            x.set_ranges(ranges);
        }
        a.at(r).set_regexes(regexes);
        let mut out = a.at(r);
        let mut l = out.sizes();
        l.set_stack(self.sizes.stack);
        l.set_locals(self.sizes.locals);
        l.set_regex(self.sizes.regex);
        let t = &self.tables;
        let imports = a.alloc_list::<program::Import>(t.imports.len() as u32)?;
        for (i, &(link, interface)) in t.imports.iter().enumerate() {
            let mut x = a.at(imports.at(i as u32));
            x.set_link(link);
            x.set_interface(interface);
        }
        a.at(r).set_imports(imports);
        let values = a.alloc_list::<program::Value>(t.values.len() as u32)?;
        for (i, v) in t.values.iter().enumerate() {
            let mut x = a.at(values.at(i as u32));
            x.set_import(v.import);
            x.set_member(v.member);
            x.set_type(v.ty);
        }
        a.at(r).set_values(values);
        let hosts = a.alloc_list::<program::Host>(t.hosts.len() as u32)?;
        for (i, h) in t.hosts.iter().enumerate() {
            let mut x = a.at(hosts.at(i as u32));
            x.set_import(h.import);
            x.set_member(h.member);
        }
        a.at(r).set_hosts(hosts);
        let exports = a.alloc_list::<program::Export>(t.exports.len() as u32)?;
        for (i, e) in t.exports.iter().enumerate() {
            let mut x = a.at(exports.at(i as u32));
            x.set_link(e.link);
            x.set_interface(e.interface);
            x.set_member(e.member);
            x.set_func(e.func);
        }
        a.at(r).set_exports(exports);
        let sources = a.alloc_list::<program::SourceFile>(t.sources.len() as u32)?;
        for (i, s) in t.sources.iter().enumerate() {
            let (label, lines) = (a.alloc_str(&s.label)?, a.alloc_slice(&s.lines)?);
            let mut x = a.at(sources.at(i as u32));
            x.set_label(label);
            x.set_start(s.start);
            x.set_lines(lines);
        }
        a.at(r).set_sources(sources);
        Ok(())
    }
}

pub(crate) fn empty() -> Vec<u8> {
    let mut a = Arena::new();
    let r = a.alloc::<program::Program>().expect("an empty program fits");
    a.at(r).set_version(VERSION);
    a.into_vec()
}
