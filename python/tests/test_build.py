"""Building: header, messages, escaping, refusal."""

from __future__ import annotations

from datetime import datetime
from decimal import Decimal
from enum import Enum
from pathlib import Path
from typing import Any

import pytest

import edifact

FIXTURES = Path(__file__).resolve().parents[2] / "crates/edifact/tests/fixtures"
HEADER = edifact.Header(
    sender="SENDER", recipient="RECEIVER", control_ref="IC1", prepared=datetime(2026, 1, 1, 9, 0)
)


def test_bytes_are_counted_and_escaped() -> None:
    builder = edifact.InterchangeBuilder(HEADER)
    with builder.message("1", "ORDERS:D:96A:UN") as message:
        message.segment("BGM", "220", "PO+1:'?", "9")
        message.segment("DTM", ("137", "202601010900", "203"))
        message.segment("FTX", "AAI", None, None, ("a", None, "c"))
    assert builder.build() == (
        b"UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC1'"
        b"UNH+1+ORDERS:D:96A:UN'BGM+220+PO?+1?:?'??+9'DTM+137:202601010900:203'"
        b"FTX+AAI+++a::c'UNT+5+1'UNZ+1+IC1'"
    )


def test_version_4_header_and_repetitions() -> None:
    header = edifact.Header(
        sender="S",
        recipient="R",
        control_ref="IC1",
        prepared=datetime(2026, 1, 1, 9, 0),
        syntax_version=4,
        sender_qualifier="14",
    )
    builder = edifact.InterchangeBuilder(header)
    with builder.message("1", "UTILMD:D:11A:UN:S2.1") as message:
        message.segment("FTX", "AAI", None, None, ["A", ("C", "D")])
    data = builder.build()
    assert data.startswith(b"UNB+UNOC:4+S:14+R+20260101:0900+IC1'UNH+1+UTILMD:D:11A:UN:S2.1'")
    ftx = edifact.parse(data)[2]
    element = ftx.element(3)
    assert element is not None
    assert [r.components for r in element.repetitions] == [("A",), ("C", "D")]


def test_a_refused_segment_changes_nothing() -> None:
    builder = edifact.InterchangeBuilder(HEADER)
    with builder.message("1", "ORDERS:D:96A:UN") as message:
        with pytest.raises(edifact.WriteError) as caught:
            message.segment("bgm", "220")
        assert caught.value.code == "E006"
        message.segment("BGM", "220")
    assert b"UNT+3+1'" in builder.build()


def test_an_exception_in_a_message_block_poisons_the_interchange() -> None:
    builder = edifact.InterchangeBuilder(HEADER)
    with pytest.raises(RuntimeError), builder.message("1", "ORDERS:D:96A:UN") as message:
        message.segment("BGM", "220")
        message.segment("DTM", ("137", "20260101", "102"))
        raise RuntimeError("boom")
    with pytest.raises(edifact.WriteError) as caught:
        builder.message("2", "ORDERS:D:96A:UN")
    assert caught.value.code == "E072"
    with pytest.raises(edifact.WriteError) as caught:
        builder.build()
    assert caught.value.code == "E072"


def test_an_open_or_empty_message_is_refused() -> None:
    builder = edifact.InterchangeBuilder(HEADER)
    message = builder.message("1", "ORDERS:D:96A:UN")
    with pytest.raises(edifact.WriteError) as caught:
        builder.build()
    assert caught.value.code == "E024"
    with pytest.raises(edifact.WriteError) as caught, message:
        pass
    assert caught.value.code == "E043"
    with pytest.raises(ValueError, match="TYPE:VERSION"):
        edifact.InterchangeBuilder(HEADER).message("1", "ORDERS")
    with pytest.raises(TypeError):
        with edifact.InterchangeBuilder(HEADER).message("1", "ORDERS:D:96A:UN") as m:
            m.segment("BGM", 2.5)  # type: ignore[arg-type]


def test_a_header_is_checked() -> None:
    with pytest.raises(edifact.UsageError):
        edifact.Header(
            sender="S",
            recipient="R",
            control_ref="1",
            prepared=datetime(2026, 1, 1),
            charset="XXXX",
        )
    with pytest.raises(ValueError, match="syntax_version"):
        edifact.Header(
            sender="S",
            recipient="R",
            control_ref="1",
            prepared=datetime(2026, 1, 1),
            syntax_version=9,
        )


@pytest.mark.parametrize(
    "path", sorted(FIXTURES.glob("d96a_*conforming.edi")), ids=lambda p: p.name
)
def test_rebuilding_a_message_from_its_data_gives_the_same_segments(path: Path) -> None:
    parsed = edifact.parse(path.read_bytes())
    data = parsed.to_data()["segments"]
    builder = edifact.InterchangeBuilder(HEADER)
    original = parsed.messages[0]
    with builder.message(original.reference, original.type) as message:
        for segment in data[1:-1]:
            message.segment(
                segment["tag"],
                *[
                    tuple(reps[0]) if len(reps) == 1 and len(reps[0]) > 1 else reps[0][0]
                    for reps in segment["elements"]
                ],
            )
    rebuilt = edifact.parse(builder.build()).to_data()["segments"]
    assert rebuilt[1:-1] == data


Value = str | tuple[str | None, ...]


def _value(repetitions: list[list[str]]) -> Value | list[Value]:
    def one(components: list[str]) -> Value:
        return tuple(components) if len(components) > 1 else components[0]

    return [one(c) for c in repetitions] if len(repetitions) > 1 else one(repetitions[0])


