use edifact::EdifactSerialize;

// A repeated key silently took the last value; it must be an error.
#[derive(EdifactSerialize)]
#[edifact(segment = "BGM", segment = "RFF")]
struct Bad {
    #[edifact(element = 0)]
    value: String,
}

fn main() {}
