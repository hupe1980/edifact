# edifact — task runner.
#
# Recipes mirror .github/workflows/ci.yml so a green `just ci` means a green CI.
# When you change a CI job, change the matching recipe in the same commit.
#
#   just              list every recipe
#   just check        type-check only, the fastest signal
#   just pre-commit   fmt, clippy and tests
#   just ci           the CI jobs that run on this toolchain (needs nightly for docs.rs)
#   just ci-full      `just ci` plus MSRV, coverage and the benchmark smoke run
#
# `just VAR=value recipe` overrides a variable, e.g. `just locked= test` to drop
# `--locked` while you are adding a dependency.

set shell := ["bash", "-euo", "pipefail", "-c"]

# The MSRV, kept in step with `rust-version` in Cargo.toml and the msrv-check job.
msrv := "1.88.0"

# CI passes --locked so a stale Cargo.lock fails the build rather than being
# silently rewritten.  Clear it locally while changing dependencies.
locked := "--locked"

# Enables the derive trybuild suite, which is off by default because it is slow.
ui_env := "EDIFACT_UI_TESTS=1"

# The cargo-semver-checks release the `semver` CI job installs.
semver_checks_version := "0.51.0"

# Printed by every semver run: the derive's contract has a different gate.
derive_note := "edifact-derive is a proc-macro crate and is not semver-analysed; its contract is covered by the derive UI suite (EDIFACT_UI_TESTS=1)."

[private]
default:
    @just --list --unsorted

# ── inner loop ────────────────────────────────────────────────────────────────

# Build the whole workspace.
build:
    cargo build --workspace --all-targets --all-features {{ locked }}

# Type-check without codegen — the fastest signal.
check:
    cargo check --workspace --all-targets --all-features {{ locked }}

# Run the workspace test suite, including the derive UI expectations.
test *ARGS:
    {{ ui_env }} cargo test --workspace --all-features {{ locked }} {{ ARGS }}

# Run one test by name, e.g. `just test-one value_by_code`.
test-one PATTERN:
    {{ ui_env }} cargo test --workspace --all-features {{ locked }} -- {{ PATTERN }} --nocapture

# Doctests only — the guides and README compile through these.
test-docs:
    cargo test -p edifact --all-features --doc {{ locked }}

# Format every crate.
fmt:
    cargo fmt --all

# Mirrors the `lint` CI job.
fmt-check:
    cargo fmt --all --check

# Deny all warnings, as the `lint` CI job does.
clippy:
    cargo clippy --workspace --all-targets --all-features {{ locked }} -- -D warnings

# Format, lint, and test — what to run before every commit.
pre-commit: fmt-check clippy test

# ── local planning ────────────────────────────────────────────────────────────

# Published files must not cite the gitignored planning paths; mirrors CI.
concepts-check:
    bash scripts/test-concepts-check.sh
    bash scripts/concepts-check.sh

# ── site ──────────────────────────────────────────────────────────────────────

# Serve the Zola site with live reload at http://127.0.0.1:1111.
site-serve:
    cd site && zola serve

# Build the Zola site into site/public.
site-build:
    cd site && zola build

# Mirrors the `site` CI job: validates every internal link and anchor.
site-check:
    cd site && zola check --skip-external-links

# ── documentation ─────────────────────────────────────────────────────────────

# Build the public docs with warnings denied.
doc:
    RUSTDOCFLAGS="-D warnings" cargo doc -p edifact --all-features --no-deps {{ locked }}

# Build the docs and open them in a browser.
doc-open:
    RUSTDOCFLAGS="-D warnings" cargo doc -p edifact --all-features --no-deps --open {{ locked }}

# The `docsrs-check` CI job.  Nightly, with the `docsrs` cfg docs.rs itself sets.
#
# Run this, not just `doc`: nightly carries rustdoc lints stable does not —
# `redundant_explicit_links` among them — and those are what gate the published
# documentation.  A green `just doc` says nothing about docs.rs.
doc-docsrs:
    RUSTDOCFLAGS="--cfg docsrs -D warnings" cargo +nightly doc -p edifact --all-features --no-deps {{ locked }}

# ── derive UI suite ───────────────────────────────────────────────────────────

# The `test-derive-ui` CI job: compile-fail/compile-pass expectations for the macros.
ui:
    {{ ui_env }} cargo test -p edifact-derive {{ locked }}

# Review the diff before committing.  The expectations must hold ONLY this
# crate's own messages: one that captures a rustc warning or note will drift on
# the next release and bury real regressions.  Silence incidental lints at the
# source instead.

[doc("Re-bless the .stderr expectations after an intentional diagnostic change.")]
ui-bless:
    {{ ui_env }} TRYBUILD=overwrite cargo test -p edifact-derive
    @echo
    @echo "Blessed. Now: git diff crates/edifact-derive/tests/ui/"
    @echo "Then confirm both toolchains agree: just ui && just ui-msrv"

