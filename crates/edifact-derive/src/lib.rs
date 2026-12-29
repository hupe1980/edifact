#![forbid(unsafe_code)]
//! Derive macros for the [`edifact`](https://docs.rs/edifact) crate:
//! `EdifactSerialize` / `EdifactDeserialize` for segment and message structs,
//! `EdifactCompositeSerialize` / `EdifactCompositeDeserialize` for composite
//! elements. Use them through `edifact` (feature `derive`, on by default).
//! Every attribute is documented in the
//! [Typed Derive guide](https://hupe1980.github.io/edifact/docs/typed-derive/).
//!
//! # Segment struct (single segment)
//!
//! ```
//! # use edifact::{EdifactDeserialize, EdifactSerialize};
//! #[derive(EdifactSerialize, EdifactDeserialize)]
//! #[edifact(segment = "BGM")]
//! pub struct BgmSegment {
//!     #[edifact(element = 0)]
//!     pub doc_name_code: String,
//!     #[edifact(element = 1)]
//!     pub doc_id: String,
//!     #[edifact(element = 2)]
//!     pub msg_function: Option<String>,
//! }
//! ```
//!
//! # Segment struct with qualifier
//!
//! ```
//! # use edifact::{EdifactDeserialize, EdifactSerialize};
//! #[derive(EdifactSerialize, EdifactDeserialize)]
//! #[edifact(segment = "NAD", qualifier = "MS")]
//! pub struct NadMs {
//!     #[edifact(element = 1)]
//!     pub party_id: String,
//! }
//! ```
//!
//! With a pattern (`qualifier = "M*"`) a field at element 0 holds the code.
//!
//! # Message struct (multiple segments)
//!
//! ```
//! # use edifact::{EdifactDeserialize, EdifactSerialize};
//! # #[derive(EdifactSerialize, EdifactDeserialize)] #[edifact(segment = "BGM")] pub struct BgmSegment { code: String }
//! # #[derive(EdifactSerialize, EdifactDeserialize)] #[edifact(segment = "NAD", qualifier = "MS")] pub struct NadMs { #[edifact(element = 1)] party: String }
//! # #[derive(EdifactSerialize, EdifactDeserialize)] #[edifact(segment = "DTM")] pub struct DtmSegment { code: String }
//! #[derive(EdifactSerialize, EdifactDeserialize)]
//! pub struct OrdersMessage {
//!     pub bgm: BgmSegment,
//!     pub buyer: Option<NadMs>,
//!     pub dates: Vec<DtmSegment>,     // every DTM, in message order
//! }
//! ```
//!
//! # Segment groups
//!
//! A group struct names its group; its first field is the trigger segment.
//! `#[edifact(group)]` marks the field that holds it (`T`, `Option<T>` or
//! `Vec<T>`). A message with groups is read in order, and a segment that fits no
//! field is an error unless the message struct has `allow_unplaced`.
//!
//! ```
//! # use edifact::{EdifactDeserialize, EdifactSerialize};
//! # #[derive(EdifactSerialize, EdifactDeserialize)] #[edifact(segment = "BGM")] pub struct BgmSegment { code: String }
//! # #[derive(EdifactSerialize, EdifactDeserialize)] #[edifact(segment = "LIN")] pub struct LinSegment { number: u32 }
//! # #[derive(EdifactSerialize, EdifactDeserialize)] #[edifact(segment = "QTY")] pub struct QtySegment { code: String }
//! #[derive(EdifactSerialize, EdifactDeserialize)]
//! #[edifact(group = "SG25")]
//! pub struct Line {
//!     pub lin: LinSegment,
//!     pub quantities: Vec<QtySegment>,
//! }
//!
//! #[derive(EdifactSerialize, EdifactDeserialize)]
//! pub struct OrdersMessage {
//!     pub bgm: BgmSegment,
//!     #[edifact(group)]
//!     pub lines: Vec<Line>,
//! }
//! ```
//!
//! # `#[edifact(repeat)]` — a repeating *data element*
//!
//! A `Vec<T>` in a message struct repeats the **segment**; `repeat` in a segment
//! struct repeats the **data element inside one segment** (ISO 9735-1 §8.7):
//!
//! ```text
//! RFF+ON:1'RFF+ON:2'      two RFF segments
//! RFF+ON:1*ON:2           one RFF, two occurrences
//! ```
//!
//! ```
//! # use edifact::{EdifactDeserialize, EdifactSerialize};
//! #[derive(EdifactDeserialize, EdifactSerialize)]
//! #[edifact(segment = "RFF")]
//! struct OrderReferences {
//!     #[edifact(element = 0, component = 0)]
//!     qualifier: String,                     // "ON", in every occurrence
//!     #[edifact(element = 0, component = 1, repeat)]
//!     numbers: Vec<String>,                  // ["1", "2"]
//! }
//! ```
//!
//! # `#[edifact(required)]` on `Option<T>` fields
//!
//! An absent or empty element is `MissingRequiredElement` instead of `None`.
//!
//! # Non-`String` fields
//!
//! They are written with `Display` and read with `FromStr`. `f32` and `f64` use
//! the decimal mark of the interchange.

