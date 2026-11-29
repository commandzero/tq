---
type: Playbook
title: "Releasing tq"
description: "Prepare, validate, package, and publish a coordinated tq release."
generated: { by: codex/gpt-6.2-sol, at: 2026-11-29T07:48:04Z }
---

# Releasing tq

All 4 public crates release together. The workspace manifest is the version
source. Use `v<version>` tags and preserve existing tags and published bytes.
The internal test-support crate is never published.

The November 28 audit found that 0.5.1 appears in the changelog and workspace
manifests without a corresponding GitHub tag or release. The latest published
GitHub release in that audit was v0.5.0. Treat 0.5.1 as pending release review.

## Prepare a release PR

1. Choose the version from the public CLI, format, and library changes.
   Before 1.0, incompatible changes use the next minor version.
2. Update the workspace version and all versioned tq path dependencies together.
   Refresh Cargo.lock and create a dated changelog section from Unreleased.
   Update comparison links and leave a fresh Unreleased section.
   Select the canonical production source epoch in `scripts/release-build-env.sh`
   before native capture; keep it fixed through metadata-only review commits.
3. Record compatibility changes, Rust minimum changes, and upgrade actions.
   Follow the [changelog policy](changelog-policy.md).
4. Pass the [contributor checks](contributor-checks.md), including this PR's
   OpenSpec completion check. Review and merge the release PR before tagging.
5. Create the version tag on the reviewed release commit. Preserve existing tags
   except for explicitly authorized unpublished recovery as described below.

## Validate native archives before publication

Run the Release candidate checks workflow with the reviewed tag.
The workflow builds each target natively and retains verified archives as
workflow artifacts. It does not publish a GitHub release or registry package.

| Candidate target | GitHub runner | Local host |
| --- | --- | --- |
| aarch64-apple-darwin | macos-15 | Sideswipe |
| x86_64-unknown-linux-gnu | ubuntu-24.04 | Ironhide, with Ubuntu 24.04 for the matching glibc baseline |
| aarch64-unknown-linux-gnu | ubuntu-24.04-arm | Ubuntu 24.04 arm64 in Sideswipe's arm64 VM |

This is the candidate validation matrix, not evidence that a given tag has
passed. Do not advertise a target until that release's run succeeds.
The reusable native contract workflow retains main's reviewed jq provisioning,
shell invocation tests, native math regressions, and explicit reviewed-completion
manual gate on Linux x86_64 and macOS ARM64. It runs against the candidate tag
before publication. Windows execution remains deferred; its source tests remain
in the repository. Windows, Intel macOS, and musl archives have no recipe here.
Record measured OS/ABI minimums before promising older-host compatibility.
Ubuntu build success alone does not establish compatibility with older glibc.

### Review the manual acceptance scope before tagging

`./scripts/campaign-run.sh compatibility strict` remains an independent exact
audit: every jq difference fails, including reviewed exceptions. The separate
`./scripts/campaign-run.sh compatibility completion` command selects
`tests/compatibility/reviews/release-v<workspace-version>/disparities-<native-target>.toon`.
Missing version/target files, unapproved differences, stale fingerprints or
executable/library identities, changed raw observations, skipped cases, crashes,
timeouts, and coverage regressions fail closed. Other targets cannot inherit
these approvals.

Approve only individually investigated safe-library limitations or separately
reviewed native presentation/internal-diagnostic exceptions. Correct safely
reproducible implementation defects instead of approving them. Preserve
underlying values, result order/count, framing, required stderr, status, all
303 protected baseline contracts, and the complete 952-case inventory.
Do not normalize captures, introduce blanket numeric/ANSI tolerances, regenerate
approvals during CI, or describe exceptions as exact jq matches.

Record fresh native source/run provenance, exact identities and observations,
causes, practical impact, regression coverage, and reconsideration conditions in
the versioned review files and [manual coverage report](tests/jq-manual/coverage.md).
The release workflow must use the same native host classes, explicit native
Cargo target, and default-feature release profile as the archive recipes.
A completion pass does not replace the complete native archive matrix,
registry dry runs, consumer installation checks, or OpenSpec/review completion.

The compiler is pinned in `rust-toolchain.toml`; do not update it between native
capture and publication. A compiler update requires fresh native evidence and
review, not a hash-only approval refresh. Native archive jobs provision Go for
installing actionlint, and preflight reports a missing Go executable directly.
Install its `llvm-tools-preview` component as well: release stripping must use
the complete reviewed LLVM toolset, not a partially installed compiler.

