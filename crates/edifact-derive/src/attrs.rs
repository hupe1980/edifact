//! The `#[edifact(...)]` attributes and the struct they describe.

use crate::types::Shape;
use syn::{Data, DeriveInput, Field, Fields, Type, spanned::Spanned};

// ── attribute containers ───────────────────────────────────────────────────────

/// How a field's element slot was written in the attribute.
///
/// `Index` is a zero-based position.  `Code` is a UN/EDIFACT data
/// element identifier resolved against the struct's `layout` — during *const
/// evaluation*, so a stale or mistyped identifier is a compile error rather
/// than a silent read of the neighbouring element.
#[derive(Clone)]
pub enum Position {
    /// `#[edifact(element = 4)]`
    Index(u32),
    /// `#[edifact(element = "3055")]`
    Code(String),
}

#[derive(Default)]
pub struct StructAttrs {
    /// `#[edifact(segment = "TAG")]`
    pub segment: Option<String>,
    /// `#[edifact(qualifier = "Q")]` — element 0 value for segment matching
    pub qualifier: Option<String>,
    pub qualifier_span: Option<proc_macro2::Span>,
    /// `#[edifact(qualifier_from = N)]` — zero-based element index; qualifier is dynamic at runtime.
    pub qualifier_from: Option<u32>,
    pub qualifier_from_span: Option<proc_macro2::Span>,
    /// `#[edifact(layout = path::to::SEGMENT_DEFINITION)]` — the directory
    /// definition that code-based `element` attributes resolve against.
    pub layout: Option<syn::Path>,
    pub layout_span: Option<proc_macro2::Span>,
    /// `#[edifact(group = "SG4")]` — a segment group struct.
    pub group: Option<String>,
    pub group_span: Option<proc_macro2::Span>,
    /// `#[edifact(allow_unplaced)]` — skip segments that fit no field.
    pub allow_unplaced: Option<proc_macro2::Span>,
}

#[derive(Default)]
pub struct FieldAttrs {
    /// `#[edifact(element = N)]` or `#[edifact(element = "3055")]`
    pub element: Option<Position>,
    pub element_span: Option<proc_macro2::Span>,
    /// `#[edifact(component = N)]` — component index within the element (for composite data elements)
    pub component: Option<u32>,
    pub component_span: Option<proc_macro2::Span>,
    /// `#[edifact(composite)]` — map the field as a full composite element via composite serde traits.
    pub composite: bool,
    pub composite_span: Option<proc_macro2::Span>,
    /// `#[edifact(group)]` — the field's type is a segment group struct.
    pub group: bool,
    pub group_span: Option<proc_macro2::Span>,
    /// `#[edifact(qualifier = "Q")]` — message field constrained to qualifier.
    pub qualifier: Option<String>,
    pub qualifier_span: Option<proc_macro2::Span>,
    /// `#[edifact(required)]` — treat an `Option<T>` field as mandatory.
    ///
    /// Without this attribute, `Option<T>` fields produce `None` when the element
    /// is absent.  With `#[edifact(required)]` the deserialization emits
    /// `EdifactError::MissingRequiredElement` instead, even though the Rust type is
    /// still `Option<T>`.  This is useful for elements that the EDIFACT spec marks as
    /// mandatory but which your domain model represents as optional for other reasons.
    pub required: bool,
    pub required_span: Option<proc_macro2::Span>,
    /// `#[edifact(repeat)]` — `Vec<T>`: the *data element* repeats within one
    /// segment (ISO 9735-1 §8.7), rather than the segment repeating.
    ///
    /// Distinct from `group`, which is about repeated segments. `RFF+ON:1*ON:2`
    /// is one `RFF` whose element 0 occurs twice; `RFF+ON:1'RFF+ON:2'` is two
    /// `RFF` segments. Both are `Vec<T>` in Rust and nothing but the attribute
    /// can tell them apart.
    pub repeat: bool,
    pub repeat_span: Option<proc_macro2::Span>,
}

