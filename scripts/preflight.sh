#!/bin/bash
set -euo pipefail

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
cd "$repository_root"
source scripts/toolchain-select.sh
toolchain_select --default

if [ "${1:-}" = rust-lint ]; then
    exec bash scripts/rust-lint.sh
fi

if ! command -v go >/dev/null 2>&1; then
    echo "Preflight requires Go to install actionlint; install Go and add it to PATH." >&2
    exit 1
fi

cargo_bin=${CARGO:-cargo}
./scripts/repository-check.sh
if [ "${1:-}" = --docs ]; then exit 0; fi

"$cargo_bin" fmt --all --check
"$cargo_bin" check --workspace --all-targets --locked
bash scripts/rust-lint.sh
export CARGO_BUILD_WARNINGS=deny
"$cargo_bin" test --workspace --locked
# Main specifications are the repository contract. Associated active changes are
# selected and checked separately by openspec-check.sh at the PR boundary.
./scripts/openspec-check.sh
