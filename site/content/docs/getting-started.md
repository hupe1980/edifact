+++
title = "Getting Started"
description = "Install the edifact crate, parse a first EDIFACT interchange, map it to structs, validate it, and choose feature flags."
weight = 10

[extra]
seo_title = "Getting Started: EDIFACT in Rust"
+++

Requires **Rust 1.88 or later** (edition 2024).

## 1. Add the dependency

```bash
cargo add edifact
```

The default `derive` feature re-exports the `EdifactDeserialize`,
`EdifactSerialize`, `EdifactCompositeDeserialize` and
`EdifactCompositeSerialize` macros from `edifact-derive`.

### Optional features

| Feature | Default | What it adds |
|---|---|---|
| `derive` | ✅ yes | Proc-macro derive for typed structs |
| `diagnostics` | ❌ no | `miette::Diagnostic` on `EdifactError` — human-friendly output |
| `serde` | ❌ no | `Serialize` / `Deserialize` on `ValidationReport`, `ValidationIssue` and the envelope types |
| `dtm` | ❌ no | `DTM` date/time codec for UNCL 2379 codes, no dependencies ([Dates and times](@/docs/dates-and-times.md)) |
| `dtm-time` | ❌ no | `dtm` plus conversions to and from the `time` crate |
| `faults` | ❌ no | Catalogue of faulty test messages, one per error code; for tests |

```bash
cargo add edifact --features diagnostics   # enable diagnostics
cargo add edifact --no-default-features    # core parse + write only
```

## 2. Parse your first EDIFACT message

```rust
use edifact::from_bytes;

fn main() -> Result<(), edifact::EdifactError> {
    // Minimal ORDERS interchange (UNA is optional)
    let input = b"UNA:+.? '\
                  UNH+1+ORDERS:D:11A:UN'\
                  BGM+220+PO-4711+9'\
                  NAD+BY+4000001000002::9'\
                  UNT+4+1'";

    let segments: Vec<_> = from_bytes(input).collect::<Result<_, _>>()?;

    for seg in &segments {
        println!("{} ({} elements)", seg.tag, seg.elements.len());
    }
    // UNH (2 elements)
    // BGM (3 elements)
    // NAD (2 elements)
    // UNT (2 elements)

    Ok(())
}
```

`from_bytes` returns an **iterator** of `Result<Segment<'_>, EdifactError>`.
Each `Segment` borrows its tag and element text from `input`.

## 3. Access segment data

```rust
use edifact::from_bytes;

fn main() -> Result<(), edifact::EdifactError> {
    let input = b"BGM+220+PO-4711+9'";
    let segs: Vec<_> = from_bytes(input).collect::<Result<_, _>>()?;
    let bgm = &segs[0];

    // element_str(n) — shorthand for component 0 of element n
    assert_eq!(bgm.element_str(0), Some("220"));
    assert_eq!(bgm.element_str(1), Some("PO-4711"));

    // get_element(n) then get_component(c) for composite access
    let doc_code = bgm
        .get_element(0)
        .and_then(|e| e.get_component(0))
        .unwrap_or_default();
    assert_eq!(doc_code, "220");

    Ok(())
}
```

## 4. Typed mapping with derive macros

Instead of accessing elements by index, declare a struct:

```rust
use edifact::{EdifactDeserialize, EdifactSerialize, from_bytes};

#[derive(Debug, EdifactDeserialize, EdifactSerialize)]
#[edifact(segment = "BGM")]
struct Bgm {
    #[edifact(element = 0)]
    document_name_code: String,
    #[edifact(element = 1)]
    document_number: String,
    #[edifact(element = 2)]
    function_code: Option<String>,
}

fn main() -> Result<(), edifact::EdifactError> {
    let input = b"BGM+220+PO-4711+9'";
    let segs: Vec<_> = from_bytes(input).collect::<Result<_, _>>()?;
    let bgm = Bgm::edifact_deserialize(&segs)?;

    println!("doc_code={}", bgm.document_name_code);
    println!("doc_number={}", bgm.document_number);
    Ok(())
}
```

→ Full derive reference: [Typed Derive](@/docs/typed-derive.md)

## 5. Validate a message

```rust
use edifact::{
    ValidationContext, ValidationLayer, Validator, ValidationReport, ValidationRuleContext,
    Segment, from_bytes,
};

struct MyValidator;

impl Validator for MyValidator {
    fn validate_batch(
        &self,
        _segments: &[Segment<'_>],
        _report: &mut ValidationReport,
        _context: &ValidationRuleContext<'_>,
    ) {
        // your validation logic here
    }
}

fn main() -> Result<(), edifact::EdifactError> {
    let input = b"UNH+1+ORDERS:D:11A:UN'BGM+220+PO-4711+9'UNT+3+1'";
    let segs: Vec<_> = from_bytes(input).collect::<Result<_, _>>()?;

    let ctx = ValidationContext::builder()
        .with_message_type("ORDERS")
        .with_validator(ValidationLayer::Structure, MyValidator)
        .build();

    let report = ctx.validate(&segs);
    if report.is_valid() {
        println!("valid");
    } else {
        for issue in report.errors() {
            eprintln!("{}", issue.message);
        }
    }
    Ok(())
}
```

→ Full validation guide: [Validation](@/docs/validation.md)

## 6. Process a reader (large files)

```rust,no_run
use edifact::from_reader;
use std::fs::File;

fn main() -> Result<(), edifact::EdifactError> {
    let f = File::open("interchange.edi")?;
    for result in from_reader(f) {
        let segment = result?;
        println!("{}", segment.tag);
    }
    Ok(())
}
```

`from_reader` yields one `OwnedSegment` (`Segment<'static>`) at a time without
buffering the file. Every entry point is bounded by default: 64 KiB per
segment, 16 MiB per message, 256 MiB of input (`E036` beyond).

→ Full streaming guide: [Streaming](@/docs/streaming.md)

## 7. Next steps

| Goal | Guide |
|---|---|
| Understand UNA, delimiters, release chars | [Core Concepts](@/docs/core-concepts.md) |
| Parse byte slices efficiently | [Parsing](@/docs/parsing.md) |
| Write EDIFACT output, build an interchange | [Writing](@/docs/writing.md) |
| Derive typed structs for segments and messages | [Typed Derive](@/docs/typed-derive.md) |
| Stream multi-message interchanges | [Streaming](@/docs/streaming.md) |
| Validate envelope, syntax and structure | [Validation](@/docs/validation.md) |
| Validate segment-group structure | [Segment Groups](@/docs/segment-groups.md) |
| Decode and compare `DTM` values | [Dates and times](@/docs/dates-and-times.md) |
| Add business-rule validation | [Profile Packs](@/docs/profile-packs.md) |
| Acknowledge with `CONTRL` | [CONTRL](@/docs/contrl.md) |
| Pretty-print errors in a CLI | [Diagnostics](@/docs/diagnostics.md) |
| Integrate with async / tokio | [Async Integration](@/docs/async-integration.md) |
