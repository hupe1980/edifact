"""The fault catalogue from Python, and the pytest plugin."""

from __future__ import annotations

import json
from datetime import datetime
from pathlib import Path
from typing import Any

import pytest

import edifact
from edifact.faults import CASES, FaultCase, get

pytest_plugins = ["edifact.testing"]

# The crate's own reply to every case, written by its fault_catalogue test.
MANIFEST: dict[str, Any] = {
    case["id"]: case
    for case in json.loads(
        (Path(__file__).resolve().parents[2] / "crates/edifact/faults/cases.json").read_text()
    )["cases"]
}


def test_the_catalogue_is_complete_and_addressable() -> None:
    assert len(CASES) == len({case.id for case in CASES}) > 30
    case = get("E019")
    assert case is not None and case.code == "E019" and isinstance(case.data, bytes)
    assert get("E999") is None


def test_every_case_meets_its_expectation(edifact_fault_case: FaultCase) -> None:
    case = edifact_fault_case
    if case.check == "parse":
        with pytest.raises(edifact.ParseError) as caught:
            edifact.parse(case.data, limits=case.limits)
        assert (caught.value.code, caught.value.offset) == (case.code, case.offset)
        return
    # The layered report keeps the crate's severities: a code-list finding
    # (E014) is a warning there, an error from the envelope check alone.
    # `decode=False`: an unusable encoding is then a finding, not a ParseError.
    report = edifact.parse(case.data, limits=case.limits, decode=False).validate()
    assert case.code in [issue.code for issue in report]


def test_every_acknowledgement_is_the_crates(edifact_fault_case: FaultCase) -> None:
    case = edifact_fault_case
    reference = MANIFEST[case.id]
    try:
        contrl = edifact.acknowledge(
            case.data,
            control_ref="ACK",
            prepared=datetime(2026, 1, 1),
            limits=case.limits,
        )
    except (edifact.EnvelopeError, edifact.WriteError) as error:
        assert (reference["contrl"], error.code) == (None, reference["contrl_error"])
        return
    assert contrl == reference["contrl"].encode()
    # A reply names the case's level, or rejects the interchange when the
    # message or group it belongs to cannot be named.
    segments = contrl.split(b"'")
    assert any(s.startswith(case.level.encode()) for s in segments) or any(
        s.startswith(b"UCI") and s.endswith(b"+4") for s in segments
    )


def test_the_plugin_runs_a_test_per_case(pytester: pytest.Pytester) -> None:
    pytester.makeconftest('pytest_plugins = ["edifact.testing"]')
    pytester.makepyfile("def test_case(edifact_fault_case):\n    assert edifact_fault_case.id\n")
    pytester.runpytest("-q", "-p", "no:cacheprovider").assert_outcomes(passed=len(CASES))
