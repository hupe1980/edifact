"""Reading: values, positions, errors, limits, streams, threads."""

from __future__ import annotations

import io
import json
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime
from pathlib import Path
from typing import Any

import pytest

import edifact

FIXTURES = Path(__file__).resolve().parents[2] / "crates/edifact/tests/fixtures"
ORDERS = (
    b"UNA:+.? 'UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC1'"
    b"UNH+1+ORDERS:D:96A:UN'BGM+220+PO?+1+9'DTM+137:202601010900:203'"
    b"UNT+4+1'UNZ+1+IC1'"
)
REPEATING = b"UNB+UNOC:4+S+R+20260101:0900+IC1'UNH+1+X:D:1:UN'FTX+AAI+++A:B*C:D'UNT+3+1'UNZ+1+IC1'"


def reference(data: bytes) -> list[tuple[str, list[list[list[str]]]]]:
    """An independent split of simple interchanges: tag, elements, repetitions, components."""
    comp, elem, rel, rep, term = ":", "+", "?", None, "'"
    text = data.decode()
    if text.startswith("UNA"):
        comp, elem, rel, r, term = text[3], text[4], text[6], text[7], text[8]
        rep = None if r == " " else r
        text = text[9:]
    segments = []
    for raw in split(text.strip(), term, rel):
        raw = raw.strip("\r\n")
        if not raw:
            continue
        tag, *elements = split(raw, elem, rel)
        segments.append(
            (
                tag,
                [
                    [[unescape(c, rel) for c in split(o, comp, rel)] for o in split(e, rep, rel)]
                    for e in elements
                ],
            )
        )
    return segments


def split(text: str, sep: str | None, rel: str) -> list[str]:
    if sep is None:
        return [text]
    parts, current, i = [], "", 0
    while i < len(text):
        if text[i] == rel and i + 1 < len(text):
            current += text[i : i + 2]
            i += 2
            continue
        if text[i] == sep:
            parts.append(current)
            current = ""
        else:
            current += text[i]
        i += 1
    parts.append(current)
    return parts


def unescape(text: str, rel: str) -> str:
    out, i = "", 0
    while i < len(text):
        if text[i] == rel:
            i += 1
        out += text[i]
        i += 1
    return out


@pytest.mark.parametrize("path", sorted(FIXTURES.glob("*conforming.edi")), ids=lambda p: p.name)
def test_every_value_equals_an_independent_split(path: Path) -> None:
    data = path.read_bytes()
    interchange = edifact.parse(data)
    expected = reference(data)
    assert [s.tag for s in interchange] == [tag for tag, _ in expected]
    for segment, (_, elements) in zip(interchange, expected, strict=True):
        assert len(segment) == len(elements)
        for index, occurrences in enumerate(elements):
            found = segment.element(index)
            assert found is not None
            got = [list(r.components) for r in found.repetitions]
            assert got == occurrences
            assert segment[index] == occurrences[0][0]


def test_positions_components_and_absence() -> None:
    interchange = edifact.parse(ORDERS)
    bgm = interchange.messages[0][1]
    assert (bgm.tag, bgm[0], bgm[1], bgm[2]) == ("BGM", "220", "PO+1", "9")
    assert bgm[3] is None and bgm[0, 5] is None
    assert bgm[-1] == "9"
    dtm = interchange[3]
    assert dtm[0, 1] == "202601010900" and dtm[0, 2] == "203"
    composite = dtm.element(0)
    assert composite is not None
    assert composite.components == ("137", "202601010900", "203")
    assert dtm.element(9) is None
    assert ORDERS[slice(*dtm.span)].startswith(b"DTM+137")
    with pytest.raises(TypeError):
        bgm["1004"]  # type: ignore[index]


def test_repetitions_follow_the_declared_separator() -> None:
    ftx = edifact.parse(REPEATING)[2]
    element = ftx.element(3)
    assert element is not None
    assert [r.components for r in element.repetitions] == [("A", "B"), ("C", "D")]
    assert ftx[3] == "A"