// ── attribute parsing ──────────────────────────────────────────────────────────

/// Largest accepted `element` / `component` index.
///
/// Serialization emits one statement per slot up to the highest declared index,
/// so an unbounded value (a typo such as `element = 200000`) would make rustc
/// generate an arbitrary amount of code.
const MAX_POSITION_INDEX: u32 = 256;

fn check_index_bound(lit: &syn::LitInt, value: u32, key: &str) -> syn::Result<()> {
    if value > MAX_POSITION_INDEX {
        return Err(syn::Error::new(
            lit.span(),
            format!(
                "`{key}` index {value} exceeds the code-generation limit of {MAX_POSITION_INDEX}"
            ),
        ));
    }
    Ok(())
}

fn parse_struct_attrs(input: &DeriveInput) -> syn::Result<StructAttrs> {
    let mut out = StructAttrs::default();
    for attr in &input.attrs {
        if !attr.path().is_ident("edifact") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("segment") {
                if out.segment.is_some() {
                    return Err(meta.error("duplicate `segment`"));
                }
                let lit = meta.value()?.parse::<syn::LitStr>()?;
                let tag = lit.value();
                if tag.len() != 3 || !tag.bytes().all(|b| b.is_ascii_uppercase()) {
                    return Err(syn::Error::new(
                        lit.span(),
                        format!(
                            "segment tag must be exactly 3 ASCII uppercase letters; got {tag:?}"
                        ),
                    ));
                }
                out.segment = Some(tag);
            } else if meta.path.is_ident("qualifier") {
                if out.qualifier.is_some() {
                    return Err(meta.error("duplicate `qualifier`"));
                }
                out.qualifier = Some(meta.value()?.parse::<syn::LitStr>()?.value());
                out.qualifier_span = Some(meta.path.span());
            } else if meta.path.is_ident("qualifier_from") {
                if out.qualifier_from.is_some() {
                    return Err(meta.error("duplicate `qualifier_from`"));
                }
                let lit = meta.value()?.parse::<syn::LitInt>()?;
                let idx: u32 = lit.base10_parse()?;
                check_index_bound(&lit, idx, "qualifier_from")?;
                out.qualifier_from = Some(idx);
                out.qualifier_from_span = Some(meta.path.span());
            } else if meta.path.is_ident("layout") {
                if out.layout.is_some() {
                    return Err(meta.error("duplicate `layout`"));
                }
                out.layout_span = Some(meta.path.span());
                let value = meta.value()?;
                // Accept both `layout = crate::defs::NAD` and the string form
                // `layout = "crate::defs::NAD"`, since attribute paths are
                // commonly written either way.
                out.layout = Some(if value.peek(syn::LitStr) {
                    value.parse::<syn::LitStr>()?.parse()?
                } else {
                    value.parse::<syn::Path>()?
                });
            } else if meta.path.is_ident("group") {
                if out.group.is_some() {
                    return Err(meta.error("duplicate `group`"));
                }
                let lit = meta.value()?.parse::<syn::LitStr>()?;
                if lit.value().is_empty() {
                    return Err(syn::Error::new(lit.span(), "a group needs a name, such as \"SG4\""));
                }
                out.group = Some(lit.value());
                out.group_span = Some(meta.path.span());
            } else if meta.path.is_ident("allow_unplaced") {
                out.allow_unplaced = Some(meta.path.span());
            } else {
                return Err(meta.error("unknown struct-level `edifact` key; expected `segment`, `qualifier`, `qualifier_from`, `layout`, `group`, or `allow_unplaced`"));
            }
            Ok(())
        })?;
    }
    if let (Some(span), true) = (out.group_span, out.segment.is_some()) {
        return Err(syn::Error::new(
            span,
            "a struct is either one segment (`segment = ...`) or a segment group (`group = ...`)",
        ));
    }
    if let (Some(span), true) = (
        out.allow_unplaced,
        out.segment.is_some() || out.group.is_some(),
    ) {
        return Err(syn::Error::new(
            span,
            "#[edifact(allow_unplaced)] belongs on the message struct",
        ));
    }
    if out.layout.is_some() && out.segment.is_none() {
        return Err(syn::Error::new(
            out.layout_span.unwrap_or_else(|| input.span()),
            "#[edifact(layout = ...)] requires #[edifact(segment = ...)]: a layout describes one segment",
        ));
    }
    if (out.qualifier.is_some() || out.qualifier_from.is_some()) && out.segment.is_none() {
        return Err(syn::Error::new(
            out.qualifier_span
                .or(out.qualifier_from_span)
                .unwrap_or_else(|| input.span()),
            "#[edifact(qualifier = ...)] / #[edifact(qualifier_from = ...)] require #[edifact(segment = ...)]",
        ));
    }
    if out.qualifier.is_some() && out.qualifier_from.is_some() {
        return Err(syn::Error::new(
            out.qualifier_from_span
                .or(out.qualifier_span)
                .unwrap_or_else(|| input.span()),
            "use either #[edifact(qualifier = ...)] or #[edifact(qualifier_from = ...)], not both",
        ));
    }
    Ok(out)
}

