#!/bin/bash
set -euo pipefail

repository_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
cd "$repository_root"
source scripts/toolchain-select.sh
toolchain_select --repository
cargo_bin=${CARGO:-cargo}

# Criterion's test mode runs each case once, including its correctness oracle.
# cargo bench uses the optimized bench profile even with --test.
"$cargo_bin" bench --locked --bench event_stream \
    -p tq-core -p tq-toon -p tq-formats -p tq-cli -- --test
