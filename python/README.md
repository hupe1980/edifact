# edifact

Parse, validate, acknowledge and build UN/EDIFACT interchanges (ISO 9735) from
Python. The engine is the Rust crate
[`edifact`](https://crates.io/crates/edifact): bounded by default, refuses to
guess, and gives every error a stable code.

```sh
pip install edifact
```

Wheels for Linux, macOS and Windows, Python 3.11 and later. No dependencies.

## Read

```python
import edifact

data = (
    b"UNA:+.? 'UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC1'"
    b"UNH+1+ORDERS:D:96A:UN'BGM+220+PO?+1+9'DTM+137:202601010900:203'"
    b"UNT+4+1'UNZ+1+IC1'"
)
interchange = edifact.parse(data)

bgm = interchange.messages[0][1]
assert bgm.tag == "BGM"
assert bgm[1] == "PO+1"  # element 1, release character resolved
assert bgm[3] is None  # a position the segment does not carry
assert interchange[3][0, 1] == "202601010900"  # element 0, component 1
assert interchange.header.sender == "SENDER"
```

`parse` takes `bytes`, `str`, `bytearray`, `memoryview` or a path. Segments are
views over one buffer; text is made when you ask for it. `iter_segments` and
`iter_messages` stream a file or a binary file object one segment or message
at a time. Limits apply unless you lift them: 64 KiB per segment, 16 MiB per
message, 256 MiB in all (`edifact.Limits`). Bytes are decoded from the
encoding the `UNB` declares; `decode=False` reads them as UTF-8 whatever it
says. `encode_interchange(text)` and `decode_interchange(data)` convert between
interchange text and those bytes.

For asyncio, trio or any source that hands you bytes in pieces, `FeedParser`
does no I/O and returns the segments each chunk completes, with the same
answer as `parse` whatever the split:

```python
import edifact

parser = edifact.FeedParser()
tags = [s.tag for s in parser.feed(b"UNH+1+ORDERS:D:96A:UN'BG")]
tags += [s.tag for s in parser.feed(b"M+220'UNT+3+1'")]
tags += [s.tag for s in parser.close()]
assert tags == ["UNH", "BGM", "UNT"]
```

## Errors

```python
import edifact

try:
    edifact.parse(b"BGM+220'bGM+1'")
except edifact.ParseError as error:
    assert error.code == "E006"
    assert error.offset == 8
```

Every `EdifactError` carries a stable `code`, and the byte `offset` when it has
one, else `None`. Errors from `parse` and `recover` with an offset also carry an
escaped `excerpt` of the input around it, shown as a note in the traceback.
`LimitError` means a limit stopped reading, not that the bytes are wrong. An
exception a file object raises reaches you as it is.

## Acknowledge

```python
from datetime import datetime

import edifact

received = (
    b"UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC1'"
    b"UNH+1+ORDERS:D:96A:UN'BGM+220+PO1+9'UNT+9+1'UNZ+1+IC1'"
)
contrl = edifact.acknowledge(received, control_ref="ACK1", prepared=datetime(2026, 1, 1, 9, 30))
assert b"UCM+1+ORDERS:D:96A:UN+4+29+UNT'" in contrl
```

`acknowledge` reads past faults, places each one at its CONTRL level and
returns the CONTRL interchange, addressed back to the sender. `recover` gives
the same scan with its fault locations, for adding your own before
`Recovered.contrl`.

## Validate

```python
import edifact

directory = edifact.Directory(
    "ORDERS",
    {
        "BGM": [
            edifact.ElementDef(
                "C002", components=[edifact.ComponentDef("1001", codes=["220", "105"])]
            ),
            edifact.ElementDef("1004", repr="an..35"),
        ],
    },
)
report = edifact.parse(b"UNH+1+ORDERS:D:96A:UN'BGM+999+PO1'UNT+3+1'").validate(directory=directory)
assert [issue.code for issue in report.warnings] == ["E014"]
```

`validate` checks the envelope, ISO 9735 syntax and the declared character set;
a `Directory` built from Python data adds segment tables and code lists, and a
`Guide` (`Guide.from_json`) an implementation guide:
`interchange.validate(guide=guide)`.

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
data = builder.build()
assert edifact.parse(data)[2][1] == "PO+1"
```

`UNH`, `UNT` and `UNZ` are counted for you, and values (`str`, `int`,
`Decimal`) are escaped. A
`with` block that raises discards its message, and `build` then refuses with
`WriteError` instead of writing an incomplete interchange.

## Typed segments

```python
from datetime import datetime
from typing import Annotated

import edifact
from edifact.model import Model, element


class Dtm(Model, tag="DTM"):
    qualifier: Annotated[str, element(0)]
    when: Annotated[datetime, element(0, 1, dtm="203")]


interchange = edifact.parse(b"DTM+137:202601010900:203'")
(dtm,) = Dtm.find(interchange)
assert dtm.when == datetime(2026, 1, 1, 9, 0)
assert dtm.values() == (("137", "202601010900"),)
```

## Testing a receiver

`edifact.faults.CASES` holds deliberately wrong interchanges, one per
error code the parser can produce, with the code, offset and CONTRL level each
must give. With `pytest_plugins = ["edifact.testing"]`, a test that takes an
`edifact_fault_case` argument runs once per case.

## Links

- [Documentation](https://hupe1980.github.io/edifact/docs/python/)
- [Error reference](https://hupe1980.github.io/edifact/docs/error-reference/)
- [Changelog](https://github.com/hupe1980/edifact/blob/main/CHANGELOG.md)

Licensed under MIT or Apache-2.0, at your option.