pub fn parse_field_attrs(field: &Field) -> syn::Result<FieldAttrs> {
    let mut out = FieldAttrs::default();
    for attr in &field.attrs {
        if !attr.path().is_ident("edifact") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("element") {
                if out.element.is_some() {
                    return Err(meta.error("duplicate `element`"));
                }
                out.element_span = Some(meta.path.span());
                let value = meta.value()?;
                out.element = Some(if value.peek(syn::LitStr) {
                    let lit = value.parse::<syn::LitStr>()?;
                    let code = lit.value();
                    if code.is_empty() {
                        return Err(syn::Error::new(
                            lit.span(),
                            "`element` data element identifier must not be empty",
                        ));
                    }
                    Position::Code(code)
                } else {
                    let lit = value.parse::<syn::LitInt>()?;
                    let idx: u32 = lit.base10_parse()?;
                    check_index_bound(&lit, idx, "element")?;
                    Position::Index(idx)
                });
            } else if meta.path.is_ident("component") {
                if out.component.is_some() {
                    return Err(meta.error("duplicate `component`"));
                }
                out.component_span = Some(meta.path.span());
                let value = meta.value()?;
                if value.peek(syn::LitStr) {
                    let lit = value.parse::<syn::LitStr>()?;
                    return Err(syn::Error::new(
                        lit.span(),
                        "put the data element identifier in `element`: \
                         `#[edifact(element = \"3055\")]` resolves both the element and the \
                         component position from the directory",
                    ));
                }
                let lit = value.parse::<syn::LitInt>()?;
                let idx: u32 = lit.base10_parse()?;
                check_index_bound(&lit, idx, "component")?;
                out.component = Some(idx);
            } else if meta.path.is_ident("composite") {
                out.composite = true;
                out.composite_span = Some(meta.path.span());
            } else if meta.path.is_ident("group") {
                out.group = true;
                out.group_span = Some(meta.path.span());
            } else if meta.path.is_ident("qualifier") {
                if out.qualifier.is_some() {
                    return Err(meta.error("duplicate `qualifier`"));
                }
                out.qualifier = Some(meta.value()?.parse::<syn::LitStr>()?.value());
                out.qualifier_span = Some(meta.path.span());
            } else if meta.path.is_ident("required") {
                out.required = true;
                out.required_span = Some(meta.path.span());
            } else if meta.path.is_ident("repeat") {
                out.repeat = true;
                out.repeat_span = Some(meta.path.span());
            } else {
                return Err(meta.error("unknown field-level `edifact` key; expected `element`, `component`, `composite`, `group`, `qualifier`, `repeat`, or `required`"));
            }
            Ok(())
        })?;
    }
    Ok(out)
}

