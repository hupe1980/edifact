"""File objects: their own errors, text mode, threads."""

from __future__ import annotations

import io
import threading
import time
from collections.abc import Callable
from datetime import datetime
from pathlib import Path
from typing import Any

import pytest

import edifact


class _Source:
    """A minimal binary file object over a callable."""

    def __init__(self, read: Callable[[], bytes]) -> None:
        self._read = read

    def read(self, _size: int = -1) -> bytes:
        return self._read()


def _source(read: Callable[[], bytes]) -> Any:
    return _Source(read)


@pytest.mark.parametrize("reader", [edifact.iter_segments, edifact.iter_messages])
@pytest.mark.parametrize(
    "error", [RuntimeError("boom"), TimeoutError("slow"), KeyboardInterrupt(), MemoryError()]
)
def test_an_exception_from_read_is_raised_as_it_is(
    reader: Callable[[Any], Any], error: BaseException
) -> None:
    def fail() -> bytes:
        raise error

    with pytest.raises(type(error)) as caught:
        next(reader(_source(fail)))
    assert caught.value is error


def test_an_exception_after_some_segments() -> None:
    chunks = iter([b"UNH+1+X:D:1:UN'BGM+1'"])
    segments = edifact.iter_segments(_source(lambda: next(chunks)))
    assert [next(segments).tag, next(segments).tag] == ["UNH", "BGM"]
    # `StopIteration` from `read` must not look like the end of the input.
    with pytest.raises((RuntimeError, StopIteration)):
        next(segments)


def test_a_text_file_is_a_type_error(tmp_path: Path) -> None:
    path = tmp_path / "x.edi"
    path.write_text("BGM+220'")
    with path.open() as file, pytest.raises(TypeError, match="binary mode"):
        list(edifact.iter_segments(file))  # type: ignore[arg-type]
    with pytest.raises(TypeError, match="binary mode"):
        list(edifact.iter_messages(io.StringIO("BGM+220'")))  # type: ignore[arg-type]


def test_a_path_that_cannot_be_read_is_an_os_error(tmp_path: Path) -> None:
    with pytest.raises(FileNotFoundError):
        list(edifact.iter_segments(tmp_path / "absent.edi"))
    with pytest.raises(OSError):
        list(edifact.iter_segments(tmp_path))


def test_a_read_that_uses_its_own_iterator_is_refused() -> None:
    iterators: list[Any] = []
    iterators.append(edifact.iter_segments(_source(lambda: bytes(next(iterators[0])))))
    with pytest.raises(ValueError, match="already executing"):
        next(iterators[0])


def _run(work: Callable[[], None], threads: int = 4) -> None:
    """Run `work` on several threads; a deadlock fails instead of hanging."""
    errors: list[BaseException] = []

    def guarded() -> None:
        try:
            work()
        except BaseException as error:
            errors.append(error)

    workers = [threading.Thread(target=guarded, daemon=True) for _ in range(threads)]
    for worker in workers:
        worker.start()
    deadline = time.monotonic() + 20
    for worker in workers:
        worker.join(max(0.0, deadline - time.monotonic()))
    assert not any(worker.is_alive() for worker in workers), "deadlock"
    assert errors == []


@pytest.mark.parametrize("reader", [edifact.iter_segments, edifact.iter_messages])
def test_threads_share_one_iterator(reader: Callable[[Any], Any]) -> None:
    messages = 200
    chunks = iter([b"UNH+1+X:D:1:UN'BGM+1'UNT+3+1'"] * messages)

    def read() -> bytes:
        time.sleep(0.0001)  # releases the GIL in the middle of `__next__`
        return next(chunks, b"")

    shared = reader(_source(read))
    taken: list[object] = []
    _run(lambda: taken.extend(shared))
    assert len(taken) == messages * (3 if reader is edifact.iter_segments else 1)


def test_threads_build_one_interchange() -> None:
    builder = edifact.InterchangeBuilder(
        edifact.Header(sender="S", recipient="R", control_ref="1", prepared=datetime(2026, 1, 1))
    )
    with builder.message("1", "ORDERS:D:96A:UN") as message:
        for _ in range(5_000):
            message.segment("BGM", "220")
    built: list[bytes] = []
    _run(lambda: built.extend(builder.build() for _ in range(5)))
    assert len(built) == 20 and len(set(built)) == 1


def test_threads_feed_one_parser() -> None:
    parser = edifact.FeedParser()
    taken: list[edifact.Segment] = []
    _run(lambda: taken.extend(s for _ in range(200) for s in parser.feed(b"BGM+1'")))
    assert len(taken) == 800
