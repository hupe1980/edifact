//! Fail case: `#[edifact(required)]` cannot be combined with `#[edifact(composite)]`.
//!
//! The `required` attribute is only enforced in the scalar element/component
//! deserialization path; composite fields do not implement its semantics.  The
//! macro must reject this combination at compile time.
use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "DTM")]
struct DtmSegment {
    #[edifact(element = 0, composite, required)]
    date_time: Option<Vec<String>>,
}

fn main() {}
