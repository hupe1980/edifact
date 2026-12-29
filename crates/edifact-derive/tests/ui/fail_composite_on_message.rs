use edifact::{EdifactDeserialize, EdifactSerialize};

#[derive(EdifactSerialize, EdifactDeserialize)]
#[edifact(segment = "RFF")]
struct RffSegment {
    #[edifact(element = 0, composite)]
    reference: Vec<String>,
}

#[derive(EdifactSerialize)]
struct Message {
    #[edifact(composite)]
    rff: RffSegment,
}

fn main() {}
