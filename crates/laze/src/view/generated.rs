/// Defines the read view and the write view of a record, tuple, variant, result or flags type.
/// `laze gen` writes the calls, each followed by `impl` blocks with the accessors.
///
/// ```ignore
/// laze::view_struct! {
///     /// A person's public profile.
///     pub struct Profile, ProfileMut: PACKAGE.at(3);
/// }
/// ```
///
/// After the names of the views comes the [`Type`](crate::Type). Its size and alignment are those
/// in the layout of the schema's file. The call defines:
///
/// - `Profile<'a>`, a `Copy` view of a [`View`](crate::view::View). It implements
///   [`Elem`](crate::view::Elem), [`Typed`](crate::view::Typed) and `Debug`, which shows the value
///   with its schema's names.
/// - `ProfileMut<'a>`, a view of a [`Place`](crate::view::Place) that implements
///   [`ElemMut`](crate::view::ElemMut).
/// - [`Family`](crate::view::Family) for `Profile<'static>`, which links the two.
///
/// Neither view has methods of its own, so the names in the `impl` blocks can't clash with one.
///
/// A list, map, option or box that contains itself is a struct around the type that its declaration
/// names. It has the write view of that type:
///
/// ```ignore
/// laze::view_struct! {
///     /// Comments and the replies to them.
///     pub struct Thread as List<'static, Thread<'static>>: PACKAGE.at(4);
/// }
/// ```
// `verify/Proofs/Generated.lean` states by hand what this writes of `Elem`, `Typed` and `Reads`. Change both together.
#[doc(hidden)]
#[macro_export]
macro_rules! view_struct {
    (
        $(#[$meta:meta])*
        pub struct $name:ident, $mut:ident: $type:expr;
    ) => {
        $crate::view_struct!(@read [$(#[$meta])*] $name, $type);

        impl $crate::view::Family for $name<'static> {
            type View<'a> = $name<'a>;
            type Mut<'a> = $mut<'a>;
            const FLAT: bool = <Self as $crate::view::Typed>::TYPE.is($crate::formats::layout::NodeKind::Flags);

            #[inline]
            fn copy(src: $name<'_>, dst: &mut $crate::view::Arena, at: u32) -> ::core::result::Result<(), $crate::view::Error> {
                if Self::FLAT {
                    dst.place(at).put_raw(src.0, <Self as $crate::view::Elem>::SIZE);
                    return ::core::result::Result::Ok(());
                }
                <Self as $crate::view::Typed>::TYPE.copy_to(src.0, dst, at)
            }
        }

        #[doc = concat!("The write view of [`", stringify!($name), "`].")]
        pub struct $mut<'a>(pub $crate::view::Place<'a>);

        impl<'a> $crate::view::ElemMut<'a> for $mut<'a> {
            #[inline]
            fn of(p: $crate::view::Place<'a>) -> Self {
                Self(p)
            }
        }
    };
    (
        $(#[$meta:meta])*
        pub struct $name:ident as $of:ty: $type:expr;
    ) => {
        $crate::view_struct!(@read [$(#[$meta])*] $name, $type);

        impl $crate::view::Family for $name<'static> {
            type View<'a> = $name<'a>;
            type Mut<'a> = $crate::view::MutOf<'a, $of>;

            fn copy(src: $name<'_>, dst: &mut $crate::view::Arena, at: u32) -> ::core::result::Result<(), $crate::view::Error> {
                <Self as $crate::view::Typed>::TYPE.copy_to(src.0, dst, at)
            }
        }
    };
    (@read [$(#[$meta:meta])*] $name:ident, $type:expr) => {
        $(#[$meta])*
        #[derive(Clone, Copy)]
        pub struct $name<'a>(pub $crate::view::View<'a>);

        impl<'a> $crate::view::Elem<'a> for $name<'a> {
            const SIZE: u32 = <Self as $crate::view::Typed>::TYPE.size();
            const ALIGN: u32 = <Self as $crate::view::Typed>::TYPE.align();
            #[inline]
            fn of(v: $crate::view::View<'a>) -> Self {
                Self(v)
            }
        }

        impl<'a> $crate::view::FamilyElem<'a> for $name<'a> {
            type Family = $name<'static>;
        }

        impl $crate::view::Typed for $name<'_> {
            const TYPE: $crate::Type<'static> = $type;
        }

        impl<'a, N: $crate::view::Typed> $crate::view::Reads<'a, N> for $name<'a> {
            const READS: bool = N::TYPE.is_same(<Self as $crate::view::Typed>::TYPE);
        }

        impl ::core::fmt::Debug for $name<'_> {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                ::core::fmt::Debug::fmt(&<Self as $crate::view::Typed>::TYPE.debug(self.0), f)
            }
        }
    };
}

