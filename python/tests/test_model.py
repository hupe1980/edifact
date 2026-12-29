"""Typed segments: read, write, refuse."""

from __future__ import annotations

from datetime import UTC, date, datetime, timedelta, timezone
from decimal import Decimal
from typing import Annotated, Any, cast

import pytest

import edifact
from edifact.model import Model, element


class Bgm(Model, tag="BGM"):
    name: Annotated[str, element(0)]
    number: Annotated[str, element(1)]
    function: Annotated[str | None, element(2)] = None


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


def _one(cls: type[Model], text: str) -> Any:
    return cls.from_segment(edifact.parse(text)[0])


class Num(Model, tag="QTY"):
    count: Annotated[int | None, element(0)] = None
    amount: Annotated[Decimal | None, element(1)] = None


@pytest.mark.parametrize(
    "text", ["1_000", "\uff11\uff12", " 1", "1 ", "?+1", "1e3", "NaN", "", "-", "0x1"]
)
def test_only_edifact_numbers_convert(text: str) -> None:
    for wire in (f"QTY+{text}'", f"QTY++{text}'"):
        if not text:
            assert _one(Num, wire) == Num()
            continue
        with pytest.raises(edifact.ValidationError) as caught:
            _one(Num, wire)
        assert caught.value.code == "E027"


@pytest.mark.parametrize("text", ["1.", ".5", ",5", "1.2.3", "Infinity"])
def test_a_decimal_has_digits_on_both_sides(text: str) -> None:
    with pytest.raises(edifact.ValidationError):
        _one(Num, f"QTY++{text}'")
    assert _one(Num, "QTY+-7+-12,50'") == Num(-7, Decimal("-12.50"))


def test_numbers_are_written_without_an_exponent() -> None:
    assert Num(1, Decimal("1E+3")).values() == ("1", "1000")
    assert Num(1, Decimal("1E-7")).values() == ("1", "0.0000001")
    for value in (Decimal("NaN"), Decimal("-Infinity")):
        with pytest.raises(ValueError, match="not a number"):
            Num(1, value).values()


def test_a_value_of_another_type_is_not_written() -> None:
    wrong: list[Model] = [
        Num(cast(Any, True)),
        Num(cast(Any, "1")),
        Num(1, cast(Any, 1.5)),
        Bgm(cast(Any, 220), "1"),
        Ftx("AAI", cast(Any, "text")),
        Ftx("AAI", [cast(Any, None)]),
        Day("137", datetime(2026, 1, 1)),
        Dtm("137", cast(Any, date(2026, 1, 1))),
    ]
    for value in wrong:
        with pytest.raises(TypeError):
            value.values()
    with pytest.raises(ValueError, match=r"Bgm.number is required"):
        Bgm("220", cast(Any, None)).values()


def test_a_date_keeps_everything_or_is_refused() -> None:
    assert Dtm("137", datetime(26, 1, 2, 3, 4)).values() == (("137", "002601020304"),)
    assert Day("137", date(2026, 5, 7)).values() == (("137", "20260507"),)
    for lossy in (
        datetime(2026, 1, 1, 9, 30, 15),
        datetime(2026, 1, 1, 9, 30, 0, 1),
        datetime(2026, 1, 1, 9, 30, tzinfo=UTC),
    ):
        with pytest.raises(ValueError, match="dtm=203"):
            Dtm("137", lossy).values()


@pytest.mark.parametrize("list_first", [True, False])
def test_a_list_shares_its_element_with_no_field(list_first: bool) -> None:
    fields = [
        ("texts", Annotated[list[str], element(3)]),
        ("code", Annotated[str | None, element(3, 1)]),
    ]
    annotations = dict(fields if list_first else reversed(fields))
    with pytest.raises(TypeError, match="one component only"):
        type("Both", (Model,), {"__annotations__": annotations}, tag="FTX")


class Sparse(Model, tag="FTX"):
    counts: Annotated[list[int | None], element(3)]


class Counts(Model, tag="FTX"):
    counts: Annotated[list[int], element(3)]


class Second(Model, tag="FTX"):
    texts: Annotated[list[str], element(3, 1)]


def test_empty_repetitions_keep_their_place() -> None:
    v4 = "UNB+UNOC:4+S+R+20260101:0900+1'"

    def read(cls: type[Model], element: str) -> Any:
        return cls.from_segment(edifact.parse(f"{v4}FTX+AAI+++{element}'")[1])

    assert read(Ftx, "a**b").texts == ["a", "", "b"]
    assert read(Second, "a:1*b*c:3").texts == ["1", "", "3"]
    assert read(Sparse, "1**3").counts == [1, None, 3]
    assert Sparse([1, None, 3]).values() == (None, None, None, ["1", None, "3"])
    assert Second(["1", "", "3"]).values()[3] == [(None, "1"), None, (None, "3")]
    with pytest.raises(edifact.ValidationError, match="a repetition is empty") as caught:
        read(Counts, "1**3")
    assert caught.value.code == "E027"
    assert read(Ftx, "").texts == [] and read(Counts, "").counts == []
    assert Ftx("AAI", []).values() == ("AAI",)


def test_trailing_optional_fields_default_to_none() -> None:
    assert cast(Any, Bgm)("220", "PO1") == Bgm("220", "PO1", None)

    class Middle(Model, tag="BGM"):
        a: Annotated[str | None, element(0)]
        b: Annotated[str, element(1)]
        c: Annotated[str | None, element(2)]

    class More(Middle, tag="BGM"):
        d: Annotated[str, element(3)]

    assert cast(Any, Middle)(None, "x").c is None
    with pytest.raises(TypeError, match="missing"):
        cast(Any, Middle)("x")
    with pytest.raises(TypeError, match="missing"):
        cast(Any, More)("a", "b", "c")
