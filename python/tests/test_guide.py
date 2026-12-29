"""Implementation guides: load, match, check, validate with."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import edifact

TEXT = (
    Path(__file__).resolve().parents[2] / "crates/edifact/tests/fixtures/guides/orders.json"
).read_text()
GUIDE = edifact.Guide.from_json(TEXT)
DATA = (
    b"UNB+UNOC:3+S+R+260101:0900+IC1'"
    b"UNH+1+ORDERS:D:96A:UN'BGM+999+PO1'UNT+3+1'"
    b"UNH+2+INVOIC:D:96A:UN'BGM+380+1'UNT+3+2'UNZ+2+IC1'"
)


def test_a_guide_states_its_message() -> None:
    assert GUIDE.title == "Example ORDERS guide"
    assert (GUIDE.message_type, GUIDE.version, GUIDE.release, GUIDE.agency) == (
        "ORDERS",
        "D",
        "96A",
        "UN",
    )
    assert GUIDE.association is None
    assert repr(GUIDE) == "<Guide ORDERS Example ORDERS guide>"
    again = edifact.Guide.from_json(GUIDE.to_json().encode())
    assert again.to_json() == GUIDE.to_json()


def test_check_and_matches() -> None:
    orders, invoic = edifact.parse(DATA).messages
    assert GUIDE.matches(orders) and not GUIDE.matches(invoic)
    report = GUIDE.check(orders)
    assert not report.ok
    code = next(i for i in report if (i.tag, i.element) == ("BGM", 0))
    assert code.rule is not None and code.rule.startswith("GUIDE")
    assert (code.message_ref, code.segment_position) == ("1", 2)
    assert code.span is not None and DATA[slice(*code.span)] == b"999"


def test_validate_checks_the_messages_a_guide_matches() -> None:
    parsed = edifact.parse(DATA)
    plain = list(parsed.validate())
    report = parsed.validate(guide=GUIDE)
    found = [issue for issue in report if issue not in plain]
    assert found and {issue.message_ref for issue in found} == {"1"}
    assert parsed.validate(guide=[GUIDE]) == report
    assert parsed.validate(guide=[]) == parsed.validate()


def test_prefix_and_ceiling() -> None:
    orders = edifact.parse(DATA).messages[0]
    guide = edifact.Guide.from_json(TEXT, rule_prefix="ACME", max_issues=1)
    rules = [issue.rule or "" for issue in guide.check(orders)]
    assert 1 <= len(rules) <= 2 and rules[0].startswith("ACME")


@pytest.mark.parametrize("text", ["", "{}", "[1]", TEXT.replace('"M"', '"Q"'), "\x1b"])
def test_a_text_that_is_no_guide_is_a_value_error(text: str) -> None:
    with pytest.raises(ValueError) as caught:
        edifact.Guide.from_json(text)
    assert "\x1b" not in str(caught.value)


def test_an_unknown_format_version_is_refused() -> None:
    changed = json.loads(TEXT) | {"format_version": 99}
    with pytest.raises(ValueError, match="99"):
        edifact.Guide.from_json(json.dumps(changed))
