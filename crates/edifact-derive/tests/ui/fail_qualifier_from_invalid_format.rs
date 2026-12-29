use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "RFF", qualifier_from = "0")]
struct Reference {
    #[edifact(element = 0)]
    qualifier: String,
}

fn main() {}
