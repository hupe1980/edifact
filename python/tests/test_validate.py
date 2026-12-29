"""Validating: envelope, syntax, charset, directory tables."""

from __future__ import annotations

import pytest

import edifact

GOOD = (
    b"UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC1'"
    b"UNH+1+ORDERS:D:96A:UN'BGM+220+PO1+9'UNT+3+1'UNZ+1+IC1'"
)
DIRECTORY = edifact.Directory(
    "ORDERS",
    {
        "BGM": [
            edifact.ElementDef(
                "C002", components=[edifact.ComponentDef("1001", mandatory=True, codes=["220"])]
            ),
            edifact.ElementDef("1004", repr="an..3"),
            edifact.ElementDef("1225", codes=["9"]),
        ]
    },
)


def test_a_conforming_interchange_is_ok() -> None:
    report = edifact.parse(GOOD).validate()
    assert report.ok and len(report) == 0 and not report


def test_envelope_faults_are_reported_with_positions() -> None:
    report = edifact.parse(GOOD.replace(b"UNT+3+1", b"UNT+9+1")).validate()
    assert not report.ok
    issue = report.errors[0]
    assert (issue.code, issue.severity, issue.tag) == ("E005", "error", "UNT")
    assert issue.span is not None and issue.layer == "envelope"


def test_directory_tables_and_code_lists() -> None:
    report = edifact.parse(GOOD.replace(b"BGM+220+PO1", b"BGM+105+PO1234")).validate(
        directory=DIRECTORY
    )
    codes = sorted(issue.code or "" for issue in report)
    assert "E014" in codes and "E049" in codes
    (issue,) = [i for i in report if i.code == "E049"]
    assert (issue.tag, issue.element) == ("BGM", 1)
    data = report.to_data()
    assert {"code", "severity", "span", "element"} <= data[0].keys()


def test_values_by_identifier() -> None:
    bgm = edifact.parse(GOOD)[2]
    assert bgm.value("1004", DIRECTORY) == "PO1"
    assert bgm.value("1001", DIRECTORY) == "220"
    with pytest.raises(edifact.UsageError) as caught:
        bgm.value("9999", DIRECTORY)
    assert caught.value.code == "E033"
    with pytest.raises(edifact.UsageError):
        bgm.value("1004")  # no layout for a directory segment
    unb, unh = edifact.parse(GOOD)[0], edifact.parse(GOOD)[1]
    assert (unb.value("0004"), unb.value("0020"), unh.value("0065")) == ("SENDER", "IC1", "ORDERS")


def test_malformed_definitions_name_the_element() -> None:
    with pytest.raises(ValueError, match="1004"):
        edifact.ElementDef("1004", repr="an..0")
    with pytest.raises(ValueError, match="max_repeat"):
        edifact.ElementDef("1004", max_repeat=0)
    with pytest.raises(ValueError, match="bgm"):
        edifact.Directory("X", {"bgm": [edifact.ElementDef("1004")]})


def test_a_code_list_belongs_to_its_position() -> None:
    def qualified(*codes: str) -> list[edifact.ElementDef]:
        parts = [edifact.ComponentDef("9000", codes=codes), edifact.ComponentDef("9001")]
        return [edifact.ElementDef("C900", max_repeat=9, components=parts)]

    directory = edifact.Directory("X", {"AAA": qualified("1"), "BBB": qualified("2")})
    parsed = edifact.parse(
        b"UNB+UNOC:4+S+R+20260101:0900+1'UNH+1+X:D:1:UN'AAA+1:x'BBB+2:x'BBB+1:x*2:x*3:x'"
        b"UNT+5+1'UNZ+1+1'"
    )
    issues = list(parsed.validate(directory=directory))
    assert [(i.code, i.tag, i.segment_position, i.element, i.component) for i in issues] == [
        ("E014", "BBB", 4, 0, 0),
        ("E014", "BBB", 4, 0, 0),
    ]
    assert all(i.severity == "warning" and i.layer == "structure" for i in issues)
    assert [i.span is not None and i.span[1] - i.span[0] for i in issues] == [1, 1]
    assert "'1'" in issues[0].message or '"1"' in issues[0].message


def test_an_element_definition_is_checked() -> None:
    for repeat in (0, 256):
        with pytest.raises(ValueError, match="max_repeat"):
            edifact.ElementDef("1", max_repeat=repeat)
    part = edifact.ComponentDef("2")
    with pytest.raises(ValueError, match="composite"):
        edifact.ElementDef("C1", components=[part], codes=["1"])
