use edifact::EdifactSerialize;

#[derive(EdifactSerialize)]
#[edifact(segment = "NAD")]
struct Nad {
    #[edifact(element = 1, composite)]
    party: Vec<String>,
    #[edifact(element = 1, component = 2)]
    agency: Option<String>,
}

fn main() {}
