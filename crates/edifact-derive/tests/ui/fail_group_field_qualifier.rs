use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "NAD")]
struct Nad {
    code: String,
}

#[derive(EdifactDeserialize)]
#[edifact(group = "SG1")]
struct Group {
    nad: Nad,
}

#[derive(EdifactDeserialize)]
struct Message {
    #[edifact(group, qualifier = "BY")]
    buyer: Group,
}

fn main() {}