def test_sequence_protocol() -> None:
    interchange = edifact.parse(ORDERS)
    assert len(interchange) == 6
    assert [s.tag for s in interchange[1:3]] == ["UNH", "BGM"]
    assert interchange[-1].tag == "UNZ"
    with pytest.raises(IndexError):
        interchange[6]
    message = interchange.messages[0]
    assert (message.reference, message.type, len(message)) == ("1", "ORDERS:D:96A:UN", 4)
    assert [s.tag for s in message] == ["UNH", "BGM", "DTM", "UNT"]
    from collections.abc import Sequence

    assert isinstance(interchange, Sequence) and isinstance(message, Sequence)


def test_header_is_typed() -> None:
    header = edifact.parse(ORDERS).header
    assert header is not None
    assert (header.sender, header.recipient, header.control_ref) == ("SENDER", "RECEIVER", "IC1")
    assert (header.charset, header.syntax_version) == ("UNOC", 3)
    assert header.prepared == datetime(2026, 1, 1, 9, 0)
    assert edifact.parse(b"BGM+220'").header is None


def test_every_source_type_gives_the_same_result(tmp_path: Path) -> None:
    path = tmp_path / "orders.edi"
    path.write_bytes(ORDERS)
    shapes = [
        edifact.parse(source).to_data()
        for source in (ORDERS, ORDERS.decode(), bytearray(ORDERS), memoryview(ORDERS), path)
    ]
    assert all(shape == shapes[0] for shape in shapes)


def test_a_mutated_bytearray_does_not_change_parsed_values() -> None:
    buffer = bytearray(ORDERS)
    interchange = edifact.parse(buffer)
    buffer[:] = b"X" * len(buffer)
    assert interchange.messages[0][1][1] == "PO+1"


def test_errors_carry_code_offset_and_an_escaped_excerpt() -> None:
    with pytest.raises(edifact.ParseError) as caught:
        edifact.parse(b"BGM+220'bGM+1'")
    error = caught.value
    assert (error.code, error.offset) == ("E006", 8)
    assert error.excerpt == "BGM+220'bGM+1'\n        ^ byte 8"
    assert error.__notes__ == [error.excerpt]
    with pytest.raises(edifact.ParseError) as caught:
        edifact.parse(b"BGM+\x1b[31m\xe2\x80\xae'bGM'")
    assert caught.value.excerpt is not None
    assert "\x1b" not in caught.value.excerpt and "\u202e" not in caught.value.excerpt
    assert isinstance(caught.value, edifact.EdifactError)


def test_limits_stop_endless_input() -> None:
    with pytest.raises(edifact.LimitError) as caught:
        edifact.parse(b"BGM+" + b"A" * 70_000 + b"'")
    assert caught.value.code == "E020"
    with pytest.raises(edifact.LimitError) as caught:
        edifact.parse(b"BGM+1'" * 3, limits=edifact.Limits(max_segments=2))
    assert caught.value.code == "E036"
    assert (
        len(edifact.parse(b"BGM+" + b"A" * 70_000 + b"'", limits=edifact.Limits.unbounded())) == 1
    )
    defaults = edifact.Limits()
    assert (defaults.max_segment_bytes, defaults.max_message_bytes) == (65_536, 16_777_216)
    assert defaults.max_input_bytes == 268_435_456 and defaults.max_segments is None


class _Endless(io.RawIOBase):
    def __init__(self, head: bytes, fill: bytes) -> None:
        self._head, self._fill = head, fill

    def readable(self) -> bool:
        return True

    def readinto(self, buffer: Any) -> int:
        size = len(buffer)
        if len(self._fill) != size:
            self._fill = self._fill[:1] * size
        buffer[:size] = (self._head + self._fill)[:size] if self._head else self._fill
        self._head = self._head[size:]
        return size


def test_default_limits_stop_endless_streams() -> None:
    with pytest.raises(edifact.LimitError) as caught:
        list(edifact.iter_segments(io.BufferedReader(_Endless(b"", b" ")), decode=False))
    assert (caught.value.code, caught.value.offset) == ("E036", edifact.Limits().max_input_bytes)
    limits = edifact.Limits(max_input_bytes=1 << 20)
    with pytest.raises(edifact.LimitError) as caught:
        list(edifact.iter_segments(io.BufferedReader(_Endless(b"", b" ")), limits=limits))
    assert (caught.value.code, caught.value.offset) == ("E036", 1 << 20)
    with pytest.raises(edifact.LimitError) as caught:
        list(edifact.iter_messages(io.BufferedReader(_Endless(b"BGM+", b"A"))))
    assert caught.value.code == "E020"


