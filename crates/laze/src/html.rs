//! The package `laze:html` (`spec/html.json`): the trusted types [`Html`], [`Url`] and
//! [`ResourceUrl`], and the [`Report`] of a filter. A template set that writes HTML uses them
//! (`spec/template.md` HTML mode).
//!
//! These are the types that `laze gen` writes for the package, with three functions added:
//! [`HtmlRef::escape`], [`UrlRef::sanitize`] and [`Filter::message`]. Generated code uses this
//! module for `laze:html`.

use crate::view;

/// The package's name.
pub const NAME: &str = "laze:html";

/// HTML that starts and ends in element content, safe to write into a page as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Html<'a>(&'a str);

impl<'a> Html<'a> {
    /// `s` as it is. The caller vouches that it is safe HTML whose elements are all closed. Search
    /// for this name to audit an application.
    pub fn known_to_satisfy_contract(s: &'a str) -> Self {
        Self(s)
    }

    /// The text.
    pub fn as_str(self) -> &'a str {
        self.0
    }
}

impl<'a> view::Elem<'a> for Html<'a> {
    const SIZE: u32 = 8;
    const ALIGN: u32 = 4;

    fn of(v: view::View<'a>) -> Self {
        Self(view::Str(v).as_str())
    }
}

impl<'a> view::FamilyElem<'a> for Html<'a> {
    type Family = Html<'static>;
}

impl view::Family for Html<'static> {
    type View<'a> = Html<'a>;
    type Mut<'a> = HtmlMut<'a>;

    fn copy(src: Html<'_>, dst: &mut view::Arena, at: u32) -> Result<(), view::Error> {
        let s = dst.alloc_str(src.0)?;
        dst.place(at).put_str(0, s);
        Ok(())
    }
}

/// A string in an arena that is a [`Html`]: what a field or a result of the type is set to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HtmlRef(view::StrRef);

impl HtmlRef {
    /// `s` as it is. The caller vouches that it is safe HTML whose elements are all closed. Search
    /// for this name to audit an application.
    pub fn known_to_satisfy_contract(s: view::StrRef) -> Self {
        Self(s)
    }
}

/// The write view of [`Html`], which takes a [`HtmlRef`] and nothing else.
pub struct HtmlMut<'a>(view::Place<'a>);

impl<'a> view::ElemMut<'a> for HtmlMut<'a> {
    fn of(p: view::Place<'a>) -> Self {
        Self(p)
    }
}

impl HtmlMut<'_> {
    /// Points the value at `v`.
    pub fn set(&mut self, v: HtmlRef) {
        self.0.put_str(0, v.0);
    }
}

/// A URL that is safe to navigate to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Url<'a>(&'a str);

impl<'a> Url<'a> {
    /// `s` as it is. The caller vouches that it is safe to navigate to. Search for this name to
    /// audit an application.
    pub fn known_to_satisfy_contract(s: &'a str) -> Self {
        Self(s)
    }

    /// The text.
    pub fn as_str(self) -> &'a str {
        self.0
    }
}

impl<'a> view::Elem<'a> for Url<'a> {
    const SIZE: u32 = 8;
    const ALIGN: u32 = 4;

    fn of(v: view::View<'a>) -> Self {
        Self(view::Str(v).as_str())
    }
}

impl<'a> view::FamilyElem<'a> for Url<'a> {
    type Family = Url<'static>;
}

impl view::Family for Url<'static> {
    type View<'a> = Url<'a>;
    type Mut<'a> = UrlMut<'a>;

    fn copy(src: Url<'_>, dst: &mut view::Arena, at: u32) -> Result<(), view::Error> {
        let s = dst.alloc_str(src.0)?;
        dst.place(at).put_str(0, s);
        Ok(())
    }
}

/// A string in an arena that is a [`Url`]: what a field or a result of the type is set to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UrlRef(view::StrRef);

impl UrlRef {
    /// `s` as it is. The caller vouches that it is safe to navigate to. Search for this name to
    /// audit an application.
    pub fn known_to_satisfy_contract(s: view::StrRef) -> Self {
        Self(s)
    }
}

/// The write view of [`Url`], which takes a [`UrlRef`] and nothing else.
pub struct UrlMut<'a>(view::Place<'a>);