def test_data_keeps_repetitions_components_and_empty_positions() -> None:
    source = (
        b"UNA:+.?*'UNB+UNOC:4+S+R+20260101:0900+IC1'UNH+1+ORDERS:D:96A:UN'"
        b"FTX+AAA++A:B*C:D+x::z++'UNT+3+1'UNZ+1+IC1'"
    )
    parsed = edifact.parse(source)
    data = parsed.to_data()["segments"]
    header = edifact.Header(
        sender="S",
        recipient="R",
        control_ref="IC1",
        prepared=datetime(2026, 1, 1),
        syntax_version=4,
    )
    builder = edifact.InterchangeBuilder(header)
    ftx = next(segment for segment in data if segment["tag"] == "FTX")
    with builder.message("1", "ORDERS:D:96A:UN") as message:
        message.segment(ftx["tag"], *[_value(reps) for reps in ftx["elements"]])
    rebuilt = next(
        segment
        for segment in edifact.parse(builder.build()).to_data()["segments"]
        if segment["tag"] == "FTX"
    )
    assert ftx["elements"] == [
        [["AAA"]],
        [[""]],
        [["A", "B"], ["C", "D"]],
        [["x", "", "z"]],
        [[""]],
        [[""]],
    ]
    # The writer omits trailing empty elements (ISO 9735); every other position stays.
    assert rebuilt["elements"] == ftx["elements"][:4]


def test_syntax_version_x_writes_the_8_digit_date_and_no_repetition_default() -> None:
    header = edifact.Header(
        sender="S",
        recipient="R",
        control_ref="IC1",
        prepared=datetime(2026, 1, 1, 9, 0),
        syntax_version="X",
    )
    assert header.syntax_version == "X"
    builder = edifact.InterchangeBuilder(header)
    with builder.message("1", "ORDERS:D:96A:UN") as message:
        message.segment("FTX", "AAI", None, None, "A*B")
    data = builder.build()
    assert data.startswith(b"UNB+UNOC:X+S+R+20260101:0900+IC1'")
    parsed = edifact.parse(data)
    assert parsed.header is not None and parsed.header.syntax_version == "X"
    assert parsed[2].element(3) is not None


def _message(*values: Any) -> bytes:
    builder = edifact.InterchangeBuilder(HEADER)
    with builder.message("1", "ORDERS:D:96A:UN") as message:
        message.segment("QTY", *values)
    return builder.build().split(b"'")[2]


class _Unit(int, Enum):
    BOX = 7


def test_numbers_are_written_plain() -> None:
    assert _message(21, ("a", 12, Decimal("1E+3")), Decimal("-0.50")) == b"QTY+21+a:12:1000+-0.50"
    assert _message(_Unit.BOX, 10**25) == b"QTY+7+" + str(10**25).encode()
    for refused in (True, 2.5, b"1", object()):
        with pytest.raises(TypeError, match="str, int, Decimal or None"):
            _message(refused)
    for text in ("NaN", "Infinity"):
        with pytest.raises(ValueError, match="not a number"):
            _message(Decimal(text))


def test_a_finished_message_is_not_entered_again() -> None:
    builder = edifact.InterchangeBuilder(HEADER)
    first = builder.message("1", "ORDERS:D:96A:UN")
    with first:
        first.segment("BGM", "1")
        with pytest.raises(edifact.WriteError, match="already open"):
            first.__enter__()
    second = builder.message("2", "ORDERS:D:96A:UN")
    with pytest.raises(edifact.WriteError) as caught, first:
        pass
    assert caught.value.code == "E024"
    assert first.__exit__(None, None, None) is False
    # The second message is still open: nothing may be written without it.
    with pytest.raises(edifact.WriteError, match="still open"):
        builder.build()
    with second:
        second.segment("BGM", "2")
    assert [m.reference for m in edifact.parse(builder.build()).messages] == ["1", "2"]
    with pytest.raises(edifact.WriteError, match="finished"):
        first.segment("BGM", "3")


def test_an_open_message_is_named() -> None:
    builder = edifact.InterchangeBuilder(HEADER)
    builder.message("M7", "ORDERS:D:96A:UN")
    for refused in (builder.build, lambda: builder.message("M8", "ORDERS:D:96A:UN")):
        with pytest.raises(edifact.WriteError, match=r'E024: message "M7" \(ORDERS:D:96A:UN\)'):
            refused()


def test_a_message_type_keeps_every_part_or_is_refused() -> None:
    builder = edifact.InterchangeBuilder(HEADER)
    for wrong in ("ORDERS:D:96A:UN:EAN008:1:2:X", "ORDERS:D:96A", "ORDERS"):
        with pytest.raises(ValueError, match="TYPE:VERSION"):
            builder.message("1", wrong)
    with builder.message("1", "ORDERS:D:96A:UN:EAN008::") as message:
        message.segment("BGM", "1")
    assert edifact.parse(builder.build()).messages[0].type == "ORDERS:D:96A:UN:EAN008"


def test_a_message_type_carries_every_part_of_s009() -> None:
    builder = edifact.InterchangeBuilder(HEADER)
    with builder.message("1", "ORDERS:D:96A:UN::21:SUB") as message:
        message.segment("BGM", "220")
    assert b"UNH+1+ORDERS:D:96A:UN::21:SUB'" in builder.build()
