use edifact::EdifactSerialize;

#[derive(EdifactSerialize)]
#[edifact(segment = "RFF", qualifier = "AGI")]
struct RffSegment {
    #[edifact(element = 0)]
    qualifier: String,
    #[edifact(element = 1)]
    reference: String,
}

fn main() {}
