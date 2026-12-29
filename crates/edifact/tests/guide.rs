//! An implementation guide loaded as data: placement of repeated, qualified
//! places, one precise finding per fault, the per-place hook, and the JSON form.
//!
//! The guide is synthetic (`tests/fixtures/guides/orders.json`).
#![cfg(feature = "serde")]

use edifact::guide::{Guide, GuideDef, GuideElement, GuideGroup, GuideSegment, Requirement};
use edifact::{Segment, Status, ValidationContext, ValidationIssue};

const GUIDE: &str = include_str!("fixtures/guides/orders.json");

const HEAD: &str = "UNH+1+ORDERS:D:96A:UN'";
const BODY: [&str; 10] = [
    "BGM+220+PO-1+9'",
    "DTM+137:20260101:102'",
    "DTM+2:20260201:102'",
    "DTM+64:20260202:102'",
    "NAD+BY+4012345000009'",
    "CTA+OC'",
    "NAD+SU+4098765000004'",
    "LIN+1'",
    "QTY+21:5'",
    "UNS+S'",
];

fn guide() -> Guide {
    serde_json::from_str(GUIDE).expect("the example guide compiles")
}

fn message(body: &[&str]) -> String {
    format!("{HEAD}{}UNT+{}+1'", body.concat(), body.len() + 2)
}

fn parse(text: &str) -> Vec<Segment<'_>> {
    edifact::from_bytes(text.as_bytes())
        .collect::<Result<_, _>>()
        .expect("valid syntax")
}

fn check(body: &[&str]) -> Vec<ValidationIssue> {
    guide().check(&parse(&message(body)))
}

/// `rule_id code` of every finding.
fn found(body: &[&str]) -> Vec<String> {
    check(body)
        .iter()
        .map(|i| {
            format!(
                "{} {}",
                i.rule_id().unwrap_or("-"),
                i.error_code().unwrap_or("-")
            )
        })
        .collect()
}

/// The body with segment `at` replaced by `with`.
fn replaced(at: usize, with: &'static str) -> Vec<&'static str> {
    let mut body = BODY.to_vec();
    body[at] = with;
    body
}

#[test]
fn a_conformant_message_has_no_findings() {
    assert_eq!(found(&BODY), [""; 0]);
}

#[test]
fn each_fault_gives_one_finding() {
    let without = |at: usize| {
        let mut body = BODY.to_vec();
        body.remove(at);
        body
    };
    let with = |at: usize, extra: &'static str| {
        let mut body = BODY.to_vec();
        body.insert(at, extra);
        body
    };
    let cases: Vec<(Vec<&str>, &str)> = vec![
        // Places.
        (without(0), "GUIDE-0010-BGM-REQUIRED E015"),
        (without(1), "GUIDE-0020-DTM-REQUIRED E015"),
        (without(6), "GUIDE-SG2-0060-REQUIRED E015"),
        (without(8), "GUIDE-0080-QTY-REQUIRED E015"),
        (with(1, "BGM+220+PO-1'"), "GUIDE-0010-BGM-MAX E069"),
        (with(1, "DTM+137:20260101:102'"), "GUIDE-0020-DTM-MAX E069"),
        (with(4, "DTM+2:20260301:102'"), "GUIDE-0030-DTM-MAX E069"),
        (with(7, "NAD+SU+4098765000004'"), "GUIDE-SG2-0060-MAX E070"),
        (with(9, "FTX+AAI'"), "GUIDE-0090-FTX-NOTUSED E074"),
        (with(9, "ALI+DE'"), "GUIDE-STRUCTURE E068"),
        // Elements.
        (
            replaced(0, "BGM++PO-1'"),
            "GUIDE-0010-BGM-C002-REQUIRED E008",
        ),
        (
            replaced(0, "BGM+220+PO-1:2'"),
            "GUIDE-0010-BGM-1056-NOTUSED E074",
        ),
        (
            replaced(0, "BGM+220+PO-1+9+AB'"),
            "GUIDE-0010-BGM-EXTRA E012",
        ),
        (
            replaced(0, "BGM+220:x+PO-1'"),
            "GUIDE-0010-BGM-C002-EXTRA E013",
        ),
        (
            replaced(1, "DTM+137::102'"),
            "GUIDE-0020-DTM-2380-REQUIRED E021",
        ),
        (
            replaced(1, "DTM+137:20260101:999'"),
            "GUIDE-0020-DTM-2379-CODE E014",
        ),
        (
            replaced(4, "NAD+BY+40123450000AB'"),
            "GUIDE-0040-NAD-3039-FORMAT E048",
        ),
        (
            replaced(4, "NAD+BY+40123'"),
            "GUIDE-0040-NAD-3039-FORMAT E050",
        ),
        (
            replaced(4, "NAD+BY+40123450000091'"),
            "GUIDE-0040-NAD-3039-FORMAT E049",
        ),
    ];
    for (body, expected) in cases {
        assert_eq!(found(&body), [expected], "{}", body.concat());
    }
}

