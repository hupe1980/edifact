"""Long work releases the GIL: other Python threads keep running."""

from __future__ import annotations

import threading
import time
from collections.abc import Callable
from datetime import datetime

import pytest

import edifact

BODY = b"BGM+220+1+9'" * 100_000
DATA = b"UNB+UNOC:3+S+R+260101:0900+IC1'UNH+1+ORDERS:D:96A:UN'" + BODY + b"UNT+100002+1'UNZ+1+IC1'"


WORK: dict[str, Callable[[], object]] = {
    "parse": lambda: edifact.parse(DATA),
    "validate": edifact.parse(DATA).validate,
    "recover": lambda: edifact.recover(DATA),
    "acknowledge": lambda: edifact.acknowledge(
        DATA, control_ref="ACK", prepared=datetime(2026, 1, 1)
    ),
}


def _longest_pause(work: Callable[[], object]) -> tuple[float, float]:
    """The longest stretch a spinning Python thread could not run, and the call's time."""
    done = threading.Event()

    def run() -> None:
        work()
        done.set()

    worker = threading.Thread(target=run)
    start = last = time.perf_counter()
    pause = 0.0
    worker.start()
    while not done.is_set():
        now = time.perf_counter()
        pause, last = max(pause, now - last), now
    worker.join()
    return pause, time.perf_counter() - start


@pytest.mark.parametrize("name", sorted(WORK))
def test_other_threads_run_while_the_crate_works(name: str) -> None:
    pause, total = _longest_pause(WORK[name])
    assert pause < total / 2, f"{name}: paused {pause:.3f}s of {total:.3f}s"


def test_other_threads_run_while_an_interchange_is_built() -> None:
    builder = edifact.InterchangeBuilder(
        edifact.Header(sender="S", recipient="R", control_ref="IC1", prepared=datetime(2026, 1, 1))
    )
    with builder.message("1", "ORDERS:D:96A:UN") as message:
        for _ in range(100_000):
            message.segment("BGM", "220", "1", "9")
    pause, total = _longest_pause(builder.build)
    assert pause < total / 2, f"build: paused {pause:.3f}s of {total:.3f}s"
