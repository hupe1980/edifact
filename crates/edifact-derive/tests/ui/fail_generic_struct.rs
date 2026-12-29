use edifact::EdifactSerialize;

#[derive(EdifactSerialize)]
#[edifact(segment = "BGM")]
struct GenericSegment<T> {
    #[edifact(element = 0)]
    pub value: T}

fn main() {}
