use laze::Package;

pub fn add<'a>(schema: Package<'a>, all: &mut Vec<Package<'a>>) {
    if all.iter().any(|l| l.linked().hash == schema.linked().hash) {
        return;
    }
    (0..schema.linked().imports.len() as u32).for_each(|i| add(schema.import(i), all));
    all.push(schema);
}
