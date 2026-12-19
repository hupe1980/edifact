"""FeedParser: bytes as they arrive, the answer of parse for every split."""

from __future__ import annotations

import asyncio
from pathlib import Path
from typing import Any, cast

import pytest

import edifact

FIXTURES = Path(__file__).resolve().parents[2] / "crates/edifact/tests/fixtures"
ORDERS = (FIXTURES / "d96a_orders_conforming.edi").read_bytes()


def _segments(parser: edifact.FeedParser, chunks: list[bytes]) -> list[tuple[str, tuple[int, int]]]:
    out = []
    for chunk in chunks:
        out += [(s.tag, s.span) for s in parser.feed(chunk)]
    out += [(s.tag, s.span) for s in parser.close()]
    return out


@pytest.mark.parametrize("size", [1, 3, 64, 1 << 16])
def test_any_split_parses_as_a_whole(size: int) -> None:
    chunks = [ORDERS[i : i + size] for i in range(0, len(ORDERS), size)]
    whole = [(s.tag, s.span) for s in edifact.parse(ORDERS)]
    assert _segments(edifact.FeedParser(), chunks) == whole


def test_values_and_sources() -> None:
    parser = edifact.FeedParser()
    assert list(parser.feed(bytearray(b"BGM+220+PO?+1"))) == []
    assert parser.buffered == len(b"BGM+220+PO?+1")
    (bgm,) = parser.feed(memoryview(b"+9'"))
    assert (bgm.tag, bgm[1, 0]) == ("BGM", "PO+1")
    assert not parser.closed and list(parser.close()) == [] and parser.closed
    with pytest.raises(TypeError):
        parser.feed(cast(Any, "text"))


def test_a_fault_raises_as_parse_does_and_ends_the_parser() -> None:
    data = b"BGM+1'bGM+2'BGM+3'"
    with pytest.raises(edifact.ParseError) as whole:
        edifact.parse(data)
    parser = edifact.FeedParser()
    segments = parser.feed(data)
    assert next(segments).tag == "BGM"
    with pytest.raises(edifact.ParseError) as caught:
        next(segments)
    assert (caught.value.code, caught.value.offset) == (whole.value.code, whole.value.offset)
    assert parser.closed
    assert list(parser.feed(b"BGM+4'")) == [] and list(parser.close()) == []


def test_default_limits_stop_an_endless_segment() -> None:
    parser = edifact.FeedParser()
    list(parser.feed(b"BGM+"))
    with pytest.raises(edifact.LimitError) as caught:
        for _ in range(100):
            list(parser.feed(b"A" * 1024))
    assert caught.value.code == "E020"
    limited = edifact.FeedParser(limits=edifact.Limits(max_segments=1))
    with pytest.raises(edifact.LimitError):
        list(limited.feed(b"BGM+1'BGM+2'"))


def test_an_asyncio_stream() -> None:
    async def receive() -> list[str]:
        reader = asyncio.StreamReader()
        for i in range(0, len(ORDERS), 7):
            reader.feed_data(ORDERS[i : i + 7])
        reader.feed_eof()
        parser = edifact.FeedParser()
        tags = []
        while chunk := await reader.read(5):
            tags += [segment.tag for segment in parser.feed(chunk)]
        tags += [segment.tag for segment in parser.close()]
        return tags

    assert asyncio.run(receive()) == [s.tag for s in edifact.parse(ORDERS)]


def test_repr() -> None:
    assert repr(edifact.FeedParser()) == "<FeedParser buffered=0 closed=False>"
