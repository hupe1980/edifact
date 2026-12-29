use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "NAD")]
struct NadSegment {
    #[edifact(element = 0)]
    qualifier: String,
    #[edifact(element = 1)]
    party_id: Option<String>,
}

#[derive(EdifactDeserialize)]
#[edifact(segment = "RFF", qualifier_from = 0)]
struct RffSegment {
    #[edifact(element = 0)]
    qualifier: String,
    #[edifact(element = 1)]
    value: Option<String>,
}

#[derive(EdifactDeserialize)]
struct Message {
    #[edifact(qualifier = "MS")]
    market_sender: Option<NadSegment>,
    #[edifact(qualifier = "MR")]
    market_receiver: Option<NadSegment>,
    reference: Option<RffSegment>,
}

fn main() {
    let _ = std::any::type_name::<Message>();
}
