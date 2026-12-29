use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "BGM")]
struct BgmSegment {
    #[edifact(element = 0, required)]
    doc_name_code: String,
}

fn main() {}
