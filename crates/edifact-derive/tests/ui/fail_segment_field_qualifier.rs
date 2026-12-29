use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "NAD")]
struct NadSegment {
    #[edifact(qualifier = "MS")]
    party_id: String,
}

fn main() {}