# Run the UI suite on the MSRV toolchain, where CI also runs it.
ui-msrv:
    {{ ui_env }} cargo +{{ msrv }} test -p edifact-derive {{ locked }}

# ── feature matrix (the `feature-matrix` CI job) ──────────────────────────────

# No features: the crate must build without the derive and serde layers.
test-no-default:
    cargo test -p edifact --no-default-features {{ locked }}

# All features enabled.
test-all-features:
    cargo test -p edifact --all-features {{ locked }}

# The `dtm` codec alone, in debug and release (range edges); `dtm` must add no
# crate to the dependency tree.
test-dtm:
    cargo test -p edifact --no-default-features --features dtm {{ locked }}
    cargo test -p edifact --release --no-default-features --features dtm {{ locked }} --test dtm_compare
    bash scripts/no-new-crates.sh dtm

# The `time` conversions without the default features.
test-dtm-time:
    cargo test -p edifact --no-default-features --features dtm-time {{ locked }}

# The fault catalogue alone; `faults` must add no crate to the dependency tree.
test-faults:
    cargo test -p edifact --no-default-features --features faults {{ locked }} --test fault_catalogue
    cargo test -p edifact --no-default-features --features faults {{ locked }} --doc faults
    bash scripts/no-new-crates.sh faults

# Compile and run the cookbook examples.
test-examples:
    cargo test -p edifact --all-features --examples {{ locked }}

# `cargo test` skips `harness = false` bench targets, so build them explicitly.
build-benches:
    cargo test -p edifact --benches --no-run {{ locked }}

# Every feature-matrix entry, in CI's order.
feature-matrix: check test test-no-default test-all-features test-dtm test-dtm-time test-faults ui test-examples build-benches

# ── MSRV (the `msrv-check` CI job) ───────────────────────────────────────────

# Install the MSRV toolchain if it is missing.
msrv-install:
    rustup toolchain install {{ msrv }} --profile minimal

# Install the nightly toolchain the `docsrs-check` job needs.
nightly-install:
    rustup toolchain install nightly --profile minimal

# Run the full workspace suite on the MSRV toolchain.
msrv:
    {{ ui_env }} cargo +{{ msrv }} test --workspace --all-features {{ locked }} --no-fail-fast

# ── audits and release (the `deny`, `release-check` and `semver` CI jobs) ──────

# --all-features decides whether the optional miette subtree is in the graph;
# without it the audit covers a graph CI never sees.

[doc("Advisory, licence, and dependency-ban audit.")]
deny:
    cargo deny --all-features check advisories bans licenses sources

# Install cargo-deny if it is missing.
deny-install:
    cargo install cargo-deny --locked

# On a clean tree this is byte-for-byte the `release-check` CI job.  With
# uncommitted work it adds --allow-dirty and packages the working tree instead,
# because otherwise `just ci` would be unusable mid-change — the one time you
# most want to know whether a new file made it into the package.

