use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "RFF", qualifier = "AGI", qualifier_from = 0)]
struct Message {
    party_id: String,
}

fn main() {}
