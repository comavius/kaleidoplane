#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."

target=wasm32-wasip1
compiler="${RUSTC:-rustc}"
target_libdir="$("$compiler" --print target-libdir --target "$target")"
shopt -s nullglob
standard_library=("$target_libdir"/libcore-*.rlib)
if (( ${#standard_library[@]} == 0 )); then
    echo "The selected Rust compiler ($compiler) lacks $target." >&2
    echo "Install the target in a Rust toolchain and set RUSTC to its rustc. See crates/kaleido_plugin_wasm/README.md." >&2
    exit 1
fi

bash examples/bevy_wasm/prepare-wasi.sh
cargo --config examples/bevy_wasm/target/wasi-patches.toml build \
    -p bevy_wasm --target "$target" --release --target-dir target/bevy-wasi "$@"
