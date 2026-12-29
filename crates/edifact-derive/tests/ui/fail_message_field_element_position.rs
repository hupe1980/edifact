use edifact::{EdifactDeserialize, EdifactSerialize};

#[derive(EdifactSerialize, EdifactDeserialize)]
#[edifact(segment = "BGM")]
struct BgmSegment {
    #[edifact(element = 0)]
    code: String,
}

#[derive(EdifactSerialize)]
struct Message {
    #[edifact(element = 0)]
    bgm: BgmSegment,
}

fn main() {}
