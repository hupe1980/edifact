use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "BGM", unknown = "X")]
struct Message {
    #[edifact(element = 0)]
    doc_name_code: String,
}

fn main() {}
