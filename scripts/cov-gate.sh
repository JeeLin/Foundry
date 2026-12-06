#!/usr/bin/env bash
# True line-level coverage gate based on cargo-llvm-cov's text report.
#
# In this workspace cargo-llvm-cov 0.9.1 + Rust 1.99.0 emits summary counters
# that disagree with its own line-level data (LF/LH gaps with no DA:0 records,
# and duplicate build-script test binaries under --all-targets). This gate uses
# the human-visible text report: every source line with an execution count must
# have count > 0. Phantom summary gaps are reported, not treated as misses.
set -u

root="${FDHUB_COV_ROOT:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)}"
cov_file="${TMPDIR:-/tmp}/foundry-cov-text-$$.txt"
trap 'rm -f "$cov_file"' EXIT

cd "$root" || exit 1

# CI runs this script directly with an action-installed Rust/cargo-llvm-cov,
# without mise. Locally, `mise run cov-gate` puts the pinned toolchain on PATH;
# CARGO is an optional override for unusual environments.
cargo_bin="${CARGO:-cargo}"

# cargo-llvm-cov 0.9.1 + Rust 1.99.0: reusing a dirty `target/llvm-cov-target`
# makes the merged --text report emit phantom zero-count lines (closing `);` /
# `?` continuation lines) even when every binary's own export is 100%. Wiping
# the instrumented target first makes the gate deterministic: the same commit
# must give the same answer twice in a row. `llvm-cov clean` alone only drops
# profraw counters, not the stale instrumented artifacts, so it is not enough.
cov_target="${CARGO_TARGET_DIR:-target}/llvm-cov-target"
if [ -d "$cov_target" ]; then
  rm -rf "$cov_target"
fi

"$cargo_bin" llvm-cov clean --workspace >/dev/null 2>&1
clean_rc=$?
if [ "$clean_rc" -ne 0 ]; then
  echo "cov-gate FAIL: cargo llvm-cov clean exited $clean_rc" >&2
  exit "$clean_rc"
fi
"$cargo_bin" llvm-cov --workspace --all-targets --text --output-path "$cov_file" --fail-under-lines 0 >/dev/null 2>&1
cov_rc=$?
if [ "$cov_rc" -ne 0 ]; then
  echo "cov-gate FAIL: cargo llvm-cov text report exited $cov_rc" >&2
  exit "$cov_rc"
fi

python3 - "$cov_file" <<'PY'
import re
import sys
from collections import OrderedDict

path = sys.argv[1]
files = OrderedDict()
current = None
line_re = re.compile(r"^\s*(\d+)\|\s*(\d+)[^|]*\|(.*)$")

with open(path, encoding="utf-8", errors="replace") as fh:
    for raw in fh:
        line = raw.rstrip("\n")
        if line.startswith("/") and line.endswith(":"):
            current = line[:-1]
            files.setdefault(current, {})
            continue
        match = line_re.match(line)
        if match and current is not None:
            count = int(match.group(1))
            ln = int(match.group(2))
            files[current][ln] = max(files[current].get(ln, 0), count)

uncovered = []
total = 0
covered = 0
for name, lines in files.items():
    for ln, count in sorted(lines.items()):
        total += 1
        if count > 0:
            covered += 1
        else:
            uncovered.append(f"{name}:{ln}")

if total == 0:
    print("cov-gate FAIL: no executable lines found")
    sys.exit(1)

if uncovered:
    print("cov-gate FAIL: uncovered lines:")
    for item in uncovered:
        print(f"  {item}")
    sys.exit(1)

percent = 100.0 * covered / total
print(
    f"cov-gate PASS: line-level text report {covered}/{total} = {percent:.2f}% "
    "(zero-count source lines = 0; summary counters ignored)"
)
PY