Timestamp-bearing native dependencies use the shared release build environment.
Mimalloc embeds C compilation date/time in reachable diagnostics, so release
entry points and the native workflow export the same `SOURCE_DATE_EPOCH` before
any bootstrap or candidate compilation. This denotes the reviewed source epoch,
not the actual build/run time or a changing HEAD timestamp.
The accompanying reserved CFLAGS epoch key is required: cc forwards the epoch
but does not track it, so the key invalidates warm allocator caches when the
policy changes. Preserve the key, do not override it, and use a fresh environment
if an inherited key conflicts. Independent clean native-profile builds must
produce identical executable digests before approvals are frozen.

To reproduce one native job, use a clean checkout of the tag:

```sh
./scripts/release-package.sh v0.5.0
```

The version above is an example, not a release claim.
The script checks tag/HEAD identity, all package versions, and the dated
changelog section. It runs preflight and platform contracts before a locked
release build. It then extracts the archive and checks the executable version,
license file, and a JSON query result.

Archives use `tq-v<version>-<rust-target-triple>.tar.gz`.
Each archive has `tq`, `LICENSE`, and `release.txt` at its root.
The packaging script copies the repository's `LICENCE.md` to the existing
archive entry `LICENSE`. The four public Cargo packages keep their own
`LICENSE` entries listed in their manifests. Keep their text identical to
`LICENCE.md`. The vendored TOON fixture retains its upstream `LICENSE` and
manifest path.
The metadata records tag, commit, compiler, source-date epoch, default features, target, and host.
A `.sha256` sidecar records the digest and archive basename, without a builder
path. Existing outputs cause failure rather than replacement.

Before tagging, exercise the archive boundaries with a locally built candidate:

```sh
cargo build --release --locked -p tq-cli --bin tq
TQ_PACKAGE_SMOKE_BINARY="$PWD/target/release/tq" ./scripts/release-package-test.sh
```

This disposable 0.5.0 fixture packages the real executable and license, checks
the extracted version/query/checksum, and tests invalid identities and
non-clobbering publication. Compiler/preflight steps remain fixture shims;
this smoke does not replace native release checks or authorize a release.
Its temporary fixture tags do not tag the product repository.

For an unpublished candidate, use a disposable local clone of the exact
reviewed commit. A fixture tag in that clone can exercise the native recipe
without tagging the product checkout or triggering GitHub. Extract and run the
archive in the matching userspace. Also smoke-test a source install with the
pinned compiler and a disposable installation root:

```bash
source scripts/toolchain-select.sh
toolchain_select --default
install_root=$(mktemp -d)
cargo install --locked --path crates/tq-cli --bin tq --root "$install_root"
"$install_root/bin/tq" --version
printf '{"answer":42}\n' | "$install_root/bin/tq" -i json -o json -c '.answer'
```

Run the registry and Homebrew consumer checks below when the corresponding
candidate packages and bottles are available. GitHub artifact uploads and
release publication require their hosted steps and review.

Download each workflow artifact and verify its sidecar with `shasum -a 256 -c`.
For each manual target, also extract `tq` and compare its executable SHA-256
with that version/target's reviewed identity; a mismatch blocks publication
and requires source/profile/identity reconciliation, not a digest-only update.
Collect the complete verified matrix before creating a draft GitHub release.
Use the curated changelog section as its notes. Mark prereleases explicitly.

## Run the native release contracts locally

In a clean checkout of the candidate, install the pinned Rust toolchain and
its components. Set `TQ_REFERENCE_JQ_URL` and `TQ_REFERENCE_JQ_SHA256` to the
reviewed pair for the native host in
`.github/workflows/regex-date-platform.yml`. Use a private target directory in
the checkout and record any reviewed reference override with the evidence.

```bash
(
    set -euo pipefail
    source scripts/toolchain-select.sh
    toolchain_select --default
    rustc -vV
    export CARGO_BUILD_TARGET
    CARGO_BUILD_TARGET=$(rustc -vV | sed -n 's/^host: //p')
    test -n "$CARGO_BUILD_TARGET"
    source scripts/release-build-env.sh
    cargo test --locked -p tq-core regex_date_platform_release_host_contract
    cargo test --locked -p tq-cli ambient
    cargo test --locked -p tq-cli --test platform_shell
    cargo test --locked -p tq-core --test math_compat
    unset TQ_JQ TQ_REFERENCE_JQ
    TQ_JQ=$(./scripts/reference-jq-provision.sh)
    export TQ_JQ
    cargo install --locked --path crates/tq-cli --bin tq \
        --target "$CARGO_BUILD_TARGET" --root "$PWD/target/tq-host"
    export TQ_HOST_TQ="$PWD/target/tq-host/bin/tq"
    "$TQ_HOST_TQ" --version
    ./scripts/campaign-run.sh compatibility completion
    cargo test --release --locked -p tq-test-support --test campaign_scripts
)
```

