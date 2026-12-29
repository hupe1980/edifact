use edifact::EdifactSerialize;

// Two fields claiming the same slot would silently drop one on serialize.
#[derive(EdifactSerialize)]
#[edifact(segment = "BGM")]
struct Bad {
    #[edifact(element = 1)]
    first: String,
    #[edifact(element = 1)]
    second: String,
}

fn main() {}
