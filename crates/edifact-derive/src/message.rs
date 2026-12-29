//! Message and segment group structs: one field per segment or group, in
//! message order.

use crate::attrs::{NamedField, Struct};
use crate::types::Shape;
use proc_macro2::TokenStream;
use quote::quote;

fn qualifier(field: &NamedField<'_>) -> TokenStream {
    match &field.attrs.qualifier {
        Some(code) => quote! { ::core::option::Option::Some(#code) },
        None => quote! { ::core::option::Option::None },
    }
}

pub fn serialize(parsed: &Struct<'_>) -> TokenStream {
    let name = parsed.name;
    let fields = parsed.fields.iter().map(|field| {
        let ident = field.ident;
        let one = match &field.attrs.qualifier {
            Some(code) => quote! { ::edifact::__derive::emit_qualified(__v, #code, __emitter)?; },
            None => quote! { ::edifact::EdifactSerialize::edifact_serialize(__v, __emitter)?; },
        };
        match Shape::of(field.ty) {
            Shape::One(_) => quote! { { let __v = &self.#ident; #one } },
            Shape::Optional(_) | Shape::Many(_) => {
                quote! { for __v in self.#ident.iter() { #one } }
            }
        }
    });
    quote! {
        #[automatically_derived]
        impl ::edifact::EdifactSerialize for #name {
            fn edifact_serialize<__E: ::edifact::EventEmitter>(
                &self,
                __emitter: &mut __E,
            ) -> ::core::result::Result<(), ::edifact::EdifactError> {
                #(#fields)*
                ::core::result::Result::Ok(())
            }
        }
    }
}

/// The schema entries of `fields`, one per field.
fn entries(fields: &[NamedField<'_>]) -> impl Iterator<Item = TokenStream> {
    fields.iter().map(|field| {
        let shape = Shape::of(field.ty);
        let (inner, bounds) = (shape.inner(), shape.bounds());
        if field.attrs.group {
            quote! { ::edifact::__derive::group_entry::<#inner>(#bounds) }
        } else {
            let qualifier = qualifier(field);
            quote! {
                ::core::result::Result::Ok(
                    ::edifact::__derive::segment_entry::<#inner>(#qualifier, #bounds)
                )
            }
        }
    })
}

/// `field: value,` for each of `fields`, read from `__instance` place by place.
fn placed(fields: &[NamedField<'_>]) -> impl Iterator<Item = TokenStream> {
    fields.iter().enumerate().map(|(index, field)| {
        let ident = field.ident;
        let shape = Shape::of(field.ty);
        let inner = shape.inner();
        let (one, many) = if field.attrs.group {
            (quote! { read_group }, quote! { read_groups })
        } else {
            (quote! { read_segment }, quote! { read_segments })
        };
        let value = match shape {
            Shape::One(_) => quote! {
                __instance.require(#index, __instance.#one::<#inner>(#index)?)?
            },
            Shape::Optional(_) => quote! { __instance.#one::<#inner>(#index)? },
            Shape::Many(_) => quote! { __instance.#many::<#inner>(#index)? },
        };
        quote! { #ident: #value, }
    })
}

pub fn deserialize(parsed: &Struct<'_>) -> TokenStream {
    let name = parsed.name;
    let body = if parsed.has_groups() {
        let entries = entries(&parsed.fields);
        let values = placed(&parsed.fields);
        let allow_unplaced = parsed.attrs.allow_unplaced.is_some();
        quote! {
            static __SCHEMA: ::std::sync::OnceLock<::edifact::group::GroupSchema> =
                ::std::sync::OnceLock::new();
            ::edifact::__derive::read_message(
                &__SCHEMA,
                stringify!(#name),
                || ::std::vec![#(#entries),*],
                #allow_unplaced,
                __segments,
                |__instance| ::core::result::Result::Ok(Self { #(#values)* }),
            )
        }
    } else {
        let values = parsed.fields.iter().map(|field| {
            let ident = field.ident;
            let qualifier = qualifier(field);
            let shape = Shape::of(field.ty);
            let inner = shape.inner();
            let value = match shape {
                Shape::Optional(_) => quote! {
                    ::edifact::__derive::first::<#inner>(__segments, #qualifier)?
                },
                Shape::Many(_) => quote! {
                    ::edifact::__derive::all::<#inner>(__segments, #qualifier)?
                },
                Shape::One(_) if field.attrs.qualifier.is_some() => quote! {
                    ::edifact::__derive::required::<#inner>(__segments, #qualifier)?
                },
                // Also a nested message struct, which has no tag of its own.
                Shape::One(_) => quote! {
                    <#inner as ::edifact::EdifactDeserialize>::edifact_deserialize(__segments)?
                },
            };
            quote! { #ident: #value, }
        });
        quote! { ::core::result::Result::Ok(Self { #(#values)* }) }
    };
    quote! {
        #[automatically_derived]
        impl ::edifact::EdifactDeserialize for #name {
            fn edifact_deserialize(
                __segments: &[::edifact::Segment<'_>],
            ) -> ::core::result::Result<Self, ::edifact::EdifactError> {
                #body
            }
        }
    }
}

pub fn deserialize_group(parsed: &Struct<'_>, group: &str) -> TokenStream {
    let name = parsed.name;
    let (trigger, rest) = parsed
        .fields
        .split_first()
        .expect("a group struct has its trigger");
    let (trigger_ident, trigger_type) = (trigger.ident, trigger.ty);
    let trigger_qualifier = qualifier(trigger);
    let entries = entries(rest);
    let values = placed(rest);
    quote! {
        #[automatically_derived]
        impl ::edifact::EdifactGroup for #name {
            fn group_def(
                __min: u32,
                __max: ::core::option::Option<u32>,
            ) -> ::core::result::Result<::edifact::group::GroupDef, ::edifact::EdifactError> {
                ::edifact::__derive::group_def::<#trigger_type>(
                    #group,
                    #trigger_qualifier,
                    [#(#entries),*],
                    __min,
                    __max,
                )
            }

            fn from_instance(
                __instance: &::edifact::group::GroupInstance<'_, '_, '_>,
            ) -> ::core::result::Result<Self, ::edifact::EdifactError> {
                ::core::result::Result::Ok(Self {
                    #trigger_ident: __instance.read_trigger::<#trigger_type>()?,
                    #(#values)*
                })
            }
        }
    }
}
