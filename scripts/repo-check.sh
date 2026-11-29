#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/toolchain-select.sh
toolchain_select --repository
mkdir -p target/repository-checks
rustc --edition=2024 -D warnings scripts/repo-check.rs -o target/repository-checks/repo-check
exec target/repository-checks/repo-check "$@"
