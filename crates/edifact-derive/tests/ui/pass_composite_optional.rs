//! Pass case: segment with an optional composite element field (`#[edifact(composite)]` on `Option<Vec<String>>`).
use edifact::{EdifactDeserialize, EdifactSerialize};

/// A segment where the composite element is optional.
#[derive(EdifactSerialize, EdifactDeserialize)]
#[edifact(segment = "DTM")]
struct DtmSegment {
    /// Date/time/period composite — present on most DTM segments but optional.
    #[edifact(element = 0, composite)]
    date_time: Option<Vec<String>>,
}

fn main() {
    let _ = std::any::type_name::<DtmSegment>();
}
