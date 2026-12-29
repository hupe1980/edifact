use edifact::EdifactSerialize;

#[derive(EdifactSerialize)]
#[edifact(segment = "RFF")]
struct RffSegment {
    #[edifact(element = 0, component = 1, composite)]
    reference: Vec<String>,
}

fn main() {}
