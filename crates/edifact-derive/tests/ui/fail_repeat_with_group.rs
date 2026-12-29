use edifact::EdifactSerialize;

#[derive(EdifactSerialize)]
#[edifact(segment = "RFF")]
struct Reference {
    #[edifact(repeat, group)]
    numbers: Vec<String>,
}

fn main() {}
