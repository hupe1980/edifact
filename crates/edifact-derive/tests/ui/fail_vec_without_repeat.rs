use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "RFF")]
struct References {
    numbers: Vec<String>,
}

fn main() {}
