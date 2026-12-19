"""Typed segments: declare a class, read it from segments, write it back.

::

    from datetime import datetime
    from typing import Annotated

    from edifact.model import Model, element

    class Dtm(Model, tag="DTM"):
        qualifier: Annotated[str, element(0)]
        when: Annotated[datetime, element(0, 1, dtm="203")]

    dates = list(Dtm.find(interchange))
    message.segment("DTM", *dates[0].values())

A field is ``str``, ``int``, ``Decimal``, ``date`` or ``datetime`` (the last two
need ``dtm=``, a DE 2379 format code), ``T | None`` when it may be absent, or
``list[T]`` for the repetitions of an element. Subclasses are frozen
dataclasses; a mapping that cannot work fails when the class is defined.
"""

from __future__ import annotations

import dataclasses
import types
import typing
from collections.abc import Iterable, Iterator
from datetime import date, datetime, timedelta, timezone
from decimal import Decimal, InvalidOperation
from typing import Annotated, Any, ClassVar, Self, Union, dataclass_transform, get_args, get_origin

from edifact._native import Segment, ValidationError, parse_dtm

__all__ = ["Field", "Model", "Value", "element"]

#: One data element as `MessageBuilder.segment` takes it.
Value = str | None | tuple[str | None, ...] | list[str | tuple[str | None, ...]]

_WRITE_DTM: dict[str, str] = {"102": "%Y%m%d", "203": "%Y%m%d%H%M", "204": "%Y%m%d%H%M%S"}
_SCALARS: tuple[type, ...] = (str, int, Decimal, date, datetime)


@dataclasses.dataclass(frozen=True)
class Field:
    """Where a field lives: element ``position`` and ``component`` (0-based)."""

    position: int
    component: int = 0
    dtm: str | None = None


def element(position: int, component: int = 0, *, dtm: str | None = None) -> Field:
    """Mark a field as element ``position``, component ``component`` (both 0-based).

    ``dtm`` is the DE 2379 format code of a ``date`` or ``datetime`` field.
    """
    if position < 0 or component < 0:
        raise ValueError("positions count from 0")
    return Field(position, component, dtm)


def _error(code: str, message: str) -> ValidationError:
    error = ValidationError(f"{code}: {message}")
    error.code = code
    error.offset = None
    error.excerpt = None
    return error


@dataclasses.dataclass(frozen=True)
class _Slot:
    name: str
    field: Field
    kind: type
    optional: bool
    repeated: bool


def _unwrap(name: str, hint: Any) -> tuple[type, bool, bool]:
    """``(scalar type, optional, repeated)`` of a field's type."""
    optional = False
    if get_origin(hint) in (Union, types.UnionType):
        args = [arg for arg in get_args(hint) if arg is not type(None)]
        if len(args) != 1 or len(get_args(hint)) != 2:
            raise TypeError(f"field {name!r}: only T | None is supported")
        hint, optional = args[0], True
    repeated = get_origin(hint) is list
    if repeated:
        (hint,) = get_args(hint)
    if hint not in _SCALARS:
        raise TypeError(f"field {name!r}: {hint!r} is not str, int, Decimal, date or datetime")
    return hint, optional, repeated


def _slots(cls: type) -> tuple[_Slot, ...]:
    hints = typing.get_type_hints(cls, include_extras=True)
    slots: list[_Slot] = []
    seen: dict[tuple[int, int], str] = {}
    for name, hint in hints.items():
        if name.startswith("__edifact") or get_origin(hint) is ClassVar:
            continue
        if get_origin(hint) is not Annotated:
            raise TypeError(f"{cls.__name__}.{name} needs Annotated[T, element(...)]")
        base, *extras = get_args(hint)
        marks = [extra for extra in extras if isinstance(extra, Field)]
        if len(marks) != 1:
            raise TypeError(f"{cls.__name__}.{name} needs exactly one element(...)")
        mark = marks[0]
        kind, optional, repeated = _unwrap(f"{cls.__name__}.{name}", base)
        if kind in (date, datetime) and mark.dtm is None:
            raise TypeError(f"{cls.__name__}.{name}: a {kind.__name__} needs dtm=")
        where = (mark.position, mark.component)
        if where in seen:
            raise TypeError(
                f"{cls.__name__}.{seen[where]} and {cls.__name__}.{name} "
                f"both map element {mark.position}, component {mark.component}"
            )
        if repeated and any(s.field.position == mark.position for s in slots):
            raise TypeError(f"{cls.__name__}.{name}: a repeated element maps one component only")
        seen[where] = name
        slots.append(_Slot(name, mark, kind, optional, repeated))
    return tuple(slots)


