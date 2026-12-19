"""Parse and read every value: edifact against pydifact, and threads.

uv pip install pydifact   # optional
python bench/compare.py
"""

from __future__ import annotations

import time
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import edifact

ROOT = Path(__file__).resolve().parents[2]
MESSAGE = (ROOT / "crates/edifact/tests/fixtures/d96a_orders_conforming.edi").read_text()
BODY = MESSAGE.split("'", 1)[1]  # drop UNA


def interchange(messages: int) -> str:
    """An interchange of `messages` copies of the fixture's message."""
    head = "UNA:+.? 'UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC1'"
    return head + BODY.strip() * messages + f"UNZ+{messages}+IC1'"


def best(run: Callable[[], object], repeat: int = 5) -> float:
    times = []
    for _ in range(repeat):
        start = time.perf_counter()
        run()
        times.append(time.perf_counter() - start)
    return min(times)


def with_edifact(text: bytes) -> int:
    count = 0
    for segment in edifact.parse(text):
        for element in segment:
            count += len(element.components)
    return count


def with_pydifact(text: str) -> int:
    import warnings

    from pydifact.segmentcollection import Interchange

    warnings.simplefilter("ignore")

    count = 0
    for segment in Interchange.from_str(text).segments:
        for element in segment.elements:
            count += len(element) if isinstance(element, list) else 1
    return count


def main() -> None:
    text = interchange(5_000)
    data = text.encode()
    print(f"input: {len(data) / 1e6:.1f} MB, {text.count(chr(39))} segments")
    mine = best(lambda: with_edifact(data))
    print(f"edifact   parse + read all values: {mine * 1e3:8.1f} ms")
    try:
        theirs = best(lambda: with_pydifact(text), repeat=2)
        print(f"pydifact  parse + read all values: {theirs * 1e3:8.1f} ms  ({theirs / mine:.0f}x)")
    except ImportError:
        print("pydifact not installed: skipped")

    parse_only = best(lambda: edifact.parse(data))
    print(f"edifact   parse only:              {parse_only * 1e3:8.1f} ms")

    # Four workers, each parsing and walking its own ~10 MB input.
    big = interchange(70_000).encode()
    limits = edifact.Limits(max_input_bytes=1 << 30)

    def work(blob: bytes) -> int:
        return len(edifact.parse(blob, limits=limits))

    one = best(lambda: [work(big) for _ in range(4)], repeat=3)
    with ThreadPoolExecutor(4) as pool:
        four = best(lambda: list(pool.map(work, [big] * 4)), repeat=3)
    size = f"4 x {len(big) / 1e6:.0f} MB"
    print(f"{size}, 1 / 4 threads:       {one * 1e3:8.0f} / {four * 1e3:.0f} ms ({four / one:.0%})")


if __name__ == "__main__":
    main()
