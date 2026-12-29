use edifact::EdifactSerialize;

#[derive(EdifactSerialize)]
struct Message {
    #[edifact(group, element = 0)]
    lines: Vec<String>,
}

fn main() {}
