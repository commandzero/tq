#!/bin/bash
# Source this helper from the repository root before invoking Rust tools.
toolchain_select() {
    local toolchain="${1:?Pass --default or a Rust toolchain version.}" cargo_path
    if [[ $toolchain == --default ]]; then
        toolchain=${RUSTUP_TOOLCHAIN:-}
        if [[ -z $toolchain ]]; then
            toolchain=$(awk -F '"' '/^channel =/ {print $2}' rust-toolchain.toml) || return
        fi
    fi
    if [[ -z $toolchain ]]; then
        echo "Missing Rust toolchain channel in rust-toolchain.toml." >&2
        return 1
    fi
    cargo_path=$(rustup which --toolchain "$toolchain" cargo) || return
    export PATH="${cargo_path%/*}:$PATH"
    export RUSTUP_TOOLCHAIN="$toolchain"
}