/// Defines the Rust enum of an enum type. `laze gen` writes the calls.
///
/// ```ignore
/// laze::view_enum! {
///     /// What an employee does.
///     pub enum Role: PACKAGE.at(4) {
///         Engineer = 0 => "engineer",
///         Manager = 1 => "manager",
///     }
/// }
/// ```
///
/// After the name comes the [`Type`](crate::Type). Each case has its discriminant and its name in the
/// schema. The enum has `from_disc` and `name`, and
/// implements [`Elem`](crate::view::Elem), [`Typed`](crate::view::Typed),
/// [`Family`](crate::view::Family), [`Scalar`](crate::view::Scalar), [`Bits`](crate::link::Bits)
/// and `Display`, which writes the name.
// `verify/Proofs/Generated.lean` states by hand what this writes of `Elem`, `Typed` and `Reads`. Change both together.
#[doc(hidden)]
#[macro_export]
macro_rules! view_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident: $package:ident.at($index:literal) {
            $($case:ident = $disc:literal => $text:literal,)*
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name {
            $(#[doc = concat!("`", $text, "`")] $case = $disc,)*
        }

        impl $name {
            /// The case of discriminant `d`, or `None` if there is none.
            #[inline]
            pub const fn from_disc(d: u32) -> ::core::option::Option<Self> {
                match d {
                    $($disc => ::core::option::Option::Some(Self::$case),)*
                    _ => ::core::option::Option::None,
                }
            }

            /// The name of the case in the schema.
            #[inline]
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$case => $text,)*
                }
            }
        }

        impl ::core::fmt::Display for $name {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.write_str(self.name())
            }
        }

        impl<'a> $crate::view::Elem<'a> for $name {
            const SIZE: u32 = {
                let ty = <Self as $crate::view::Typed>::TYPE;
                assert!(
                    ty.is($crate::formats::layout::NodeKind::Enum) && [$($disc),*].len() == ty.labels() as usize,
                    "the enum has other cases in the schema: regenerate its file"
                );
                ty.size()
            };
            const ALIGN: u32 = <Self as $crate::view::Typed>::TYPE.align();
            #[inline]
            fn of(v: $crate::view::View<'a>) -> Self {
                Self::from_disc(v.uint(0, <Self as $crate::view::Elem>::SIZE) as u32).expect("bad discriminant")
            }
        }

        impl<'a> $crate::view::FamilyElem<'a> for $name {
            type Family = $name;
        }

        impl $crate::view::Typed for $name {
            const TYPE: $crate::Type<'static> = $package.at($index);
        }

        impl<'a, N: $crate::view::Typed> $crate::view::Reads<'a, N> for $name {
            const READS: bool = N::TYPE.is_same(<Self as $crate::view::Typed>::TYPE);
        }

        impl $crate::link::Bits for $name {
            #[inline]
            fn into_bits(self) -> u64 {
                self as u64
            }

            #[inline]
            fn try_from_bits(bits: u64) -> ::core::option::Option<Self> {
                Self::from_disc(u32::try_from(bits).ok()?)
            }
        }

        impl $crate::view::Family for $name {
            type View<'a> = $name;
            type Mut<'a> = $crate::view::Slot<'a, $name>;
            const FLAT: bool = true;

            #[inline]
            fn copy(src: $name, dst: &mut $crate::view::Arena, at: u32) -> ::core::result::Result<(), $crate::view::Error> {
                $crate::view::Scalar::store(src, &mut dst.place(at));
                ::core::result::Result::Ok(())
            }
        }

        impl $crate::view::Scalar for $name {
            const KIND: $crate::formats::layout::NodeKind = $crate::formats::layout::NodeKind::Enum;

            #[inline]
            fn store(self, p: &mut $crate::view::Place<'_>) {
                p.put_disc(<Self as $crate::view::Elem>::SIZE, self as u32)
            }

            fn store_all(xs: &[Self], to: &mut [u8]) {
                let size = <Self as $crate::view::Elem>::SIZE as usize;
                for (x, b) in xs.iter().zip(to.chunks_exact_mut(size)) {
                    b.copy_from_slice(&(*x as u32).to_le_bytes()[..size]);
                }
            }
        }
    };
}
