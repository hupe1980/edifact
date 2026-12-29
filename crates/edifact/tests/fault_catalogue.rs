//! The fault catalogue keeps its promises.
//!
//! - Every case fails its check first with its code at its offset, and the
//!   one-call scan's first location carries its DE 0085 code and level.
//! - Every stable code is either covered by a case or listed below with the
//!   reason it has none.
//! - `faults/cases.json` and the `.edi` files equal the Rust table
//!   (`UPDATE_FAULTS=1 cargo test --features faults --test fault_catalogue`
//!   rewrites the JSON), including the crate's `CONTRL` reply to each case.

#![cfg(feature = "faults")]

use std::collections::BTreeSet;
use std::path::PathBuf;

use edifact::faults::{CASES, FaultCase, FaultCheck, FaultLimit};
use edifact::{
    CharsetValidator, Contrl, ContrlOptions, ContrlSubject, EdifactError, RecoveredInterchange,
    RecoveryConfig, SyntaxValidator, ValidationReport, ValidationRuleContext, Validator,
    from_bytes_with_config, validate_envelope,
};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The first error of `case`'s check: stable code and offset.
fn first_error(case: &FaultCase) -> (String, Option<usize>) {
    let parsed: Result<Vec<_>, EdifactError> =
        from_bytes_with_config(case.bytes, case.reader_config()).collect();
    let error = |e: &EdifactError| (e.stable_code().to_owned(), e.offset());
    match case.check {
        FaultCheck::Parse => error(&parsed.expect_err("a parse case must not parse")),
        check => {
            let segments = parsed.unwrap_or_else(|e| panic!("{}: does not parse: {e}", case.id));
            match validate_envelope(&segments) {
                Err(e) if check == FaultCheck::Envelope => error(&e),
                Err(e) => panic!("{}: envelope fails first: {e}", case.id),
                Ok(_) if check == FaultCheck::Envelope => panic!("{}: envelope passes", case.id),
                Ok(_) => {
                    let mut report = ValidationReport::default();
                    let context = ValidationRuleContext::empty();
                    if check == FaultCheck::Syntax {
                        SyntaxValidator.validate_batch(&segments, &mut report, &context);
                    } else {
                        CharsetValidator::from_envelope().validate_batch(
                            &segments,
                            &mut report,
                            &context,
                        );
                    }
                    let issue = report.errors().first().unwrap_or_else(|| {
                        panic!("{}: the {check:?} layer reports no error", case.id)
                    });
                    (
                        issue.error_code().unwrap_or_default().to_owned(),
                        issue.span.map(|span| span.start),
                    )
                }
            }
        }
    }
}

#[test]
fn every_case_meets_its_expectation() {
    for case in CASES {
        assert_eq!(
            first_error(case),
            (case.code.to_owned(), case.offset),
            "{}: first error",
            case.id
        );
        let config = RecoveryConfig::new().reader(case.reader_config());
        let locations = RecoveredInterchange::scan(case.bytes, &config).fault_locations();
        let first = locations
            .first()
            .unwrap_or_else(|| panic!("{}: no fault location", case.id));
        assert_eq!(
            (first.error(), first.level()),
            (case.syntax_error, case.level),
            "{}: first location",
            case.id
        );
        // Wrong in exactly one way.
        assert_eq!(locations.len(), 1, "{}: {locations:?}", case.id);
    }
}

#[test]
fn ids_are_unique_sorted_and_name_their_code() {
    let ids: Vec<&str> = CASES.iter().map(|c| c.id).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(ids, sorted, "ids must be unique and sorted");
    for case in CASES {
        assert_eq!(case.id.split('-').next(), Some(case.code), "{}", case.id);
        assert!(!case.description.is_empty(), "{}", case.id);
    }
}

/// Stable codes with no case, and why. Every code in the error reference is
/// either covered or listed here.
const WITHOUT_CASE: &[(&str, &str)] = &[
    (
        "E009",
        "not a fault of the input: the serializer's own output",
    ),
    ("E018", "retired"),
    ("E022", "retired"),
    ("E029", "retired"),
    ("E063", "a warning: the data still decodes"),
    ("E010", "not a fault of the input: I/O"),
    ("E017", "needs caller data: a directory or profile rule"),
    (
        "E023",
        "unreachable in practice: more than 2^32 messages or segments",
    ),
    ("E024", "not a fault of the input: writer call order"),
    (
        "E025",
        "not a fault of the input: a caller's element definition",
    ),
    ("E026", "not a fault of the input: profile pack composition"),
    ("E027", "needs caller data: a typed field rule"),
    (
        "E028",
        "unreachable from bytes: the tokenizer reads a tag first; kept as a guard",
    ),
    ("E030", "a wrapper: carries a whole validation report"),
    (
        "E033",
        "not a fault of the input: a caller's directory lookup",
    ),
    (
        "E034",
        "not a fault of the input: a caller's directory definition",
    ),
    (
        "E035",
        "not a fault of the input: a caller's segment layout",
    ),
    ("E037", "not a fault of the input: writer configuration"),
    (
        "E040",
        "not a fault of the input: a non-finite number handed to the serializer",
    ),
    ("E041", "not a fault of the input: writer repertoire"),
    ("E045", "a warning: a blank value rejects nothing"),
    ("E051", "a warning: a trailing separator rejects nothing"),
    ("E053", "a warning, and only with a directory"),
    ("E066", "not a fault of the input: CONTRL policy"),
    ("E067", "not a fault of the input: CONTRL identifier"),
    ("E068", "needs caller data: a group schema"),
    ("E069", "needs caller data: a group schema"),
    ("E070", "needs caller data: a group schema"),
    ("E071", "not a fault of the input: a group schema"),
    ("E072", "not a fault of the input: a poisoned writer"),
    ("E073", "not a fault of the input: CONTRL input"),
    ("E074", "needs caller data: a guide"),
    (
        "E075",
        "not a fault of the input: a writer without a release character",
    ),
];

