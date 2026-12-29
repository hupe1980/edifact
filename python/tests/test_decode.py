"""Decoding: every entry point reads the repertoire the UNB declares."""

from __future__ import annotations

import io
import time
from collections.abc import Callable, Iterable
from datetime import datetime
from pathlib import Path
from typing import Any

import pytest

import edifact

PREPARED = datetime(2026, 1, 1, 9, 30)
#: Syntax identifier, Python codec, a name only that codec's bytes give.
REPERTOIRES = [
    ("UNOA", "ascii", "MUELLER"),
    ("UNOB", "ascii", "Mueller"),
    ("UNOC", "iso8859-1", "Müller"),
    ("UNOD", "iso8859-2", "Łódź"),
    ("UNOE", "iso8859-5", "Иванов"),
    ("UNOF", "iso8859-7", "Αθήνα"),
    ("UNOG", "iso8859-3", "Ħamrun"),
    ("UNOH", "iso8859-4", "Rīga"),
    ("UNOI", "iso8859-6", "سلام"),
    ("UNOJ", "iso8859-8", "שלום"),
    ("UNOK", "iso8859-9", "İzmir"),
    ("UNOL", "iso8859-15", "Œuvre €"),
    ("UNOW", "utf-8", "東京"),
    ("UNOY", "utf-8", "東京"),
]


def _text(charset: str, name: str) -> str:
    return (
        f"UNB+{charset}:4+{name}+R+20260101:0900+IC1'UNH+1+ORDERS:D:96A:UN'"
        f"NAD+BY+{name}'UNT+3+1'UNZ+1+IC1'"
    )


def _fed(data: bytes, size: int) -> list[edifact.Segment]:
    parser = edifact.FeedParser()
    chunks = [data[i : i + size] for i in range(0, len(data), size)]
    return [s for chunk in chunks for s in parser.feed(chunk)] + list(parser.close())


READERS: dict[str, Callable[[bytes], Iterable[edifact.Segment]]] = {
    "parse": edifact.parse,
    "parse(bytearray)": lambda data: edifact.parse(bytearray(data)),
    "iter_segments": lambda data: edifact.iter_segments(io.BytesIO(data)),
    "feed": lambda data: _fed(data, len(data)),
    "feed by byte": lambda data: _fed(data, 1),
}


@pytest.mark.parametrize("reader", READERS)
@pytest.mark.parametrize(("charset", "codec", "name"), REPERTOIRES, ids=lambda v: str(v))
def test_every_repertoire_is_read(reader: str, charset: str, codec: str, name: str) -> None:
    text = _text(charset, name)
    segments = list(READERS[reader](text.encode(codec)))
    assert segments == list(edifact.parse(text))
    assert (segments[0][1], segments[2][1]) == (name, name)


@pytest.mark.parametrize(("charset", "codec", "name"), REPERTOIRES, ids=lambda v: str(v))
def test_every_repertoire_is_acknowledged(charset: str, codec: str, name: str) -> None:
    data = _text(charset, name).encode(codec)
    recovered = edifact.recover(data)
    assert (recovered.complete, recovered.faults) == (True, [])
    replies = [
        edifact.acknowledge(data, control_ref="A", prepared=PREPARED),
        recovered.contrl([], control_ref="A", prepared=PREPARED),
    ]
    assert replies[0] == replies[1]
    header, (contrl,) = (
        edifact.parse(replies[0]).header,
        edifact.iter_messages(io.BytesIO(replies[0])),
    )
    assert header is not None and header.recipient == name
    assert (contrl[1].tag, contrl[1][3]) == ("UCI", "7")


def test_messages_of_a_stream_are_decoded(tmp_path: Path) -> None:
    path = tmp_path / "latin1.edi"
    path.write_bytes(_text("UNOC", "Müller").encode("latin-1"))
    for source in (path, io.BytesIO(path.read_bytes())):
        (message,) = edifact.iter_messages(source)
        assert message[1][1] == "Müller"
    assert edifact.parse(path)[2][1] == "Müller"


def test_a_str_is_text_already() -> None:
    text = _text("UNOC", "Müller")
    assert edifact.parse(text) == edifact.parse(text, decode=False)
    assert edifact.parse(text)[2][1] == "Müller"
    assert edifact.recover(text).complete


