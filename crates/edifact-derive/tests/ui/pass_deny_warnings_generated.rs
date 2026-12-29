#![deny(warnings)]

use edifact::{EdifactDeserialize, EdifactSerialize};

#[derive(EdifactSerialize, EdifactDeserialize)]
#[edifact(segment = "BGM")]
struct BgmSegment {
    #[edifact(element = 0)]
    doc_name_code: String,
    #[edifact(element = 1)]
    doc_id: String,
    #[edifact(element = 2)]
    msg_function: Option<String>,
}

fn main() {
    let value = BgmSegment {
        doc_name_code: "220".to_owned(),
        doc_id: "PO-1".to_owned(),
        msg_function: Some("9".to_owned())};
    let _ = std::hint::black_box(value);
}