[doc("Verify both crates package cleanly and carry README and licences.")]
publish-check:
    #!/usr/bin/env bash
    set -euo pipefail
    rm -f target/package/*.crate target/package/tmp-crate/*.crate
    if [[ -n "$(git status --porcelain 2>/dev/null)" ]]; then
        echo "note: working tree is dirty — packaging it as-is (--allow-dirty)"
        cargo publish --dry-run --workspace --allow-dirty
    else
        cargo publish --dry-run --workspace {{ locked }}
    fi
    bash scripts/package-contents-check.sh

# They are released as a pair, and the main crate depends on the derive by
# exact version.

[doc("Verify both crates carry the same version.")]
versions-match:
    #!/usr/bin/env bash
    set -euo pipefail
    read_version() {
        cargo metadata --no-deps --format-version 1 \
            | python3 -c "import sys,json;print(next(p['version'] for p in json.load(sys.stdin)['packages'] if p['name']=='$1'))"
    }
    derive_ver=$(read_version edifact-derive)
    main_ver=$(read_version edifact)
    echo "edifact-derive=${derive_ver}  edifact=${main_ver}"
    if [[ "${derive_ver}" != "${main_ver}" ]]; then
        echo "Version mismatch: derive=${derive_ver} main=${main_ver}" >&2
        exit 1
    fi

# The `semver` CI job.  Needs network: the baseline is the newest non-yanked
# `edifact` on crates.io (never the old `edifact-rs`).  The release type comes
# from the workspace version: equal to or a patch above the baseline rejects
# breaking changes, the next minor allows them.

[doc("Install the pinned cargo-semver-checks.")]
semver-install:
    cargo install cargo-semver-checks --locked --version {{ semver_checks_version }}

[doc("Fail on a breaking change to `edifact` at a non-breaking version.")]
semver-check:
    #!/usr/bin/env bash
    set -euo pipefail
    found=$(cargo semver-checks --version 2>/dev/null || true)
    if [[ "$found" != "cargo-semver-checks {{ semver_checks_version }}" ]]; then
        echo "cargo-semver-checks {{ semver_checks_version }} required (found: ${found:-none}) — run \`just semver-install\`" >&2
        exit 1
    fi
    hint="Breaking change at a non-breaking version: bump workspace.package.version to the next minor (and the edifact-derive requirement in crates/edifact/Cargo.toml) and add a Migration note under [Unreleased]."
    status=0
    cargo semver-checks -p edifact --all-features || status=$?
    if [[ "$status" -eq 0 ]]; then
        cargo semver-checks -p edifact --default-features || status=$?
    fi
    echo "{{ derive_note }}"
    if [[ "$status" -eq 100 ]]; then
        echo "error: $hint" >&2
    elif [[ "$status" -ne 0 ]]; then
        echo "error: semver check could not run (crates.io baseline unreachable or build failed)" >&2
    fi
    exit "$status"

[doc("Advisory: list every break against the last release; never fails.")]
semver-report:
    -cargo semver-checks -p edifact --all-features --release-type minor

# Everything the `release-check` and `semver` CI jobs verify.
release-check: publish-check versions-match semver-check

# ── property tests and benchmarks ────────────────────────────────────────────

# The `fuzz-smoke` CI job: bolero targets in release, with a long random sweep.
fuzz ITERATIONS="50000":
    BOLERO_RANDOM_ITERATIONS="{{ ITERATIONS }}" cargo test -p edifact --release --features dtm,serde --test bolero_harness {{ locked }}

# The slice and reader paths agree on every input, and the parser agrees with
# the ISO 9735 reference decoder: the bolero targets at CI depth, then the
# exhaustive sweeps over short inputs (release: length <= 5).
fuzz-parity ITERATIONS="1000000":
    BOLERO_RANDOM_ITERATIONS="{{ ITERATIONS }}" cargo test -p edifact --release --test bolero_harness {{ locked }} fuzz_parity
    BOLERO_RANDOM_ITERATIONS="{{ ITERATIONS }}" cargo test -p edifact --release --test bolero_harness {{ locked }} fuzz_reference
    cargo test -p edifact --release --test parse_path_parity {{ locked }} exhaustive
    cargo test -p edifact --release --test reference_decoder {{ locked }}

# Coverage-guided fuzzing of every target (the weekly `fuzz` workflow). Needs
# nightly and `cargo install cargo-bolero@0.13.5 --locked`.
fuzz-guided SECONDS="60" PARALLEL="2" FILTER=".":
    bash scripts/fuzz-guided.sh {{ SECONDS }} {{ PARALLEL }} '{{ FILTER }}'

# Resource bounds at the default limits (256 MiB streams) and the heap
# factor, in release.
test-release-limits:
    cargo test -p edifact --release --test resource_limits --test allocation_budget {{ locked }}

# Divan microbenchmarks.
bench:
    cargo bench -p edifact --bench bench_core

# The criterion smoke run CI uses on pull requests.
bench-smoke:
    cargo bench -p edifact --bench bench_criterion -- --noplot --sample-size 10

# Record the current criterion numbers under a named baseline.
bench-baseline NAME="main":
    cargo bench -p edifact --bench bench_criterion -- --noplot --sample-size 50 --warm-up-time 2 --measurement-time 8 --save-baseline {{ NAME }}

# Compare two recorded baselines; needs `cargo install critcmp --locked`.
bench-compare FROM="main" TO="pr":
    critcmp {{ FROM }} {{ TO }} --threshold 5

# ── aggregates ───────────────────────────────────────────────────────────────

# Benchmarks and the MSRV job are not included — see `ci-full`.

[doc("The CI jobs that run on this toolchain and OS.")]
ci: fmt-check clippy concepts-check feature-matrix doc doc-docsrs deny release-check fuzz fuzz-parity test-release-limits python python-sdist

# The Python package: build in place, ruff, mypy strict, stubtest, pytest. Needs uv.
python:
    bash tools/python-check.sh

# Build the Python source archive and install it alone; runs the documented examples.
python-sdist:
    bash tools/python-sdist.sh

# `ci` plus the MSRV job, coverage and the benchmark smoke run: the full
# pre-release gate.
ci-full: ci msrv coverage bench-smoke

# Line coverage of the library against the floor in scripts/coverage.sh.
coverage:
    bash scripts/coverage.sh

# ── housekeeping ─────────────────────────────────────────────────────────────

# Refresh Cargo.lock.
update:
    cargo update

# Remove build artifacts.
clean:
    cargo clean

# Report the toolchains these recipes use.
toolchains:
    @echo "default: $(rustc --version)"
    @echo "msrv:    $(rustc +{{ msrv }} --version 2>/dev/null || echo 'not installed — run: just msrv-install')"
    @echo "nightly: $(rustc +nightly --version 2>/dev/null || echo 'not installed — run: just nightly-install')"
