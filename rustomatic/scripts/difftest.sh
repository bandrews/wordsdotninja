#!/bin/sh
# Differential test: run a list of queries through the reference C++
# find-expr (via Docker, see oracle.sh) and through rustomatic, and diff the
# complete outputs. Usage:
#
#   scripts/difftest.sh 12dicts [queries-file]
#
# Each line of the queries file is one expression. Output for each side is
# capped with --limit / head so unbounded searches terminate.
set -u
DICT="${1:-12dicts}"
QUERIES="${2:-$(dirname "$0")/queries.txt}"
LIMIT="${LIMIT:-2000}"
HERE="$(cd "$(dirname "$0")" && pwd)"
BIN="${RUSTOMATIC:-$HERE/../target/release/rustomatic}"
OUT="${DIFF_OUT:-/tmp/rustomatic-difftest}"
mkdir -p "$OUT"
pass=0; fail=0
while IFS= read -r q || [ -n "$q" ]; do
  case "$q" in ''|'#'*) continue;; esac
  name=$(printf '%s' "$q" | tr -c 'a-zA-Z0-9' '_')
  "$HERE/oracle.sh" find-expr "/data/$DICT.index" "$q" < /dev/null 2>&1 | grep -v '^#' | head -n "$LIMIT" > "$OUT/$name.cpp"
  "$BIN" find-expr "$HERE/../../data/$DICT.index" "$q" 2>&1 | grep -v '^#' | head -n "$LIMIT" > "$OUT/$name.rs"
  if cmp -s "$OUT/$name.cpp" "$OUT/$name.rs"; then
    pass=$((pass+1)); printf 'ok   %s (%s lines)\n' "$q" "$(wc -l < "$OUT/$name.rs" | tr -d ' ')"
  else
    fail=$((fail+1)); printf 'FAIL %s\n' "$q"; diff "$OUT/$name.cpp" "$OUT/$name.rs" | head -6
  fi
done < "$QUERIES"
echo "passed=$pass failed=$fail"
[ "$fail" -eq 0 ]
