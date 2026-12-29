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
``list[T]`` for the repetitions of an element (``list[T | None]`` when one may
be empty). Subclasses are frozen dataclasses; a mapping that cannot work fails
when the class is defined. ``T | None`` fields after the last required one
default to ``None``; write ``= None`` for a type checker to know it.
"""

from __future__ import annotations

import dataclasses
import re
import types
import typing
from collections.abc import Iterable, Iterator
from datetime import date, datetime, timedelta, timezone
from decimal import Decimal
from typing import Annotated, Any, ClassVar, Self, Union, dataclass_transform, get_args, get_origin

from edifact._native import Segment, ValidationError, parse_dtm

__all__ = ["Component", "Field", "Model", "Value", "element"]

#: One component, and one data element, as `MessageBuilder.segment` takes it.
Component = str | int | Decimal | None
Value = Component | tuple[Component, ...] | list[Component | tuple[Component, ...]]

#: The numbers of ISO 9735-1 §10: ASCII digits, a digit on both sides of the mark.
_INT = re.compile(r"-?[0-9]+")
_DECIMAL = re.compile(r"-?[0-9]+(?:[.,][0-9]+)?")
#: Digits a DE 2379 code writes of ``YYYYMMDDhhmmss``.
_WRITE_DTM: dict[str, int] = {"102": 8, "203": 12, "204": 14}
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
    #: ``list[T | None]``: a repetition may be empty.
    sparse: bool


def _optional(name: str, hint: Any) -> tuple[Any, bool]:
    """``(T, True)`` of ``T | None``, else ``(hint, False)``."""
    if get_origin(hint) not in (Union, types.UnionType):
        return hint, False
    args = [arg for arg in get_args(hint) if arg is not type(None)]
    if len(args) != 1:
        raise TypeError(f"field {name!r}: only T | None is supported")
    return args[0], True


def _unwrap(name: str, hint: Any) -> tuple[type, bool, bool, bool]:
    """``(scalar type, optional, repeated, sparse)`` of a field's type."""
    hint, optional = _optional(name, hint)
    repeated, sparse = get_origin(hint) is list, False
    if repeated:
        (hint,) = get_args(hint)
        hint, sparse = _optional(name, hint)
    if hint not in _SCALARS:
        raise TypeError(f"field {name!r}: {hint!r} is not str, int, Decimal, date or datetime")
    return hint, optional, repeated, sparse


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
        kind, optional, repeated, sparse = _unwrap(f"{cls.__name__}.{name}", base)
        if kind in (date, datetime) and mark.dtm is None:
            raise TypeError(f"{cls.__name__}.{name}: a {kind.__name__} needs dtm=")
        where = (mark.position, mark.component)
        if where in seen:
            raise TypeError(
                f"{cls.__name__}.{seen[where]} and {cls.__name__}.{name} "
                f"both map element {mark.position}, component {mark.component}"
            )
        if any(s.field.position == mark.position and (repeated or s.repeated) for s in slots):
            raise TypeError(f"{cls.__name__}.{name}: a repeated element maps one component only")
        seen[where] = name
        slots.append(_Slot(name, mark, kind, optional, repeated, sparse))
    return tuple(slots)


def _read(where: str, slot: _Slot, text: str) -> object:
    try:
        if slot.kind is str:
            return text
        if slot.kind is int:
            if not _INT.fullmatch(text):
                raise ValueError("not an integer")
            return int(text)
        if slot.kind is Decimal:
            if not _DECIMAL.fullmatch(text):
                raise ValueError("not a number")
            return Decimal(text.replace(",", "."))
        year, month, day, hour, minute, second, offset = parse_dtm(text, slot.field.dtm or "")
        if year is None or month is None or day is None:
            raise ValueError(f"format {slot.field.dtm} carries no calendar date")
        if slot.kind is date:
            return date(year, month, day)
        zone = timezone(timedelta(hours=offset)) if offset is not None else None
        return datetime(year, month, day, hour or 0, minute or 0, second or 0, tzinfo=zone)
    except ValueError as cause:
        raise _error("E027", f"{where}: invalid value {text!r}: {cause}") from cause