#[test]
fn an_open_code_list_admits_other_codes() {
    assert_eq!(found(&replaced(0, "BGM+220+PO-1+47'")), [""; 0]);
}

#[test]
fn an_unknown_code_is_a_code_finding_at_the_place_it_reaches() {
    assert_eq!(
        found(&replaced(1, "DTM+999:20260101:102'")),
        ["GUIDE-0020-DTM-2005-CODE E014"]
    );
    let issues = check(&replaced(1, "DTM+137:20260101:999'"));
    assert_eq!(
        (issues[0].element_index(), issues[0].component_index()),
        (Some(0), Some(2))
    );
}

#[test]
fn a_finding_names_its_place_position_and_group() {
    let issues = check(&replaced(4, "NAD+BY'"));
    let issue = &issues[0];
    assert_eq!(issue.rule_id(), Some("GUIDE-0040-NAD-C082-REQUIRED"));
    assert_eq!(issue.segment_position(), Some(6));
    assert_eq!(issue.context_get("place"), Some("0040"));
    assert_eq!(issue.group_path().expect("a path").to_string(), "SG2[0]");
}

#[test]
fn the_hook_decides_places_groups_and_elements() {
    let guide = guide();
    let text = message(&BODY);
    let segments = parse(&text);
    let rules = |hook: fn(&edifact::guide::Slot<'_>) -> Requirement| -> Vec<String> {
        guide
            .check_with(&segments, hook)
            .iter()
            .map(|i| {
                assert_eq!(i.context_get("decided_by"), Some("caller"));
                i.rule_id().unwrap().to_owned()
            })
            .collect()
    };
    assert_eq!(rules(|_| Requirement::AsGuide), [""; 0]);
    assert_eq!(
        rules(|slot| match (slot.place, slot.data_element) {
            ("0030", None) => Requirement::NotUsed,
            _ => Requirement::AsGuide,
        }),
        ["GUIDE-0030-DTM-NOTUSED"]
    );
    assert_eq!(
        rules(|slot| match (slot.group, slot.place) {
            (Some("SG3"), "0050") => Requirement::NotUsed,
            _ => Requirement::AsGuide,
        }),
        ["GUIDE-SG3-0050-NOTUSED"]
    );
    assert_eq!(
        rules(|slot| match slot.data_element {
            Some("1056") => Requirement::Required,
            _ => Requirement::AsGuide,
        }),
        ["GUIDE-0010-BGM-1056-REQUIRED"]
    );
}

#[test]
fn a_hook_can_relax_the_guide() {
    let mut body = BODY.to_vec();
    body.remove(6);
    let text = message(&body);
    let issues = guide().check_with(&parse(&text), |slot| match slot.place {
        "0060" => Requirement::Optional,
        _ => Requirement::AsGuide,
    });
    assert!(issues.is_empty(), "{issues:?}");
}

#[test]
fn in_a_context_a_guide_checks_only_its_own_messages() {
    let mut body = BODY.to_vec();
    body.remove(0);
    let text = format!(
        "{}UNH+2+INVOIC:D:96A:UN'BGM+380'UNT+3+2'{}",
        message(&body),
        message(&body).replace("ORDERS:D:96A", "ORDERS:D:01B")
    );
    let report = ValidationContext::builder()
        .with_guide(guide())
        .build()
        .validate(&parse(&text));
    let rules: Vec<_> = report.errors().iter().filter_map(|i| i.rule_id()).collect();
    assert_eq!(rules, ["GUIDE-0010-BGM-REQUIRED"]);
}

#[test]
fn findings_stop_at_the_limit() {
    let mut body = BODY[..7].to_vec();
    body.extend(std::iter::repeat_n("LIN+1'", 50));
    body.push("UNS+S'");
    let text = message(&body);
    let issues = guide().with_max_issues(10).check(&parse(&text));
    assert_eq!(issues.len(), 11);
    assert_eq!(issues[10].rule_id(), Some("GUIDE-LIMIT"));
}

