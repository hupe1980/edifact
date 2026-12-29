use edifact::EdifactDeserialize;

#[derive(EdifactDeserialize)]
#[edifact(segment = "BGM")]
struct Bgm {
    code: String,
}

#[derive(EdifactDeserialize)]
#[edifact(allow_unplaced)]
struct Message {
    bgm: Bgm,
}

fn main() {}