def _read_repetition(where: str, slot: _Slot, text: str) -> object:
    if text or (slot.kind is str and not slot.sparse):
        return _read(where, slot, text)
    if not slot.sparse:
        raise _error("E027", f"{where}: a repetition is empty; list[T | None] reads it as None")
    return None


def _write(slot: _Slot, value: object) -> str:
    """The text of ``value``; what the field cannot carry is refused."""
    name = slot.name
    if slot.kind is str and isinstance(value, str):
        return str.__str__(value)
    if slot.kind is int and isinstance(value, int) and not isinstance(value, bool):
        return int.__repr__(value)
    if slot.kind is Decimal and not isinstance(value, bool) and isinstance(value, Decimal | int):
        number = Decimal(value)
        if not number.is_finite():
            raise ValueError(f"{name}: {value} is not a number")
        return format(number, "f")
    if slot.kind is datetime and isinstance(value, datetime):
        return _write_date(slot, value)
    if slot.kind is date and isinstance(value, date) and not isinstance(value, datetime):
        return _write_date(slot, value)
    raise TypeError(f"{name} is {slot.kind.__name__}, not {type(value).__name__}")


def _write_date(slot: _Slot, value: date) -> str:
    name, code = slot.name, slot.field.dtm
    width = _WRITE_DTM.get(code or "")
    if width is None:
        raise ValueError(f"{name}: writing dtm={code} is not supported")
    text = f"{value.year:04}{value.month:02}{value.day:02}"
    if not isinstance(value, datetime):
        if width > len(text):
            raise ValueError(f"{name}: dtm={code} needs a time, and a date has none")
        return text
    if value.tzinfo is not None:
        raise ValueError(f"{name}: dtm={code} carries no time zone")
    text += f"{value.hour:02}{value.minute:02}{value.second:02}"
    if value.microsecond or text[width:].strip("0"):
        raise ValueError(f"{name}: dtm={code} cannot carry the time {value.time()}")
    return text[:width]


def _default_to_none(cls: type, slots: tuple[_Slot, ...]) -> None:
    """Give ``None`` to the optional parameters after the last required one."""
    init: Any = vars(cls)["__init__"]
    given: tuple[object, ...] = init.__defaults__ or ()
    optional = {slot.name for slot in slots if slot.optional}
    names = [f.name for f in dataclasses.fields(cls) if f.init and not f.kw_only]
    for name in reversed(names[: len(names) - len(given)]):
        if name not in optional:
            break
        given = (None, *given)
    init.__defaults__ = given or None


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
        own_init = "__init__" in vars(cls)
        dataclasses.dataclass(frozen=True)(cls)
        if not own_init:
            _default_to_none(cls, cls.__edifact_slots__)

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
                texts = [rep[component] or "" for rep in found.repetitions] if found else []
                if texts in ([], [""]):
                    values[slot.name] = None if slot.optional else []
                else:
                    values[slot.name] = [_read_repetition(where, slot, text) for text in texts]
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
            return self._repetitions(slots[0])
        texts: dict[int, str] = {}
        for slot in slots:
            value = getattr(self, slot.name)
            if value is not None:
                texts[slot.field.component] = _write(slot, value)
            elif not slot.optional:
                raise ValueError(f"{type(self).__name__}.{slot.name} is required")
        if not texts:
            return None
        parts = tuple(texts.get(c) for c in range(max(texts) + 1))
        return parts[0] if len(parts) == 1 else parts

    def _repetitions(self, slot: _Slot) -> Value:
        items: object = getattr(self, slot.name)
        if items is None and slot.optional:
            return None
        if not isinstance(items, list | tuple):
            raise TypeError(f"{slot.name} is a list, not {type(items).__name__}")
        if not items:
            return None
        texts = [None if item is None and slot.sparse else _write(slot, item) for item in items]
        if slot.field.component == 0:
            return [*texts]
        pad: tuple[None, ...] = (None,) * slot.field.component
        return [(*pad, text) if text else None for text in texts]
