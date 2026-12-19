"""A pytest plugin: run a test once per fault catalogue case.

Enable it with ``pytest_plugins = ["edifact.testing"]`` in ``conftest.py``, then
ask for the ``edifact_fault_case`` argument::

    def test_my_receiver_refuses(edifact_fault_case):
        assert not my_receiver.accepts(edifact_fault_case.data)
"""

from __future__ import annotations

from typing import TYPE_CHECKING

from edifact.faults import CASES

if TYPE_CHECKING:
    import pytest

__all__ = ["pytest_generate_tests"]


def pytest_generate_tests(metafunc: pytest.Metafunc) -> None:
    """Parametrise ``edifact_fault_case`` over every case, by id."""
    if "edifact_fault_case" in metafunc.fixturenames:
        metafunc.parametrize("edifact_fault_case", CASES, ids=[case.id for case in CASES])
