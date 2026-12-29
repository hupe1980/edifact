use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(qualifier_from = 0)]
struct Message {
    party_id: String,
}

fn main() {}
