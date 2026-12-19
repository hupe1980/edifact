"""Deliberately wrong interchanges with the outcome the parser guarantees.

Feed each case to your receiver and assert what it does with it, or use the
pytest fixture in :mod:`edifact.testing`.
"""

from typing import Final

from edifact._native import FaultCase, fault_cases

__all__ = ["CASES", "FaultCase", "get"]

CASES: Final[tuple[FaultCase, ...]] = fault_cases()
_BY_ID: Final[dict[str, FaultCase]] = {case.id: case for case in CASES}


def get(id: str) -> FaultCase | None:
    """The case with this id (a stable code such as ``"E019"``), or ``None``."""
    return _BY_ID.get(id)
