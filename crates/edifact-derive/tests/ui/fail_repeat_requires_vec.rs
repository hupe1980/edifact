use edifact::EdifactSerialize;

#[derive(EdifactSerialize)]
#[edifact(segment = "RFF")]
struct Reference {
    #[edifact(element = 0, repeat)]
    number: String,
}

fn main() {}
