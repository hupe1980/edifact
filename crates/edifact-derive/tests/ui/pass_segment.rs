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
    let _ = std::any::type_name::<BgmSegment>();
}
