use edifact::EdifactSerialize;

#[derive(EdifactSerialize)]
struct Message {
    #[edifact(composite, group)]
    lines: Vec<String>,
}

fn main() {}
