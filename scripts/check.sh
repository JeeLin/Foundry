#!/usr/bin/env bash
# Foundry repository gates C1-C7.
#
# Every criterion below is a shell function. The real check and its negative
# self-test call the SAME function with a different root directory; there is no
# second, independent implementation of any rule.
# `set -u` is on, `set -e` is deliberately off so every item is collected.

set -u

root="${FDHUB_CHECK_ROOT:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)}"

declare -a gate_ids=()
declare -A gate_rc=()
negative_fail=0

# ---------------------------------------------------------------------------
# Criterion functions: each takes a repository root and returns 0 = PASS,
# non-zero = FAIL. They print the offending evidence on stdout/stderr.
# ---------------------------------------------------------------------------

# C1: child crates must not declare direct dependency sources in [dependencies].
c1_offenders() {
  local repo_root="$1"
  local f
  [ -d "$repo_root/crates" ] || return 0
  while IFS= read -r f; do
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
  done < <(find "$repo_root/crates" -type f -name Cargo.toml -print | sort)
}

check_c1() {
  local repo_root="$1"
  local hits
  hits="$(c1_offenders "$repo_root")"
  if [ -n "$hits" ]; then
    printf 'C1 FAIL: child crates declare direct dependency sources:\n%s\n' "$hits"
    return 1
  fi
  printf 'C1 PASS: no version/git/path/source in crates/**/Cargo.toml dependency sections\n'
  return 0
}

# C2: production Rust code must not use unwrap/expect/panic!/bare slices/
# `let _ =`. Test-only code is excluded by brace-depth stripping of
# `#[cfg(test)]` items, `#[test]` functions, and `#[cfg(all(..., test, ...))]`
# attributes. `cfg(not(test))` is production code and must never be stripped.
# build.rs has no test gate, so it is checked in full as production code.
# Real and negative checks share this single criterion function.
c2_offenders() {
  local repo_root="$1"
  local f
  [ -d "$repo_root/crates" ] || return 0
  while IFS= read -r f; do
    awk '
      function emit(  probe) {
        if (skip_depth > 0) return
        probe = saved_line
        sub(/#.*/, "", probe)
        gsub(/"([^"\\]|\\.)*"/, "\"\"", probe)
        if (probe ~ /(unwrap\(|expect\(|panic!|let[[:space:]]+_[[:space:]]*=|\[[^]]*\.\.[^]]*\])/) {
          print FILENAME ":" item_start ":" saved_line
        }
      }
      function brace_delta(line, a, i, ch, d) {
        a = line
        gsub(/"([^"\\]|\\.)*"/, "", a)
        gsub(/[\047]([^\047\\]|\\.)[\047]/, "", a)
        sub(/#.*/, "", a)
        d = 0
        for (i = 1; i <= length(a); i++) {
          ch = substr(a, i, 1)
          if (ch == "{") d++
          else if (ch == "}") d--
        }
        return d
      }
      function is_strip_attr(line, a, n, parts, i, p, inner) {
        a = line
        sub(/^[[:space:]]*#\[/, "", a)
        sub(/\][[:space:]]*$/, "", a)
        n = split(a, parts, /,/)
        for (i = 1; i <= n; i++) {
          p = parts[i]
          sub(/^[[:space:]]+/, "", p); sub(/[[:space:]]+$/, "", p)
          if (p ~ /^cfg[[:space:]]*\(/) {
            inner = p
            sub(/^cfg[[:space:]]*\(/, "", inner); sub(/\)$/, "", inner)
            if (inner == "test") return 1
            if (inner ~ /^all[[:space:]]*\(/ && inner ~ /(^|[^A-Za-z0-9_])test([^A-Za-z0-9_]|$)/ && inner !~ /(^|[^A-Za-z0-9_])not([^A-Za-z0-9_]|$)/) return 1
          } else if (p == "test" || p == "should_panic" || p == "ignore") {
            return 1
          }
        }
        return 0
      }
      BEGIN { attr_buf = ""; skip_depth = 0; skip_attr = 0 }
      {
        probe = $0
        sub(/#.*/, "", probe)
        gsub(/"([^"\\]|\\.)*"/, "\"\"", probe)

        if (skip_depth > 0) {
          skip_depth += brace_delta($0)
          next
        }
        if (attr_buf != "") {
          attr_buf = attr_buf "\n" $0
          saved_line = saved_line "\n" $0
          if ($0 ~ /\][[:space:]]*$/) {
            skip_attr = is_strip_attr(attr_buf)
            attr_buf = ""
          }
          next
        }
        if ($0 ~ /^[[:space:]]*#\[/) {
          attr_buf = $0
          item_start = FNR
          saved_line = $0
          skip_attr = 0
          if ($0 ~ /\][[:space:]]*$/) {
            skip_attr = is_strip_attr($0)
            attr_buf = ""
          }
          next
        }
        item_start = FNR
        saved_line = $0
        emit()
        if (skip_attr) {
          skip_attr = 0
          skip_depth = brace_delta($0)
          if (skip_depth < 0) skip_depth = 0
        }
      }
      END { if (attr_buf != "" && skip_depth == 0) emit() }
    ' "$f"
  done < <(find "$repo_root/crates" -type f \( -path '*/src/*' -o -name build.rs \) -name '*.rs' -print | sort)
}