pub fn named_fields(input: &DeriveInput) -> syn::Result<&syn::FieldsNamed> {
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new(
            input.generics.params.span(),
            "EdifactSerialize/EdifactDeserialize do not support generic structs",
        ));
    }
    match &input.data {
        Data::Struct(s) => match &s.fields {
            Fields::Named(f) => Ok(f),
            _ => Err(syn::Error::new(
                input.span(),
                "EdifactSerialize/EdifactDeserialize only support structs with named fields",
            )),
        },
        _ => Err(syn::Error::new(
            input.span(),
            "EdifactSerialize/EdifactDeserialize only support structs",
        )),
    }
}

// ── the parsed struct ─────────────────────────────────────────────────────────

/// What a struct stands for.
pub enum Kind {
    /// One segment, by its tag.
    Segment(String),
    /// One segment group, by its name.
    Group(String),
    /// A message: its segments and groups.
    Message,
}

pub struct NamedField<'i> {
    pub ident: &'i syn::Ident,
    pub ty: &'i Type,
    pub attrs: FieldAttrs,
}

pub struct Struct<'i> {
    pub name: &'i syn::Ident,
    pub kind: Kind,
    pub attrs: StructAttrs,
    pub fields: Vec<NamedField<'i>>,
}

impl<'i> Struct<'i> {
    pub fn parse(input: &'i DeriveInput) -> syn::Result<Self> {
        let attrs = parse_struct_attrs(input)?;
        let kind = match (&attrs.segment, &attrs.group) {
            (Some(tag), _) => Kind::Segment(tag.clone()),
            (None, Some(name)) => Kind::Group(name.clone()),
            (None, None) => Kind::Message,
        };
        let fields = named_fields(input)?
            .named
            .iter()
            .map(|field| {
                let ident = field.ident.as_ref().expect("named_fields checked it");
                let attrs = parse_field_attrs(field)?;
                let is_segment = matches!(kind, Kind::Segment(_));
                validate_field_attrs(ident, &field.ty, &attrs, is_segment)?;
                Ok(NamedField {
                    ident,
                    ty: &field.ty,
                    attrs,
                })
            })
            .collect::<syn::Result<Vec<_>>>()?;
        let this = Self {
            name: &input.ident,
            kind,
            attrs,
            fields,
        };
        this.check_groups()?;
        Ok(this)
    }

    pub fn has_groups(&self) -> bool {
        self.fields.iter().any(|f| f.attrs.group)
    }

    fn check_groups(&self) -> syn::Result<()> {
        if let Kind::Group(name) = &self.kind {
            let Some(trigger) = self.fields.first() else {
                return Err(syn::Error::new(
                    self.name.span(),
                    format!("group {name} needs a first field: its trigger segment"),
                ));
            };
            if trigger.attrs.group || !matches!(Shape::of(trigger.ty), Shape::One(_)) {
                return Err(syn::Error::new(
                    trigger.ident.span(),
                    format!(
                        "field `{}`: the first field of group {name} is its trigger, one segment \
                         that is always present; give it a plain segment type",
                        trigger.ident
                    ),
                ));
            }
        }
        if let (Some(span), false) = (self.attrs.allow_unplaced, self.has_groups()) {
            return Err(syn::Error::new(
                span,
                "#[edifact(allow_unplaced)] needs a #[edifact(group)] field; a message without \
                 one already skips what fits no field",
            ));
        }
        // A group inside itself has no finite definition.
        for field in &self.fields {
            if field.attrs.group
                && matches!(Shape::of(field.ty).inner(), Type::Path(p) if p.path.is_ident(self.name))
            {
                return Err(syn::Error::new(
                    field.ident.span(),
                    format!("field `{}`: a group cannot contain itself", field.ident),
                ));
            }
        }
        Ok(())
    }
}

