#!/usr/bin/env bash
# Rust doc-test gate. Binary-only workspaces have no doctest targets; run the
# gate only when at least one library target exists.
set -eu
root="${FDHUB_CHECK_ROOT:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)}"
cd "$root"
cargo_bin="${CARGO:-cargo}"
targets="$($cargo_bin metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(sum(1 for p in json.load(sys.stdin)["packages"] for t in p["targets"] if "lib" in t["kind"] or "proc-macro" in t["kind"]))')"
if [ "$targets" -eq 0 ]; then
  echo "test-doc PASS: workspace has no library targets; no doctests to run"
  exit 0
fi
$cargo_bin test --workspace --doc
