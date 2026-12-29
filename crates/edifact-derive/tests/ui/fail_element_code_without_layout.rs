use edifact::EdifactDeserialize;

// A data element identifier has nothing to resolve against without a layout.
#[derive(EdifactDeserialize)]
#[edifact(segment = "NAD")]
struct Message {
    #[edifact(element = "3035")]
    qualifier: String,
}

fn main() {}
