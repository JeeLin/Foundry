#!/usr/bin/env bash
# True line-level coverage gate based on cargo-llvm-cov's text report.
#
# cargo-llvm-cov's summary counters have been observed to disagree with its own
# line-level data (LF/LH gaps with no DA:0 records, duplicate build-script test
# binaries under --all-targets). This gate therefore parses the human-visible
# text report, whose row format is `line|count|source`: every listed source line
# must have count > 0 (100% line coverage). Summary counters are ignored.
set -euo pipefail

root="${FDHUB_COV_ROOT:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)}"
cov_file="${TMPDIR:-/tmp}/foundry-cov-text-$$.txt"
cov_log="${TMPDIR:-/tmp}/foundry-cov-log-$$.txt"
trap 'rm -f "$cov_file" "$cov_log"' EXIT

cd "$root"

# CI runs this script directly with an action-installed Rust/cargo-llvm-cov,
# without mise. Locally, `mise run cov-gate` puts the pinned toolchain on PATH;
# CARGO is an optional override for unusual environments.
cargo_bin="${CARGO:-cargo}"

# Use a dedicated coverage target directory. Reusing the project `target/`
# conflicts with `mise run dev` / `cargo watch`, and stale instrumented
# artifacts can make the merged --text report emit phantom zero-count lines.
# Wiping this dedicated target first makes the gate deterministic while leaving
# the normal development build cache untouched.
# `-` rather than `:-`: an explicitly empty override is a mistake to reject,
# not a request for the default.
cov_target="${FDHUB_COV_TARGET_DIR-${TMPDIR:-/tmp}/foundry-llvm-cov-target}"
# Normalize first: trailing slashes and `..` must not slip past the prefix match.
root_real="$(realpath -m -- "$root")"
# An empty value would make realpath itself fail under `set -e`, hiding the
# guard message, so reject it before normalizing.
if [ -z "$cov_target" ]; then
  echo "cov-gate FAIL: refusing to clean an empty coverage target" >&2
  exit 2
fi
cov_target_real="$(realpath -m -- "$cov_target")"
case "$cov_target_real" in
  "/")
    echo "cov-gate FAIL: refusing to clean an empty or root coverage target" >&2
    exit 2
    ;;
esac
if [ "$cov_target_real" = "$root_real" ] || [ "${root_real#"$cov_target_real"/}" != "$root_real" ]; then
  echo "cov-gate FAIL: refusing to clean coverage target that contains the repository: $cov_target" >&2
  exit 2
fi
cov_target="$cov_target_real"
# Only ever delete a directory this script created: a marker file proves it.
# Without this, FDHUB_COV_TARGET_DIR=/tmp would pass the checks above and be
# removed wholesale.
marker=".foundry-cov-target"
if [ -d "$cov_target" ]; then
  if [ ! -f "$cov_target/$marker" ]; then
    echo "cov-gate FAIL: refusing to clean $cov_target: no $marker marker; delete it manually or pick another FDHUB_COV_TARGET_DIR" >&2
    exit 2
  fi
  rm -rf "$cov_target"
fi
mkdir -p "$cov_target"
touch "$cov_target/$marker"

if ! CARGO_TARGET_DIR="$cov_target" "$cargo_bin" llvm-cov clean --workspace >"$cov_log" 2>&1; then
  echo "cov-gate FAIL: cargo llvm-cov clean failed; log:" >&2
  tail -n 50 "$cov_log" >&2
  exit 1
fi
run_cov() {
  local label="$1"
  shift
  if ! CARGO_TARGET_DIR="$cov_target" "$cargo_bin" llvm-cov "$@" \
    --text --output-path "$cov_file" --fail-under-lines 0 >"$cov_log" 2>&1; then
    echo "cov-gate FAIL: cargo llvm-cov text report failed ($label); log:" >&2
    tail -n 50 "$cov_log" >&2
    exit 1
  fi
  python3 - "$cov_file" "$label" <<'PY'
import re
import sys
from collections import OrderedDict

path = sys.argv[1]
label = sys.argv[2]
files = OrderedDict()
current = None
# cargo-llvm-cov text rows are `line|count|source`; the source may itself
# contain `|`, so only the first two columns are parsed.
row_re = re.compile(r"^\s*(\d+)\|\s*(\d+)\|(.*)$")

with open(path, encoding="utf-8", errors="replace") as fh:
    for raw in fh:
        line = raw.rstrip("\n")
        if line.startswith("/") and line.endswith(":"):
            current = line[:-1]
            files.setdefault(current, {})
            continue
        match = row_re.match(line)
        if match and current is not None:
            ln = int(match.group(1))
            count = int(match.group(2))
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
    print(f"cov-gate FAIL: no executable lines found ({label})")
    sys.exit(1)

if uncovered:
    print(f"cov-gate FAIL: {len(uncovered)} uncovered lines ({covered}/{total} = {100.0 * covered / total:.2f}%, {label}):")
    for item in uncovered:
        print(f"  {item}")
    sys.exit(1)

print(f"cov-gate PASS ({label}): line-level text report {covered}/{total} = 100.00% (zero-count source lines = 0)")
PY
}

# The shipped binary embeds the frontend, so that configuration must be fully
# covered; the default configuration (API-only Hub) is checked separately.
run_cov "all features" --workspace --all-targets --all-features
run_cov "hub without embed-web" -p foundry-hub --all-targets --no-default-features
