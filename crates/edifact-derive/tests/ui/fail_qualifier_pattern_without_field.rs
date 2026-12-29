use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "NAD", qualifier = "M*")]
struct Party {
    #[edifact(element = 1)]
    id: String,
}

fn main() {}
