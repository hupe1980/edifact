"""Typed segments: read, write, refuse."""

from __future__ import annotations

from datetime import date, datetime, timedelta, timezone
from decimal import Decimal
from typing import Annotated

import pytest

import edifact
from edifact.model import Model, element


class Bgm(Model, tag="BGM"):
    name: Annotated[str, element(0)]
    number: Annotated[str, element(1)]
    function: Annotated[str | None, element(2)]


class Dtm(Model, tag="DTM"):
    qualifier: Annotated[str, element(0)]
    when: Annotated[datetime, element(0, 1, dtm="203")]


class Day(Model, tag="DTM"):
    qualifier: Annotated[str, element(0)]
    day: Annotated[date, element(0, 1, dtm="102")]


class Qty(Model, tag="QTY"):
    qualifier: Annotated[str, element(0)]
    amount: Annotated[Decimal, element(0, 1)]
    unit: Annotated[str | None, element(0, 2)]


class Ftx(Model, tag="FTX"):
    subject: Annotated[str, element(0)]
    texts: Annotated[list[str], element(3)]


DATA = (
    b"UNB+UNOC:4+S+R+20260101:0900+IC1'UNH+1+ORDERS:D:96A:UN'BGM+220+PO1'"
    b"DTM+137:202601010930:203'QTY+21:12,5'FTX+AAI+++a*b'UNT+6+1'UNZ+1+IC1'"
)


def test_read() -> None:
    interchange = edifact.parse(DATA)
    assert list(Bgm.find(interchange)) == [Bgm("220", "PO1", None)]
    (dtm,) = Dtm.find(interchange)
    assert dtm.when == datetime(2026, 1, 1, 9, 30)
    (qty,) = Qty.find(interchange)
    assert (qty.amount, qty.unit) == (Decimal("12.5"), None)
    (ftx,) = Ftx.find(interchange)
    assert ftx.texts == ["a", "b"]
    assert Day.from_segment(edifact.parse(b"DTM+137:20260517:102'")[0]).day == date(2026, 5, 17)


def test_zoned_times() -> None:
    class Zoned(Model, tag="DTM"):
        when: Annotated[datetime, element(0, 1, dtm="303")]

    (zoned,) = Zoned.find(edifact.parse(b"DTM+137:202601010930?+01:303'"))
    assert zoned.when == datetime(2026, 1, 1, 9, 30, tzinfo=timezone(timedelta(hours=1)))


def test_write_round_trips() -> None:
    builder = edifact.InterchangeBuilder(
        edifact.Header(
            sender="S",
            recipient="R",
            control_ref="IC1",
            prepared=datetime(2026, 1, 1),
            syntax_version=4,
        )
    )
    values = [
        Bgm("220", "PO1", None),
        Dtm("137", datetime(2026, 1, 1, 9, 30)),
        Qty("21", Decimal("12.5"), "PCE"),
        Ftx("AAI", ["a", "b"]),
    ]
    with builder.message("1", "ORDERS:D:96A:UN") as message:
        for value in values:
            message.segment(value.__edifact_tag__, *value.values())
    interchange = edifact.parse(builder.build())
    assert [
        *Bgm.find(interchange),
        *Dtm.find(interchange),
        *Qty.find(interchange),
        *Ftx.find(interchange),
    ] == values


def test_an_absent_required_value_names_class_field_and_position() -> None:
    with pytest.raises(edifact.ValidationError) as caught:
        Bgm.from_segment(edifact.parse(b"BGM+220'")[0])
    assert caught.value.code == "E008"
    assert "Bgm.number (BGM element 1, component 0)" in str(caught.value)
    with pytest.raises(edifact.ValidationError) as caught:
        Dtm.from_segment(edifact.parse(b"DTM+137:2026:203'")[0])
    assert caught.value.code == "E027"
    with pytest.raises(ValueError, match="reads BGM"):
        Bgm.from_segment(edifact.parse(b"DTM+137'")[0])


def test_mistakes_fail_at_definition() -> None:
    with pytest.raises(TypeError, match="both map"):

        class Twice(Model, tag="BGM"):
            a: Annotated[str, element(0)]
            b: Annotated[str, element(0)]

    with pytest.raises(TypeError, match="needs dtm"):

        class NoFormat(Model, tag="DTM"):
            when: Annotated[datetime, element(0, 1)]

    with pytest.raises(TypeError, match="Annotated"):

        class Bare(Model, tag="BGM"):
            a: str

    with pytest.raises(TypeError, match="segment tag"):

        class BadTag(Model, tag="bgm"):
            a: Annotated[str, element(0)]
