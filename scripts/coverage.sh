#!/usr/bin/env bash
# Line coverage of `edifact`, printed per file; fails below the floor. The
# derive macros run inside rustc, where they are not instrumented: the UI suite
# and the derive tests cover them. The floor is only ever raised.
set -euo pipefail

floor=89

cd "$(dirname "$0")/.."
cargo llvm-cov -p edifact --all-features --locked \
    --ignore-filename-regex '(edifact-derive|/tests/|/benches/|/examples/)' \
    --summary-only --fail-under-lines "$floor"
