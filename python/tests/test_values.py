"""Views as values: equality, hashing, pickling, sequence methods."""

from __future__ import annotations

import copy
import pickle
from datetime import datetime
from typing import Any

import pytest

import edifact

DATA = (
    b"UNB+UNOC:4+S:14+R+20260101:0900+IC1'UNH+1+ORDERS:D:96A:UN'"
    b"FTX+AAI+++a:b*c'BGM+220'BGM+220'UNT+5+1'UNZ+1+IC1'"
)


def test_segments_are_equal_by_content() -> None:
    interchange = edifact.parse(DATA)
    first, second = interchange[3], interchange[4]
    assert first == second and hash(first) == hash(second) and first.span != second.span
    assert first != interchange[2] and first != "BGM"
    assert len({*interchange}) == len(interchange) - 1
    # A component boundary is part of the content.
    split, joined = edifact.parse(b"FTX+a:b'")[0], edifact.parse(b"FTX+a?:b'")[0]
    assert split != joined
    assert split.element(0) != joined.element(0)
    assert split.element(0) == edifact.parse(b"XXX+a:b'")[0].element(0)
    assert hash(split.element(0)) == hash(edifact.parse(b"XXX+a:b'")[0].element(0))


def test_one_repetition_is_not_the_whole_element() -> None:
    element = edifact.parse(DATA)[2].element(3)
    assert element is not None
    first, second = element.repetitions
    assert first != second and first != element
    assert first == edifact.parse(b"FTX+a:b'")[0].element(0)


@pytest.mark.parametrize("copied", [lambda v: pickle.loads(pickle.dumps(v)), copy.deepcopy])
def test_segments_and_headers_are_pickled(copied: Any) -> None:
    interchange = edifact.parse(DATA)
    for segment in interchange:
        again = copied(segment)
        assert again == segment and again.span == segment.span
        assert [e.repetitions for e in again] == [e.repetitions for e in segment]
    header = interchange.header
    assert header is not None
    again = copied(header)
    assert again == header and hash(again) == hash(header)
    assert (again.sender_qualifier, again.prepared) == ("14", header.prepared)


def test_sequences_have_index_and_count() -> None:
    interchange = edifact.parse(DATA)
    message = interchange.messages[0]
    bgm = interchange[3]
    assert (interchange.index(bgm), interchange.count(bgm)) == (3, 2)
    assert (message.index(bgm), message.count(bgm)) == (2, 2)
    assert interchange.index(bgm, 4) == interchange.index(bgm, -3) == 4
    for sequence in (interchange, message):
        with pytest.raises(ValueError, match="not in"):
            sequence.index(bgm, 0, 2)
        with pytest.raises(ValueError, match="not in"):
            sequence.index("BGM")
        assert sequence.count("BGM") == 0
        assert bgm in sequence and "BGM" not in sequence
    assert interchange == edifact.parse(DATA) and hash(interchange) == hash(edifact.parse(DATA))
    assert message == edifact.parse(DATA).messages[0] and message != interchange


def test_reports_are_equal_by_issue() -> None:
    wrong = DATA.replace(b"UNT+5", b"UNT+9")
    report, again = edifact.parse(wrong).validate(), edifact.parse(wrong).validate()
    assert report and report == again and hash(report) == hash(again)
    assert (report.index(again[0]), report.count(again[0])) == (0, 1)
    assert report[0] == again[0] and hash(report[0]) == hash(again[0])
    assert report.count("E019") == 0
    with pytest.raises(ValueError, match="not in"):
        report.index("E019")
    assert report != edifact.parse(DATA).validate()


def _header(**changes: Any) -> edifact.Header:
    arguments: dict[str, Any] = {
        "sender": "S",
        "recipient": "R",
        "control_ref": "1",
        "prepared": datetime(2026, 1, 1, 9, 5),
    }
    return edifact.Header(**(arguments | changes))


def test_headers_are_values() -> None:
    assert _header() == _header() and hash(_header()) == hash(_header())
    assert _header() != _header(sender="T") and _header() != _header(test=True)
    assert _header(prepared=datetime(2026, 1, 1, 9, 5, 30)) == _header()


@pytest.mark.parametrize(("year", "read"), [("26", 2026), ("87", 2087), ("88", 1988), ("99", 1999)])
def test_a_two_digit_year_gets_its_century(year: str, read: int) -> None:
    header = edifact.parse(f"UNB+UNOC:3+S+R+{year}0228:0900+1'").header
    assert header is not None and header.prepared == datetime(read, 2, 28, 9, 0)
    assert _header(syntax_version=4).prepared == datetime(2026, 1, 1, 9, 5)


def test_prepared_is_a_datetime() -> None:
    with pytest.raises(TypeError, match="prepared is a datetime, not date"):
        _header(prepared=datetime(2026, 1, 1).date())
    day: Any = datetime(2026, 1, 1).date()
    with pytest.raises(TypeError, match="prepared is a datetime, not date"):
        edifact.acknowledge(DATA, control_ref="A", prepared=day)
    with pytest.raises(TypeError, match="prepared is a datetime, not date"):
        edifact.recover(DATA).contrl([], control_ref="A", prepared=day)


@pytest.mark.parametrize("value", [-1, 1 << 64])
def test_out_of_range_arguments_are_value_errors(value: int) -> None:
    for name in ("max_segment_bytes", "max_message_bytes", "max_input_bytes", "max_segments"):
        with pytest.raises(ValueError, match=name):
            edifact.Limits(**{name: value})
    with pytest.raises(TypeError):
        edifact.Limits(max_messages="1")  # type: ignore[arg-type]


def test_an_unterminated_message_is_listed() -> None:
    parsed = edifact.parse(
        b"UNH+1+X:D:1:UN'BGM+1'UNT+3+1'UNH+2+X:D:1:UN'BGM+2'UNH+3+X:D:1:UN'BGM+3'UNZ+3+1'"
    )
    assert [(m.reference, len(m), m.complete) for m in parsed.messages] == [
        ("1", 3, True),
        ("2", 2, False),
        ("3", 2, False),
    ]
    assert parsed.messages[2][-1][0] == "3"


def test_a_file_name_as_text_is_explained() -> None:
    with pytest.raises(edifact.ParseError) as parsed:
        edifact.parse("orders.edi")
    with pytest.raises(edifact.EnvelopeError) as answered:
        edifact.acknowledge("orders.edi", control_ref="A", prepared=datetime(2026, 1, 1))
    for caught in (parsed, answered):
        assert any("pathlib.Path" in note for note in caught.value.__notes__)
    with pytest.raises(edifact.ParseError) as text:
        edifact.parse("BGM+220'bGM+1'")
    assert not any("pathlib.Path" in note for note in text.value.__notes__)
