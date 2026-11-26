#!/usr/bin/env bash
# Parses every .pact file under the Pact corpus and every .pact/.repl file
# under the reference implementation, and fails on any file whose tree has
# an ERROR or MISSING node unless the compiler's parser rejects that file
# too. `pact fmt` is the oracle: it reports syntax errors and nothing else.
#
# Usage: scripts/check-corpus.sh [refs-dir]   (default: ../kadena-refs)
# Env:   PACT  the pact binary (default: `pact` on PATH, else the repo's
#              target/release or target/debug build)
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo="$(cd "$here/../.." && pwd)"
refs="$(cd "${1:-$repo/../kadena-refs}" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

pact="${PACT:-}"
if [ -z "$pact" ]; then
  for candidate in "$(command -v pact || true)" "$repo/target/release/pact" "$repo/target/debug/pact"; do
    if [ -n "$candidate" ] && [ -x "$candidate" ]; then
      pact="$candidate"
      break
    fi
  done
fi

cd "$here"
{
  find "$refs/pact-corpus" -name '*.pact' \( -type f -o -type l \)
  find "$refs/pact-5" -path '*/dist-newstyle' -prune -o \
    \( -name '*.pact' -o -name '*.repl' \) -type f -print
} | LC_ALL=C sort > "$work/files"

# Built here rather than through the CLI's shared cache, which is keyed by
# language name and reuses any `pact` parser newer than src/, including one
# built from another checkout of a Pact grammar.
npx tree-sitter build -o "$work/pact.so" . > /dev/null
# The CLI exits non-zero when any file has errors; its report is the result.
npx tree-sitter parse --quiet --stat --lib-path "$work/pact.so" --lang-name pact \
  --paths "$work/files" 2>/dev/null > "$work/out" || true
grep '^Total parses' "$work/out"

grep -E '\((ERROR|MISSING)' "$work/out" | cut -f1 | sed 's/ *$//' | LC_ALL=C sort -u > "$work/failed" || true

rejected=0
unexpected=0
while IFS= read -r file; do
  mode=()
  case "$file" in *.pact) ;; *) mode=(--repl) ;; esac
  if [ -n "$pact" ] && ! "$pact" fmt "${mode[@]}" < "$file" > /dev/null 2>&1; then
    rejected=$((rejected + 1))
    echo "invalid ${file#"$refs"/}"
  else
    unexpected=$((unexpected + 1))
    echo "FAIL ${file#"$refs"/}"
  fi
done < "$work/failed"

echo "with errors: $((rejected + unexpected)); rejected by the compiler's parser too: $rejected; unexpected: $unexpected"
[ -n "$pact" ] || echo "no pact binary found, so no file could be confirmed invalid"
[ "$unexpected" -eq 0 ]
