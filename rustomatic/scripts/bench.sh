#!/bin/sh
# Side-by-side benchmark of the C++ Nutrimatic find-expr and rustomatic,
# both run inside the same Linux container so they share CPU, libc, page
# cache and I/O path.
#
#   scripts/bench.sh [linux-rustomatic-binary]
#
# Needs: the reference C++ build in $NUTRIMATIC_BIN (default
# ~/src/nutrimatic/bin) and a Linux build of rustomatic (default
# /tmp/rl-target/release/rustomatic, e.g. from
#   docker run --rm -v $PWD:/src:ro -v /tmp/rl-target:/target -w /src \
#     -e CARGO_TARGET_DIR=/target rust:1-bookworm cargo build --release ).
set -e
HERE="$(cd "$(dirname "$0")" && pwd)"
BIN_DIR="${NUTRIMATIC_BIN:-$HOME/src/nutrimatic/bin}"
RUST_BIN="${1:-/tmp/rl-target/release/rustomatic}"
REPO_DIR="$(cd "$HERE/../.." && pwd)"
exec docker run --rm -i \
  -v "$BIN_DIR:/nbin:ro" \
  -v "$RUST_BIN:/rbin/rustomatic:ro" \
  -v "$REPO_DIR/data:/data:ro" \
  -v "$HERE/bench-inner.sh:/bench-inner.sh:ro" \
  ubuntu:22.04 bash /bench-inner.sh
