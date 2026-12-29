use edifact::EdifactDeserialize;

/// Trybuild pass: `qualifier_from = N` on a segment struct used in a message
/// must compile cleanly.  The qualifier element index can be any valid u32.
/// Qualifier is taken from element 0, component 0 at runtime.
#[derive(EdifactDeserialize)]
#[edifact(segment = "RFF", qualifier_from = 0)]
struct RffAny {
    #[edifact(element = 0)]
    qualifier: String,
    #[edifact(element = 0, component = 1)]
    value: Option<String>,
}

/// Qualifier is taken from element 1 (non-zero index).
#[derive(EdifactDeserialize)]
#[edifact(segment = "NAD", qualifier_from = 0)]
struct NadAny {
    #[edifact(element = 0)]
    party_qualifier: String,
    #[edifact(element = 1)]
    party_id: Option<String>,
}

/// A message struct that maps dynamically-qualified segments.
#[derive(EdifactDeserialize)]
struct Message {
    #[edifact(qualifier = "ON")]
    order_reference: Option<RffAny>,
    #[edifact(qualifier = "BY")]
    buyer: Option<NadAny>,
}

fn main() {
    let _ = std::any::type_name::<Message>();
}
