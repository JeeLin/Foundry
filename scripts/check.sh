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

# Fills the caller's `roots` array; fails (and says which gate) when the repo
# has no Rust crate directory at all, so both gates cannot silently pass.
require_rust_roots() {
  local gate="$1" repo_root="$2"
  mapfile -t roots < <(rust_roots "$repo_root")
  if [ "${#roots[@]}" -eq 0 ]; then
    printf '%s FAIL: no Rust crate directories found under apps/ or crates/\n' "$gate"
    return 1
  fi
}

check_c1() {
  local repo_root="$1"
  local roots hits
  require_rust_roots C1 "$repo_root" || return 1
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
  require_rust_roots C2 "$repo_root" || return 1
  if ! hits="$(find "${roots[@]}" -type f -name '*.rs' -print | sort | while IFS= read -r f; do
    awk '
      # Drop Rust raw strings (r"..", r#".."#, br#".."#), which may span lines
      # and contain unbalanced braces, remembering the closing delimiter in
      # raw_close across calls. Plain strings are dropped too, or kept intact
      # when `keep` is set so a caller can still see an indexing expression
      # such as foo["key"]. Scanning left to right matters: `"r"` is a plain
      # string, not the start of a raw one.
      function strip_strings(line, keep, out, i, n, ch, j, c, hashes, closer, idx) {
        out = ""
        i = 1
        n = length(line)
        if (raw_close != "") {
          idx = index(line, raw_close)
          if (idx == 0) return ""
          i = idx + length(raw_close)
          raw_close = ""
        }
        while (i <= n) {
          ch = substr(line, i, 1)
          if (ch == "\"") {
            j = i + 1
            while (j <= n) {
              c = substr(line, j, 1)
              if (c == "\\") { j += 2; continue }
              if (c == "\"") break
              j++
            }
            if (keep) out = out substr(line, i, (j > n ? n : j) - i + 1)
            i = (j > n) ? n + 1 : j + 1
          } else if (ch == "r" && raw_prefix(line, i)) {
            j = i + 1
            hashes = 0
            while (substr(line, j, 1) == "#") { hashes++; j++ }
            if (substr(line, j, 1) != "\"") {
              out = out ch
              i++
              continue
            }
            closer = "\"" substr(line, i + 1, hashes)
            idx = index(substr(line, j + 1), closer)
            if (idx == 0) {
              raw_close = closer
              i = n + 1
              break
            }
            i = j + idx + length(closer)
          } else {
            out = out ch
            i++
          }
        }
        return out
      }
      # The `r` at position i starts a raw string unless it is part of an
      # identifier; `br".."` is raw too, `bar".."` is not.
      function raw_prefix(line, i, prev) {
        if (i == 1) return 1
        prev = substr(line, i - 1, 1)
        if (prev == "b" && (i == 2 || substr(line, i - 2, 1) !~ /[A-Za-z0-9_]/)) return 1
        return prev !~ /[A-Za-z0-9_]/
      }
      # Shared normalization for code text: replace plain string literals with
      # `quoted`, then drop attributes and line comments. Callers pass "" when
      # they only count braces and "\"\"" when an indexing expression such as
      # foo["key"] must stay recognizable.
      function strip(line, quoted, a) {
        a = line
        gsub(/\"([^\"\\]|\\.)*\"/, quoted, a)
        while (match(a, /#\[[^]]*\]/)) {
          a = substr(a, 1, RSTART - 1) substr(a, RSTART + RLENGTH)
        }
        sub(/\/\/.*/, "", a)
        return a
      }
      # Count braces in code only.
      function code_braces(line, a, i, ch, d) {
        a = strip(strip_strings(line, 0), "")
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
        a = strip(line, "")
        return a ~ /;[[:space:]]*$/ || a ~ /}[[:space:]]*$/
      }
      BEGIN { skip_depth = 0; skip_pending = 0; raw_close = "" }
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
        # A test module declared in its own file (mod tests; -> src/tests.rs).
        if (FILENAME ~ /(^|\/)tests\.rs$/) next
        # Production lines go through the raw-string-aware stripper first: a raw
        # string such as r#"a "unwrap()" b"# would otherwise keep its inner
        # quotes and be flagged as production code.
        probe = strip(strip_strings($0, 1), "\"\"")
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
  # Only the scripts field matters, and only a command word counts: scanning
  # the whole file flags descriptions and misses a bare `"test": "npm"`.
  local hits
  if ! hits="$(python3 - "$package_json" <<'PY'
import json
import re
import sys

with open(sys.argv[1], encoding="utf-8") as fh:
    data = json.load(fh)
scripts = data.get("scripts") or {}
command = re.compile(r"(^|[\s;&|(`])(npm|npx|yarn|pnpm)(\s|$)")
for name, value in scripts.items():
    if isinstance(value, str) and command.search(value):
        print(f"{name}: {value}")
PY
  )"; then
    printf 'C4 FAIL: packages/web/package.json scripts could not be parsed\n'
    return 1
  fi
  if [ -n "$hits" ]; then
    printf 'C4 FAIL: frontend scripts must use bun instead of npm/npx/yarn/pnpm:\n%s\n' "$hits"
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
