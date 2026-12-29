//! Every shape of a group field, with warnings denied.
#![deny(warnings)]

use edifact::{EdifactDeserialize, EdifactSerialize};

#[derive(EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "LIN")]
struct Lin {
    number: u32,
}

#[derive(EdifactDeserialize, EdifactSerialize)]
#[edifact(group = "SG1")]
struct Inner {
    line: Lin,
}

#[derive(EdifactDeserialize, EdifactSerialize)]
#[edifact(group = "SG2")]
struct Outer {
    #[edifact(qualifier = "1")]
    line: Lin,
    #[edifact(group)]
    one: Inner,
}

#[derive(EdifactDeserialize, EdifactSerialize)]
#[edifact(allow_unplaced)]
struct Message {
    head: Option<Lin>,
    #[edifact(group)]
    optional: Option<Inner>,
    #[edifact(group)]
    many: Vec<Outer>,
}

fn main() {
    let message: Message = edifact::deserialize(b"LIN+7'LIN+8'").unwrap();
    let _ = edifact::to_bytes(&message).unwrap();
}
