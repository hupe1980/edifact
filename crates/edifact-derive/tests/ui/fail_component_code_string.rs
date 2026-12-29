use edifact::EdifactDeserialize;

// Identifiers belong in `element`, which resolves both coordinates.
#[derive(EdifactDeserialize)]
#[edifact(segment = "NAD")]
struct Message {
    #[edifact(element = 1, component = "3055")]
    agency: String,
}

fn main() {}
