//! Keeps the Performance guide's figures tied to the tests that assert them.
//!
//! The guide quotes the committed allocation constants and names, in its
//! "Where these numbers come from" table, the test functions behind each claim.
//! A re-committed constant or a renamed test fails here until the guide follows.

#[allow(dead_code)]
#[path = "../benches/bench_data.rs"]
mod bench_data;

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn guide() -> String {
    read(&root().join("../../site/content/docs/performance.md"))
}

/// `value` grouped in threes with spaces, as the guides print numbers.
fn grouped(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// The value of `const <name>: usize = …;` in `tests/allocation_budget.rs`.
fn committed(name: &str) -> usize {
    let source = read(&root().join("tests/allocation_budget.rs"));
    let prefix = format!("const {name}: usize = ");
    let start = source
        .find(&prefix)
        .unwrap_or_else(|| panic!("allocation_budget.rs has no `{prefix}`"))
        + prefix.len();
    let end = start + source[start..].find(';').expect("constant ends with ';'");
    source[start..end]
        .replace('_', "")
        .parse()
        .expect("integer constant")
}

#[test]
fn quoted_figures_match_committed_constants() {
    let guide = guide();
    let fixture = bench_data::one_mb().len();
    let collect = committed("ONE_MB_SLICE_COLLECT_PEAK");
    let expected = [
        grouped(fixture),
        grouped(collect),
        format!("{:.1} × input", collect as f64 / fixture as f64),
        grouped(committed("ONE_MB_SLICE_STREAM_PEAK")),
        grouped(committed("ONE_MB_READER_STREAM_PEAK")),
    ];
    for figure in expected {
        assert!(
            guide.contains(figure.as_str()),
            "performance.md does not quote `{figure}`"
        );
    }
}

#[test]
fn evidence_table_names_existing_tests() {
    let guide = guide();
    let section = guide
        .split("## Where these numbers come from")
        .nth(1)
        .and_then(|s| s.split("\n## ").next())
        .expect("performance.md has a \"Where these numbers come from\" section");
    let mut checked = 0;
    for row in section.lines().filter(|l| l.starts_with('|')) {
        let Some(cell) = row.trim_end_matches('|').rsplit('|').next() else {
            continue;
        };
        let Some((file, functions)) = cell.trim().split_once(':') else {
            continue;
        };
        let file = file.trim().trim_matches('`');
        let source = read(&root().join(format!("tests/{file}.rs")));
        for function in functions.split(',') {
            let function = function.trim().trim_matches('`');
            assert!(
                source.contains(&format!("fn {function}(")),
                "performance.md cites `{file}::{function}`, which does not exist"
            );
            checked += 1;
        }
    }
    assert!(checked > 10, "only {checked} test references found");
}

#[test]
fn guides_quote_default_limits() {
    use edifact::ReaderConfig;
    let factor = format!("{} ×", committed("HEAP_FACTOR"));
    let limits = [
        grouped(ReaderConfig::DEFAULT_MAX_SEGMENT_BYTES),
        grouped(ReaderConfig::DEFAULT_MAX_INPUT_BYTES as usize),
        grouped(ReaderConfig::DEFAULT_MAX_MESSAGE_BYTES as usize),
    ];
    for name in ["performance.md", "parsing.md"] {
        let text = read(&root().join("../../site/content/docs").join(name));
        for figure in limits.iter().chain([&factor]) {
            assert!(
                text.contains(figure.as_str()),
                "{name} does not quote `{figure}`"
            );
        }
    }
    let rustdoc = read(&root().join("src/parser.rs"));
    for figure in limits.iter().chain([&factor]) {
        assert!(
            rustdoc.contains(figure.as_str()),
            "the ReaderConfig rustdoc does not quote `{figure}`"
        );
    }
}

/// Every file below `dir` whose name ends in one of `extensions`.
fn files(dir: &Path, extensions: &[&str], out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a directory") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            files(&path, extensions, out);
        } else if path
            .extension()
            .is_some_and(|e| extensions.iter().any(|x| e == *x))
        {
            out.push(path);
        }
    }
}

#[test]
fn every_example_in_the_docs_is_compiled() {
    let mut sources = Vec::new();
    files(&root().join("src"), &["rs"], &mut sources);
    files(&root().join("../edifact-derive/src"), &["rs"], &mut sources);
    files(&root().join("../../site/content"), &["md"], &mut sources);
    for path in sources {
        for (line, text) in read(&path).lines().enumerate() {
            let fence = text.trim_start_matches(['/', '!', ' ']);
            assert!(
                !(fence.starts_with("```") && fence.contains("ignore")),
                "{}:{} is not compiled",
                path.display(),
                line + 1
            );
        }
    }
}

#[test]
fn the_threat_model_names_tests_that_exist() {
    let mut tests = std::collections::HashMap::new();
    let mut paths = Vec::new();
    files(&root().join("tests"), &["rs"], &mut paths);
    files(&root().join("../../python/tests"), &["py"], &mut paths);
    for path in paths {
        let name = path.file_name().and_then(|n| n.to_str()).expect("UTF-8");
        tests.insert(name.to_owned(), read(&path));
    }
    let model = read(&root().join("THREAT_MODEL.md"));
    let mut checked = 0;
    for row in model.lines().filter(|l| l.starts_with("| E-")) {
        let evidence = row.trim_end_matches(['|', ' ']).rsplit(" | ").next();
        let mut file = None;
        for item in evidence.unwrap_or_default().split([',', ';']) {
            let Some((prefix, path)) = item.trim().split_once("::") else {
                continue;
            };
            if prefix.contains('`') {
                continue; // an in-crate test
            }
            if !prefix.is_empty() {
                file = Some(prefix.rsplit('/').next().unwrap_or(prefix));
            }
            let name = path.split([' ', '`', '(']).next().unwrap_or(path);
            let name = name.rsplit("::").next().unwrap_or(name);
            let text = file.and_then(|f| tests.get(f));
            assert!(
                text.is_some_and(|t| t.contains(&format!(" {name}("))),
                "the threat model names {file:?}::{name}, which does not exist"
            );
            checked += 1;
        }
    }
    assert!(checked > 100, "only {checked} names were read");
}

#[test]
fn llms_txt_and_the_readme_list_every_guide() {
    let mut guides = Vec::new();
    files(
        &root().join("../../site/content/docs"),
        &["md"],
        &mut guides,
    );
    let llms = read(&root().join("../../site/static/llms.txt"));
    let readme = read(&root().join("../../README.md"));
    for path in guides {
        let slug = path.file_stem().and_then(|n| n.to_str()).expect("UTF-8");
        if slug == "_index" {
            continue;
        }
        let page = read(&path);
        let description = page
            .lines()
            .find_map(|l| l.strip_prefix("description = \""))
            .expect("a description")
            .trim_end_matches('"');
        assert!(description.chars().count() <= 160, "{slug}: too long");
        let url = format!("https://hupe1980.github.io/edifact/docs/{slug}/");
        assert!(readme.contains(&url), "README.md lacks {slug}");
        assert!(
            llms.contains(&format!("({url}): {description}")),
            "llms.txt lacks {slug} or its description"
        );
    }
}
