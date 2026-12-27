use alloc::{string::ToString, vec::Vec};
use crate::generator;
use laze::formats::layout::WorldEntry;
use laze::link::ArgKind;
use laze::view::{Arena, Error, List, ListRef};
use laze::{wasm, Package};

/// Allocates a [`generator::WasmWorld`] for each world of `p`.
pub(crate) fn write(p: Package<'_>, a: &mut Arena) -> Result<ListRef<generator::WasmWorld<'static>>, Error> {
    let worlds = p.linked().layout.worlds();
    let decls = p.linked().schema.declarations().entries();
    let out = a.alloc_list::<generator::WasmWorld>(worlds.len())?;
    for (i, w) in (0..).zip(worlds.iter()) {
        let name = a.alloc_str(decls.get(w.node()).key().as_str())?;
        let (imports, exports) = (side(p, w.imports(), a)?, side(p, w.exports(), a)?);
        let mut m = a.at(out.at(i));
        m.set_name(name);
        m.set_imports(imports);
        m.set_exports(exports);
    }
    Ok(out)
}

fn side(p: Package<'_>, entries: List<'_, WorldEntry<'_>>, a: &mut Arena) -> Result<ListRef<generator::WasmInterface<'static>>, Error> {
    let out = a.alloc_list::<generator::WasmInterface>(entries.len())?;
    for (i, e) in (0..).zip(entries.iter()) {
        let of = match e.package() {
            0 => p,
            k => p.import(k - 1),
        };
        let x = of.interface_at(e.interface());
        let (name, module) = (a.alloc_str(x.name())?, a.alloc_str(&wasm::module_name(x).to_string())?);
        let members = a.alloc_list::<generator::WasmFunc>(x.members().len())?;
        for (j, member) in (0..).zip(x.members().iter()) {
            let name = a.alloc_str(member.name().as_str())?;
            let field = a.alloc_str(&wasm::field_name(member.name().as_str()).to_string())?;
            let params: Vec<&str> =
                member.params().iter().flat_map(|p| wasm::params(x.at(p.type_()))).map(|t| t.name()).collect();
            let params = a.alloc_strs(&params)?;
            let result = member.type_().get().map(|t| x.at(t));
            let result_name = result.map(|t| a.alloc_str(wasm::result(t).name())).transpose()?;
            let mut f = a.at(members.at(j));
            f.set_name(name);
            f.set_field(field);
            f.set_params(params);
            if let (Some(t), Some(r)) = (result, result_name) {
                f.result().insert().set(r);
                f.set_memory(t.arg_kind() != ArgKind::Scalar);
            }
        }
        let mut m = a.at(out.at(i));
        m.set_schema(e.package());
        m.set_name(name);
        m.set_module(module);
        m.set_members(members);
    }
    Ok(out)
}
