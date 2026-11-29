#!/bin/bash
# Exercise packaging boundaries in a disposable repository with a fake compiler.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
real_binary=${TQ_PACKAGE_SMOKE_BINARY:-}
unset TQ_PACKAGE_SMOKE_BINARY
fixture=$(mktemp -d "${TMPDIR:-/tmp}/tq-package-test.XXXXXX")
trap 'rm -rf "$fixture"' EXIT
mkdir -p "$fixture/repo/scripts" "$fixture/bin"
cp "$root/scripts/release-package.sh" "$fixture/repo/scripts/"
cp "$root/scripts/release-build-env.sh" "$fixture/repo/scripts/"
cp "$root/scripts/toolchain-select.sh" "$fixture/repo/scripts/"
printf '[toolchain]\nchannel = "fixture-tag"\n' > "$fixture/repo/rust-toolchain.toml"
cat > "$fixture/repo/scripts/preflight.sh" <<'MOCK'
#!/bin/bash
set -euo pipefail
source scripts/toolchain-select.sh
toolchain_select --default
[[ $RUSTUP_TOOLCHAIN == "$EXPECTED_TOOLCHAIN" ]]
MOCK
cp "$root/LICENCE.md" "$fixture/repo/LICENCE.md"
printf '## [0.5.0] - 2026-10-06\n' > "$fixture/repo/CHANGELOG.md"
printf '/target/\n' > "$fixture/repo/.gitignore"
cat > "$fixture/bin/cargo" <<'MOCK'
#!/bin/bash
set -euo pipefail
case "$1" in
    pkgid) printf 'path+file:///fixture/crate#%s\n' "${PACKAGE_VERSION:-0.5.0}" ;;
    test) exit 0 ;;
    build)
        mkdir -p target/aarch64-apple-darwin/release
        if [[ -n ${TQ_PACKAGE_SMOKE_BINARY:-} ]]; then
            cp "$TQ_PACKAGE_SMOKE_BINARY" target/aarch64-apple-darwin/release/tq
            exit 0
        fi
        cat > target/aarch64-apple-darwin/release/tq <<'BINARY'
#!/bin/bash
if [[ ${1:-} == --version ]]; then
    echo "tq ${BINARY_VERSION:-0.5.0}"
else
    echo "${QUERY_RESULT:-42}"
fi
BINARY
        chmod +x target/aarch64-apple-darwin/release/tq
        ;;
    *) exit 1 ;;
esac
MOCK
printf '#!/bin/bash\nprintf "host: aarch64-apple-darwin\\n"\n' > "$fixture/bin/rustc"
cat > "$fixture/bin/rustup" <<'MOCK'
#!/bin/bash
set -eu
[[ $1 == which && $2 == --toolchain && $3 == "$EXPECTED_TOOLCHAIN" && $4 == cargo ]]
printf '%s/cargo\n' "${0%/*}"
MOCK
printf '#!/bin/bash\necho "fixture OS"\n' > "$fixture/bin/sw_vers"
chmod +x "$fixture/bin/"* "$fixture/repo/scripts/"*.sh
export PATH="$fixture/bin:$PATH"
unset RUSTUP_TOOLCHAIN
export EXPECTED_TOOLCHAIN=fixture-tag
cd "$fixture/repo"
git init -q
git config user.name 'Release fixture'
git config user.email 'fixture@example.invalid'
git add .
git -c commit.gpgsign=false commit -qm fixture
git -c tag.gpgsign=false tag v0.5.0

expect_failure() {
    if "$@" > "$fixture/output" 2>&1; then
        echo "Expected release packaging to reject: $*" >&2
        cat "$fixture/output" >&2
        exit 1
    fi
}

expect_failure ./scripts/release-package.sh not-a-version
expect_failure ./scripts/release-package.sh v0.5.0-rc.01
expect_failure ./scripts/release-package.sh v0.5.0-rc.
expect_failure ./scripts/release-package.sh v0.6.0
expect_failure env PACKAGE_VERSION=0.3.0 ./scripts/release-package.sh v0.5.0
printf 'dirty\n' >> LICENCE.md
expect_failure ./scripts/release-package.sh v0.5.0
git restore LICENCE.md
expect_failure env BINARY_VERSION=0.3.0 ./scripts/release-package.sh v0.5.0
[[ -z $(ls -A target/release-artifacts) ]]
expect_failure env QUERY_RESULT=wrong ./scripts/release-package.sh v0.5.0
[[ -z $(ls -A target/release-artifacts) ]]
(
    source scripts/toolchain-select.sh
    toolchain_select --default
    [[ $RUSTUP_TOOLCHAIN == fixture-tag ]]
)
env RUSTUP_TOOLCHAIN=1.99.0 EXPECTED_TOOLCHAIN=1.99.0 \
    TQ_PACKAGE_SMOKE_BINARY="$real_binary" ./scripts/release-package.sh v0.5.0
archive=target/release-artifacts/tq-v0.5.0-aarch64-apple-darwin.tar.gz
before=$(shasum -a 256 "$archive")
expect_failure ./scripts/release-package.sh v0.5.0
[[ $(shasum -a 256 "$archive") == "$before" ]]
[[ $(tar -tzf "$archive") == $'tq\nLICENSE\nrelease.txt' ]]
tar -xOf "$archive" LICENSE | cmp - LICENCE.md
echo "Release package checks pass."
for invalid_date in abcd-ef-gh 2026-XX-06 2026-09-XX; do
    printf '## [0.5.0] - %s\n' "$invalid_date" > CHANGELOG.md
    git add CHANGELOG.md
    git -c commit.gpgsign=false commit -qm 'Malformed date fixture'
    git -c tag.gpgsign=false tag -f v0.5.0
    expect_failure ./scripts/release-package.sh v0.5.0
    if ! rg -q 'Add the dated 0.5.0 changelog section' "$fixture/output"; then
        cat "$fixture/output" >&2
        exit 1
    fi
done
echo "Malformed release dates rejected."