/// The stable codes the public error reference lists.
fn documented_codes() -> BTreeSet<String> {
    let reference =
        std::fs::read_to_string(crate_dir().join("../../site/content/docs/error-reference.md"))
            .expect("error-reference.md");
    reference
        .lines()
        .filter_map(|line| line.strip_prefix("| E"))
        .map(|rest| format!("E{}", &rest[..3]))
        .collect()
}

#[test]
fn every_stable_code_has_a_case_or_a_reason() {
    let documented = documented_codes();
    assert!(documented.len() >= 60, "error reference not read");
    let covered: BTreeSet<String> = CASES.iter().map(|c| c.code.to_owned()).collect();
    let excused: BTreeSet<String> = WITHOUT_CASE.iter().map(|(c, _)| (*c).to_owned()).collect();
    let overlap: Vec<_> = covered.intersection(&excused).collect();
    assert!(overlap.is_empty(), "covered and excused: {overlap:?}");
    let missing: Vec<_> = documented
        .iter()
        .filter(|code| !covered.contains(*code) && !excused.contains(*code))
        .collect();
    assert!(
        missing.is_empty(),
        "codes with neither a case nor a reason: {missing:?}"
    );
    let unknown: Vec<_> = covered
        .union(&excused)
        .filter(|c| !documented.contains(*c))
        .collect();
    assert!(
        unknown.is_empty(),
        "codes the error reference does not list: {unknown:?}"
    );
}

/// The crate's `CONTRL` reply to `case` (UNOC, version 3, prepared
/// 260101:0000, reference `ACK`), or the stable code of the reason it has none.
fn reply(case: &FaultCase) -> Result<String, String> {
    let config = RecoveryConfig::new().reader(case.reader_config());
    let recovered = RecoveredInterchange::scan(case.bytes, &config);
    let code = |e: EdifactError| e.stable_code().to_owned();
    let subject = ContrlSubject::recovered(&recovered).map_err(code)?;
    let bytes = Contrl::from_locations(
        &subject,
        &recovered.fault_locations(),
        &ContrlOptions::default(),
    )
    .map_err(code)?
    .to_interchange_bytes("UNOC", "3", "260101", "0000", "ACK")
    .map_err(code)?;
    Ok(String::from_utf8(bytes).unwrap_or_else(|_| panic!("{}: CONTRL is not UTF-8", case.id)))
}

/// The JSON form of the table, for tests in other languages.
fn manifest() -> String {
    let cases: Vec<serde_json::Value> = CASES
        .iter()
        .map(|case| {
            let limit = match case.limit {
                None => serde_json::Value::Null,
                Some(FaultLimit::MaxSegmentBytes(n)) => serde_json::json!({"max_segment_bytes": n}),
                Some(FaultLimit::MaxSegments(n)) => serde_json::json!({"max_segments": n}),
                Some(other) => panic!("no JSON form for {other:?}"),
            };
            let check = match case.check {
                FaultCheck::Parse => "parse",
                FaultCheck::Envelope => "envelope",
                FaultCheck::Syntax => "syntax",
                FaultCheck::Charset => "charset",
                other => panic!("no JSON form for {other:?}"),
            };
            serde_json::json!({
                "id": case.id,
                "file": format!("{}.edi", case.id),
                "check": check,
                "limit": limit,
                "code": case.code,
                "offset": case.offset,
                "syntax_error": case.syntax_error.code(),
                "level": case.level.tag(),
                "description": case.description,
                "contrl": reply(case).ok(),
                "contrl_error": reply(case).err(),
            })
        })
        .collect();
    let mut text = serde_json::to_string_pretty(&serde_json::json!({
        "format": 1,
        "cases": cases,
    }))
    .expect("JSON");
    text.push('\n');
    text
}

#[test]
fn the_json_manifest_and_files_equal_the_table() {
    let dir = crate_dir().join("faults");
    let path = dir.join("cases.json");
    let expected = manifest();
    if std::env::var_os("UPDATE_FAULTS").is_some() {
        std::fs::write(&path, &expected).expect("write cases.json");
    }
    let actual = std::fs::read_to_string(&path).expect("faults/cases.json");
    assert_eq!(actual, expected, "run with UPDATE_FAULTS=1 to regenerate");

    let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
        .expect("faults/")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.ends_with(".edi"))
        .collect();
    on_disk.sort();
    let mut named: Vec<String> = CASES.iter().map(|c| format!("{}.edi", c.id)).collect();
    named.sort();
    assert_eq!(on_disk, named, "every file is a case and every case a file");
    for case in CASES {
        let bytes = std::fs::read(dir.join(format!("{}.edi", case.id))).expect("case file");
        assert_eq!(bytes, case.bytes, "{}", case.id);
    }
}
