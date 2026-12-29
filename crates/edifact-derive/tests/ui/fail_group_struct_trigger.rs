use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "LIN")]
struct Lin {
    number: String,
}

#[derive(EdifactDeserialize)]
#[edifact(group = "SG1")]
struct Group {
    lines: Vec<Lin>,
}

#[derive(EdifactDeserialize)]
#[edifact(group = "SG2")]
struct Empty {}

fn main() {}