def _read(where: str, slot: _Slot, text: str) -> object:
    try:
        if slot.kind is str:
            return text
        if slot.kind is int:
            return int(text)
        if slot.kind is Decimal:
            return Decimal(text.replace(",", "."))
        year, month, day, hour, minute, second, offset = parse_dtm(text, slot.field.dtm or "")
        if year is None or month is None or day is None:
            raise ValueError(f"format {slot.field.dtm} carries no calendar date")
        if slot.kind is date:
            return date(year, month, day)
        zone = timezone(timedelta(hours=offset)) if offset is not None else None
        return datetime(year, month, day, hour or 0, minute or 0, second or 0, tzinfo=zone)
    except (ValueError, InvalidOperation) as cause:
        raise _error("E027", f"{where}: invalid value {text!r}: {cause}") from cause


def _write(slot: _Slot, value: object) -> str:
    if isinstance(value, date):
        layout = _WRITE_DTM.get(slot.field.dtm or "")
        if layout is None:
            raise ValueError(f"{slot.name}: writing dtm={slot.field.dtm} is not supported")
        return value.strftime(layout)
    return str(value)


@dataclass_transform(frozen_default=True, field_specifiers=())
class Model:
    """Base of a typed segment: ``class Nad(Model, tag="NAD"): ...``."""

    __edifact_tag__: ClassVar[str]
    __edifact_slots__: ClassVar[tuple[_Slot, ...]]

    def __init_subclass__(cls, *, tag: str, **kwargs: Any) -> None:
        super().__init_subclass__(**kwargs)
        if len(tag) != 3 or not tag.isascii() or not tag.isupper():
            raise TypeError(f"{cls.__name__}: {tag!r} is not a segment tag")
        cls.__edifact_tag__ = tag
        cls.__edifact_slots__ = _slots(cls)
        dataclasses.dataclass(frozen=True)(cls)

    @classmethod
    def from_segment(cls, seg: Segment) -> Self:
        """Read one segment; a required value that is absent raises ``ValidationError``."""
        tag = cls.__edifact_tag__
        if seg.tag != tag:
            raise ValueError(f"{cls.__name__} reads {tag}, not {seg.tag}")
        values: dict[str, object] = {}
        for slot in cls.__edifact_slots__:
            position, component = slot.field.position, slot.field.component
            where = f"{cls.__name__}.{slot.name} ({tag} element {position}, component {component})"
            if slot.repeated:
                found = seg.element(position)
                texts = [rep[component] for rep in found.repetitions] if found else []
                values[slot.name] = [_read(where, slot, text) for text in texts if text]
                continue
            text = seg[position, component]
            if not text:
                if not slot.optional:
                    raise _error("E008" if component == 0 else "E021", f"{where} is required")
                values[slot.name] = None
                continue
            values[slot.name] = _read(where, slot, text)
        return cls(**values)

    @classmethod
    def find(cls, segments: Iterable[Segment]) -> Iterator[Self]:
        """Every segment with this tag in ``segments``, read."""
        tag = cls.__edifact_tag__
        for seg in segments:
            if seg.tag == tag:
                yield cls.from_segment(seg)

    def values(self) -> tuple[Value, ...]:
        """The data elements, for ``MessageBuilder.segment(tag, *values)``."""
        by_position: dict[int, list[_Slot]] = {}
        for slot in self.__edifact_slots__:
            by_position.setdefault(slot.field.position, []).append(slot)
        width = max(by_position, default=-1) + 1
        out: list[Value] = [self._element(by_position.get(p, [])) for p in range(width)]
        while out and out[-1] is None:
            out.pop()
        return tuple(out)

    def _element(self, slots: list[_Slot]) -> Value:
        if len(slots) == 1 and slots[0].repeated:
            slot = slots[0]
            items = typing.cast(list[object], getattr(self, slot.name))
            if slot.field.component == 0:
                return [_write(slot, item) for item in items]
            pad: tuple[None, ...] = (None,) * slot.field.component
            return [(*pad, _write(slot, item)) for item in items]
        texts: dict[int, str] = {}
        for slot in slots:
            value = getattr(self, slot.name)
            if value is not None:
                texts[slot.field.component] = _write(slot, value)
        if not texts:
            return None
        parts = tuple(texts.get(c) for c in range(max(texts) + 1))
        return parts[0] if len(parts) == 1 else parts