impl<'a> view::ElemMut<'a> for UrlMut<'a> {
    fn of(p: view::Place<'a>) -> Self {
        Self(p)
    }
}

impl UrlMut<'_> {
    /// Points the value at `v`.
    pub fn set(&mut self, v: UrlRef) {
        self.0.put_str(0, v.0);
    }
}

/// A URL that the application controls, which it may load as code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceUrl<'a>(&'a str);

impl<'a> ResourceUrl<'a> {
    /// `s` as it is. The caller vouches that the application controls what is there. Search for
    /// this name to audit an application.
    pub fn known_to_satisfy_contract(s: &'a str) -> Self {
        Self(s)
    }

    /// The text.
    pub fn as_str(self) -> &'a str {
        self.0
    }
}

impl<'a> view::Elem<'a> for ResourceUrl<'a> {
    const SIZE: u32 = 8;
    const ALIGN: u32 = 4;

    fn of(v: view::View<'a>) -> Self {
        Self(view::Str(v).as_str())
    }
}

impl<'a> view::FamilyElem<'a> for ResourceUrl<'a> {
    type Family = ResourceUrl<'static>;
}

impl view::Family for ResourceUrl<'static> {
    type View<'a> = ResourceUrl<'a>;
    type Mut<'a> = ResourceUrlMut<'a>;

    fn copy(src: ResourceUrl<'_>, dst: &mut view::Arena, at: u32) -> Result<(), view::Error> {
        let s = dst.alloc_str(src.0)?;
        dst.place(at).put_str(0, s);
        Ok(())
    }
}

/// A string in an arena that is a [`ResourceUrl`]: what a field or a result of the type is set to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceUrlRef(view::StrRef);

impl ResourceUrlRef {
    /// `s` as it is. The caller vouches that the application controls what is there. Search for
    /// this name to audit an application.
    pub fn known_to_satisfy_contract(s: view::StrRef) -> Self {
        Self(s)
    }
}

/// The write view of [`ResourceUrl`], which takes a [`ResourceUrlRef`] and nothing else.
pub struct ResourceUrlMut<'a>(view::Place<'a>);

impl<'a> view::ElemMut<'a> for ResourceUrlMut<'a> {
    fn of(p: view::Place<'a>) -> Self {
        Self(p)
    }
}

impl ResourceUrlMut<'_> {
    /// Points the value at `v`.
    pub fn set(&mut self, v: ResourceUrlRef) {
        self.0.put_str(0, v.0);
    }
}

impl HtmlRef {
    /// Allocates `s` as HTML text: `&`, `<`, `>`, `"` and `'` become character references, and NUL
    /// and ESC become U+FFFD. The result is safe for any `s`.
    #[cfg(feature = "runtime")]
    pub fn escape(a: &mut view::Arena, s: &str) -> Result<HtmlRef, view::Error> {
        use crate::{formats::program::Escaper, templates::escape::{Escaped, Fill}};
        let text = Escaped::Value(Escaper::Text, s.as_bytes());
        let n = u32::try_from(text.count()).map_err(|_| a.too_large())?;
        let at = a.alloc_raw(n, 1)?;
        text.write(&mut Fill { to: &mut a.as_bytes_mut()[at as usize..][..n as usize], n: 0 });
        Ok(HtmlRef(a.str_at(at, n)))
    }
}

impl UrlRef {
    /// Allocates `s` if it has no scheme, or has the scheme `http`, `https`, `mailto` or `tel` in
    /// any case, and allocates `about:invalid#laze` otherwise. The result is safe for any `s`. A
    /// template applies the same check to a string at the start of a URL attribute.
    #[cfg(feature = "runtime")]
    pub fn sanitize(a: &mut view::Arena, s: &str) -> Result<UrlRef, view::Error> {
        use crate::templates::escape::{safe_scheme, INVALID_URL};
        Ok(UrlRef(a.alloc_str(if safe_scheme(s.as_bytes()) { s } else { INVALID_URL })?))
    }
}

crate::view_enum! {
    /// A filter that a hole's value may pass through.
    pub enum Filter: PACKAGE.at(0) {
        Url = 0 => "url",
        ResourceComponent = 1 => "resourceComponent",
    }
}