def test_decode_false_reads_utf_8_whatever_the_unb_says() -> None:
    data = _text("UNOC", "Müller").encode()
    assert edifact.parse(data, decode=False)[2][1] == "Müller"
    assert next(edifact.iter_segments(io.BytesIO(data), decode=False))[1] == "Müller"
    parser = edifact.FeedParser(decode=False)
    assert next(parser.feed(data))[1] == "Müller"
    assert edifact.recover(data, decode=False).complete


def test_spans_count_in_the_decoded_text() -> None:
    text = _text("UNOC", "Müller")
    nad = edifact.parse(text.encode("latin-1"))[2]
    assert text.encode()[slice(*nad.span)].decode() == "NAD+BY+Müller'"


@pytest.mark.parametrize("size", [1, 7, 4096])
def test_an_undefined_byte_is_the_same_fault_everywhere(size: int) -> None:
    # 0xD2 is not assigned in ISO 8859-7.
    data = _text("UNOF", "X").encode().replace(b"NAD+BY+X", b"NAD+BY+\xd2")
    with pytest.raises(edifact.ParseError) as whole:
        edifact.parse(data)
    assert whole.value.offset == data.index(b"\xd2")
    assert whole.value.excerpt is not None and "NAD+BY+" in whole.value.excerpt
    with pytest.raises(edifact.ParseError) as fed:
        _fed(data, size)
    with pytest.raises(edifact.ParseError) as streamed:
        list(edifact.iter_segments(io.BytesIO(data)))
    for caught in (fed, streamed):
        assert (caught.value.code, caught.value.offset) == (whole.value.code, whole.value.offset)
    # Reading past faults, it is one of its own segment.
    reply = edifact.acknowledge(data, control_ref="A", prepared=PREPARED)
    assert b"UCM+1+ORDERS:D:96A:UN+4'UCS+2'" in reply


def test_an_unknown_repertoire_is_refused_or_acknowledged() -> None:
    data = _text("UNOZ", "X").encode()
    with pytest.raises(edifact.ParseError) as caught:
        edifact.parse(data)
    assert caught.value.code == "E031"
    assert edifact.parse(data, decode=False)[0].tag == "UNB"
    assert b"UCI+IC1+X+R+4+46+UNB+2:1'" in edifact.acknowledge(
        data, control_ref="A", prepared=PREPARED
    )


def test_a_named_charset_is_kept() -> None:
    data = _text("UNOE", "Иванов").encode("iso8859-5")
    with pytest.raises(edifact.WriteError) as caught:
        edifact.acknowledge(data, control_ref="A", prepared=PREPARED, charset="UNOC")
    assert caught.value.code == "E038"
    reply = edifact.acknowledge(data, control_ref="A", prepared=PREPARED, charset="UNOW")
    assert "Иванов".encode() in reply


class _Live(io.RawIOBase):
    """A source that has sent one chunk and would block for the next."""

    def __init__(self, chunk: bytes) -> None:
        self._chunk: bytes | None = chunk

    def readable(self) -> bool:
        return True

    def read(self, _size: int = -1) -> bytes:
        chunk, self._chunk = self._chunk, None
        assert chunk is not None, "read again before its segments were taken"
        return chunk


def test_a_live_source_is_not_held_back() -> None:
    source: Any = _Live(b"UNB+UNOC:3+M\xfcller+R+260101:0900+IC1'UNH+1")
    segments = edifact.iter_segments(source)
    assert next(segments)[1] == "Müller"


@pytest.mark.parametrize(("before", "fill"), [(b"", b" "), (b"UNB+UNOC:3", b":")])
def test_a_trickled_head_is_decoded_in_linear_time(before: bytes, fill: bytes) -> None:
    """The head is not scanned again for every byte that arrives."""

    def cost(size: int, times: int) -> float:
        def run() -> float:
            start = time.perf_counter()
            for _ in range(times):
                parser = edifact.FeedParser()
                parser.feed(before)
                for _ in range(size):
                    parser.feed(fill)
            return time.perf_counter() - start

        return min(run() for _ in range(5))

    assert cost(8000, 1) < 3 * cost(250, 32)
