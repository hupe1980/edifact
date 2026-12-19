"""Receiving: recover, fault locations, CONTRL."""

from __future__ import annotations

from datetime import datetime

import pytest

import edifact

AT = datetime(2026, 1, 1, 9, 30)
WRONG_UNT = (
    b"UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC1'"
    b"UNH+1+ORDERS:D:96A:UN'BGM+220+PO1+9'UNT+9+1'UNZ+1+IC1'"
)
CLEAN = WRONG_UNT.replace(b"UNT+9+1", b"UNT+3+1")


def test_a_wrong_count_is_acknowledged_at_message_level() -> None:
    contrl = edifact.acknowledge(WRONG_UNT, control_ref="ACK1", prepared=AT)
    assert contrl.startswith(b"UNB+UNOC:3+RECEIVER+SENDER+260101:0930+ACK1'")
    assert b"UCM+1+ORDERS:D:96A:UN+4+29+UNT'" in contrl
    assert contrl.endswith(b"UNZ+1+ACK1'")


def test_a_clean_interchange_is_acknowledged() -> None:
    contrl = edifact.acknowledge(CLEAN, control_ref="ACK1", prepared=AT, syntax_version=4)
    assert b"UNB+UNOC:4+RECEIVER+SENDER+20260101:0930+ACK1'" in contrl
    assert b"UCI+IC1+SENDER+RECEIVER+7'" in contrl


def test_no_header_means_no_bytes() -> None:
    with pytest.raises(edifact.EnvelopeError) as caught:
        edifact.acknowledge(b"UNH+1+ORDERS:D:96A:UN'UNT+2+1'", control_ref="A", prepared=AT)
    assert caught.value.code == "E015"


def test_recover_exposes_faults_and_their_locations() -> None:
    recovered = edifact.recover(
        b"UNB+UNOC:3+S+R+260101:0900+IC1'UNH+1+ORDERS:D:96A:UN'BGME03+X'UNT+3+1'UNZ+1+IC1'"
    )
    assert recovered.complete
    (fault,) = recovered.faults
    assert isinstance(fault, edifact.ParseError) and fault.code == "E006"
    (location,) = recovered.fault_locations()
    assert (location.level, location.error, location.message) == ("UCD", "12", 0)
    assert (location.segment_position, location.element_position) == (2, 1)
    contrl = recovered.contrl([location], control_ref="ACK1", prepared=AT, message_ref="C1")
    assert b"UNH+C1+CONTRL:D:3:UN'" in contrl
    assert b"UCM+1+ORDERS:D:96A:UN+4'UCS+2'UCD+12+1'" in contrl


def test_own_locations_are_added() -> None:
    recovered = edifact.recover(CLEAN)
    mine = edifact.FaultLocation.ucd(0, 2, 2, "12")
    contrl = recovered.contrl([mine], control_ref="ACK1", prepared=AT)
    assert b"UCS+2'UCD+12+2'" in contrl
    assert mine == edifact.FaultLocation.ucd(0, 2, 2, "12")


def test_constructors_refuse_what_the_level_may_not_carry() -> None:
    with pytest.raises(edifact.UsageError) as caught:
        edifact.FaultLocation.ucd(0, 2, 1, "23")
    assert caught.value.code == "E073"
    with pytest.raises(edifact.UsageError):
        edifact.FaultLocation.uci("99")
    with pytest.raises(edifact.UsageError):
        edifact.FaultLocation.ucs(0, 0, "12")
    at = edifact.FaultLocation.ucm(0, "29", service_segment="UNT")
    assert (at.level, at.service_segment, at.exact) == ("UCM", "UNT", True)
