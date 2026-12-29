#!/usr/bin/env bash
# Coverage-guided run (libFuzzer) of every fuzz target.
#
#   scripts/fuzz-guided.sh [SECONDS_PER_TARGET] [PARALLEL_TARGETS] [NAME_FILTER]
#
# Needs a nightly toolchain and `cargo install cargo-bolero@0.13.5 --locked`.
# The corpus grows under target/fuzz-corpus/. A failing input is written to
# crates/edifact/tests/__fuzz__/<target>/crashes/, where a plain `cargo test`
# replays it: commit it with the fix.
set -euo pipefail

export budget=${1:-60}
jobs=${2:-2}
filter=${3:-.}
cd "$(dirname "$0")/.."
export root=$PWD logs=$PWD/target/fuzz-logs
mkdir -p "$logs"

fuzz() {
    local name=$1 corpus=$root/target/fuzz-corpus/$1
    local crashes=$root/crates/edifact/tests/__fuzz__/$1/crashes
    mkdir -p "$corpus" "$crashes"
    if cargo bolero test "$name" -p edifact --all-features --toolchain nightly -T "${budget}s" \
        --corpus-dir "$corpus" --crashes-dir "$crashes" > "$logs/$name.log" 2>&1; then
        printf 'ok      %s: %s\n' "$name" "$(grep -aoE 'Done [0-9]+ runs' "$logs/$name.log" | tail -1)"
    else
        printf 'FAILED  %s: see %s\n' "$name" "$logs/$name.log"
        return 1
    fi
}
export -f fuzz

targets=$(awk '/^#\[test\]/ { t = 1; next } t && /^fn fuzz_/ { sub(/^fn /, ""); sub(/\(.*/, ""); print } !/^#/ { t = 0 }' \
    crates/edifact/tests/bolero_harness.rs | grep -E "$filter")
# The first run builds; the others then share that build.
trap 'find crates/edifact/tests/__fuzz__ -type d -empty -delete' EXIT
first=$(head -1 <<< "$targets")
budget=1 fuzz "$first" > /dev/null
xargs -P "$jobs" -I{} bash -c 'fuzz {}' <<< "$targets"
