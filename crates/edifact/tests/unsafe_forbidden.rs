//! The library crates forbid unsafe code at the crate root, where no inner
//! `allow` can lift it; the Python binding forbids it through its lint table.
//! Files outside this crate are checked when the repository is present.

use std::path::Path;

#[test]
fn every_library_forbids_unsafe_code() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = here.join("../..");
    let checks = [
        (here.join("src/lib.rs"), "#![forbid(unsafe_code)]", true),
        (
            root.join("crates/edifact-derive/src/lib.rs"),
            "#![forbid(unsafe_code)]",
            false,
        ),
        (
            root.join("python/Cargo.toml"),
            "unsafe_code = \"forbid\"",
            false,
        ),
    ];
    for (path, line, required) in checks {
        let Ok(text) = std::fs::read_to_string(&path) else {
            assert!(!required, "{} is missing", path.display());
            continue;
        };
        assert!(
            text.lines().any(|l| l.trim() == line),
            "{} does not forbid unsafe code",
            path.display()
        );
    }
}