def test_line_breaks_and_controls_are_escaped_on_one_line() -> None:
    with pytest.raises(edifact.ParseError) as caught:
        edifact.parse(b"BGM+a\r\nb\x1b'bGM\xe2\x80\xa8'")
    error = caught.value
    assert "\n" not in str(error) and "\u2028" not in str(error)
    assert error.excerpt is not None
    line, caret = error.excerpt.split("\n")
    assert all(c not in line for c in "\r\x1b\u2028")
    assert line[caret.index("^") :].startswith("bGM")
    assert error.__notes__ == [error.excerpt]


def test_decode_reads_the_declared_charset() -> None:
    latin1 = b"UNB+UNOC:3+S+R+260101:0900+IC1'BGM+caf\xe9'"
    with pytest.raises(edifact.ParseError):
        edifact.parse(latin1, decode=False)
    assert edifact.parse(latin1)[1][0] == "café"
    assert [s[0] for s in edifact.iter_segments(io.BytesIO(latin1))][1] == "café"


def test_streams_equal_the_whole_parse(tmp_path: Path) -> None:
    path = tmp_path / "orders.edi"
    path.write_bytes(ORDERS)
    whole = [(s.tag, s.span) for s in edifact.parse(ORDERS)]
    for source in (path, str(path), io.BytesIO(ORDERS)):
        assert [(s.tag, s.span) for s in edifact.iter_segments(source)] == whole
    messages = list(edifact.iter_messages(io.BytesIO(ORDERS)))
    assert [m.type for m in messages] == ["ORDERS:D:96A:UN"]
    assert [s.tag for s in messages[0]] == ["UNH", "BGM", "DTM", "UNT"]
    with pytest.raises(edifact.LimitError):
        list(
            edifact.iter_segments(io.BytesIO(b"BGM+1'" * 3), limits=edifact.Limits(max_segments=2))
        )
    with pytest.raises(edifact.ParseError):
        list(edifact.iter_messages(io.BytesIO(b"UNH+1+X:D:1:UN'BGM+1'")))


def test_plain_data_is_versioned_and_json_ready() -> None:
    data = edifact.parse(ORDERS).to_data(spans=True)
    assert (data["format"], data["version"], data["service_chars"]) == ("edifact", 1, ":+.? '")
    assert data["segments"][2] == {
        "tag": "BGM",
        "elements": [[["220"]], [["PO+1"]], [["9"]]],
        "span": [ORDERS.index(b"BGM"), ORDERS.index(b"DTM")],
    }
    assert json.loads(edifact.parse(ORDERS).to_json()) == edifact.parse(ORDERS).to_data()


def test_one_interchange_read_from_many_threads() -> None:
    interchange = edifact.parse((FIXTURES / "d96a_orders_conforming.edi").read_bytes())

    def read(_: int) -> list[list[tuple[str, ...]]]:
        return [[e.components for e in s] for s in interchange]

    with ThreadPoolExecutor(8) as pool:
        results = list(pool.map(read, range(32)))
    assert all(result == results[0] for result in results)


def test_reprs_are_escaped() -> None:
    segment = edifact.parse(b"BGM+a\x1bb'")[0]
    assert "\x1b" not in repr(segment)


def test_de_0133_utf_8_is_decoded_and_an_unknown_encoding_refused() -> None:
    data = "UNB+UNOC:4::7+S+R+20260101:0900+1'NAD+BY+Müller'UNZ+0+1'".encode()
    assert edifact.parse(data)[1].element(1) is not None
    with pytest.raises(edifact.EdifactError) as caught:
        edifact.parse(b"UNB+UNOY:4::5+S+R+20260101:0900+1'UNZ+0+1'")
    assert caught.value.code == "E062"
