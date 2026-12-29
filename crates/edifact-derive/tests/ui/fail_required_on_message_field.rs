//! Fail case: `#[edifact(required)]` is not supported on message struct fields.
//!
//! The `required` attribute applies only to segment struct element fields.  On a
//! message struct the attribute would be silently ignored, so the macro rejects
//! it at compile time with a clear diagnostic.
use edifact::{EdifactDeserialize, EdifactSerialize};

#[derive(EdifactSerialize, EdifactDeserialize)]
#[edifact(segment = "BGM")]
struct BgmSegment {
    #[edifact(element = 0)]
    doc_id: String,
}

/// Message struct — `#[edifact(required)]` on an `Option` field here should be
/// rejected because the semantics are unimplemented and the attribute would be
/// silently ignored.
#[derive(EdifactDeserialize)]
struct OrdersMessage {
    #[edifact(required)]
    bgm: Option<BgmSegment>,
}

fn main() {}
