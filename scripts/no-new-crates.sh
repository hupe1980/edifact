#!/usr/bin/env bash
# The named feature of `edifact` must add no crate to its dependency tree.
set -euo pipefail

cd "$(dirname "$0")/.."
tree() {
    cargo tree -p edifact -e normal --no-default-features --prefix none --locked "$@"
}
# Assignments, so a failing `cargo tree` fails the check.
without=$(tree)
with=$(tree --features "$1")
if ! diff <(printf '%s\n' "$without") <(printf '%s\n' "$with"); then
    printf 'Feature %s adds a dependency.\n' "$1" >&2
    exit 1
fi
