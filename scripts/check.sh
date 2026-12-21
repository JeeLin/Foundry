#!/usr/bin/env bash
# Foundry repository gates for v0.1.0.
# Minimal adaptation of the old repository gate script: C1 dependency sources,
# C2 forbidden production patterns, C4 bun-only frontend scripts.
set -u

root="${FDHUB_CHECK_ROOT:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)}"
failed=0

check_c1() {
  local repo_root="$1"
  local hits
  hits="$(find "$repo_root/apps" -type f -name Cargo.toml -print | sort | while IFS= read -r f; do
    awk '
      /^[[:space:]]*\[/ { section = $0; next }
      section ~ /^\[(dev-|build-)?dependencies\][[:space:]]*$/ {
        probe = $0
        sub(/#.*/, "", probe)
        if (probe ~ /(^|[[:space:]])(version|git|path|source)[[:space:]]*=/ ||
            probe ~ /^[[:space:]]*[A-Za-z0-9_.-]+[[:space:]]*=[[:space:]]*"/) {
          print FILENAME ":" FNR ":" $0
        }
      }
    ' "$f"
  done)"
  if [ -n "$hits" ]; then
    printf 'C1 FAIL: child crates declare direct dependency sources:\n%s\n' "$hits"
    return 1
  fi
  printf 'C1 PASS: no version/git/path/source in apps/**/Cargo.toml dependency sections\n'
}

check_c2() {
  local repo_root="$1"
  local hits
  hits="$(find "$repo_root/apps" -type f -name '*.rs' -print | sort | while IFS= read -r f; do
    awk '
      function brace_delta(line, a, i, ch, d) {
        a = line
        gsub(/"([^"\\]|\\.)*"/, "", a)
        sub(/#.*/, "", a)
        d = 0
        for (i = 1; i <= length(a); i++) {
          ch = substr(a, i, 1)
          if (ch == "{") d++
          else if (ch == "}") d--
        }
        return d
      }
      BEGIN { skip_depth = 0 }
      skip_depth > 0 { skip_depth += brace_delta($0); next }
      /^[[:space:]]*#\[cfg\(test\)\]/ { skip_depth = 1; next }
      /^[[:space:]]*mod[[:space:]]+tests[[:space:]]*;/ { next }
      {
        probe = $0
        sub(/#.*/, "", probe)
        gsub(/"([^"\\]|\\.)*"/, "\"\"", probe)
        if (probe ~ /(unwrap\(|expect\(|panic!|let[[:space:]]+_[[:space:]]*=|\[[^]]*\.\.[^]]*\])/) {
          print FILENAME ":" FNR ":" $0
        }
      }
    ' "$f"
  done)"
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
  if grep -q 'npm run' "$package_json"; then
    printf 'C4 FAIL: frontend scripts use npm run\n'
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