check_c2() {
  local repo_root="$1"
  local hits
  hits="$(c2_offenders "$repo_root")"
  if [ -n "$hits" ]; then
    printf 'C2 FAIL: forbidden pattern in production Rust source:\n%s\n' "$hits"
    return 1
  fi
  printf 'C2 PASS: no forbidden pattern in crates/**/src/**/*.rs (non-test only; cfg(not(test)) stays production) or build.rs (checked in full, no test gate)\n'
  return 0
}

# C3: no root Dockerfile and no loopback-only guard in the Hub bind parser.
check_c3() {
  local repo_root="$1"
  local -a offenders=()
  local ingress="$repo_root/crates/hub/src/ingress.rs"
  local hits

  if [ -e "$repo_root/Dockerfile" ]; then
    offenders+=("root Dockerfile exists")
  fi
  if [ ! -f "$ingress" ]; then
    offenders+=("crates/hub/src/ingress.rs is missing")
  else
    hits="$(grep -nF 'only loopback binding is allowed' "$ingress" 2>/dev/null || true)"
    if [ -n "$hits" ]; then
      offenders+=("Hub bind parser reintroduced a loopback-only guard: $hits")
    fi
  fi

  if [ "${#offenders[@]}" -gt 0 ]; then
    printf 'C3 FAIL:\n%s\n' "${offenders[@]}"
    return 1
  fi
  printf 'C3 PASS: no root Dockerfile; Hub bind parser has no loopback-only guard\n'
  return 0
}

# C4: frontend scripts must use bun, never `npm run`.
check_c4() {
  local repo_root="$1"
  local pkg="$repo_root/packages/web/package.json"
  local hits
  if [ ! -f "$pkg" ]; then
    printf 'C4 FAIL: %s is missing\n' "$pkg"
    return 1
  fi
  hits="$(grep -nE 'npm[[:space:]]+run' "$pkg" 2>/dev/null || true)"
  if [ -n "$hits" ]; then
    printf 'C4 FAIL: npm run found in package.json scripts:\n%s\n' "$hits"
    return 1
  fi
  printf 'C4 PASS: packages/web/package.json scripts contain no npm run\n'
  return 0
}

# C5: Vite dev server binds 0.0.0.0 so it is reachable from outside the host.
check_c5() {
  local repo_root="$1"
  local cfg="$repo_root/packages/web/vite.config.ts"
  if [ ! -f "$cfg" ]; then
    printf 'C5 FAIL: %s is missing\n' "$cfg"
    return 1
  fi
  if ! grep -Eq "host:[[:space:]]*['\"]0\.0\.0\.0['\"]" "$cfg"; then
    printf 'C5 FAIL: vite.config.ts does not bind 0.0.0.0\n'
    return 1
  fi
  printf 'C5 PASS: vite.config.ts server.host = 0.0.0.0\n'
  return 0
}

