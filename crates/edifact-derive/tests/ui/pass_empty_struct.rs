use edifact::{EdifactDeserialize, EdifactSerialize};

#[derive(EdifactSerialize, EdifactDeserialize)]
struct Empty {}

fn main() {
    let _ = std::any::type_name::<Empty>();
}
