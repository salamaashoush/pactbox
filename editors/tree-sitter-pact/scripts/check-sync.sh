#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ZED_DIR="$ROOT/../zed/languages/pact"

for zed_query in "$ZED_DIR"/*.scm; do
  name="$(basename "$zed_query")"
  src_query="$ROOT/queries/$name"
  if [[ ! -f "$src_query" ]]; then
    echo "error: $zed_query has no matching query in $ROOT/queries/" >&2
    exit 1
  fi
  if ! cmp -s "$src_query" "$zed_query"; then
    echo "error: $zed_query is out of sync with $src_query" >&2
    diff -u "$src_query" "$zed_query" || true
    exit 1
  fi
done
echo "ok: all Zed Pact queries match tree-sitter-pact/queries/"
