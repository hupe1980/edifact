use edifact::EdifactSerialize;

// element index far beyond the UN/EDIFACT maximum — must be rejected at compile
// time rather than making rustc emit one statement per slot.
#[derive(EdifactSerialize)]
#[edifact(segment = "BGM")]
struct Bad {
    #[edifact(element = 200000)]
    value: String,
}

fn main() {}
