+++
title = "Python"
description = "The edifact package on PyPI: parse, validate, acknowledge and build interchanges from Python with the same engine, limits and error codes."
weight = 12
+++

The [`edifact`](https://pypi.org/project/edifact/) package on PyPI is this
crate compiled for Python. Limits, checks, positions and error codes are the
crate's own; the package converts types and nothing else.

```sh
pip install edifact
```

Wheels: Linux (x86-64, ARM64, glibc and musl), macOS (x86-64, ARM64), Windows
(x86-64, ARM64). Python 3.11 or later, one wheel per platform for every
version. No runtime dependencies. The package version is the crate version.

---

## Read

```python
import edifact

data = (
    b"UNA:+.? 'UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC1'"
    b"UNH+1+ORDERS:D:96A:UN'BGM+220+PO?+1+9'DTM+137:202601010900:203'"
    b"UNT+4+1'UNZ+1+IC1'"
)
interchange = edifact.parse(data)

message = interchange.messages[0]
assert (message.reference, message.type) == ("1", "ORDERS:D:96A:UN")
bgm = message[1]
assert bgm[1] == "PO+1"          # element 1, first component, unescaped
assert bgm[3] is None            # a position the segment does not carry
dtm = message[2]
assert dtm[0, 1] == "202601010900"
assert dtm.element(0).components == ("137", "202601010900", "203")
assert interchange[0].value("0004") == "SENDER"   # UNB by data element identifier
assert interchange.header.prepared(century=20).year == 2026
```

| Call | Takes | Holds |
|------|-------|-------|
| `parse(data)` | `bytes`, `str`, `bytearray`, `memoryview`, a path | the whole interchange |
| `iter_segments(source)` | a path or a binary file object | one segment |
| `iter_messages(source)` | a path or a binary file object | one message |
| `FeedParser().feed(chunk)` | bytes as they arrive | one incomplete segment |

`parse` keeps the input once, and segments are views into it: a value
becomes a `str` when you read it. `bytes` and `str` are not copied. A
`bytearray` or `memoryview` is copied, so changing it later cannot change what
was parsed. Positions count from 0 and exclude the tag: `seg[i]` is element `i`,
`seg[i, j]` component `j` of it. A position the segment does not carry is
`None`, not an exception. `seg.value("0004")` reads by data element
identifier: service segments are located by ISO 9735, others by a `Directory`
(`seg.value("1004", directory)`).

`Element.repetitions` lists the occurrences of a repeating element (syntax
version 4, or a `UNA` that declares a repetition separator). `Segment.span` and
`Message.span` are byte ranges in the input.

`decode=True` reads the encoding the `UNB` declares (repertoire and DE 0133)
and parses the text as UTF-8. Without it, the input must already be UTF-8 or
ASCII. A `str` needs no decoding.

`encode_interchange` turns interchange text into the bytes its `UNB` declares,
and `decode_interchange` turns them back:

```python
import edifact

text = "UNB+UNOC:3+S+R+260101:0900+1'FTX+AAA+++Prüfung'UNZ+0+1'"
data = edifact.encode_interchange(text)
assert b"Pr\xfcfung" in data  # ISO 8859-1
assert edifact.decode_interchange(data) == text

# DE 0133 7: the same repertoire, written as UTF-8.
utf8 = "UNB+UNOC:4::7+S+R+20260101:0900+1'FTX+AAA+++Prüfung'UNZ+0+1'"
assert edifact.encode_interchange(utf8) == utf8.encode()
```

A character the bytes cannot carry (`€` in `UNOC`) raises `WriteError` `E038`.

### Bytes as they arrive

`FeedParser` does no I/O: feed it whatever your framework hands you (asyncio,
trio, a callback, an HTTP body in chunks) and it returns the segments the
bytes complete. Whatever the split, the segments and the first error equal
`parse` of the whole input; segments not taken stay queued for the next call.

```python
import asyncio

import edifact


async def receive(reader: asyncio.StreamReader) -> list[str]:
    parser = edifact.FeedParser()
    tags = []
    while chunk := await reader.read(65536):
        tags += [segment.tag for segment in parser.feed(chunk)]
    tags += [segment.tag for segment in parser.close()]
    return tags


async def main() -> list[str]:
    reader = asyncio.StreamReader()
    reader.feed_data(b"UNB+UNOC:3+S+R+260101:0900+IC1'UNH+1+ORD")
    reader.feed_data(b"ERS:D:96A:UN'BGM+220'UNT+3+1'UNZ+1+IC1'")
    reader.feed_eof()
    return await receive(reader)


assert asyncio.run(main()) == ["UNB", "UNH", "BGM", "UNT", "UNZ"]
```

The limits apply as for `parse` (`FeedParser(limits=...)`); whitespace between
segments is dropped as it arrives.

## Limits

The crate's defaults apply: 64 KiB per segment, 16 MiB per message, 256 MiB in
all. Going over raises `LimitError`, never a silently shortened result.

```python
import edifact

limits = edifact.Limits(max_segments=2)
try:
    edifact.parse(b"BGM+1'BGM+2'BGM+3'", limits=limits)
except edifact.LimitError as error:
    assert error.code == "E036"

assert len(edifact.parse(b"BGM+" + b"A" * 70_000 + b"'", limits=edifact.Limits.unbounded())) == 1
```

`Limits.unbounded()` is for input you trust.

## Errors

| Exception | Raised when |
|-----------|-------------|
| `ParseError` | the bytes are not EDIFACT |
| `LimitError` (a `ParseError`) | a limit stopped reading |
| `EnvelopeError` | there is no usable `UNB` |
| `ValidationError` | a typed field's value does not fit |
| `WriteError` | building was refused; nothing was produced |
| `UsageError` | a location, directory entry or charset the caller gave is invalid |

All derive from `EdifactError` and carry `code` (from the
[error reference](@/docs/error-reference.md)), `offset` (a byte offset, or
`None`) and `excerpt`: the input around the offset with a caret, control and
bidirectional characters escaped. The excerpt is also added as a note, so a
traceback shows it.

```python
import edifact

try:
    edifact.parse(b"BGM+220'bGM+1'")
except edifact.ParseError as error:
    assert (error.code, error.offset) == ("E006", 8)
    assert error.excerpt == "BGM+220'bGM+1'\n        ^ byte 8"
```

Arguments of the wrong type raise `TypeError`; out-of-range arguments to a
constructor (`ElementDef`, `Header`) raise `ValueError`.

## Acknowledge

`acknowledge` answers an interchange with a `CONTRL`: it reads past faults,
places each at its level (see [CONTRL](@/docs/contrl.md)) and addresses the
reply back to the sender.

```python
from datetime import datetime

import edifact

received = (
    b"UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC1'"
    b"UNH+1+ORDERS:D:96A:UN'BGM+220+PO1+9'UNT+9+1'UNZ+1+IC1'"
)
reply = edifact.acknowledge(received, control_ref="ACK1", prepared=datetime(2026, 1, 1, 9, 30))
assert reply.startswith(b"UNB+UNOC:3+RECEIVER+SENDER+260101:0930+ACK1'")
assert b"UCM+1+ORDERS:D:96A:UN+4+29+UNT'" in reply
```

To add what your own checks find, use `recover`:

```python
from datetime import datetime

import edifact

recovered = edifact.recover(
    b"UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC1'"
    b"UNH+1+ORDERS:D:96A:UN'BGM+220+PO1+9'UNT+3+1'UNZ+1+IC1'"
)
assert recovered.complete and recovered.fault_locations() == []
mine = edifact.FaultLocation.ucd(0, 2, 2, "12")  # message 0, segment 2, element 2
reply = recovered.contrl([mine], control_ref="ACK1", prepared=datetime(2026, 1, 1, 9, 30))
assert b"UCS+2'UCD+12+2'" in reply
```

`Recovered.faults` lists the scan faults as exceptions (not raised). The
`FaultLocation` constructors refuse a DE 0085 code the level may not carry
(`UsageError`, `E073`). An interchange without a readable `UNB` cannot be
answered: `EnvelopeError`.

## Validate

```python
import edifact

directory = edifact.Directory("ORDERS", {
    "BGM": [
        edifact.ElementDef("C002", components=[edifact.ComponentDef("1001", codes=["220", "105"])]),
        edifact.ElementDef("1004", repr="an..35"),
        edifact.ElementDef("1225"),
    ],
})
interchange = edifact.parse(
    b"UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC1'"
    b"UNH+1+ORDERS:D:96A:UN'BGM+999+PO1+9'UNT+3+1'UNZ+1+IC1'"
)
report = interchange.validate(directory=directory)
assert report.ok                                   # no error-severity issue
(issue,) = report.warnings
assert (issue.code, issue.tag, issue.element) == ("E014", "BGM", 0)
assert interchange[2].value("1004", directory) == "PO1"
```

`validate` always checks the envelope, ISO 9735 syntax and the declared
character set; `directory=` adds segment tables and code lists. An
`ElementDef`'s position is its place in the list. `repr` is the directory's
representation (`an..35`, `n3`). `Report` is a sequence of `Issue`s with
`errors`, `warnings`, `ok` and `to_data()`.

## Build

```python
from datetime import datetime

import edifact

header = edifact.Header(
    sender="SENDER", recipient="RECEIVER", control_ref="IC1", prepared=datetime(2026, 1, 1, 9, 0)
)
builder = edifact.InterchangeBuilder(header)
with builder.message("1", "ORDERS:D:96A:UN") as message:
    message.segment("BGM", "220", "PO+1", "9")
    message.segment("DTM", ("137", "202601010900", "203"))
    message.segment("FTX", "AAI", None, None, ("free", None, "text"))
data = builder.build()
assert data.endswith(b"FTX+AAI+++free::text'UNT+5+1'UNZ+1+IC1'")
```

A value is a `str`, `None` (empty), a tuple of components, or a list of
repetitions (syntax version 4). `UNH`, `UNT` and `UNZ` and their counts are
written for you; separators in values are escaped. Syntax versions 1 to 3 write
a two-digit year. A segment the writer refuses raises `WriteError` and changes
nothing. A `with` block that raises discards its message and `build()` refuses
(`E072`): an interchange is never written without one of its messages.

## Typed segments

A `Model` subclass maps fields to positions and reads or writes segments.

```python
from datetime import datetime
from decimal import Decimal
from typing import Annotated

import edifact
from edifact.model import Model, element


class Qty(Model, tag="QTY"):
    qualifier: Annotated[str, element(0)]
    amount: Annotated[Decimal, element(0, 1)]
    unit: Annotated[str | None, element(0, 2)]


class Dtm(Model, tag="DTM"):
    qualifier: Annotated[str, element(0)]
    when: Annotated[datetime, element(0, 1, dtm="203")]


interchange = edifact.parse(b"QTY+21:12,5'DTM+137:202601010930:203'")
(qty,) = Qty.find(interchange)
assert (qty.amount, qty.unit) == (Decimal("12.5"), None)
(dtm,) = Dtm.find(interchange)
assert dtm.when == datetime(2026, 1, 1, 9, 30)
assert dtm.values() == (("137", "202601010930"),)
```

Fields are `str`, `int`, `Decimal`, `date` and `datetime` (with `dtm=`, a
UNCL 2379 code; see [Dates and Times](@/docs/dates-and-times.md)), `T | None`
and `list[T]` for repetitions. Subclasses are frozen dataclasses; two fields on
one position, a date without `dtm=` or an unsupported type fail when the class
is defined. A required value that is absent raises `ValidationError` naming the
class, field and position (`E008`, or `E021` for a component); a value that does
not convert raises `E027`. `values()` gives the elements for
`MessageBuilder.segment`; writing a date supports `dtm` codes `102`, `203` and
`204`.

## Plain data

`Interchange.to_data()` returns dicts, lists and strings only, for `json`,
pandas or polars; `to_json()` is the same as text.

```python
import edifact

data = edifact.parse(b"BGM+220+PO1'DTM+137:20260101:102'").to_data(spans=True)
assert data["format"] == "edifact" and data["version"] == 1
assert data["segments"][1] == {
    "tag": "DTM",
    "elements": [[["137", "20260101", "102"]]],
    "span": [12, 33],
}
```

`elements[i]` lists the repetitions of element `i`, each a list of components.
A change to this shape raises `version`.

## Testing a receiver

`edifact.faults.CASES` holds the [fault catalogue](@/docs/fault-catalogue.md):
one deliberately wrong interchange per error code the parser can produce, with
its code, offset, CONTRL level and DE 0085 code. The pytest plugin runs a test
once per case:

```python
# conftest.py
pytest_plugins = ["edifact.testing"]
```

```python
import edifact


def test_receiver_refuses(edifact_fault_case):
    assert not my_receiver_accepts(edifact_fault_case.data)


def my_receiver_accepts(data: bytes) -> bool:
    try:
        return edifact.parse(data).validate().ok
    except edifact.EdifactError:
        return False
```

The plugin is opt-in: importing `edifact` does not import pytest.

## Concurrency

Parsing, scanning, validating, acknowledging and building release the GIL, and
large results are freed without it. A stream reads a file object in chunks of
up to 1 MiB through `read1` where the object has it, so a pipe yields segments
as they arrive. An `Interchange`
and its views are immutable and safe to read from many threads; parse separate
inputs on separate threads to use several cores.
