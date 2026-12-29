use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "LIN")]
struct Lin {
    number: String,
}

#[derive(EdifactDeserialize)]
#[edifact(group = "SG1")]
struct Group {
    line: Lin,
    #[edifact(group)]
    lines: Vec<Group>,
}

fn main() {}
