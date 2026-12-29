use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(qualifier = "MS")]
struct Message {
    party_id: String,
}

fn main() {}