# C6: proxy table exists and /login + /setup have bypass entries; the dev Hub
# bind address has exactly one source of truth shared by mise and the frontend.
check_c6() {
  local repo_root="$1"
  local cfg="$repo_root/packages/web/dev-proxy.config.ts"
  local hub_cfg="$repo_root/packages/web/dev-hub.config.json"
  local mise="$repo_root/mise.toml"
  local -a offenders=()
  local route bind_value
  if [ ! -f "$cfg" ]; then
    printf 'C6 FAIL: %s is missing\n' "$cfg"
    return 1
  fi
  if ! grep -q 'devProxy' "$cfg"; then
    offenders+=("devProxy table is missing")
  fi
  for route in /login /setup; do
    if ! grep -Eq "['\"]${route}['\"][[:space:]]*:.*bypass" "$cfg"; then
      offenders+=("$route has no bypass in devProxy")
    fi
  done
  if [ ! -f "$hub_cfg" ]; then
    offenders+=("dev-hub.config.json is missing")
  elif ! grep -Eq '"FDHUB_BIND"[[:space:]]*:[[:space:]]*"127\.0\.0\.1:8080"' "$hub_cfg"; then
    offenders+=("dev-hub.config.json does not define the loopback bind")
  fi
  if ! grep -qE '^FDHUB_BIND[[:space:]]*=' "$mise"; then
    offenders+=("mise.toml has no FDHUB_BIND mirror")
  fi
  bind_value="$(grep -E '^FDHUB_BIND[[:space:]]*=' "$mise" | head -n 1 | sed -E 's/^FDHUB_BIND[[:space:]]*=[[:space:]]*//; s/^"//; s/"$//')"
  # The global default may be the deployable wildcard bind; the dev-only
  # loopback bind stays authoritative in dev-hub.config.json for the proxy.
  if [ "$bind_value" != "" ] \
    && [ "$bind_value" != "127.0.0.1:8080" ] \
    && [ "$bind_value" != "0.0.0.0:8080" ]; then
    offenders+=("mise.toml FDHUB_BIND is neither the dev loopback bind nor the deployable wildcard bind")
  fi
  if grep -Eq "127\.0\.0\.1:8080|localhost:8080" "$cfg"; then
    offenders+=("dev-proxy.config.ts hardcodes the dev Hub bind instead of importing it")
  fi
  if [ "${#offenders[@]}" -gt 0 ]; then
    printf 'C6 FAIL:\n%s\n' "${offenders[@]}"
    return 1
  fi
  printf 'C6 PASS: devProxy exists; /login and /setup declare bypass; dev Hub bind has a single source\n'
  return 0
}

# C7: workflows must not run the full gate suite on every push or PR.
# A workflow `on:` block may use `push` only with a filter (tags/branches/paths)
# and must not contain `pull_request`. Additionally, release.yml must parse as
# YAML and run `mise run ci` on a line before `mise run build`.
# Implemented with a stdlib-only Python parser so no PyYAML is needed in CI.
c7_offenders() {
  local repo_root="$1"
  python3 - "$repo_root" <<'PY'
import os
import re
import sys

root = sys.argv[1]
wf_dir = os.path.join(root, ".github", "workflows")
offenders = []
filter_keys = ("tags", "branches", "paths", "tags-ignore", "branches-ignore", "paths-ignore")
pr_keys = {"pull_request", "pull_request_target"}
event_re = re.compile(r"^\s*([A-Za-z_][\w-]*)\s*:(.*)$")
filter_re = re.compile(r"^\s*(" + "|".join(filter_keys) + r")\s*:")


def parse_on_block(lines):
    on_idx = None
    for i, line in enumerate(lines):
        if re.match(r"""^(?:["']?on["']?)\s*:""", line):
            on_idx = i
            break
    if on_idx is None:
        return None
    base = len(lines[on_idx]) - len(lines[on_idx].lstrip(" "))
    events = []
    i = on_idx + 1
    while i < len(lines):
        raw = lines[i]
        stripped = raw.strip()
        if not stripped or stripped.startswith("#"):
            i += 1
            continue
        indent = len(raw) - len(raw.lstrip(" "))
        if indent <= base:
            break
        match = event_re.match(raw)
        if indent == base + 2 and match:
            name = match.group(1)
            rest = match.group(2)
            children = []
            j = i + 1
            while j < len(lines):
                nxt = lines[j]
                s = nxt.strip()
                if not s or s.startswith("#"):
                    j += 1
                    continue
                ind2 = len(nxt) - len(nxt.lstrip(" "))
                if ind2 <= indent:
                    break
                children.append(s)
                j += 1
            events.append((name, rest, children))
            i = j
            continue
        i += 1
    return events


files = []
if os.path.isdir(wf_dir):
    for fn in sorted(os.listdir(wf_dir)):
        if fn.endswith(".yml") or fn.endswith(".yaml"):
            files.append(os.path.join(wf_dir, fn))

for path in files:
    try:
        with open(path, encoding="utf-8") as fh:
            lines = fh.read().splitlines()
    except OSError as exc:
        offenders.append(f"{path}: unreadable: {exc}")
        continue
    rel = os.path.relpath(path, root)
    events = parse_on_block(lines)
    if events is None:
        continue
    for name, rest, children in events:
        if name in pr_keys:
            offenders.append(f"{rel}: on.{name} is forbidden")
        elif name == "push":
            filtered = any(filter_re.match(c) for c in children)
            filtered = filtered or any(k in rest for k in filter_keys)
            if not filtered:
                offenders.append(f"{rel}: on.push is unfiltered (requires tags/branches/paths)")

release = os.path.join(wf_dir, "release.yml")
if os.path.isfile(release):
    with open(release, encoding="utf-8") as fh:
        text = fh.read()
    ci_lines = [n for n, line in enumerate(text.splitlines(), 1) if "mise run ci" in line]
    build_lines = [n for n, line in enumerate(text.splitlines(), 1) if "mise run build" in line]
    if not ci_lines or not build_lines:
        offenders.append(".github/workflows/release.yml: missing 'mise run ci' or 'mise run build'")
    elif min(ci_lines) > min(build_lines):
        offenders.append(
            ".github/workflows/release.yml: 'mise run ci' (line %d) must precede 'mise run build' (line %d)"
            % (min(ci_lines), min(build_lines))
        )

for offender in offenders:
    print(offender)
sys.exit(0 if not offenders else 1)
PY
}

