use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "NAD")]
struct Nad {
    code: String,
}

#[derive(EdifactDeserialize)]
struct Message {
    #[edifact(qualifier = "M*")]
    parties: Vec<Nad>,
}

fn main() {}
