+++
title = "Fault Catalogue"
description = "One deliberately wrong EDIFACT interchange per fault the parser and envelope find in the bytes, with its stable code, byte offset, DE 0085 syntax error and CONTRL level: test fixtures for receivers in any language."
weight = 115
+++

A receiver built on `edifact`, or one written in another language, has to
refuse broken interchanges and acknowledge them correctly. The catalogue gives
it the broken interchanges: one per fault the crate finds in the bytes alone,
each wrong in exactly one way, with the outcome the crate guarantees.

The crate's own test suite asserts every case, so an expectation is a contract,
not documentation.

## What a case states

| Field | Meaning |
|---|---|
| `id` | The stable code (`E005`), with a suffix when one code has several cases (`E016-unt`) |
| `bytes` | A complete interchange |
| `check` | The first check that sees the fault: `parse`, `envelope`, `syntax` or `charset` |
| `limit` | A `ReaderConfig` limit the case needs to fire on small input, if any |
| `code`, `offset` | The first error of that check: its stable code and byte offset (`None` when it has no position) |
| `syntax_error`, `level` | The first location of `RecoveredInterchange::fault_locations`: the DE 0085 code and the `CONTRL` level that reports it |
| `description` | What is wrong, in one sentence |

## From Rust

Feature `faults` (off by default, no dependencies) adds `edifact::faults`:

```toml
[dev-dependencies]
edifact = { version = "0.24", features = ["faults"] }
```

Run every case through your receiver and compare with what the crate
guarantees. Here the receiver is the crate's own one call:

```rust
use edifact::contrl::{Contrl, ContrlOptions, ContrlSubject};
use edifact::faults;
use edifact::{RecoveredInterchange, RecoveryConfig};

for case in faults::CASES {
    let config = RecoveryConfig::new().reader(case.reader_config());
    let recovered = RecoveredInterchange::scan(case.bytes, &config);
    let locations = recovered.fault_locations();
    assert_eq!(locations[0].error(), case.syntax_error, "{}", case.id);
    assert_eq!(locations[0].level(), case.level, "{}", case.id);

    // The CONTRL that reports it, when the UNB is readable enough to
    // address one back to the sender.
    let Ok(subject) = ContrlSubject::recovered(&recovered) else {
        println!("{}: no CONTRL without a readable UNB", case.id);
        continue;
    };
    let contrl = Contrl::from_locations(&subject, &locations, &ContrlOptions::default())?;
    assert!(!contrl.to_edifact_string()?.is_empty());
}
# Ok::<(), edifact::EdifactError>(())
```

Look one case up by id:

```rust
use edifact::faults;
use edifact::faults::FaultCheck;

let case = faults::get("E005").expect("a case per stable code");
assert_eq!(case.check, FaultCheck::Envelope);
assert_eq!(case.syntax_error.code(), "29"); // control count does not match
```

## From any language

The same cases are files in the repository:
[`crates/edifact/faults/`](https://github.com/hupe1980/edifact/tree/main/crates/edifact/faults)
holds `<id>.edi` (the bytes, unchanged by git) and `cases.json`:

```json
{
  "id": "E005",
  "file": "E005.edi",
  "check": "envelope",
  "limit": null,
  "code": "E005",
  "offset": 77,
  "syntax_error": "29",
  "level": "UCM",
  "description": "UNT counts nine segments; the message has three.",
  "contrl": "UNB+UNOC:3+RECEIVER+SENDER+260101:0000+ACK'UNH+IC1+CONTRL:D:3:UN'UCI+IC1+SENDER+RECEIVER+7'UCM+1+ORDERS:D:96A:UN+4+29+UNT'UNT+4+IC1'UNZ+1+ACK'",
  "contrl_error": null
}
```

`limit` is `null` or `{"max_segment_bytes": n}` / `{"max_segments": n}`.
`contrl` is the crate's reply to the case (UNOC, syntax version 3, prepared
`260101:0000`, reference `ACK`); when no reply can be built, it is `null` and
`contrl_error` holds the stable code of the reason (E015: no readable `UNB`,
E049: a sender the reply cannot be addressed to).
A test checks that the files equal the Rust table byte for byte.

## Codes without a case

A stable code has no case when the bytes alone cannot produce it:

- it needs data the interchange does not carry: a directory or profile rule
  (`E017`), a group schema (`E068`–`E070`);
- it is a warning, which rejects nothing (`E045`, `E051`, `E053`);
- it is not a fault of the input: I/O, the writer, the caller's configuration;
- the parser cannot reach it from bytes (`E023`, `E028`).

A test fails when a code has neither a case nor one of these reasons.

The [error reference](@/docs/error-reference.md) lists every code.