impl Filter {
    /// What the filter replaced, and what it wrote in its place.
    pub fn message(self) -> &'static str {
        match self {
            Filter::Url => "a URL with a scheme other than http, https, mailto or tel, written as about:invalid#laze",
            Filter::ResourceComponent => {
                "a resource URL component other than [A-Za-z0-9._~-]* without a leading dot, written as laze-invalid"
            }
        }
    }
}

crate::view_struct! {
    /// A hole whose value a filter replaced. The render went on with the filter's placeholder in
    /// its place.
    pub struct Report, ReportMut: PACKAGE.at(2);
}

impl<'a> Report<'a> {
    /// The label of the hole's source.
    #[inline]
    pub fn label(self) -> view::Str<'a> {
        self.0.read::<view::Field<Self, 0>, _>()
    }

    /// The hole's line, from 1.
    #[inline]
    pub fn line(self) -> u32 {
        self.0.read::<view::Field<Self, 1>, _>()
    }

    /// The hole's byte in its line, from 1.
    #[inline]
    pub fn col(self) -> u32 {
        self.0.read::<view::Field<Self, 2>, _>()
    }

    /// The filter that replaced its value.
    #[inline]
    pub fn filter(self) -> Filter {
        self.0.read::<view::Field<Self, 3>, _>()
    }
}

impl<'a> ReportMut<'a> {
    /// The label of the hole's source.
    #[inline]
    pub fn set_label(&mut self, v: view::StrRef) {
        self.0.write::<view::Field<Report, 0>, _>(v)
    }

    /// The hole's line, from 1.
    #[inline]
    pub fn set_line(&mut self, v: u32) {
        self.0.write::<view::Field<Report, 1>, _>(v)
    }

    /// The hole's byte in its line, from 1.
    #[inline]
    pub fn set_col(&mut self, v: u32) {
        self.0.write::<view::Field<Report, 2>, _>(v)
    }

    /// The filter that replaced its value.
    #[inline]
    pub fn set_filter(&mut self, v: Filter) {
        self.0.write::<view::Field<Report, 3>, _>(v)
    }
}

impl core::fmt::Display for Report<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}:{}:{}: {}", self.label().as_str(), self.line(), self.col(), self.filter().message())
    }
}

/// This package's `.laze` file (`spec/bundle.md`).
pub const BUNDLE: &[u8] = include_bytes!("html.laze");

/// The identity of this schema. Generated code that uses `laze:html` checks it.
pub const SCHEMA_HASH: &str = "sha256:ccbce519c7736f5585a91f9e9b142f484cedf06ac863fc4a34ab9c3bdd4d1a6c";

/// This schema and the schemas it imports, each after those it imports.
pub static SCHEMAS: [crate::Linked<'static>; 1] = [crate::Linked::embed(BUNDLE, SCHEMA_HASH, &[])];

/// This schema, the last of [`SCHEMAS`].
pub const PACKAGE: crate::Package<'static> = crate::Package { schemas: &SCHEMAS, schema: 0 };

/// The enum `filter`.
pub const TYPE_FILTER: crate::Type<'static> = PACKAGE.at(0);

/// The trusted type `html`.
pub const TYPE_HTML: crate::Type<'static> = PACKAGE.at(1);

/// The record `report`.
pub const TYPE_REPORT: crate::Type<'static> = PACKAGE.at(2);

/// The trusted type `resourceUrl`.
pub const TYPE_RESOURCE_URL: crate::Type<'static> = PACKAGE.at(3);

/// The trusted type `url`.
pub const TYPE_URL: crate::Type<'static> = PACKAGE.at(4);

/// A trusted type of `laze:html`.
#[cfg(feature = "compile")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrustedKind {
    Html,
    Url,
    ResourceUrl,
}

#[cfg(feature = "compile")]
impl TrustedKind {
    /// The trusted type of `laze:html` that `t` is, with its references followed.
    pub(crate) fn of(t: crate::Type<'_>) -> Option<TrustedKind> {
        match t.trusted()? {
            (crate::html::NAME, "html") => Some(TrustedKind::Html),
            (crate::html::NAME, "url") => Some(TrustedKind::Url),
            (crate::html::NAME, "resourceUrl") => Some(TrustedKind::ResourceUrl),
            _ => None,
        }
    }
}
