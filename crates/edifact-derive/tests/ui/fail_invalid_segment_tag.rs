use edifact::EdifactDeserialize;

// lowercase tag — must be rejected at compile time
#[derive(EdifactDeserialize)]
#[edifact(segment = "bgm")]
struct LowercaseTag {
    reference: String,
}

fn main() {}