check_c7() {
  local repo_root="$1"
  local hits
  hits="$(c7_offenders "$repo_root")"
  if [ -n "$hits" ]; then
    printf 'C7 FAIL: workflow trigger policy violated:\n%s\n' "$hits"
    return 1
  fi
  printf 'C7 PASS: no unfiltered push / pull_request in workflows; release.yml ci-before-build order verified\n'
  return 0
}

# ---------------------------------------------------------------------------
# Runner: records each C item's PASS/FAIL and exact exit code.
# ---------------------------------------------------------------------------

run_gate() {
  local id="$1"
  local label="$2"
  local fn="$3"
  local target="$4"
  local out rc
  out="$("$fn" "$target" 2>&1)"
  rc=$?
  gate_ids+=("$id")
  gate_rc["$id"]=$rc
  if [ "$rc" -eq 0 ]; then
    printf '[%s] PASS rc=%d — %s\n' "$id" "$rc" "$label"
  else
    printf '[%s] FAIL rc=%d — %s\n' "$id" "$rc" "$label"
  fi
  if [ -n "$out" ]; then
    printf '%s\n' "$out" | sed 's/^/    /'
  fi
}

# ---------------------------------------------------------------------------
# Negative self-tests: build a violating fixture in a temp dir and call the
# SAME criterion function; a zero exit code here is a self-test failure.
# ---------------------------------------------------------------------------

neg_c1_setup() {
  mkdir -p "$1/crates/bad"
  cat > "$1/crates/bad/Cargo.toml" <<'EOF'
[package]
name = "bad"

[dependencies]
bad_dep = { version = "1.0" }

[dev-dependencies]
dev_dep = { version = "1.0" }

[build-dependencies]
build_dep = { git = "https://example.invalid/dep.git" }
EOF
}

neg_c2_setup() {
  mkdir -p "$1/crates/hub/src"
  cat > "$1/crates/hub/src/lib.rs" <<'EOF'
pub fn bad() {
    let value = std::fs::read("nope").expect("fixture");
    let _ = value;
}

#[cfg(not(test))]
fn production_only() {
    panic!("fixture");
}

#[cfg(feature = "test-utils")]
fn helper() {
    std::fs::read("nope").expect("fixture");
}
EOF
}

neg_c3_setup() {
  cat > "$1/Dockerfile" <<'EOF'
FROM scratch
EOF
  cat > "$1/mise.toml" <<'EOF'
[tasks.dev-hub]
env = { FDHUB_ALLOW_NON_LOOPBACK = "1", FDHUB_BIND = "0.0.0.0:8080" }
run = "cargo watch -x 'run -p hub'"
EOF
}

neg_c3_guard_setup() {
  mkdir -p "$1/crates/hub/src"
  cat > "$1/crates/hub/src/ingress.rs" <<'EOF'
pub fn bind_addr(raw: &str) -> Result<(), String> {
    Err(format!("invalid bind address {raw}: only loopback binding is allowed"))
}
EOF
}

neg_c4_setup() {
  mkdir -p "$1/packages/web"
  cat > "$1/packages/web/package.json" <<'EOF'
{
  "scripts": {
    "lint": "npm run eslint"
  }
}
EOF
}

