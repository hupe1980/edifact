use edifact::EdifactSerialize;

#[derive(EdifactSerialize)]
#[edifact(segment = "NAD")]
struct NadSegment {
    #[edifact(group)]
    parties: Vec<String>,
}

fn main() {}
