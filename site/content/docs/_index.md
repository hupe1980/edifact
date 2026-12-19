+++
title = "Documentation"
description = "Guides for edifact: the Python package, parsing, writing, typed derive macros, dates and times, streaming, validation, segment groups, profile packs, CONTRL acknowledgements, diagnostics, and performance tuning for EDIFACT in Rust."
sort_by = "weight"
template = "docs-section.html"
page_template = "docs-page.html"
+++

From a first parse to production tuning. Rust snippets are doctests: compiled
and run, except `no_run` blocks (file and network I/O), which are compiled
only, and one `ignore`d fragment.

New here? Read [Getting Started](@/docs/getting-started.md), then
[Core Concepts](@/docs/core-concepts.md): segments, data elements and the `UNA`
service string advice.

From Python? The [Python guide](@/docs/python.md) covers the `edifact`
package on PyPI: the same engine, limits and error codes.

Reading untrusted input? The
[threat model](https://github.com/hupe1980/edifact/blob/main/crates/edifact/THREAT_MODEL.md)
states what the crate defends against, what it leaves to you (size the
`ReaderConfig` limits to your traffic; treat values as data), and the evidence
for each claim.

## Status

`edifact` is pre-1.0: a minor version may break the API, and every break has
a migration note in the
[CHANGELOG](https://github.com/hupe1980/edifact/blob/main/CHANGELOG.md).

- **Coverage**: the ISO 9735 batch syntax, versions 1–4 and `X`: parse, write,
  validate, `CONTRL`. Interactive EDI and the security parts are not
  implemented.
- **Faults**: every stable code the bytes can produce has a case in the
  [fault catalogue](@/docs/fault-catalogue.md), asserted by the test suite.
- **Parsing**: the slice and reader paths, and an independent reference
  decoder, agree exhaustively over short inputs and over a million fuzzed
  inputs per CI run.
- **Safety**: `#![forbid(unsafe_code)]` in both crates; `cargo deny`, the MSRV
  and cargo-semver-checks run in CI; the threat model names the test behind
  each claim.