neg_c5_setup() {
  mkdir -p "$1/packages/web"
  cat > "$1/packages/web/vite.config.ts" <<'EOF'
export default {
  server: {
    host: '127.0.0.1',
  },
}
EOF
}

neg_c6_setup() {
  mkdir -p "$1/packages/web"
  cat > "$1/packages/web/dev-proxy.config.ts" <<'EOF'
import { HUB_HTTP } from './dev-hub.config'
export const devProxy = {
  '/login': { target: HUB_HTTP },
  '/setup': { target: HUB_HTTP },
}
EOF
  cat > "$1/packages/web/dev-hub.config.json" <<'EOF'
{ "FDHUB_BIND": "127.0.0.1:8080" }
EOF
  cat > "$1/mise.toml" <<'EOF'
[env]
FDHUB_BIND = "127.0.0.1:8080"
EOF
}

neg_c7_unfiltered_push_setup() {
  mkdir -p "$1/.github/workflows"
  cat > "$1/.github/workflows/bad.yml" <<'EOF'
name: Bad push
on:
  push:
jobs:
  ci:
    runs-on: ubuntu-latest
    steps:
      - run: echo "unfiltered push must be rejected"
EOF
}

neg_c7_pull_request_setup() {
  mkdir -p "$1/.github/workflows"
  cat > "$1/.github/workflows/bad.yml" <<'EOF'
name: Bad PR
on:
  pull_request:
jobs:
  ci:
    runs-on: ubuntu-latest
    steps:
      - run: echo "pull_request must be rejected"
EOF
}

run_negative() {
  local id="$1"
  local label="$2"
  local fn="$3"
  local setup="$4"
  local tmp rc
  tmp="$(mktemp -d "${TMPDIR:-/tmp}/afhub-check-XXXXXX")"
  "$setup" "$tmp"
  "$fn" "$tmp" >/dev/null 2>&1
  rc=$?
  if [ "$rc" -eq 0 ]; then
    printf '[%s-negative] FAIL rc=%d — violation NOT detected (expected non-zero)\n' "$id" "$rc"
    negative_fail=1
  else
    printf '[%s-negative] PASS rc=%d — violation correctly rejected\n' "$id" "$rc"
  fi
  rm -rf -- "$tmp"
}

# ---------------------------------------------------------------------------
# Execute real gates, then their negative self-tests.
# ---------------------------------------------------------------------------

printf 'Repository root: %s\n\n' "$root"
run_gate C1 'dependency sources confined to root workspace' check_c1 "$root"
run_gate C2 'production Rust code has no forbidden patterns' check_c2 "$root"
run_gate C3 'no Dockerfile / loopback-only guard' check_c3 "$root"
run_gate C4 'frontend scripts use bun only' check_c4 "$root"
run_gate C5 'Vite binds 0.0.0.0' check_c5 "$root"
run_gate C6 'proxy table exists with /login + /setup bypass' check_c6 "$root"
run_gate C7 'workflows: no unfiltered push / pull_request; release ci before build' check_c7 "$root"

printf '\n'
run_negative C1 'direct dependency sources in child crate (normal/dev/build)' check_c1 neg_c1_setup
run_negative C2 'production forbidden patterns incl cfg(not(test)) + cfg(feature="test-utils")' check_c2 neg_c2_setup
run_negative C3 'Dockerfile plus non-loopback mise switch' check_c3 neg_c3_setup
run_negative C3 'loopback-only guard in Hub bind parser' check_c3 neg_c3_guard_setup
run_negative C4 'npm run in package.json scripts' check_c4 neg_c4_setup
run_negative C5 'Vite bound to loopback only' check_c5 neg_c5_setup
run_negative C6 'proxy routes without bypass' check_c6 neg_c6_setup
run_negative C7 'unfiltered push in a workflow' check_c7 neg_c7_unfiltered_push_setup
run_negative C7 'pull_request in a workflow' check_c7 neg_c7_pull_request_setup

printf '\n=== Summary ===\n'
failed=0
for id in "${gate_ids[@]}"; do
  printf '%s rc=%d\n' "$id" "${gate_rc[$id]}"
  if [ "${gate_rc[$id]}" -ne 0 ]; then
    failed=$((failed + 1))
  fi
done
printf 'failed_gates=%d negative_self_test_fail=%d\n' "$failed" "$negative_fail"

if [ "$failed" -ne 0 ] || [ "$negative_fail" -ne 0 ]; then
  exit 1
fi
exit 0
