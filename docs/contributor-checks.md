---
type: Policy
title: "Contributor checks"
description: "Local validation, OpenSpec completion, and required PR checks."
generated: { by: codex/gpt-6.2-sol, at: 2026-11-29T07:48:04Z }
---

# Contributor checks

Run `./scripts/preflight.sh` before submitting executable changes.
For documentation-only changes, use `./scripts/preflight.sh --docs`.
Both commands validate the complete documentation bundle and repository tooling.
The full command also checks Rust formatting, compilation, Clippy, tests,
compile-fail doctests, and the main OpenSpec specifications.
Run `./scripts/microbench-smoke.sh` when changing the Criterion cases or their
instrumented paths, or when checking an optimized build for release.

## Install the pinned tools

The compiler is pinned to Rust 1.99.0 in `rust-toolchain.toml` so native release
builds reproduce the reviewed executable identities. Install it with
`rustup toolchain install 1.99.0`. Install rustup, Node.js 22 or newer, Go,
and ShellCheck, then run from the repository root. Preflight checks for Go
before running validation:

```bash
source scripts/toolchain-select.sh
toolchain_select --default
source scripts/tools-versions.sh
cargo install okf --version "$OKF_VERSION" --locked --root target/tools
npm install --global "@fission-ai/openspec@$OPENSPEC_VERSION"
GOBIN="$PWD/target/tools/bin" go install "github.com/rhysd/actionlint/cmd/actionlint@v$ACTIONLINT_VERSION"
```

The preflight, scope, benchmark smoke, and release archive entry points use
`rust-toolchain.toml` by default and honor an explicit `RUSTUP_TOOLCHAIN`.
They resolve the selected toolchain's bin directory with rustup and put it first
on PATH, keeping standalone Homebrew Rust tools from mixing with it.
To confirm the active compiler and reproduce the hosted minimum-Rust lane:

```bash
rustup toolchain install 1.95.0 --profile minimal
(
    source scripts/toolchain-select.sh
    toolchain_select 1.95.0
    rustc --version
    cargo check --workspace --all-targets --locked
)
```

The Bash scripts support Bash 3.2 and require ripgrep for filename scans.
The dependency-free Rust repository checker handles Git-scoped association,
artifact preservation, and requirement comparison, not Markdown or task parsing.
Tool versions live in `scripts/tools-versions.sh`; update local and CI usage together.

OKF 0.2.7 provides bundle conformance, index and cross-link validation, including
section anchors. Its lint command provides document hygiene checks. The shared
docs check uses both. `okf links --broken --check` also reports non-concept assets
such as the existing traceability TSV, so it is not an unconditional gate here.
The filename check supplements OKF with the team's lowercase kebab-case rule
for all docs files and test Markdown, including hidden and ignored files.
No general Markdown parser runs alongside OKF.

## OpenSpec completion

The OpenSpec gate derives associated change IDs from committed paths changed
between the target merge base and the PR head. It checks active changes,
archives, and main-spec edits from that diff. It does not parse PR descriptions.

Check out the PR head and run against its target branch:

```sh
./scripts/openspec-check.sh origin/main HEAD
```

The checker uses the merge base, examines both sides of renames, and checks
committed state. Unrelated active changes do not block the PR.
Every changed main-spec file must have a corresponding delta in an associated
archive. Direct edits cannot bypass archival by declaring `none`. New main specs
must exist at the PR head; an unapplied ADDED delta is not synchronization.
Every selected change must leave the active directory and retain its artifacts
in one date-prefixed archive, including active artifacts committed during the PR
but absent from its final diff. Archived tasks must pass OpenSpec's native check.
The script exports only selected, committed task files to a temporary OpenSpec
root and runs `openspec validate --archived` there. Version 1.11.0 checks every
archive in its working directory, so this isolation keeps unrelated historical
findings outside the PR gate. It preserves native task semantics and diagnostics.

Added and modified requirements must match the main specification, including
scenario bodies, after whitespace normalization. Removed requirements must be
absent. Renames must remove the old name and supply the new name. A renamed
requirement with changed behavior must also have a MODIFIED requirement under
its new name. Unsupported delta syntax fails with a diagnostic.

A change with no specification deltas must include `no-spec-deltas.md` in its
archive. Explain why no product requirement changes. The PR reviewer must
approve that explanation. The checker does not claim to automate this judgment.

The command also runs strict main-spec validation with the pinned OpenSpec CLI.
It never synchronizes or archives on the contributor's behalf.

## GitHub enforcement

The `Repository preflight` job uses read-only permissions and cancels superseded
runs. PRs use the committed base/head diff. Forward pushes on `main` use the
previous tip and new head. Manual runs and pushes without a usable ancestor use
full code validation. Workflow and validator changes take the code path. PR edits
retain validation because GitHub uses the same event for base-branch changes and
metadata changes. The OpenSpec completion step runs for both PR scopes.

| Hosted job | Safe local equivalent |
| --- | --- |
| `preflight.yml` · `Repository preflight` | On Ironhide, run `./scripts/repo-check.sh scope BASE HEAD`, then the selected preflight command. For a PR, also run `./scripts/openspec-check.sh BASE HEAD` at the committed head. For code scope use the Rust 1.95.0 check above. Sideswipe can run these commands as a native macOS check. |
| `regex-date-platform.yml` · `release-host-contract` and `release-check.yml` · `native-contract` | Run the [native release contracts](releasing.md#run-the-native-release-contracts-locally) on Ironhide Linux x86-64 and Sideswipe macOS arm64. |
| `release-check.yml` · `native` | Run [native archive validation](releasing.md#validate-native-archives-before-publication) in a clean, disposable tag checkout for each target. |

The November 28 audit found a Copilot rule with review on push and no required
checks on `main`. After this workflow lands and records a successful PR run, a
maintainer should open GitHub **Settings → Rules → Rulesets** and add an active
branch ruleset for `main` or extend the existing one. Require changes through a
PR with at least one approving review, require the GitHub Actions
`Repository preflight` status check, and enable the option to require the
branch to be up to date before merging. Retain existing rules and bypass
settings, then verify the rule on an open PR. This is a separate GitHub
administration step. [Required status checks](https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/troubleshooting-required-status-checks)

Both Dependabot ecosystems check weekly. Candidate dependency changes can be
tested with the same preflight in a disposable checkout. GitHub handles review
requests, update PR creation, check reporting, cache service, and retention of
workflow artifacts.
