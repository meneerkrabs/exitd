#!/usr/bin/env bash
# Test, package and build exitd into $OUT from a clean checkout of one commit.
set -euo pipefail
: "${OUT:?set OUT to an output directory}"
mkdir -p "$OUT"
cargo test --locked
cargo package --locked
cargo build --release --locked
cp target/package/*.crate target/release/exitd "$OUT/"
rustc -Vv > "$OUT/toolchain.txt"
cd "$OUT"
rm -f SHA256SUMS
if command -v sha256sum >/dev/null; then
	sha256sum -- * > SHA256SUMS
else
	shasum -a 256 -- * > SHA256SUMS
fi
