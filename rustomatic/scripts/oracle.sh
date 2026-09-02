#!/bin/sh
# Run one of the reference C++ Nutrimatic tools (Linux aarch64 build) inside
# Docker so its output can be diffed against rustomatic.
#
#   scripts/oracle.sh find-expr /data/12dicts.index '<listen>'
#
# Paths under the repo's data/ directory are visible as /data/... inside the
# container. Override the binary directory with NUTRIMATIC_BIN.
set -e
BIN_DIR="${NUTRIMATIC_BIN:-$HOME/src/nutrimatic/bin}"
REPO_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
TOOL="$1"; shift
exec docker run --rm -i \
  -v "$BIN_DIR:/nbin:ro" \
  -v "$REPO_DIR/data:/data:ro" \
  -v "${ORACLE_TMP:-/tmp}:/tmp" \
  ubuntu:22.04 "/nbin/$TOOL" "$@"
