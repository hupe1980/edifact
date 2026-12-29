use edifact::EdifactDeserialize;

// `layout` describes one segment, so it needs `segment` to say which.
#[derive(EdifactDeserialize)]
#[edifact(layout = SOME_LAYOUT)]
struct Message {
    doc_name_code: String,
}

fn main() {}
