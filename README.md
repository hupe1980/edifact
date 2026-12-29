# edifact ⚡

[![crates.io](https://img.shields.io/crates/v/edifact.svg)](https://crates.io/crates/edifact)
[![docs.rs](https://docs.rs/edifact/badge.svg)](https://docs.rs/edifact)
[![CI](https://github.com/hupe1980/edifact/actions/workflows/ci.yml/badge.svg)](https://github.com/hupe1980/edifact/actions)
[![license](https://img.shields.io/crates/l/edifact.svg)](#license)
[![MSRV](https://img.shields.io/badge/rust-1.88%2B-blue.svg)](#msrv-and-edition)

**EDIFACT (ISO 9735) for Rust and Python**: parse, validate, write and
acknowledge interchanges. Zero-copy, strict, and bounded by default against
hostile input.

📖 **[Guides](https://hupe1980.github.io/edifact/docs/)** ·
🦀 **[API reference](https://docs.rs/edifact)** ·
🔐 **[Threat model](crates/edifact/THREAT_MODEL.md)** ·
📦 **[crates.io](https://crates.io/crates/edifact)** ·
🐍 **[PyPI](https://pypi.org/project/edifact/)**

## Install

```bash
cargo add edifact
```

`derive` is on by default. Optional features:

```bash
cargo add edifact --features diagnostics   # miette-powered error rendering
cargo add edifact --features serde         # Serialize/Deserialize on reports
cargo add edifact --features dtm           # DTM date/time codec (UNCL 2379), no dependencies
cargo add edifact --features dtm-time      # dtm plus conversions to the `time` crate
cargo add edifact --dev --features faults  # one wrong interchange per fault, for testing a receiver
cargo add edifact --no-default-features    # core parse, write and validate only
```

### Python

```bash
pip install edifact
```

The same engine, limits and error codes, with wheels for Linux, macOS and
Windows (Python 3.11+):

```python
from datetime import datetime

import edifact

received = (
    b"UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC1'"
    b"UNH+1+ORDERS:D:96A:UN'BGM+220+PO1+9'UNT+9+1'UNZ+1+IC1'"
)
assert edifact.parse(received).messages[0][1][1] == "PO1"
reply = edifact.acknowledge(received, control_ref="ACK1", prepared=datetime(2026, 1, 1, 9, 30))
assert b"UCM+1+ORDERS:D:96A:UN+4+29+UNT'" in reply  # the UNT count is wrong
```

See the [Python guide](https://hupe1980.github.io/edifact/docs/python/).

## Quick start

Parsing borrows from the input; a value is copied only where a release escape
was resolved:

```rust
use edifact::{SegmentSliceExt, from_bytes};

let input = b"UNA:+.? 'UNH+1+ORDERS:D:11A:UN'BGM+220+PO-4711+9'NAD+BY+4000001::9'UNT+4+1'";
let segments: Vec<_> = from_bytes(input).collect::<Result<_, _>>()?;

let bgm = segments.first_tag("BGM").expect("BGM");
assert_eq!(bgm.element_str(0), Some("220"));      // document code
assert_eq!(bgm.element_str(1), Some("PO-4711"));  // document number

// Look up by tag and qualifier (element 0).
assert_eq!(segments.qualified_value("NAD", "BY", 1, 0), Some("4000001"));
# Ok::<(), edifact::EdifactError>(())
```

Bytes that arrive in pieces — a socket, an HTTP body, an async runtime — go to
a `FeedParser`, which does no I/O and hands out each segment once its bytes are
complete:

```rust
use edifact::FeedParser;

let mut parser = FeedParser::new();
let mut tags = Vec::new();
for chunk in [&b"UNH+1+ORDERS:D:11A:UN'BG"[..], b"M+220+PO-4711+9'UNT+3+1'"] {
    for segment in parser.feed(chunk) {
        tags.push(segment?.tag);
    }
}
for segment in parser.finish() {
    tags.push(segment?.tag);
}
assert_eq!(tags, ["UNH", "BGM", "UNT"]);
# Ok::<(), edifact::EdifactError>(())
```

Map segments and whole messages onto structs, dispatching repeated segments by
their qualifier:

```rust
use edifact::{EdifactDeserialize, EdifactSerialize, from_bytes};

#[derive(Debug, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "BGM")]
struct Bgm {
    #[edifact(element = 0)]
    doc_code: String,
    #[edifact(element = 1)]
    doc_number: String,
}

#[derive(Debug, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "NAD", qualifier_from = 0)]
struct Nad {
    #[edifact(element = 0)]
    qualifier: String,
    #[edifact(element = 1)]
    party_id: Option<String>,
}

#[derive(Debug, EdifactDeserialize)]
struct OrderMessage {
    bgm: Option<Bgm>,
    #[edifact(qualifier = "BY")]
    buyer: Option<Nad>,
    #[edifact(qualifier = "SU")]
    supplier: Option<Nad>,
}

let input = b"UNH+1+ORDERS:D:11A:UN'BGM+220+PO-4711+9'\
              NAD+BY+4000001000002::9'NAD+SU+4000001000001::9'UNT+5+1'";
let segments: Vec<_> = from_bytes(input).collect::<Result<_, _>>()?;
let msg = OrderMessage::edifact_deserialize(&segments)?;

assert_eq!(msg.buyer.unwrap().party_id.as_deref(), Some("4000001000002"));
# Ok::<(), edifact::EdifactError>(())
```

Write it back out with delimiters escaped for you:

```rust
use edifact::to_edifact_string;
# use edifact::EdifactSerialize;
# #[derive(EdifactSerialize)]
# #[edifact(segment = "BGM")]
# struct Bgm { #[edifact(element = 0)] doc_code: String }

let wire = to_edifact_string(&Bgm { doc_code: "220".into() })?;
assert_eq!(wire, "BGM+220'");
# Ok::<(), edifact::EdifactError>(())
```

Build an interchange; `UNT` and `UNZ` are counted for you:

```rust
use edifact::{Charset, InterchangeBuilder, InterchangeHeader, MessageBuilder, MessageIdentifier,
              Party, PreparationDateTime, SyntaxVersion};

let header = InterchangeHeader::new(Charset::UnoC, SyntaxVersion::V3,
    Party::new("SENDER"), Party::new("RECEIVER"), PreparationDateTime::new(2026, 1, 1, 9, 0)?, "IC1");
let mut msg = MessageBuilder::new(MessageIdentifier::new("1", "ORDERS", "D", "96A", "UN"))?;
msg.write_simple("BGM", &["220", "PO-1", "9"])?;
let bytes = InterchangeBuilder::new(header).message_segments(msg.finish()?).build()?;
assert_eq!(
    bytes,
    b"UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC1'\
      UNH+1+ORDERS:D:96A:UN'BGM+220+PO-1+9'UNT+3+1'UNZ+1+IC1'"
        .to_vec(),
);
# Ok::<(), edifact::EdifactError>(())
```

Acknowledge one with `CONTRL` (ISO 9735-4), built from the validation report or
from the faults of an interchange that does not parse:

```rust
use edifact::{Contrl, from_bytes, validate_envelope};

let raw = b"UNB+UNOC:3+SENDER+RECEIVER+260101:0900+IC4711'\
            UNH+MSG1+ORDERS:D:96A:UN'BGM+220+PO-1+9'UNT+3+MSG1'\
            UNZ+1+IC4711'";
let segments: Vec<_> = from_bytes(raw).collect::<Result<Vec<_>, _>>()?;
let validated = validate_envelope(&segments)?;

let wire = Contrl::acknowledgement(&validated)
    .to_interchange_string("UNOC", "3", "260101", "0930", "ACK-1")?;

// Its own interchange, addressed back the way it came.
assert!(wire.starts_with("UNB+UNOC:3+RECEIVER+SENDER+260101:0930+ACK-1'"));
assert!(wire.contains("UCI+IC4711+SENDER+RECEIVER+7'"));
# Ok::<(), edifact::EdifactError>(())
```

### Address a field by identifier

A transposed positional index reads the wrong data element and still validates
clean. Addressed by identifier, a wrong reference is an error:

```rust
use edifact::{ComponentRef, ElementRef, SegmentDefinition, Status, from_bytes};

static C082: &[ComponentRef] = &[
    ComponentRef::new(1, "3039", Status::Mandatory),
    ComponentRef::new(2, "1131", Status::Conditional),
    ComponentRef::new(3, "3055", Status::Conditional),
];
static NAD_ELEMENTS: &[ElementRef] = &[
    ElementRef::new(1, "3035", Status::Mandatory, 1),
    ElementRef::composite(2, "C082", Status::Conditional, 1, C082),
];
static NAD: SegmentDefinition = SegmentDefinition::new("NAD", "Name and address", NAD_ELEMENTS);

let segs: Vec<_> = from_bytes(b"NAD+BY+4000001000002::9'").collect::<Result<Vec<_>, _>>()?;

assert_eq!(segs[0].value_by_code(&NAD, "3039")?, Some("4000001000002"));
assert_eq!(segs[0].value_by_code(&NAD, "3055")?, Some("9"));
assert!(segs[0].value_by_code(&NAD, "2380").is_err()); // DE 2380 belongs to DTM
# Ok::<(), edifact::EdifactError>(())
```

The derive performs the same resolution at compile time — see
[Typed Derive](https://hupe1980.github.io/edifact/docs/typed-derive/#element-by-identifier).

## Features

| | |
|---|---|
| **Strict** | Slice, reader and fed parsing give the same segments or the same error for every input, and agree with an independent reference decoder. |
| **Bounded** | 64 KiB per segment, 16 MiB per message, 256 MiB per input by default. A limit is an error (`E036`), never a quiet end. |
| **Zero-copy** | `from_bytes` borrows; a value is copied only to resolve a release escape. The [allocation budget](https://hupe1980.github.io/edifact/docs/performance/) is tested. |
| **Sans-I/O** | `FeedParser` takes bytes as they arrive: tokio, asyncio or a callback, no runtime dependency. |
| **Honest writer** | Counts are computed, delimiters escaped. An aborted message gets no `UNT`; after a failed write the writer refuses to go on. |
| **Layered validation** | Envelope, syntax, character set, directory, code lists and your own rules in one report with stable codes and byte spans. |
| **Implementation guides** | Load a guide (MIG) as JSON; check places, order, counts, representations and codes. |
| **Typed** | Derive structs for segments, groups and messages, addressed by position or data element identifier. |
| **`CONTRL`** | Each fault at the level ISO 9735-10 allows, in message order. |
| **Character sets** | `UNOA`–`UNOL`, `UNOW`, `UNOY` and DE 0133, decoded and encoded as the `UNB` declares. |
| **Dates** | `DTM` values by UNCL 2379 code: decode, compare, build. |
| **Test data** | One broken interchange per error code, with the expected outcome, for receivers in any language. |
| **No `unsafe`** | Forbidden in both crates; fuzzed; a [threat model](crates/edifact/THREAT_MODEL.md) names the test behind each claim. |

## Documentation

All guides: **[hupe1980.github.io/edifact](https://hupe1980.github.io/edifact/docs/)**.
Every example is compiled or run by the test suite.

| Guide | |
|---|---|
| [Getting Started](https://hupe1980.github.io/edifact/docs/getting-started/) | Install, first parse, feature flags |
| [Python](https://hupe1980.github.io/edifact/docs/python/) | The `edifact` package on PyPI: read, validate, acknowledge, build, typed segments |
| [Core Concepts](https://hupe1980.github.io/edifact/docs/core-concepts/) | Wire format, UNA, release characters, repetitions, Rust type mapping |
| [Character Sets](https://hupe1980.github.io/edifact/docs/character-sets/) | `UNOA`–`UNOL`/`UNOW`/`UNOY` decoding, encoding, and repertoire validation |
| [Parsing](https://hupe1980.github.io/edifact/docs/parsing/) | Entry points, byte spans, and the `ReaderConfig` budgets |
| [Writing](https://hupe1980.github.io/edifact/docs/writing/) | `Writer`, interchange and message builders, escaping, custom UNA, repeating elements |
| [Dates and Times](https://hupe1980.github.io/edifact/docs/dates-and-times/) | `DTM` values by UNCL 2379 format code: decode, compare, build, validate, `time` conversions |
| [Typed Derive](https://hupe1980.github.io/edifact/docs/typed-derive/) | Every derive attribute, including identifier-addressed fields |
| [Streaming](https://hupe1980.github.io/edifact/docs/streaming/) | Reader iterators, the feed parser, message windows, typed extraction |
| [Validation](https://hupe1980.github.io/edifact/docs/validation/) | `Validator`, `ValidationContext`, the validation layers (envelope, syntax, charset, structure, code list, profile) |
| [Segment Groups](https://hupe1980.github.io/edifact/docs/segment-groups/) | Group trees, ordered groups, placements, group-scoped rules |
| [Implementation Guides](https://hupe1980.github.io/edifact/docs/implementation-guides/) | Check messages against a guide (MIG) loaded as data |
| [CONTRL](https://hupe1980.github.io/edifact/docs/contrl/) | Acknowledgements and rejections from a validation report, a broken interchange or stored faults |
| [Profile Packs](https://hupe1980.github.io/edifact/docs/profile-packs/) | Authoring, composing, and filtering business rules |
| [Diagnostics](https://hupe1980.github.io/edifact/docs/diagnostics/) | `miette` integration |
| [Async Integration](https://hupe1980.github.io/edifact/docs/async-integration/) | `FeedParser` with async sources; blocking readers on `tokio` |
| [Error Reference](https://hupe1980.github.io/edifact/docs/error-reference/) | Every stable code, `E001`–`E075` |
| [Fault Catalogue](https://hupe1980.github.io/edifact/docs/fault-catalogue/) | Deliberately wrong interchanges with their guaranteed outcome, from Rust or any language |
| [Performance](https://hupe1980.github.io/edifact/docs/performance/) | Allocation budget, memory bounds, benchmarks, tuning |

Runnable programs: [`crates/edifact/examples/`](crates/edifact/examples). Report
vulnerabilities as described in [SECURITY.md](SECURITY.md).

## Scope

`edifact` implements the ISO 9735 **batch syntax**, versions 1–4 and `X`, with its
service segments (`edifact::service`). It does not include:

- **UN/EDIFACT directories** (`BGM`, `NAD`, `C507`, …): the
  [UNTDID licence](https://service.unece.org/trade/untdid/license.htm) forbids
  distributing modified copies. Supply the subset you use as tables or data and
  check it with
  [`SegmentLayout::audit`](https://hupe1980.github.io/edifact/docs/validation/#auditing-a-hand-written-layout).
- **Implementation guide content**, mapping and transport.
- **Interactive EDI and security segments** (ISO 9735 parts 3 and 5–9): refused
  with a stable error code.

Before 1.0 a minor version may break the API; each break has a migration note in
the [CHANGELOG](CHANGELOG.md).

## Development

The [`justfile`](justfile) mirrors the CI jobs:

```bash
just pre-commit     # fmt + clippy + tests
just test           # workspace tests, all features
just site-serve     # preview the documentation site with live reload
just ci             # the CI jobs that run on this toolchain and OS
just release-check  # package both crates (README + licences), versions, semver
just semver-install # the cargo-semver-checks release CI pins
just semver-report  # advisory: every break against the last release
```

A breaking change to `edifact`'s public API (cargo-semver-checks against the
last release) needs the next minor version and a CHANGELOG migration note.
`edifact-derive` is covered by its UI suite.

## MSRV and edition

Rust **1.88**, edition **2024**, checked by CI. Raising the MSRV is a breaking
change.

## License

Dual-licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this work shall be dual-licensed as above, without any
additional terms or conditions.
