//! Segment structs: one field per data element or component.

use crate::attrs::{NamedField, Position, Struct};
use crate::types::{Shape, from_text, to_text};
use proc_macro2::TokenStream;
use quote::quote;

/// The position a field maps to, as `usize` and `bool` expressions.
///
/// A field addressed by data element identifier gets its position from the
/// layout during const evaluation, so a stale identifier is a compile error.
struct Slot {
    element: TokenStream,
    component: TokenStream,
    /// Whether the field addresses a component inside a composite: decides
    /// between `E021` and `E008`.
    in_composite: TokenStream,
}

/// The slot of every field, and the `const` items they and their checks need.
struct Layout {
    consts: TokenStream,
    slots: Vec<Slot>,
}

/// Whether the struct qualifier is a pattern, which leaves the value to a field.
fn is_pattern(qualifier: &str) -> bool {
    qualifier.contains('*')
}

/// The zero-based element index of `field`, the `index`-th; `None` when only
/// the layout knows it.
fn static_element(field: &NamedField<'_>, index: usize) -> Option<usize> {
    match &field.attrs.element {
        Some(Position::Index(element)) => Some(*element as usize),
        Some(Position::Code(_)) => None,
        None => Some(index),
    }
}

/// Refuse fields that share a position: one of them would be lost on writing.
///
/// Fields addressed by identifier have no position yet; [`layout`] checks them
/// in the same way during const evaluation.
fn check_positions(parsed: &Struct<'_>) -> syn::Result<()> {
    let qualifier = parsed.attrs.qualifier.as_deref();
    let mut seen: Vec<(usize, usize, &NamedField<'_>)> = Vec::new();
    for (index, field) in parsed.fields.iter().enumerate() {
        let Some(element) = static_element(field, index) else {
            continue;
        };
        let component = field.attrs.component.unwrap_or(0) as usize;
        let (ident, composite) = (field.ident, field.attrs.composite);
        let span = field
            .attrs
            .element_span
            .or(field.attrs.component_span)
            .unwrap_or_else(|| ident.span());
        if element == 0
            && (component == 0 || composite)
            && qualifier.is_some_and(|q| !is_pattern(q))
        {
            return Err(syn::Error::new(
                span,
                format!(
                    "field `{ident}`: cannot use #[edifact(qualifier = ...)] with a field at \
                     element = 0 without component >= 1; the qualifier owns element 0 component 0"
                ),
            ));
        }
        for (other_element, other_component, other) in &seen {
            if *other_element != element {
                continue;
            }
            if composite || other.attrs.composite {
                return Err(syn::Error::new(
                    ident.span(),
                    format!(
                        "field `{ident}`: element {element} is already mapped by field `{}`; a \
                         #[edifact(composite)] field spans the whole element",
                        other.ident
                    ),
                ));
            }
            if *other_component == component {
                return Err(syn::Error::new(
                    ident.span(),
                    format!(
                        "field `{ident}` maps to element {element} component {component}, which is \
                         already claimed by field `{}`; give each field a distinct \
                         `#[edifact(element = ..., component = ...)]` slot",
                        other.ident
                    ),
                ));
            }
        }
        seen.push((element, component, field));
    }
    if parsed.attrs.layout.is_none()
        && qualifier.is_some_and(is_pattern)
        && !seen
            .iter()
            .any(|(e, c, f)| (*e, *c) == (0, 0) && !f.attrs.composite && !f.attrs.repeat)
    {
        return Err(syn::Error::new(
            parsed.attrs.qualifier_span.unwrap_or(parsed.name.span()),
            "a qualifier pattern matches several codes; add a field at element = 0 to hold the \
             one that was read",
        ));
    }
    Ok(())
}

fn layout(parsed: &Struct<'_>) -> syn::Result<Layout> {
    check_positions(parsed)?;
    let mut consts: Vec<TokenStream> = Vec::new();
    let mut slots: Vec<Slot> = Vec::with_capacity(parsed.fields.len());
    for (index, field) in parsed.fields.iter().enumerate() {
        let (ident, attrs) = (field.ident, &field.attrs);
        let component = attrs.component.unwrap_or(0) as usize;
        let explicit = attrs.component.is_some();
        if let Some(element) = static_element(field, index) {
            slots.push(Slot {
                element: quote! { #element },
                component: quote! { #component },
                in_composite: quote! { #explicit },
            });
            continue;
        }
        let Some(Position::Code(code)) = &attrs.element else {
            unreachable!("every other position is static");
        };
        let span = attrs.element_span.unwrap_or_else(|| ident.span());
        let Some(layout) = &parsed.attrs.layout else {
            return Err(syn::Error::new(
                span,
                format!(
                    "field `{ident}`: `element = \"{code}\"` addresses a UN/EDIFACT data \
                     element identifier, which needs a directory to resolve against; add \
                     #[edifact(layout = path::to::SEGMENT_DEFINITION)] to the struct"
                ),
            ));
        };
        let slot = syn::Ident::new(&format!("__EDIFACT_SLOT_{index}"), span);
        let unknown = format!(
            "field `{ident}`: data element {code} is not defined exactly once in the \
             segment layout — check the identifier against the directory"
        );
        consts.push(quote! {
            const _: () = ::core::assert!(#layout.code_positions(#code) == 1, #unknown);
        });
        // The guard above reports an unresolvable identifier by name;
        // short-circuiting keeps `element_slot` from a second, vaguer panic.
        let (resolved, in_composite) = if explicit {
            let conflict = format!(
                "field `{ident}`: `component = N` may only accompany an identifier that \
                 names a whole data element, but {code} names a component inside one"
            );
            consts.push(quote! {
                const _: () = ::core::assert!(#layout.component_slot(#code) == 0, #conflict);
            });
            (quote! { #component }, quote! { true })
        } else {
            (
                quote! { #layout.component_slot(#code) },
                quote! { #layout.code_is_component(#code) },
            )
        };
        consts.push(quote! {
            const #slot: (usize, usize) = if #layout.code_positions(#code) == 1 {
                (#layout.element_slot(#code), #resolved)
            } else {
                (0, 0)
            };
        });
        slots.push(Slot {
            element: quote! { #slot.0 },
            component: quote! { #slot.1 },
            in_composite,
        });
    }
    if parsed.attrs.layout.is_some() {
        consts.push(const_position_checks(parsed, &slots));
    }
    Ok(Layout {
        consts: quote! { #(#consts)* },
        slots,
    })
}

/// [`check_positions`] for the slots only const evaluation knows.
fn const_position_checks(parsed: &Struct<'_>, slots: &[Slot]) -> TokenStream {
    let qualifier = parsed.attrs.qualifier.as_deref();
    let owned = qualifier.filter(|q| !is_pattern(q)).map(|_| {
        quote! { (0usize, 0usize, false) }
    });
    let fields = slots.iter().zip(&parsed.fields).map(|(slot, field)| {
        let (element, component) = (&slot.element, &slot.component);
        let composite = field.attrs.composite;
        quote! { (#element, #component, #composite) }
    });
    let entries: Vec<TokenStream> = owned.into_iter().chain(fields).collect();
    if entries.is_empty() {
        return TokenStream::new();
    }
    let count = entries.len();
    let holds_pattern = qualifier.is_some_and(is_pattern).then(|| {
        quote! {
            const _: () = {
                let mut i = 0;
                let mut held = false;
                while i < __EDIFACT_SLOTS.len() {
                    let (element, component, composite) = __EDIFACT_SLOTS[i];
                    held = held || (element == 0 && component == 0 && !composite);
                    i += 1;
                }
                ::core::assert!(
                    held,
                    "a qualifier pattern matches several codes; add a field at element 0 to hold \
                     the one that was read"
                );
            };
        }
    });
    quote! {
        const __EDIFACT_SLOTS: [(usize, usize, bool); #count] = [#(#entries),*];
        const _: () = {
            let mut i = 0;
            while i < __EDIFACT_SLOTS.len() {
                let mut j = i + 1;
                while j < __EDIFACT_SLOTS.len() {
                    let (a, b) = (__EDIFACT_SLOTS[i], __EDIFACT_SLOTS[j]);
                    ::core::assert!(
                        a.0 != b.0 || (a.1 != b.1 && !a.2 && !b.2),
                        "two fields resolve to the same element/component slot; \
                         give each field a distinct data element identifier or index"
                    );
                    j += 1;
                }
                i += 1;
            }
        };
        #holds_pattern
    }
}

pub fn serialize(parsed: &Struct<'_>, tag: &str) -> syn::Result<TokenStream> {
    let name = parsed.name;
    let Layout { consts, slots } = layout(parsed)?;
    let mut parts: Vec<TokenStream> = Vec::new();
    let mut check = None;
    match &parsed.attrs.qualifier {
        Some(pattern) if is_pattern(pattern) => {
            check = Some(quote! { __parts.check_qualifier(#pattern)?; });
        }
        Some(code) => parts.push(quote! {
            __parts.push(0, 0, ::std::borrow::Cow::Borrowed(#code));
        }),
        None => {}
    }
    for (field, slot) in parsed.fields.iter().zip(&slots) {
        let ident = field.ident;
        let (element, component) = (&slot.element, &slot.component);
        let shape = Shape::of(field.ty);
        parts.push(if field.attrs.composite {
            let value = match shape {
                Shape::Optional(_) => quote! { self.#ident.as_ref() },
                // `Vec<String>` is a composite itself.
                _ => quote! { ::core::option::Option::Some(&self.#ident) },
            };
            quote! { __parts.push_composite(#element, #value)?; }
        } else {
            let text = to_text(shape.inner());
            match shape {
                Shape::One(_) => quote! {
                    {
                        let __v = &self.#ident;
                        let __text: ::edifact::__derive::Text<'_> = #text;
                        __parts.push(#element, #component, __text?);
                    }
                },
                Shape::Optional(_) => quote! {
                    __parts.push(#element, #component, match &self.#ident {
                        ::core::option::Option::Some(__v) => {
                            let __text: ::edifact::__derive::Text<'_> = #text;
                            __text?
                        }
                        ::core::option::Option::None => ::std::borrow::Cow::Borrowed(""),
                    });
                },
                Shape::Many(_) => quote! {
                    __parts.push_repeating(#element, #component, self.#ident.iter().map(|__v| #text))?;
                },
            }
        });
    }
    Ok(quote! {
        #[automatically_derived]
        impl ::edifact::EdifactSerialize for #name {
            fn edifact_serialize<__E: ::edifact::EventEmitter>(
                &self,
                __emitter: &mut __E,
            ) -> ::core::result::Result<(), ::edifact::EdifactError> {
                #consts
                #[allow(unused_variables)]
                let __mark = ::edifact::EventEmitter::decimal_mark(__emitter);
                #[allow(unused_mut)]
                let mut __parts = ::edifact::__derive::SegmentParts::new(#tag);
                #(#parts)*
                #check
                __parts.emit(__emitter)
            }
        }
    })
}

pub fn deserialize(parsed: &Struct<'_>, tag: &str) -> syn::Result<TokenStream> {
    let name = parsed.name;
    let Layout { consts, slots } = layout(parsed)?;
    let repeating: Vec<&TokenStream> = slots
        .iter()
        .zip(&parsed.fields)
        .filter(|(_, field)| field.attrs.repeat)
        .map(|(slot, _)| &slot.element)
        .collect();
    let values = parsed.fields.iter().zip(&slots).map(|(field, slot)| {
        let ident = field.ident;
        let shape = Shape::of(field.ty);
        let inner = shape.inner();
        let Slot {
            element,
            component,
            in_composite,
        } = slot;
        if field.attrs.composite {
            let value = match shape {
                Shape::Optional(_) => quote! {
                    ::edifact::__derive::composite::<#inner>(__segment, #tag, #element)?
                },
                _ => {
                    let ty = field.ty;
                    quote! {
                        ::edifact::__derive::required_composite::<#ty>(__segment, #tag, #element)?
                    }
                }
            };
            return quote! { #ident: #value, };
        }
        let value = from_text(inner);
        let read = match shape {
            Shape::One(_) => quote! {
                { let __v = __slot.required(__segment)?; #value }
            },
            Shape::Optional(_) if field.attrs.required => quote! {
                { let __v = __slot.required(__segment)?; ::core::option::Option::Some(#value) }
            },
            Shape::Optional(_) => quote! {
                match __slot.optional(__segment)? {
                    ::core::option::Option::Some(__v) => ::core::option::Option::Some(#value),
                    ::core::option::Option::None => ::core::option::Option::None,
                }
            },
            Shape::Many(_) => quote! {
                {
                    let mut __values = ::std::vec::Vec::new();
                    for __v in __slot.occurrences(__segment) {
                        __values.push(#value);
                    }
                    __values
                }
            },
        };
        quote! {
            #ident: {
                let __slot = ::edifact::__derive::Slot {
                    tag: #tag,
                    element: #element,
                    component: #component,
                    in_composite: #in_composite,
                    repeats: false #(|| #repeating == #element)*,
                };
                #read
            },
        }
    });
    let segment = if parsed.fields.is_empty() {
        quote! { ::edifact::__derive::own_segment::<Self>(__segments)?; }
    } else {
        quote! { let __segment = ::edifact::__derive::own_segment::<Self>(__segments)?; }
    };

    // Declared once here, so every consumer of the trait sees the same rule.
    let matching = if let Some(qualifier) = &parsed.attrs.qualifier {
        quote! {
            const QUALIFIER_PATTERN: ::core::option::Option<&'static str> =
                ::core::option::Option::Some(#qualifier);
        }
    } else if let Some(element) = parsed.attrs.qualifier_from {
        // "Any value at this element" is no pattern: those address element 0.
        let element = element as usize;
        quote! {
            fn matches_segment(__segment: &::edifact::Segment<'_>) -> bool {
                __segment.tag() == #tag
                    && !__segment.element_str(#element).unwrap_or("").is_empty()
            }
        }
    } else {
        TokenStream::new()
    };

    Ok(quote! {
        #[automatically_derived]
        impl ::edifact::EdifactDeserialize for #name {
            fn edifact_deserialize(
                __segments: &[::edifact::Segment<'_>],
            ) -> ::core::result::Result<Self, ::edifact::EdifactError> {
                #consts
                #segment
                ::core::result::Result::Ok(Self { #(#values)* })
            }
        }
        #[automatically_derived]
        impl ::edifact::EdifactSegmentTag for #name {
            const SEGMENT_TAG: &'static str = #tag;
            #matching
        }
    })
}
