# The package of a template set

`pages` is a template set whose package, `pages/package.json`, uses `shop.json` as `shop`. Its world
imports the values `site` and `tags` of `data`, and the host funcs of `i18n`, and exports `pages`.
laze-gencheck's `tests/set.rs` links it through the views `templates/rust` generates for its
package, to host code and to another set, and other languages do the same with theirs.

The set compiles in HTML mode. `order` is rendered with the site of `site.json`, the tags `new`
and `sale`, the order of `order.json` and the coupon `TEN`, and writes `order.html` to its sink of
output. The host func `t` gives `Order` for `order`, and `label` the escaped title. `site.json` has a
URL the render filters, so `order` puts one report to its sink of reports.
