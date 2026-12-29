use edifact::EdifactSerialize;

#[derive(EdifactSerialize)]
#[edifact(segment = "BGM")]
struct Message {
    #[edifact(element = 0, foo = 1)]
    doc_name_code: String,
}

fn main() {}
