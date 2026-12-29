//! What a field's type says about its value.

use proc_macro2::TokenStream;
use quote::quote;
use syn::Type;

/// Returns `true` for the `String` path type.
///
/// Accepts only:
/// - `String` (bare, single-segment)
/// - `std::string::String` (fully qualified standard library path)
/// - `alloc::string::String` (fully qualified alloc path for `no_std` contexts)
///
/// A user-defined type whose last segment is `String` but that does not match
/// one of these three forms is **not** treated as a string type, which prevents
/// accidental string-extraction code generation for unrelated user types.
///
/// **Shadowing caveat:** bare `String` (single-segment, no path prefix) is matched
/// by name only. If a crate shadows the standard-library `String` with a local type
/// of the same name, this function will still classify it as a string type and the
/// derive macro will generate incorrect string-extraction code rather than a
/// composite or element parse. To avoid this, always use the fully-qualified path
/// (`std::string::String`) in struct fields when `String` is shadowed in scope.
pub fn is_string_type(ty: &Type) -> bool {
    let Type::Path(p) = ty else { return false };
    // Single-segment bare "String"
    if p.path.is_ident("String") {
        return true;
    }
    // Fully-qualified std::string::String or alloc::string::String
    let segs = &p.path.segments;
    segs.len() == 3
        && (segs[0].ident == "std" || segs[0].ident == "alloc")
        && segs[1].ident == "string"
        && segs[2].ident == "String"
}

/// Returns `true` for `&str` or `&'_ str` reference types.
fn is_str_ref_type(ty: &Type) -> bool {
    let Type::Reference(r) = ty else { return false };
    matches!(r.elem.as_ref(), Type::Path(p) if p.path.is_ident("str"))
}

/// `T` when `ty` is `<name><T>`.
fn wrapped<'t>(ty: &'t Type, name: &str) -> Option<&'t Type> {
    let Type::Path(path) = ty else { return None };
    let segment = path.path.segments.last().filter(|s| s.ident == name)?;
    let syn::PathArguments::AngleBracketed(args) = &segment.arguments else {
        return None;
    };
    match args.args.first()? {
        syn::GenericArgument::Type(inner) => Some(inner),
        _ => None,
    }
}

/// How often a field's type holds its value.
#[derive(Clone, Copy)]
pub enum Shape<'t> {
    /// `T`
    One(&'t Type),
    /// `Option<T>`
    Optional(&'t Type),
    /// `Vec<T>`
    Many(&'t Type),
}

impl<'t> Shape<'t> {
    pub fn of(ty: &'t Type) -> Self {
        if let Some(inner) = wrapped(ty, "Option") {
            Self::Optional(inner)
        } else if let Some(inner) = wrapped(ty, "Vec") {
            Self::Many(inner)
        } else {
            Self::One(ty)
        }
    }

    pub fn inner(self) -> &'t Type {
        match self {
            Self::One(ty) | Self::Optional(ty) | Self::Many(ty) => ty,
        }
    }

    /// The `min` and `max` of the place the field fills.
    pub fn bounds(self) -> TokenStream {
        match self {
            Self::One(_) => quote! { 1, ::core::option::Option::Some(1) },
            Self::Optional(_) => quote! { 0, ::core::option::Option::Some(1) },
            Self::Many(_) => quote! { 0, ::core::option::Option::None },
        }
    }
}

/// Whether `ty` holds a decimal number, which is written with the decimal mark
/// in use: `f32`, `f64` and `edifact::DecimalFloat<T>`.
fn is_decimal_type(ty: &Type) -> bool {
    matches!(ty, Type::Path(p) if p.path.segments.last().is_some_and(
        |s| s.ident == "f32" || s.ident == "f64" || s.ident == "DecimalFloat"
    ))
}

/// The text of `__v: &ty`, as a `Result<Cow<str>, EdifactError>`.
pub fn to_text(ty: &Type) -> TokenStream {
    if is_string_type(ty) {
        quote! { ::core::result::Result::Ok(::std::borrow::Cow::Borrowed(__v.as_str())) }
    } else if is_str_ref_type(ty) {
        quote! { ::core::result::Result::Ok(::std::borrow::Cow::Borrowed(*__v)) }
    } else if is_decimal_type(ty) {
        quote! { ::edifact::__derive::decimal(__v, __mark) }
    } else {
        quote! {
            ::core::result::Result::Ok(::std::borrow::Cow::Owned(
                ::std::string::ToString::to_string(__v),
            ))
        }
    }
}

/// A `ty` from `__v: &str` read at `__slot`; may use `?`.
pub fn from_text(ty: &Type) -> TokenStream {
    if is_string_type(ty) {
        quote! { ::std::string::String::from(__v) }
    } else if is_decimal_type(ty) {
        quote! { __slot.decimal::<#ty>(__v)? }
    } else {
        quote! { __slot.parse::<#ty>(__v)? }
    }
}
