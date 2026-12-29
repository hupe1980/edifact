use edifact::{EdifactDeserialize, EdifactSerialize};

#[derive(EdifactSerialize, EdifactDeserialize)]
#[edifact(segment = "RFF")]
struct RffSegment {
    #[edifact(element = 0, composite)]
    reference: Vec<String>,
}

fn main() {
    let _ = std::any::type_name::<RffSegment>();
}
