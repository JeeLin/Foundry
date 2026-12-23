#!/usr/bin/env bash
# Foundry repository gates:
#   C1 dependency sources are centralized in the workspace root Cargo.toml
#   C2 no forbidden patterns in production Rust code
#   C4 bun-only frontend scripts
set -euo pipefail

root="${FDHUB_CHECK_ROOT:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)}"
failed=0

rust_roots() {
  local repo_root="$1"
  local d
  for d in apps crates; do
    if [ -d "$repo_root/$d" ]; then
      printf '%s\n' "$repo_root/$d"
    fi
  done
}

check_c1() {
  local repo_root="$1"
  local roots hits
  mapfile -t roots < <(rust_roots "$repo_root")
  if [ "${#roots[@]}" -eq 0 ]; then
    printf 'C1 FAIL: no Rust crate directories found under apps/ or crates/\n'
    return 1
  fi
  if ! hits="$(find "${roots[@]}" -type f -name Cargo.toml -print | sort | while IFS= read -r f; do
    awk '
      /^[[:space:]]*\[/ {
        section = $0
        is_dep = (section ~ /(^|\.|\[)(dev-|build-)?dependencies(\]|\.)/)
        next
      }
      is_dep {
        probe = $0
        sub(/#.*/, "", probe)
        if (probe ~ /^[[:space:]]*$/) next
        if (probe ~ /(^|[^A-Za-z0-9_-])(version|git|path|source)[[:space:]]*=/ ||
            probe ~ /^[[:space:]]*[A-Za-z0-9_.-]+[[:space:]]*=[[:space:]]*"/) {
          print FILENAME ":" FNR ":" $0
        }
      }
    ' "$f"
  done)"; then
    printf 'C1 FAIL: dependency scan errored\n'
    return 1
  fi
  if [ -n "$hits" ]; then
    printf 'C1 FAIL: child crates declare direct dependency sources:\n%s\n' "$hits"
    return 1
  fi
  printf 'C1 PASS: no version/git/path/source in apps/** or crates/** Cargo.toml dependency sections\n'
}

check_c2() {
  local repo_root="$1"
  local roots hits
  mapfile -t roots < <(rust_roots "$repo_root")
  if [ "${#roots[@]}" -eq 0 ]; then
    printf 'C2 FAIL: no Rust crate directories found under apps/ or crates/\n'
    return 1
  fi
  if ! hits="$(find "${roots[@]}" -type f -name '*.rs' -print | sort | while IFS= read -r f; do
    awk '
      # Count braces in code only: drop string literals, attributes and comments.
      function code_braces(line, a, i, ch, d) {
        a = line
        gsub(/\"([^\"\\]|\\.)*\"/, "", a)
        while (match(a, /#\[[^]]*\]/)) {
          a = substr(a, 1, RSTART - 1) substr(a, RSTART + RLENGTH)
        }
        sub(/\/\/.*/, "", a)
        d = 0
        for (i = 1; i <= length(a); i++) {
          ch = substr(a, i, 1)
          if (ch == "{") d++
          else if (ch == "}") d--
        }
        return d
      }
      # A cfg(test) item is complete once its code ends a statement or a block.
      function item_done(line, a) {
        a = line
        gsub(/\"([^\"\\]|\\.)*\"/, "", a)
        sub(/\/\/.*/, "", a)
        return a ~ /;[[:space:]]*$/ || a ~ /}[[:space:]]*$/
      }
      BEGIN { skip_depth = 0; skip_pending = 0 }
      {
        if (skip_depth > 0) {
          skip_depth += code_braces($0)
          if (skip_depth <= 0) skip_depth = 0
          next
        }
        if (skip_pending) {
          d = code_braces($0)
          if (d > 0) { skip_depth = d; skip_pending = 0 }
          else if (d < 0) skip_pending = 0
          else if (item_done($0)) skip_pending = 0
          next
        }
        if ($0 ~ /^[[:space:]]*#\[cfg\(test\)\]/) {
          rest = $0
          sub(/^[[:space:]]*#\[cfg\(test\)\]/, "", rest)
          d = code_braces(rest)
          if (d > 0) skip_depth = d
          else if (!item_done(rest)) skip_pending = 1
          next
        }
        if ($0 ~ /^[[:space:]]*mod[[:space:]]+tests[[:space:]]*;/) next
        probe = $0
        gsub(/\"([^\"\\]|\\.)*\"/, "\"\"", probe)
        while (match(probe, /#\[[^]]*\]/)) {
          probe = substr(probe, 1, RSTART - 1) substr(probe, RSTART + RLENGTH)
        }
        sub(/\/\/.*/, "", probe)
        if (probe ~ /(unwrap\(|expect\(|panic!|panic\(|todo!|unimplemented!|let[[:space:]]+_[[:space:]]*=|["0-9A-Za-z_)\]]\[[^]]+\])/) {
          print FILENAME ":" FNR ":" $0
        }
      }
    ' "$f"
  done)"; then
    printf 'C2 FAIL: production pattern scan errored\n'
    return 1
  fi
  if [ -n "$hits" ]; then
    printf 'C2 FAIL: forbidden production patterns:\n%s\n' "$hits"
    return 1
  fi
  printf 'C2 PASS: no forbidden pattern in production Rust code\n'
}

check_c4() {
  local repo_root="$1"
  local package_json="$repo_root/packages/web/package.json"
  if [ ! -f "$package_json" ]; then
    printf 'C4 FAIL: packages/web/package.json missing\n'
    return 1
  fi
  if grep -Eq '(npm|npx|yarn|pnpm)[[:space:]]' "$package_json"; then
    printf 'C4 FAIL: frontend scripts must use bun instead of npm/npx/yarn/pnpm\n'
    return 1
  fi
  printf 'C4 PASS: frontend scripts use bun only\n'
}

for gate in check_c1 check_c2 check_c4; do
  if "$gate" "$root"; then
    printf '[%s] PASS\n' "$gate"
  else
    printf '[%s] FAIL\n' "$gate"
    failed=1
  fi
done

exit "$failed"