#[test]
fn a_large_message_is_checked_in_linear_time() {
    let guide = guide();
    let time = |lines: usize, runs: usize| {
        let mut body = BODY[..7].to_vec();
        for _ in 0..lines {
            body.extend(["LIN+1'", "QTY+21:5'"]);
        }
        body.push("UNS+S'");
        let text = message(&body);
        let segments = parse(&text);
        let start = std::time::Instant::now();
        for _ in 0..runs {
            assert!(guide.check(&segments).is_empty());
        }
        start.elapsed()
    };
    // The same number of lines in 8 small messages and in one large one, so a
    // busy machine slows both alike. Linear: about 1; quadratic: about 8.
    let (small, large) = (time(1_000, 8), time(8_000, 1));
    assert!(large < small * 4, "{small:?} -> {large:?}");
}

// ── the JSON form ───────────────────────────────────────────────────────────

#[test]
fn the_json_form_round_trips() {
    let guide = guide();
    let json = serde_json::to_value(&guide).unwrap();
    assert_eq!(
        json,
        serde_json::from_str::<serde_json::Value>(GUIDE).unwrap()
    );
    let again: Guide = serde_json::from_value(json).unwrap();
    assert_eq!(again.def(), guide.def());
}

#[test]
fn a_guide_built_in_rust_equals_its_json() {
    let def = GuideDef::new("ORDERS")
        .segment(GuideSegment::new("1", "BGM", Status::Mandatory, 1))
        .group(
            GuideGroup::new("SG2", Status::Advised, 2).segment(
                GuideSegment::new("2", "NAD", Status::Mandatory, 1)
                    .element(GuideElement::new("3035", Status::Mandatory).codes(["BY"])),
            ),
        );
    let json = serde_json::json!({
        "format": "edifact-guide",
        "format_version": 1,
        "message": { "type": "ORDERS" },
        "structure": [
            { "place": "1", "segment": "BGM", "status": "M", "max": 1 },
            { "group": "SG2", "status": "A", "max": 2, "children": [
                { "place": "2", "segment": "NAD", "status": "M", "max": 1, "elements": [
                    { "id": "3035", "status": "M", "codes": ["BY"] }
                ] }
            ] }
        ]
    });
    assert_eq!(serde_json::to_value(&def).unwrap(), json);
    assert_eq!(serde_json::from_value::<GuideDef>(json).unwrap(), def);
}

#[test]
fn a_faulty_guide_file_is_refused_with_its_place() {
    let refused = |from: &str, to: &str| -> String {
        let text = GUIDE.replacen(from, to, 1);
        assert_ne!(text, GUIDE, "{from} is in the guide");
        serde_json::from_str::<Guide>(&text)
            .expect_err(to)
            .to_string()
    };
    for (from, to, says) in [
        ("\"format_version\": 1", "\"format_version\": 2", "version"),
        ("edifact-guide", "other", "format"),
        ("\"place\": \"0020\"", "\"place\": \"0010\"", "0010"),
        ("\"segment\": \"BGM\"", "\"segment\": \"bgm\"", "0010"),
        ("\"max\": 9999", "\"max\": 0", "0070"),
        ("\"status\": \"M\"", "\"status\": \"Q\"", "status"),
        ("\"repr\": \"n13\"", "\"repr\": \"x13\"", "x13"),
        ("\"title\"", "\"titel\"", "titel"),
    ] {
        let error = refused(from, to);
        assert!(error.contains(says), "{to}: {error}");
    }
}

#[test]
fn a_guide_in_rust_is_checked_the_same_way() {
    let nested = (0..70).fold(
        GuideGroup::new("SG", Status::Optional, 1).segment(GuideSegment::new(
            "p",
            "LIN",
            Status::Mandatory,
            1,
        )),
        |inner, i| {
            GuideGroup::new("SG", Status::Optional, 1)
                .segment(GuideSegment::new(
                    format!("{i}"),
                    "LIN",
                    Status::Mandatory,
                    1,
                ))
                .group(inner)
        },
    );
    assert!(Guide::new(GuideDef::new("ORDERS").group(nested)).is_err());
    assert!(Guide::new(GuideDef::new("ORDERS")).is_err());
    let empty = GuideGroup::new("SG1", Status::Optional, 1);
    let error = Guide::new(GuideDef::new("ORDERS").group(empty)).unwrap_err();
    assert_eq!(error.at, "SG1");
}
