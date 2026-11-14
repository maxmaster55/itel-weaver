#!/usr/bin/env bash
# wapp-build.sh NAME [OUT.wasm]: build os/linux/wapps/src/NAME for
# wasm32-unknown-unknown (release, size-optimised) and copy it to OUT
# (default os/linux/wapps/build/NAME.wasm). The last line printed is the path.
# Needs cargo and the wasm32-unknown-unknown target
# (rustup target add wasm32-unknown-unknown). No network: the SDK is vendored.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
name=${1:?usage: wapp-build.sh NAME [OUT.wasm]}
dir=$root/os/linux/wapps/src/$name
[ -f "$dir/Cargo.toml" ] || { echo "no app at $dir (scripts/wapp-new.sh $name)"; exit 1; }
out=${2:-$root/os/linux/wapps/build/$name.wasm}
target=${CARGO_TARGET_DIR:-$dir/target}
(cd "$dir" && CARGO_TARGET_DIR=$target cargo build --release --target wasm32-unknown-unknown --quiet)
crate=$(sed -n 's/^name = "\(.*\)"/\1/p' "$dir/Cargo.toml" | head -1)
wasm=$target/wasm32-unknown-unknown/release/${crate//-/_}.wasm
mkdir -p "$(dirname "$out")"
cp "$wasm" "$out"
[ "$(head -c4 "$out" | od -An -tx1 | tr -d ' ')" = 0061736d ] || { echo "not a wasm module: $out"; exit 1; }
echo "$(stat -c%s "$out") bytes"
echo "$out"
