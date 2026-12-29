use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "LIN", group = "SG1")]
struct Lin {
    number: String,
}

fn main() {}