Retain the local reports in `target/compatibility/`. GitHub uploads these as
workflow artifacts. A release version without reviewed target-specific
disparity files still needs a fresh compatibility campaign and review.
Smokescreen can run the Windows ambient and platform-shell tests with native
MSVC Rust. That coverage is separate from the Linux and macOS release contracts.

## Publish packages and install checks

Publish in this dependency order:

```sh
cargo publish --locked -p tq-core
cargo publish --locked -p tq-toon
cargo publish --locked -p tq-formats
cargo publish --locked -p tq-cli
```

Run each command's `--dry-run` first. Later crates can require the newly
published dependency versions to be visible in the registry before their dry
runs succeed. Do not use `--no-verify` to bypass package verification.

After each publication, confirm the registry version before proceeding.
After tq-cli publishes, test the consumer installation in a temporary root:

```sh
install_root=$(mktemp -d)
cargo install tq-cli --version '=0.5.0' --locked --root "$install_root"
"$install_root/bin/tq" --version
printf '{"answer":42}\n' | "$install_root/bin/tq" -i json -o json -c '.answer'
```

Replace the example version with the selected version. Require output `42`.
Publish the draft GitHub release only after the complete matrix and registry
installation checks pass. Update any Homebrew consumer through a reviewed tap
PR after verifying archive hashes, layout, and installation on its supported hosts.

### Complete the Homebrew bottle release

The Homebrew formula is part of the coordinated release. Do not declare the
release complete or promote a source-only formula while bottles are absent.
Do not remove bottle metadata or leave stale metadata for a newly promoted
formula version. A source-build fallback is not a substitute for bottles.

Before promoting the updated tap formula or declaring the release complete,
build, publish, and verify a matching bottle for every supported bottle target:

| Bottle target | Native workflow runner |
|---|---|
| macOS ARM64 | `macos-15` |
| Linux x86_64 | `ubuntu-24.04` |
| Linux ARM64 | `ubuntu-24.04-arm` |

Use the tap's `.github/workflows/tq-bottles.yml` native build workflow for these
targets, then publish all verified bottle tarballs to the tap's `bottles` GitHub
release without replacing existing published bytes. Update formula bottle metadata
to the published bottle URLs and checksums in a reviewed tap change. Then pass
`.github/workflows/bottle-install.yml`, the pull-request bottle-pour guard:
this must install the actual published bottle on each supported runner, not
build from source or validate a product archive. A successful build alone,
workflow artifact, checksum, or formula syntax check is not bottle-pour evidence.
Keep existing published bottle bytes immutable; never overwrite a published
artifact with different bytes. If a replacement is needed, use a new immutable
artifact location and update metadata through review.

Intel macOS remains a supported source-install fallback when no bottle target is
available; do not claim a bottle for it. This exception does not permit deferring
any supported bottle target. The release completion record must include the
successful native bottle publication and real bottle-pour guard runs, together
with the reviewed formula metadata update.

## Recover a partial failure

If a crate already published successfully, verify its version and continue at the
first unpublished dependent crate. Never attempt to replace the registry version.
After any crate or release binary has been published, a source correction needs
a new version and release PR. Before the first publication, release-environment
corrections may retain the selected version. Moving an existing unpublished tag
still requires explicit maintainer authorization and complete revalidation.

For a validation-tooling failure, prefer preserving the source tag and running a
reviewed maintenance workflow ref with that tag as its checkout input. The native
workflows select Rust 1.99.0 explicitly, including its executable directory, so
an older tag's floating Rust channel cannot override the reviewed compiler.
The archive workflow also exports `RUSTUP_TOOLCHAIN` for the packaging script
and its nested preflight.
Record the workflow revision, source tag/commit, and successful run with release
evidence. This does not permit source changes, approval refreshes, or skipped gates.

If a build or upload fails, keep the GitHub release in draft. Retain successful
artifacts and diagnostics. Compare existing hashes before retrying an upload;
accept identical bytes or fail on a differing artifact. Do not use `--clobber`.
Coordinate future archive/tag naming changes with tap URL builders and installers
in the same release plan. Preserve historical tags and downloads.