mod attrs;
mod composite;
mod message;
mod segment;
mod types;

use attrs::{Kind, Struct};
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use syn::{DeriveInput, parse_macro_input};

fn impl_serialize(input: &DeriveInput) -> syn::Result<TokenStream2> {
    let parsed = Struct::parse(input)?;
    match &parsed.kind {
        Kind::Segment(tag) => segment::serialize(&parsed, tag),
        Kind::Group(_) | Kind::Message => Ok(message::serialize(&parsed)),
    }
}

fn impl_deserialize(input: &DeriveInput) -> syn::Result<TokenStream2> {
    let parsed = Struct::parse(input)?;
    match &parsed.kind {
        Kind::Segment(tag) => segment::deserialize(&parsed, tag),
        Kind::Group(name) => Ok(message::deserialize_group(&parsed, name)),
        Kind::Message => Ok(message::deserialize(&parsed)),
    }
}

// ── entry points ───────────────────────────────────────────────────────────────

#[proc_macro_derive(EdifactSerialize, attributes(edifact))]
/// Derive `edifact::EdifactSerialize` for segment or message structs.
///
/// # Limitations
///
/// - **No generics**: the struct must not have generic type parameters.
/// - **No lifetime parameters**: the struct must own all its data (`String`,
///   not `&str`).  Borrow-based structs such as `Segment<'a>` cannot use this
///   derive macro.
pub fn derive_edifact_serialize(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    impl_serialize(&input)
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

#[proc_macro_derive(EdifactDeserialize, attributes(edifact))]
/// Derive `edifact::EdifactDeserialize` for segment or message structs.
///
/// # Limitations
///
/// - **No generics**: the struct must not have generic type parameters.
/// - **No lifetime parameters**: the struct must own all its data (`String`,
///   not `&str`).  Add owned wrapper types or clone components at the
///   deserialization site if lifetime flexibility is required.
pub fn derive_edifact_deserialize(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    impl_deserialize(&input)
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

#[proc_macro_derive(EdifactCompositeDeserialize, attributes(edifact))]
/// Derive `edifact::EdifactCompositeDeserialize` for a composite-element struct.
///
/// Each named field maps to one component of the composite, in declaration
/// order, unless `#[edifact(component = N)]` overrides the index. `Option<T>`
/// fields are optional; a bare field is required and an absent or empty
/// component is an `EdifactError::MissingRequiredComponent`.
///
/// Pair the resulting type with `#[edifact(element = N, composite)]` on a
/// segment struct's field.
///
/// # Limitations
///
/// Same as [`macro@EdifactDeserialize`]: named-field structs only, no generics,
/// no lifetime parameters. Field types must be `String` or `Option<String>`.
pub fn derive_edifact_composite_deserialize(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    composite::deserialize(&input)
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

#[proc_macro_derive(EdifactCompositeSerialize, attributes(edifact))]
/// Derive `edifact::EdifactCompositeSerialize` for a composite-element struct.
///
/// The mirror of [`macro@EdifactCompositeDeserialize`]: field `n` is emitted as
/// component `n`, `None` becomes an empty component, and any gap left by a
/// `component = N` override is filled so later components keep their positions.
///
/// # Limitations
///
/// Same as [`macro@EdifactSerialize`]: named-field structs only, no generics,
/// no lifetime parameters. Field types must be `String` or `Option<String>`.
pub fn derive_edifact_composite_serialize(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    composite::serialize(&input)
        .unwrap_or_else(|e| e.to_compile_error())
        .into()
}

#[cfg(test)]
mod tests {
    /// Compile-fail / compile-pass suite for the derive macros.
    ///
    /// The blessed `.stderr` files hold only this crate's own diagnostics, so
    /// they are stable across toolchains and CI runs the suite on both MSRV and
    /// stable.  Keep it that way: an expectation that captures a *rustc*
    /// warning or note drifts between rustc releases and drowns real
    /// regressions in noise.  If a UI case triggers an incidental lint, silence
    /// it at the source rather than blessing it.
    ///
    /// The suite is off by default because it is slow; set `EDIFACT_UI_TESTS=1`
    /// to run it, or use `just ui` / `just ui-msrv`.
    ///
    /// Re-bless after intentional message changes with `just ui-bless`.
    #[test]
    fn trybuild_ui() {
        if std::env::var_os("EDIFACT_UI_TESTS").is_none() {
            eprintln!(
                "skipping derive UI suite: set EDIFACT_UI_TESTS=1 to run it \
                 (expectations are pinned to the MSRV toolchain)"
            );
            return;
        }
        let t = trybuild::TestCases::new();
        t.pass("tests/ui/pass_*.rs");
        t.compile_fail("tests/ui/fail_*.rs");
    }
}