fn validate_field_attrs(
    ident: &syn::Ident,
    ty: &Type,
    attrs: &FieldAttrs,
    is_segment: bool,
) -> syn::Result<()> {
    let shape = Shape::of(ty);
    let many = matches!(shape, Shape::Many(_));
    let optional = matches!(shape, Shape::Optional(_));
    let positioned = attrs.element.is_some() || attrs.component.is_some();
    let position_span = attrs.element_span.or(attrs.component_span);

    // Every rule: when it is broken, where, and what to do instead.
    let rules = [
        (
            attrs.group && is_segment,
            attrs.group_span,
            "#[edifact(group)] is only valid on message and group structs",
        ),
        (
            attrs.group && positioned,
            attrs.group_span,
            "#[edifact(group)] cannot be combined with element/component positioning",
        ),
        (
            attrs.group && attrs.qualifier.is_some(),
            attrs.qualifier_span,
            "#[edifact(qualifier = ...)] cannot be combined with #[edifact(group)]; put it on the \
             trigger, the first field of the group struct",
        ),
        (
            attrs.repeat && attrs.group,
            attrs.repeat_span,
            "#[edifact(repeat)] repeats a data element inside one segment; \
             #[edifact(group)] holds a segment group — they are different structures",
        ),
        (
            attrs.composite && attrs.group,
            attrs.composite_span,
            "#[edifact(composite)] cannot be combined with #[edifact(group)]",
        ),
        (
            attrs.repeat && !is_segment,
            attrs.repeat_span,
            "#[edifact(repeat)] is only valid on segment structs; a message struct repeats a whole \
             segment with a plain Vec<T> field",
        ),
        (
            attrs.repeat && !many,
            attrs.repeat_span,
            "#[edifact(repeat)] requires Vec<T> — a repeating data element has one occurrence per \
             item",
        ),
        (
            attrs.repeat && attrs.composite,
            attrs.repeat_span,
            "#[edifact(repeat)] cannot be combined with #[edifact(composite)]; map one component \
             across the occurrences instead",
        ),
        (
            is_segment && many && !attrs.repeat && !attrs.composite,
            None,
            "a Vec<T> on a segment struct needs #[edifact(repeat)], one item per occurrence of the \
             data element, or #[edifact(composite)], one per component",
        ),
        (
            attrs.composite && attrs.component.is_some(),
            attrs.component_span,
            "#[edifact(component = ...)] cannot be combined with #[edifact(composite)]",
        ),
        (
            !is_segment && positioned,
            position_span,
            "element/component positioning is only valid on segment structs",
        ),
        (
            !is_segment && attrs.composite,
            attrs.composite_span,
            "#[edifact(composite)] is only valid on segment structs",
        ),
        (
            is_segment && attrs.qualifier.is_some(),
            attrs.qualifier_span,
            "#[edifact(qualifier = ...)] is only valid on message and group struct fields",
        ),
        (
            attrs.qualifier.as_deref().is_some_and(|q| q.contains('*')),
            attrs.qualifier_span,
            "a field's qualifier is one code; put a `*` pattern on the segment struct",
        ),
        (
            attrs.required && !optional,
            attrs.required_span,
            "#[edifact(required)] only applies to Option<T> fields; non-Option fields are always \
             required",
        ),
        (
            attrs.required && attrs.composite,
            attrs.required_span,
            "#[edifact(required)] cannot be combined with #[edifact(composite)]; use a \
             non-optional field type to require the composite element",
        ),
        (
            attrs.required && !is_segment,
            attrs.required_span,
            "#[edifact(required)] is only valid on segment struct element fields; to require a \
             segment in a message struct, use a non-optional field type",
        ),
    ];
    for (broken, span, message) in rules {
        if broken {
            return Err(syn::Error::new(
                span.unwrap_or_else(|| ident.span()),
                format!("field `{ident}`: {message}"),
            ));
        }
    }
    Ok(())
}
