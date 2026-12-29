+++
title = "Documentation"
description = "Guides for edifact: parse, write, validate and acknowledge EDIFACT (ISO 9735) in Rust and Python."
sort_by = "weight"
template = "docs-section.html"
page_template = "docs-page.html"

[extra]
seo_title = "EDIFACT documentation for Rust and Python"
+++

- **Rust:** [Getting Started](@/docs/getting-started.md), then
  [Core Concepts](@/docs/core-concepts.md).
- **Python:** the [Python guide](@/docs/python.md). Same engine, limits and
  error codes.
- **Untrusted input:** the
  [threat model](https://github.com/hupe1980/edifact/blob/main/crates/edifact/THREAT_MODEL.md)
  states what the crate defends against and what it leaves to you.

Every Rust and Python example is compiled or run by the test suite.

## Scope

`edifact` implements the ISO 9735 batch syntax, versions 1–4 and `X`: parse,
write, validate, `CONTRL`. Interactive EDI, the security segments and
UN/EDIFACT directory data are not included.

Before 1.0 a minor version may break the API; each break has a migration note in
the [changelog](https://github.com/hupe1980/edifact/blob/main/CHANGELOG.md).
