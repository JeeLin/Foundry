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
    # A file mounted solely under #[cfg(test)] is test code and skips the
    # scan; the mount must be verified, not assumed from the path alone.
    # Rust 2018+ resolves `mod tests;` in `foo.rs` to `foo/tests.rs`, in
    # `foo/mod.rs` to `foo/tests.rs`, and in `lib.rs`/`main.rs` to `tests.rs`
    # beside them. A mount counts only when `#[cfg(test)]` directly precedes
    # `mod tests;` (adjacent lines, or the same line). Without a verified
    # mount the file is production code and is scanned in full.
    case "$f" in
      */src/*/tests.rs|*/src/tests.rs)
        local mount_dir mount_hit=""
        mount_dir="$(dirname "$f")"
        case "$f" in
          */src/tests.rs)
            mount_candidates=("$mount_dir/lib.rs" "$mount_dir/main.rs")
            ;;
          */src/*/tests.rs)
            local stem parent_dir
            stem="$(basename "$mount_dir")"
            parent_dir="$(dirname "$mount_dir")"
            mount_candidates=("$parent_dir/$stem.rs" "$mount_dir/mod.rs")
            ;;
        esac
        for cand in "${mount_candidates[@]}"; do
          [ -f "$cand" ] || continue
          if awk '
            /^[[:space:]]*#\[cfg\(test\)\][[:space:]]*mod[[:space:]]+tests[[:space:]]*;/ { found=1; exit }
            /^[[:space:]]*#\[cfg\(test\)\][[:space:]]*$/ { prev=1; next }
            prev && /^[[:space:]]*mod[[:space:]]+tests[[:space:]]*;/ { found=1; exit }
            { prev=0 }
            END { exit(found ? 0 : 1) }
          ' "$cand"; then
            mount_hit="$cand"
            break
          fi
        done
        if [ -n "$mount_hit" ]; then
          continue
        fi
        printf 'C2 MOUNT: test-path file without verified #[cfg(test)] mount (scanned as production): %s\n' "$f" >&2
        ;;
    esac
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

# Shared Docker image policy: built-in binaries are required; the one-click
# non-loopback switch remains forbidden everywhere outside this gate script.
dockerfile_offenders() {
  local file="$1"
  if [ ! -f "$file" ]; then
    printf '%s is missing' "$file"
    return 0
  fi
  if ! grep -Eq '^[[:space:]]*COPY[[:space:]].*node-binaries' "$file"; then
    printf 'missing COPY of node-binaries directory; '
  fi
  if ! grep -Eq '^[[:space:]]*ENV[[:space:]]+FD_NODE_BINARIES_DIR=' "$file"; then
    printf 'missing ENV FD_NODE_BINARIES_DIR; '
  fi
  if grep -Fq 'FDHUB_ALLOW_NON_LOOPBACK' "$file"; then
    printf 'contains FDHUB_ALLOW_NON_LOOPBACK; '
  fi
}

# C3: deployment must not reintroduce a one-click non-loopback switch; the
# bind parser must accept wildcard (not loopback-only); the external-bind path
# must warn on stderr and in the page. A controlled root Dockerfile is allowed
# only when it COPYs Hub-hosted node binaries and sets FD_NODE_BINARIES_DIR.
c3_offenders() {
  local repo_root="$1"
  local ingress="$repo_root/crates/hub/src/ingress.rs"
  local main_rs="$repo_root/crates/hub/src/main.rs"
  local api_ts="$repo_root/packages/web/src/api.ts"
  local app_vue="$repo_root/packages/web/src/App.vue"
  local hits

  # 1. Controlled root Dockerfile: built-in binaries must be COPYed and the
  #    directory env must be set. A bare Dockerfile or a non-loopback switch
  #    remains forbidden. This gate script legitimately names the switch below,
  #    so it is excluded from its own search.
  if [ -e "$repo_root/Dockerfile" ]; then
    hits="$(dockerfile_offenders "$repo_root/Dockerfile")"
    if [ -n "$hits" ]; then
      echo "root Dockerfile: $hits"
    fi
  fi

  # 2. No one-click non-loopback switch. A boolean env switch would bypass the
  #    external-access warning; wildcard must be an explicit FDHUB_BIND value.
  hits="$(grep -rnF 'FDHUB_ALLOW_NON_LOOPBACK' "$repo_root" \
    --exclude='check.sh' --exclude-dir=.git --exclude-dir=node_modules \
    --exclude-dir=target --exclude-dir=.mdflow 2>/dev/null || true)"
  if [ -n "$hits" ]; then
    echo "one-click non-loopback switch found: $hits"
  fi

  # 3. Loopback-only guard detection by semantics, never by a fixed error
  #    string: bind_addr must consider is_unspecified() (wildcard accepted) and
  #    the module must expose is_externally_bound() for the warning path.
  if [ ! -f "$ingress" ]; then
    echo "crates/hub/src/ingress.rs is missing"
  else
    if ! grep -Eq 'is_unspecified[[:space:]]*\(' "$ingress"; then
      echo "crates/hub/src/ingress.rs has loopback-only bind semantics: wildcard (is_unspecified) is not accepted"
    fi
    if ! grep -Eq 'pub[[:space:]]+fn[[:space:]]+is_externally_bound' "$ingress"; then
      echo "crates/hub/src/ingress.rs has no is_externally_bound: external bind cannot be detected for warnings"
    fi
  fi

  # 4. Positive: wildcard bind must carry both stderr and page warning text.
  if [ ! -f "$main_rs" ] \
    || ! grep -Eqi 'plain[[:space:]]+HTTP' "$main_rs" \
    || ! grep -Eqi 'TLS[[:space:]]+reverse[[:space:]]+proxy' "$main_rs"; then
    echo "crates/hub/src/main.rs missing stderr warning for plain HTTP behind TLS reverse proxy"
  fi
  if [ ! -f "$api_ts" ] || ! grep -q 'EXTERNAL_ACCESS_WARNING' "$api_ts"; then
    echo "packages/web/src/api.ts missing EXTERNAL_ACCESS_WARNING"
  fi
  if [ ! -f "$app_vue" ] || ! grep -q 'EXTERNAL_ACCESS_WARNING' "$app_vue"; then
    echo "packages/web/src/App.vue missing page warning EXTERNAL_ACCESS_WARNING"
  fi
}

check_c3() {
  local repo_root="$1"
  local hits
  hits="$(c3_offenders "$repo_root")"
  if [ -n "$hits" ]; then
    printf 'C3 FAIL:\n%s\n' "$hits"
    return 1
  fi
  printf 'C3 PASS: no unsafe root Dockerfile; no one-click non-loopback switch; bind parser accepts wildcard; stderr/page external-access warnings present\n'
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
# bind has exactly one source of truth: packages/web/dev-hub.config.json.
# mise.toml must not declare a global [env] FDHUB_BIND (the old wildcard second
# source); any local declaration must equal the JSON loopback value, and the
# dev-hub task must derive its bind from that JSON.
check_c6() {
  local repo_root="$1"
  local cfg="$repo_root/packages/web/dev-proxy.config.ts"
  local hub_cfg="$repo_root/packages/web/dev-hub.config.json"
  local mise="$repo_root/mise.toml"
  local -a offenders=()
  local route env_hits local_hits wildcard_hits declared_value expected_value dev_hub_line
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

  if [ -f "$mise" ]; then
    # A global [env] declaration is the forbidden second source of truth.
    env_hits="$(awk '
      /^[[:space:]]*\[/ { s=$0; sub(/^[[:space:]]*/,"",s) }
      s=="[env]" && /^[[:space:]]*"?FDHUB_BIND"?[[:space:]]*=/ { print NR ":" $0 }
    ' "$mise")"
    if [ -n "$env_hits" ]; then
      offenders+=("mise.toml [env] declares global FDHUB_BIND (wildcard second source): $env_hits")
    fi

    # Any other FDHUB_BIND declaration must mirror the JSON loopback value.
    local_hits="$(awk '
      /^[[:space:]]*\[/ { s=$0; sub(/^[[:space:]]*/,"",s) }
      s!="[env]" && /^[[:space:]]*"?FDHUB_BIND"?[[:space:]]*=/ { print NR ":" $0 }
    ' "$mise")"
    expected_value="$(grep -oE '"FDHUB_BIND"[[:space:]]*:[[:space:]]*"[^"]+"' "$hub_cfg" 2>/dev/null | head -n 1 | sed -E 's/.*:[[:space:]]*"([^"]+)"/\1/')"
    if [ -n "$local_hits" ]; then
      declared_value="$(printf '%s\n' "$local_hits" | sed -E 's/.*=[[:space:]]*//; s/^"//; s/"$//')"
      if [ "$declared_value" != "$expected_value" ]; then
        offenders+=("mise.toml FDHUB_BIND ($declared_value) must equal dev-hub.config.json ($expected_value)")
      fi
    fi

    wildcard_hits="$(grep -nE '(FDHUB_BIND|bind).*(0\.0\.0\.0:8080|\[::\]:8080)' "$mise" || true)"
    if [ -n "$wildcard_hits" ]; then
      offenders+=("mise.toml contains wildcard bind literal: $wildcard_hits")
    fi

    dev_hub_line="$(grep -nE 'FDHUB_BIND.*dev-hub\.config|dev-hub\.config.*FDHUB_BIND' "$mise" || true)"
    if [ -z "$dev_hub_line" ]; then
      offenders+=("mise.toml dev-hub task does not derive FDHUB_BIND from dev-hub.config.json")
    fi
  else
    offenders+=("mise.toml is missing")
  fi

  if grep -Eq "127\.0\.0\.1:8080|localhost:8080" "$cfg"; then
    offenders+=("dev-proxy.config.ts hardcodes the dev Hub bind instead of importing it")
  fi
  if [ "${#offenders[@]}" -gt 0 ]; then
    printf 'C6 FAIL:\n%s\n' "${offenders[@]}"
    return 1
  fi
  printf 'C6 PASS: devProxy exists; /login and /setup declare bypass; dev Hub bind derives solely from dev-hub.config.json; mise.toml has no global/wildcard FDHUB_BIND\n'
  return 0
}

# C7: the single release workflow is the authority for all CI gates.
# One Python criterion implementation is shared by the real check and every
# negative fixture below. It parses release.yml with PyYAML and mise.toml with
# stdlib tomllib, then checks workflow shape, gate-task parity, downstream
# dependencies, command text, and stale/expected tokens.
c7_offenders() {
  local repo_root="$1"
  local dockerfile_hits=""
  if [ -f "$repo_root/Dockerfile" ]; then
    dockerfile_hits="$(dockerfile_offenders "$repo_root/Dockerfile")"
  fi
  FD_C7_DOCKERFILE_HITS="$dockerfile_hits" python3 - "$repo_root" <<'PY'
import ast
import os
import re
import sys

try:
    import yaml
except ImportError:
    yaml = None
try:
    import tomllib
except ImportError:
    tomllib = None

root = sys.argv[1]
wf_dir = os.path.join(root, ".github", "workflows")
wf_path = os.path.join(wf_dir, "release.yml")
mise_path = os.path.join(root, "mise.toml")
rel_wf = ".github/workflows/release.yml"
offenders = []

expected_gate_jobs = {"gate-static", "gate-coverage", "gate-web"}
gate_task_re = re.compile(r"（mise run ([a-z0-9-]+)）")
stale_tokens = (
    "afhub", "afcli", "AFHUB_", "AFCLI_", "hub-server", "node-cli",
    "node-connector", "--fail-under-lines 98",
    "mise run web-ci", "v0.7.", "REX", "ConPTY",
    "rust-toolchain@stable", "fsnode", "FSNODE",
)
expected_tokens = ("fdhub", "fdnode")


def as_str_list(value):
    if value is None:
        return []
    if isinstance(value, list):
        return [str(v) for v in value]
    return [str(value)]


def steps_of(job):
    if not isinstance(job, dict):
        return []
    steps = job.get("steps")
    return steps if isinstance(steps, list) else []


def runs_of(job):
    result = []
    for step in steps_of(job):
        if isinstance(step, dict) and step.get("run") is not None:
            result.append(str(step["run"]))
    return result


def task_of_step(step):
    if not isinstance(step, dict):
        return None
    name = step.get("name")
    if not isinstance(name, str):
        return None
    match = gate_task_re.search(name)
    return match.group(1) if match else None


# (a) exactly one workflow file.
if not os.path.isdir(wf_dir):
    offenders.append(".github/workflows is missing")
else:
    entries = sorted(os.listdir(wf_dir))
    if entries != ["release.yml"]:
        offenders.append(".github/workflows must contain only release.yml; found: %r" % entries)

workflow_text = None
if not os.path.isfile(wf_path):
    offenders.append("%s is missing" % rel_wf)
else:
    try:
        with open(wf_path, encoding="utf-8") as fh:
            workflow_text = fh.read()
    except OSError as exc:
        offenders.append("%s: unreadable: %s" % (rel_wf, exc))

mise_data = None
if not os.path.isfile(mise_path):
    offenders.append("mise.toml is missing")
elif tomllib is not None:
    try:
        with open(mise_path, "rb") as fh:
            mise_data = tomllib.load(fh)
    except Exception as exc:
        offenders.append("mise.toml: unreadable: %s" % exc)
else:
    # Minimal TOML fallback for the only key C7 needs.
    try:
        section = None
        depends = None
        with open(mise_path, encoding="utf-8") as fh:
            for raw in fh:
                line = raw.strip()
                if line.startswith("[") and line.endswith("]"):
                    section = line
                elif section == "[tasks.ci]" and line.startswith("depends"):
                    depends = ast.literal_eval(line.split("=", 1)[1].strip())
        mise_data = {"tasks": {"ci": {"depends": depends}}}
    except Exception as exc:
        offenders.append("mise.toml: unreadable: %s" % exc)

workflow = None
if workflow_text is not None:
    if yaml is None:
        offenders.append("PyYAML is unavailable; cannot parse %s" % rel_wf)
    else:
        try:
            workflow = yaml.safe_load(workflow_text) or {}
        except Exception as exc:
            offenders.append("%s: YAML parse failed: %s" % (rel_wf, exc))
        if isinstance(workflow, dict) and True in workflow:
            # PyYAML 1.1 reads an unquoted `on:` key as boolean True.
            if "on" not in workflow:
                workflow["on"] = workflow.pop(True)
            else:
                workflow.pop(True)
        if not isinstance(workflow, dict):
            offenders.append("%s: top level must be a mapping" % rel_wf)
            workflow = None

jobs = {}
if workflow is not None:
    raw_jobs = workflow.get("jobs")
    if not isinstance(raw_jobs, dict):
        offenders.append("%s: jobs must be a mapping" % rel_wf)
    else:
        jobs = {str(name): body for name, body in raw_jobs.items()}

    # (b) trigger policy.
    events = workflow.get("on")
    if not isinstance(events, dict):
        offenders.append("%s: on must be a mapping" % rel_wf)
    else:
        event_names = {str(name) for name in events}
        for bad in ("pull_request", "pull_request_target"):
            if bad in event_names:
                offenders.append("%s: on.%s is forbidden" % (rel_wf, bad))
        push = events.get("push") if "push" in events else None
        if push is None and True in events:
            push = events[True]
        if not isinstance(push, dict):
            offenders.append("%s: on.push is missing or has no filter mapping" % rel_wf)
        elif not ({"tags", "branches", "paths"} & {str(k) for k in push}):
            offenders.append("%s: on.push requires tags/branches/paths filter" % rel_wf)

    # (d) gate jobs are exactly the three named jobs.
    present_gate_jobs = {name for name in jobs if name.startswith("gate-")}
    if present_gate_jobs != expected_gate_jobs:
        offenders.append(
            "%s: gate jobs must be exactly %s; found %s"
            % (rel_wf, sorted(expected_gate_jobs), sorted(present_gate_jobs))
        )

    tasks_by_job = {}
    for name in sorted(expected_gate_jobs):
        job = jobs.get(name)
        if not isinstance(job, dict):
            offenders.append("%s: job %s is missing or invalid" % (rel_wf, name))
            continue
        steps = steps_of(job)
        if not steps:
            offenders.append("%s: job %s has no steps" % (rel_wf, name))
        tasks_by_job[name] = [task for task in (task_of_step(s) for s in steps) if task]

    # (c) gate task set must equal mise.toml [tasks.ci].depends.
    gate_tasks = sorted(task for tasks in tasks_by_job.values() for task in tasks)
    depends = None
    if not isinstance(mise_data, dict):
        offenders.append("mise.toml: [tasks.ci].depends is unavailable")
    else:
        try:
            depends = mise_data["tasks"]["ci"]["depends"]
        except (KeyError, TypeError):
            offenders.append("mise.toml: [tasks.ci].depends is missing")
        if depends is not None:
            if not isinstance(depends, list):
                offenders.append("mise.toml: [tasks.ci].depends must be a list")
            else:
                depends_list = [str(v) for v in depends]
                if gate_tasks != sorted(depends_list):
                    offenders.append(
                        "gate tasks %r != sorted [tasks.ci].depends %r"
                        % (gate_tasks, sorted(depends_list))
                    )

    gate_coverage = jobs.get("gate-coverage")
    if isinstance(gate_coverage, dict):
        needs = as_str_list(gate_coverage.get("needs"))
        if "gate-web" not in needs:
            offenders.append("%s: gate-coverage must need gate-web" % rel_wf)

        # (f) cov-gate runs the repository script, not an inline threshold.
        cov_steps = [
            step for step in steps_of(gate_coverage)
            if isinstance(step, dict) and step.get("name") == "cov-gate（mise run cov-gate）"
        ]
        if len(cov_steps) != 1:
            offenders.append("%s: gate-coverage must have exactly one cov-gate（mise run cov-gate） step" % rel_wf)
        else:
            cov_run = str(cov_steps[0].get("run", ""))
            if "bash scripts/cov-gate.sh" not in cov_run:
                offenders.append("%s: cov-gate step must run bash scripts/cov-gate.sh" % rel_wf)
            if "--fail-under-lines 98" in cov_run:
                offenders.append("%s: cov-gate step must not use --fail-under-lines 98" % rel_wf)

    gate_static = jobs.get("gate-static")
    if isinstance(gate_static, dict):
        static_runs = runs_of(gate_static)
        for command in (
            "scripts/check.sh",
            "cargo fmt --check",
            "cargo clippy --workspace --all-targets -- -D warnings",
            "cargo test --workspace --doc",
        ):
            if not any(command in run for run in static_runs):
                offenders.append("%s: gate-static is missing command: %s" % (rel_wf, command))

    gate_web = jobs.get("gate-web")
    if isinstance(gate_web, dict):
        web_steps = [step for step in steps_of(gate_web) if task_of_step(step)]
        web_tasks = sorted(task_of_step(step) for step in web_steps)
        if web_tasks != ["web-build", "web-check", "web-cov", "web-test"]:
            offenders.append(
                "%s: gate-web must have exactly web-check/web-test/web-cov/web-build; found %r"
                % (rel_wf, web_tasks)
            )
        expected_web_commands = {
            "web-check": r"^\s*bun run type-check && bun run lint\s*$",
            "web-test": r"^\s*bun run test\s*$",
            "web-cov": r"^\s*bun run test:coverage\s*$",
            "web-build": r"^\s*bun run build\s*$",
        }
        for task, pattern in expected_web_commands.items():
            matching = [step for step in web_steps if task_of_step(step) == task]
            if len(matching) != 1:
                offenders.append("%s: gate-web must have exactly one %s step" % (rel_wf, task))
                continue
            run = str(matching[0].get("run", ""))
            if not re.search(pattern, run, re.MULTILINE):
                offenders.append("%s: %s command must be exactly %s" % (rel_wf, task, pattern.strip("^$")))

    # (h) workflow_dispatch must check out the requested tag, not the default branch.
    checkout_steps = []
    for job in jobs.values():
        for step in steps_of(job):
            if not isinstance(step, dict):
                continue
            uses = str(step.get("uses", ""))
            if uses.startswith("actions/checkout@"):
                checkout_steps.append(step)
    if not checkout_steps:
        offenders.append("%s: at least one actions/checkout step is required" % rel_wf)
    # Every checkout must defer its ref to one workflow-level env var (never an
    # inline expression): eight copies of an inline tag expression drift
    # independently — that is exactly how the original workflow regressed. We
    # require the `${{ env.X }}` spelling and require X itself to resolve to the
    # release tag, so both a missing env indirection and an unpinned env value
    # fail below. This keeps the single-source rule falsifiable.
    dispatch_ref = "github.event.inputs.tag || github.ref"
    dispatch_ref_name = "github.event.inputs.tag || github.ref_name"
    pinned_envs = {}
    workflow_env = workflow.get("env")
    workflow_env = workflow_env if isinstance(workflow_env, dict) else {}
    for name, value in workflow_env.items():
        flat = str(value).replace(" ", "")
        if dispatch_ref.replace(" ", "") in flat or dispatch_ref_name.replace(" ", "") in flat:
            pinned_envs[name] = value
    for step in checkout_steps:
        with_block = step.get("with")
        ref = with_block.get("ref") if isinstance(with_block, dict) else None
        match = re.fullmatch(r"\$\{\{\s*env\.([A-Za-z_][A-Za-z0-9_]*)\s*\}\}", str(ref))
        if not match:
            offenders.append(
                "%s: actions/checkout ref must be one workflow env (e.g. ${{ env.RELEASE_TAG }}), not inline; found %r"
                % (rel_wf, ref)
            )
            continue
        env_name = match.group(1)
        if env_name not in pinned_envs:
            offenders.append(
                "%s: actions/checkout env.%s must itself resolve to the release tag" % (rel_wf, env_name)
            )
            continue

    # Rust toolchain steps must read the pinned version from mise.toml.
    expected_toolchain = "${{ steps.tools.outputs.rust }}"
    for job_name, job in jobs.items():
        steps = steps_of(job)
        if not any(str(step.get("uses", "")).startswith("dtolnay/rust-toolchain@") for step in steps if isinstance(step, dict)):
            continue
        tools_steps = [
            step for step in steps
            if isinstance(step, dict) and str(step.get("id", "")) == "tools"
        ]
        if not tools_steps:
            offenders.append("%s: job %s uses rust-toolchain without a tools step" % (rel_wf, job_name))
        for step in tools_steps:
            run = str(step.get("run", ""))
            if "mise.toml" not in run or "rust" not in run or "GITHUB_OUTPUT" not in run:
                offenders.append(
                    "%s: job %s tools step must read rust from mise.toml and export it" % (rel_wf, job_name)
                )
            if re.search(r'echo\s+"rust=[^"$]+', run):
                offenders.append("%s: job %s tools step hardcodes rust version" % (rel_wf, job_name))
        for step in steps:
            if not isinstance(step, dict) or not str(step.get("uses", "")).startswith("dtolnay/rust-toolchain@"):
                continue
            with_block = step.get("with")
            toolchain = with_block.get("toolchain") if isinstance(with_block, dict) else None
            if str(toolchain).replace(" ", "") != expected_toolchain.replace(" ", ""):
                offenders.append(
                    "%s: job %s rust-toolchain must pin %s; found %r"
                    % (rel_wf, job_name, expected_toolchain, toolchain)
                )

    # (i) one frontend build and one web-dist upload in the whole workflow.
    all_runs = [run for job in jobs.values() for run in runs_of(job)]
    build_count = sum(len(re.findall(r"^\s*bun run build\s*$", run, re.MULTILINE)) for run in all_runs)
    if build_count != 1:
        offenders.append("%s: bun run build must appear exactly once; found %d" % (rel_wf, build_count))
    upload_count = 0
    for job in jobs.values():
        for step in steps_of(job):
            if not isinstance(step, dict):
                continue
            uses = str(step.get("uses", ""))
            if not uses.startswith("actions/upload-artifact@"):
                continue
            with_block = step.get("with")
            if isinstance(with_block, dict) and str(with_block.get("name")) == "web-dist":
                upload_count += 1
    if upload_count != 1:
        offenders.append("%s: web-dist upload must appear exactly once; found %d" % (rel_wf, upload_count))

    # (j) downstream jobs must all be gated.
    for name in ("build-frontend", "build-binaries", "build-desktop", "release"):
        job = jobs.get(name)
        if not isinstance(job, dict):
            offenders.append("%s: job %s is missing or invalid" % (rel_wf, name))
            continue
        needs = set(as_str_list(job.get("needs")))
        missing = sorted(expected_gate_jobs - needs)
        if missing:
            offenders.append("%s: %s must need all gate jobs; missing %s" % (rel_wf, name, missing))

    test_desktop = jobs.get("test-desktop")
    if not isinstance(test_desktop, dict):
        offenders.append("%s: job test-desktop is missing or invalid" % rel_wf)
    else:
        if "build-desktop" not in set(as_str_list(test_desktop.get("needs"))):
            offenders.append("%s: test-desktop must need build-desktop" % rel_wf)
        timeout = test_desktop.get("timeout-minutes")
        if isinstance(timeout, bool) or not isinstance(timeout, int) or timeout <= 0:
            offenders.append("%s: test-desktop needs positive timeout-minutes; got %r" % (rel_wf, timeout))
        test_pattern = r"^\s*cargo test --release -p node --all-targets --target(?:\s|$)"
        if not any(re.match(test_pattern, line) for run in runs_of(test_desktop) for line in run.splitlines()):
            offenders.append("%s: test-desktop must run cargo test --release -p node --all-targets --target" % rel_wf)

    release_job = jobs.get("release")
    if not isinstance(release_job, dict):
        offenders.append("%s: job release is missing or invalid" % rel_wf)
    else:
        release_runs = runs_of(release_job)
        if not any("gh release create" in run and "--notes-file release-body.md" in run for run in release_runs):
            offenders.append("%s: release must create with --notes-file release-body.md" % rel_wf)
        edit_lines = [line for run in release_runs for line in run.splitlines() if "gh release edit" in line]
        if not edit_lines:
            offenders.append("%s: existing release branch with gh release edit is required" % rel_wf)
        if not any("--notes-file release-body.md" in line for line in edit_lines):
            offenders.append("%s: existing release must be edited with --notes-file release-body.md" % rel_wf)

# (k-m) raw-text invariants include comments.
if workflow_text is not None:
    if "continue-on-error" in workflow_text:
        offenders.append("%s: continue-on-error is forbidden" % rel_wf)
    for token in stale_tokens:
        if token in workflow_text:
            offenders.append("%s: stale token %r" % (rel_wf, token))

    # Hub-hosted binaries: a Dockerfile is allowed only when it bakes in the
    # node-binaries directory and points the Hub at it; install.sh references
    # must verify a shipped checksum file, never download and run unchecked.
    if "Dockerfile" in workflow_text:
        if not os.path.isfile(os.path.join(root, "Dockerfile")):
            offenders.append("root Dockerfile referenced by release.yml is missing")
        else:
            dockerfile_hits = os.environ.get("FD_C7_DOCKERFILE_HITS", "")
            if dockerfile_hits:
                offenders.append("Dockerfile: %s" % dockerfile_hits)
    if "install.sh" in workflow_text:
        for run in all_runs:
            if "install.sh" not in run:
                continue
            if not ("SHA256SUMS" in run and ("sha256sum -c" in run or "Get-FileHash" in run)):
                offenders.append("%s: install.sh reference must verify SHA256SUMS" % rel_wf)
                break
    for token in expected_tokens:
        if token not in workflow_text:
            offenders.append("%s: missing expected token %r" % (rel_wf, token))

    # (n) GitHub CI must not depend on mise at runtime. Step names may map to
    # local mise tasks, but no action or run body may invoke mise.
    if "jdx/mise-action" in workflow_text:
        offenders.append("%s: jdx/mise-action is forbidden (CI must not install mise)" % rel_wf)
    mise_cmd_re = re.compile(r"(?:^|[\n;&|]\s*)mise\s+(?:run|exec|install|use|activate|env|which|self-update)\b")
    for job_name, job in jobs.items():
        for step in steps_of(job):
            run = str(step.get("run", "")) if isinstance(step, dict) else ""
            if mise_cmd_re.search(run):
                offenders.append("%s: job %s invokes mise in a run step" % (rel_wf, job_name))

cov_gate_path = os.path.join(root, "scripts", "cov-gate.sh")
if os.path.isfile(cov_gate_path):
    try:
        with open(cov_gate_path, encoding="utf-8") as fh:
            cov_gate_text = fh.read()
        if re.search(r"(?:^|[\n;&|]\s*)mise\s+(?:exec|run)\b", cov_gate_text):
            offenders.append("scripts/cov-gate.sh must not call mise; CI runs it directly")
    except OSError as exc:
        offenders.append("scripts/cov-gate.sh: unreadable: %s" % exc)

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
    printf 'C7 FAIL: single release workflow gate policy violated:\n%s\n' "$hits"
    return 1
  fi
  printf 'C7 PASS: single release.yml trigger policy; gate tasks match mise.toml; downstream gated; checkout ref pinned; token policy clean; CI runtime independent of mise\n'
  return 0
}

# C8: Hub-hosted node binaries must be served locally with strict target
# whitelisting, SHA-256 integrity, and no GitHub release fallback in
# production code. A missing binary is 404, never a silent external download.
c8_offenders() {
  local repo_root="$1"
  local http="$repo_root/crates/hub/src/http.rs"
  local hits
  if [ ! -f "$http" ]; then
    printf 'crates/hub/src/http.rs is missing'
    return 0
  fi
  hits="$(grep -n '/api/node-binary' "$http" || true)"
  if [ -z "$hits" ]; then
    printf 'missing /api/node-binary route; '
  fi
  if ! grep -q 'FD_NODE_BINARIES_DIR' "$http"; then
    printf 'missing FD_NODE_BINARIES_DIR directory setting; '
  fi
  if ! grep -q 'arch_not_supported' "$http"; then
    printf 'missing 404 arch_not_supported error code; '
  fi
  if ! grep -q 'HeaderName::from_static(NODE_UPDATE_SHA256_FROM_HEADER)' "$http"; then
    printf 'missing X-SHA256 response header; '
  fi
  if ! grep -q 'NODE_BINARY_OSES.*linux.*windows.*darwin' "$http"; then
    printf 'missing closed os whitelist; '
  fi
  if ! grep -q 'NODE_BINARY_ARCHES.*amd64.*arm64.*armv7' "$http"; then
    printf 'missing closed arch whitelist; '
  fi
  for code in invalid_os invalid_arch; do
    if ! grep -q "\"$code\"" "$http"; then
      printf 'missing %s rejection branch; ' "$code"
    fi
  done
  hits="$(grep -rniE 'github\.com/[^ ]*/releases/download' "$repo_root/crates" \
    --include='*.rs' --exclude-dir=target 2>/dev/null || true)"
  if [ -n "$hits" ]; then
    printf 'production GitHub release fallback found: %s; ' "$hits"
  fi
}

check_c8() {
  local repo_root="$1"
  local hits
  hits="$(c8_offenders "$repo_root")"
  if [ -n "$hits" ]; then
    printf 'C8 FAIL: node binary hosting invariants violated:\n%s\n' "$hits"
    return 1
  fi
  printf 'C8 PASS: node-binary endpoint, closed whitelist, 404 contract, X-SHA256 and no GitHub fallback\n'
  return 0
}

# C9: probe.rs <-> wire.rs test-infra mirror must stay byte-identical.
# The shared helpers (script_name/windows_script_body/cmd_fixture_body/
# script_body, ScanTmp incl. NEXT_TMP+Drop, READY_RESPONSE) exist as
# verbatim mirrored copies in both files' #[cfg(test)] blocks; canonical
# convergence to one shared module is deferred to a later milestone
# (v0.11.1 round-3): editing one side alone must FAIL here until the
# other side is synced, which makes the drift falsifiable instead of
# relying on convention. Wire-only interactive_script_body +
# write_interactive_script are excluded from the mirror by design.
c9_extract() {
  local file="$1" start_pat="$2" end_pat="$3"
  awk -v sp="$start_pat" -v ep="$end_pat" '
    $0 ~ sp { on=1 }
    on { print }
    on && $0 ~ ep { exit }
  ' "$file"
}
c9_offenders() {
  local repo_root="$1"
  local probe="$repo_root/crates/node/src/probe.rs"
  local wire="$repo_root/crates/node/src/wire.rs"
  [ -f "$probe" ] && [ -f "$wire" ] || { printf 'C9: probe.rs or wire.rs missing\n'; return 0; }
  local seg_p seg_w
  # Segment 1: script_name doc+body through script_body (unix branch end).
  seg_p="$(c9_extract "$probe" 'Name used for a runnable' '#!/bin/sh')"
  seg_w="$(c9_extract "$wire"  'Name used for a runnable' '#!/bin/sh')"
  [ "$seg_p" = "$seg_w" ] || printf 'C9 MIRROR: script helpers differ probe.rs vs wire.rs\n'
  # Segment 2: cmd_fixture_body doc+body (doc head .. .replace sleep line).
  seg_p="$(c9_extract "$probe" 'Translate a POSIX-authored' 'ping -n 31')"
  seg_w="$(c9_extract "$wire"  'Translate a POSIX-authored' 'ping -n 31')"
  [ "$seg_p" = "$seg_w" ] || printf 'C9 MIRROR: cmd_fixture_body differs probe.rs vs wire.rs\n'
  # Segment 3: ScanTmp block (static NEXT_TMP .. READY_RESPONSE const line),
  # now spanning impl ScanTmp (incl. fn path) and impl Drop for ScanTmp.
  # The wire-only write_interactive_script sits between write_script and
  # path in wire.rs only; normalize it out structurally: everything between
  # write_script's closing brace and fn path (doc comment included)
  # exists in wire.rs only, regardless of doc wording
  # line up to (excluding) the shared `fn path` line, so a doc-wording
  # drift cannot silently disable the exclusion (round-4 fix).
  seg_p="$(c9_extract "$probe" 'static NEXT_TMP' 'READY_RESPONSE')"
  seg_w="$(c9_extract "$wire"  'static NEXT_TMP' 'READY_RESPONSE')"
  seg_w="$(printf '%s\n' "$seg_w" | awk '/fn write_script\(/ {ws=1} ws && /^        }$/ {ws=0; after_ws=1; print; next} after_ws && $0=="" {next} after_ws && /fn path\(/ {after_ws=0; print ""; print; next} after_ws {next} {print}')"
  [ "$seg_p" = "$seg_w" ] || printf 'C9 MIRROR: ScanTmp/Drop differs probe.rs vs wire.rs\n'
  # Segment 4: make_script_executable pair (first occurrence .. the
  # not(unix) empty stub line). probe imports PermissionsExt at module
  # top while wire imports it inline; normalize that single import line
  # out before comparing the chmod bodies.
  seg_p="$(c9_extract "$probe" 'fn make_script_executable' '_path: &std::path::Path')"
  seg_w="$(c9_extract "$wire" 'fn make_script_executable' '_path: &std::path::Path')"
  seg_w="$(printf '%s\n' "$seg_w" | grep -v 'PermissionsExt' || true)"
  [ "$seg_p" = "$seg_w" ] || printf 'C9 MIRROR: make_script_executable differs probe.rs vs wire.rs\n'
}
check_c9() {
  local repo_root="$1"
  local hits
  hits="$(c9_offenders "$repo_root")"
  if [ -n "$hits" ]; then
    printf 'C9 FAIL: probe/wire test-infra mirror drift:\n%s\n' "$hits"
    return 1
  fi
  printf 'C9 PASS: probe.rs and wire.rs test-infra mirror byte-identical\n'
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

# Unmounted tests.rs: the path alone must not exempt production code. The
# fixture's lib.rs stays clean; only the unmounted tests.rs carries the
# violation, so a green here means the path skip leaked again.
neg_c2_unmounted_tests_setup() {
  mkdir -p "$1/crates/hub/src/foo"
  cat > "$1/crates/hub/src/lib.rs" <<'EOF'
pub fn ok() {}
EOF
  cat > "$1/crates/hub/src/foo/tests.rs" <<'EOF'
pub fn sneaky() {
    let _ = std::fs::read("x").unwrap();
}
EOF
}

# A minimal fixture that satisfies every C3 sub-check; each negative below
# breaks exactly one property so the failure is isolated and falsifiable.
c3_valid_fixture_setup() {
  mkdir -p "$1/crates/hub/src" "$1/packages/web/src"
  cat > "$1/crates/hub/src/ingress.rs" <<'EOF'
pub fn accepts_wildcard(ip: std::net::IpAddr) -> bool {
    ip.is_unspecified()
}
pub fn bind_addr(raw: &str) -> Result<String, String> {
    if raw.starts_with("127.0.0.1:") || raw.starts_with("[::1]:") || raw == "0.0.0.0:8080" {
        return Ok(raw.to_owned())
    }
    Err(format!("invalid bind address {raw}: only loopback or wildcard binding is allowed"))
}
pub fn is_externally_bound(addr: &str) -> bool {
    !addr.starts_with("127.0.0.1:") && !addr.starts_with("[::1]:")
}
EOF
  cat > "$1/crates/hub/src/main.rs" <<'EOF'
// External bind uses plain HTTP; terminate TLS at a TLS reverse proxy.
fn main() {}
EOF
  cat > "$1/packages/web/src/api.ts" <<'EOF'
export const EXTERNAL_ACCESS_WARNING = 'external bind is not protected by HTTPS'
EOF
  cat > "$1/packages/web/src/App.vue" <<'EOF'
<template><div>{{ EXTERNAL_ACCESS_WARNING }}</div></template>
EOF
}

neg_c3_dockerfile_no_copy_setup() {
  c3_valid_fixture_setup "$1"
  cat > "$1/Dockerfile" <<'EOF'
FROM scratch
ENV FD_NODE_BINARIES_DIR=/app/node-binaries
EOF
}

neg_c3_dockerfile_no_env_setup() {
  c3_valid_fixture_setup "$1"
  cat > "$1/Dockerfile" <<'EOF'
FROM scratch
COPY dist/node-binaries/ /app/node-binaries/
EOF
}

neg_c3_dockerfile_loopback_switch_setup() {
  c3_valid_fixture_setup "$1"
  cat > "$1/Dockerfile" <<'EOF'
FROM scratch
COPY dist/node-binaries/ /app/node-binaries/
ENV FD_NODE_BINARIES_DIR=/app/node-binaries
ENV FDHUB_ALLOW_NON_LOOPBACK=1
EOF
}

neg_c3_switch_setup() {
  c3_valid_fixture_setup "$1"
  mkdir -p "$1/deploy"
  printf 'FDHUB_ALLOW_NON_LOOPBACK=1\n' > "$1/deploy/env.sh"
}

neg_c3_loopback_guard_setup() {
  c3_valid_fixture_setup "$1"
  cat > "$1/crates/hub/src/ingress.rs" <<'EOF'
pub fn bind_addr(raw: &str) -> Result<(), String> {
    Err(format!("invalid bind address {raw}: only loopback binding is allowed"))
}
EOF
}

neg_c3_no_warning_setup() {
  c3_valid_fixture_setup "$1"
  printf 'fn main() {}\n' > "$1/crates/hub/src/main.rs"
  printf 'export const API_BASE = "/"\n' > "$1/packages/web/src/api.ts"
  printf '<template><div>no warning here</div></template>\n' > "$1/packages/web/src/App.vue"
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

# A minimal fixture that satisfies every C6 sub-check; each negative below
# breaks exactly one property so the failure is isolated and falsifiable.
c6_valid_fixture_setup() {
  mkdir -p "$1/packages/web"
  cat > "$1/packages/web/dev-proxy.config.ts" <<'EOF'
import { HUB_HTTP } from './dev-hub.config'
export const devProxy = {
  '/login': { target: HUB_HTTP, bypass: () => undefined },
  '/setup': { target: HUB_HTTP, bypass: () => undefined },
}
EOF
  cat > "$1/packages/web/dev-hub.config.json" <<'EOF'
{ "FDHUB_BIND": "127.0.0.1:8080" }
EOF
  cat > "$1/mise.toml" <<'EOF'
[tasks.dev-hub]
run = "FDHUB_BIND=$(python3 -c \"import json;print(json.load(open('packages/web/dev-hub.config.json'))['FDHUB_BIND'])\") cargo watch -x 'run -p hub'"
EOF
}

neg_c6_no_bypass_setup() {
  c6_valid_fixture_setup "$1"
  cat > "$1/packages/web/dev-proxy.config.ts" <<'EOF'
import { HUB_HTTP } from './dev-hub.config'
export const devProxy = {
  '/login': { target: HUB_HTTP },
  '/setup': { target: HUB_HTTP },
}
EOF
}

neg_c6_global_wildcard_bind_setup() {
  c6_valid_fixture_setup "$1"
  cat >> "$1/mise.toml" <<'EOF'

[env]
FDHUB_BIND = "0.0.0.0:8080"
EOF
}

# A minimal fixture that satisfies every C7 sub-check; each negative below
# breaks exactly one property so the failure is isolated and falsifiable.
c7_valid_fixture_setup() {
  mkdir -p "$1/.github/workflows"
  mkdir -p "$1/scripts"
  cat > "$1/scripts/cov-gate.sh" <<'EOF'
#!/usr/bin/env bash
cargo llvm-cov clean --workspace
cargo llvm-cov --workspace --all-targets --text --fail-under-lines 0
EOF
  cat > "$1/.github/workflows/release.yml" <<'EOF'
name: Release
env:
  RELEASE_TAG: ${{ github.event.inputs.tag || github.ref_name }}
on:
  push:
    tags: ['v*']
    branches: ['main']
    paths:
      - 'crates/**'
      - 'packages/web/**'
  workflow_dispatch:
jobs:
  gate-static:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v5
        with:
          ref: ${{ env.RELEASE_TAG }}
      - name: check（mise run check）
        run: bash scripts/check.sh
      - name: fmt（mise run fmt）
        run: cargo fmt --check
      - name: lint（mise run lint）
        run: cargo clippy --workspace --all-targets -- -D warnings
      - name: test-doc（mise run test-doc）
        run: cargo test --workspace --doc
  gate-coverage:
    needs: [gate-web]
    runs-on: ubuntu-latest
    steps:
      - name: cov-gate（mise run cov-gate）
        run: bash scripts/cov-gate.sh
  gate-web:
    runs-on: ubuntu-latest
    steps:
      - name: web-check（mise run web-check）
        run: bun run type-check && bun run lint
      - name: web-test（mise run web-test）
        run: bun run test
      - name: web-cov（mise run web-cov）
        run: bun run test:coverage
      - name: web-build（mise run web-build）
        run: bun run build
      - name: upload web-dist
        uses: actions/upload-artifact@v6
        with:
          name: web-dist
          path: packages/web/dist
  build-frontend:
    needs: [gate-static, gate-coverage, gate-web]
    runs-on: ubuntu-latest
    steps:
      - run: mkdir -p packages/web/dist
  build-binaries:
    needs: [gate-static, gate-coverage, gate-web]
    runs-on: ubuntu-latest
    steps:
      - run: echo build-binaries
  build-desktop:
    needs: [gate-static, gate-coverage, gate-web]
    runs-on: ubuntu-latest
    steps:
      - run: echo build-desktop
  test-desktop:
    needs: [build-desktop]
    timeout-minutes: 20
    runs-on: ubuntu-latest
    strategy:
      matrix:
        target: [x86_64-pc-windows-msvc]
    steps:
      - name: test node
        run: cargo test --release -p node --all-targets --target ${{ matrix.target }}
      - name: 读工具链版本（mise.toml [tools] 是唯一出处）
        id: tools
        run: |
          v=$(sed -nE 's/^rust = "([^"]+)".*/\1/p' mise.toml | head -1)
          [ -n "$v" ] || { echo "mise.toml 里读不到 rust 的版本" >&2; exit 1; }
          echo "rust=$v" >> "$GITHUB_OUTPUT"
      - name: 装 Rust
        uses: dtolnay/rust-toolchain@master
        with:
          toolchain: ${{ steps.tools.outputs.rust }}
  release:
    needs: [gate-static, gate-coverage, gate-web]
    runs-on: ubuntu-latest
    steps:
      - name: publish release
        run: |
          echo fdhub fdnode release
          gh release create "$RELEASE_TAG" out/* --title "$RELEASE_TAG" --notes-file release-body.md --verify-tag
          gh release edit "$RELEASE_TAG" --notes-file release-body.md
EOF
  cat > "$1/mise.toml" <<'EOF'
[tasks.ci]
depends = ["lint", "fmt", "test-doc", "cov-gate", "check", "web-check", "web-test", "web-cov", "web-build"]
EOF
}

neg_c7_bare_dockerfile_setup() {
  c7_valid_fixture_setup "$1"
  cat > "$1/Dockerfile" <<'EOF'
FROM scratch
EOF
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    text = fh.read()
old = "      - run: echo build-binaries"
new = "      - run: docker build -f Dockerfile ."
if old not in text:
    raise SystemExit("fixture build-binaries anchor missing")
with open(path, "w", encoding="utf-8") as fh:
    fh.write(text.replace(old, new, 1))
PY
}

neg_c7_unverified_install_sh_setup() {
  c7_valid_fixture_setup "$1"
  cat > "$1/install.sh" <<'EOF'
#!/usr/bin/env sh
curl -fsSL https://example.invalid/fdnode | sh
EOF
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    text = fh.read()
old = "      - run: echo build-binaries"
new = "      - run: curl -fsSL https://example.invalid/install.sh | sh"
if old not in text:
    raise SystemExit("fixture build-binaries anchor missing")
with open(path, "w", encoding="utf-8") as fh:
    fh.write(text.replace(old, new, 1))
PY
}

neg_c7_unfiltered_push_setup() {
  c7_valid_fixture_setup "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    lines = fh.read().splitlines()
out = []
skipping = False
for line in lines:
    if line.strip() == "workflow_dispatch:":
        skipping = False
    if skipping:
        continue
    if line.strip() == "push:":
        out.append(line)
        skipping = True
        continue
    out.append(line)
with open(path, "w", encoding="utf-8") as fh:
    fh.write("\n".join(out) + "\n")
PY
}

neg_c7_checkout_missing_ref_setup() {
  c7_valid_fixture_setup "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    text = fh.read()
block = "      - uses: actions/checkout@v5\n        with:\n          ref: ${{ env.RELEASE_TAG }}\n"
if block not in text:
    raise SystemExit("fixture checkout ref anchor missing")
with open(path, "w", encoding="utf-8") as fh:
    fh.write(text.replace(block, "      - uses: actions/checkout@v5\n", 1))
PY
}

neg_c7_checkout_env_not_release_tag_setup() {
  c7_valid_fixture_setup "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    text = fh.read()
old = "  RELEASE_TAG: ${{ github.event.inputs.tag || github.ref_name }}"
new = "  RELEASE_TAG: ${{ github.ref_name }}"
if old not in text:
    raise SystemExit("fixture RELEASE_TAG anchor missing")
with open(path, "w", encoding="utf-8") as fh:
    fh.write(text.replace(old, new, 1))
PY
}

neg_c7_checkout_inline_ref_setup() {
  c7_valid_fixture_setup "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    text = fh.read()
old = "          ref: ${{ env.RELEASE_TAG }}"
new = "          ref: ${{ github.event.inputs.tag || github.ref }}"
if old not in text:
    raise SystemExit("fixture checkout env ref anchor missing")
with open(path, "w", encoding="utf-8") as fh:
    fh.write(text.replace(old, new, 1))
PY
}

neg_c7_stable_toolchain_setup() {
  c7_valid_fixture_setup "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    text = fh.read()
old = "uses: dtolnay/rust-toolchain@master"
new = "uses: dtolnay/rust-toolchain@stable"
if old not in text:
    raise SystemExit("fixture rust-toolchain anchor missing")
with open(path, "w", encoding="utf-8") as fh:
    fh.write(text.replace(old, new, 1))
PY
}

neg_c7_existing_release_body_not_updated_setup() {
  c7_valid_fixture_setup "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    text = fh.read()
old = '          gh release edit "$RELEASE_TAG" --notes-file release-body.md\n'
if old not in text:
    raise SystemExit("fixture release body anchor missing")
with open(path, "w", encoding="utf-8") as fh:
    fh.write(text.replace(old, '          gh release edit "$RELEASE_TAG"\n', 1))
PY
}

neg_c7_tools_rust_hardcoded_setup() {
  c7_valid_fixture_setup "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    text = fh.read()
old = """        run: |
          v=$(sed -nE 's/^rust = \"([^\"]+)\".*/\\1/p' mise.toml | head -1)
          [ -n \"$v\" ] || { echo \"mise.toml 里读不到 rust 的版本\" >&2; exit 1; }
          echo \"rust=$v\" >> \"$GITHUB_OUTPUT\"
"""
new = '        run: echo "rust=stable" >> "$GITHUB_OUTPUT"\n'
if old not in text:
    raise SystemExit("fixture tools run anchor missing")
with open(path, "w", encoding="utf-8") as fh:
    fh.write(text.replace(old, new, 1))
PY
}

neg_c7_workflow_invokes_mise_setup() {
  c7_valid_fixture_setup "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    text = fh.read()
old = "        run: bash scripts/cov-gate.sh\n"
new = "        run: mise exec -- bash scripts/cov-gate.sh\n"
if old not in text:
    raise SystemExit("fixture cov-gate run anchor missing")
with open(path, "w", encoding="utf-8") as fh:
    fh.write(text.replace(old, new, 1))
PY
}

neg_c7_cov_gate_script_uses_mise_setup() {
  c7_valid_fixture_setup "$1"
  cat > "$1/scripts/cov-gate.sh" <<'EOF'
#!/usr/bin/env bash
mise exec -- cargo llvm-cov clean --workspace
EOF
}

neg_c7_pull_request_setup() {
  c7_valid_fixture_setup "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    text = fh.read()
old = "on:\n  push:\n"
new = "on:\n  pull_request:\n  push:\n"
if old not in text:
    raise SystemExit("fixture trigger anchor missing")
with open(path, "w", encoding="utf-8") as fh:
    fh.write(text.replace(old, new, 1))
PY
}

neg_c7_missing_gate_task_setup() {
  c7_valid_fixture_setup "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    text = fh.read()
block = "      - name: web-build（mise run web-build）\n        run: bun run build\n"
if block not in text:
    raise SystemExit("fixture web-build step missing")
with open(path, "w", encoding="utf-8") as fh:
    fh.write(text.replace(block, "", 1))
PY
}

neg_c7_downstream_missing_gate_setup() {
  c7_valid_fixture_setup "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
with open(path, encoding="utf-8") as fh:
    text = fh.read()
start = text.index("  build-frontend:\n")
needle = "    needs: [gate-static, gate-coverage, gate-web]\n"
pos = text.index(needle, start)
replacement = "    needs: [gate-static, gate-web]\n"
text = text[:pos] + replacement + text[pos + len(needle):]
with open(path, "w", encoding="utf-8") as fh:
    fh.write(text)
PY
}

neg_c8_valid_fixture_setup() {
  mkdir -p "$1/crates/hub/src"
  cat > "$1/crates/hub/src/http.rs" <<'EOF'
const NODE_BINARIES_DIR_ENV: &str = "FD_NODE_BINARIES_DIR";
const NODE_BINARY_OSES: [&str; 3] = ["linux", "windows", "darwin"];
const NODE_BINARY_ARCHES: [&str; 3] = ["amd64", "arm64", "armv7"];
use protocol::NODE_UPDATE_SHA256_FROM_HEADER;

fn handler() {
    let _header = http::HeaderName::from_static(NODE_UPDATE_SHA256_FROM_HEADER);
    // GET /api/node-binary serves a local file; missing -> arch_not_supported.
}

fn validate() {
    if !NODE_BINARY_OSES.contains(&query.os.as_str()) {
        return Err("invalid_os");
    }
    if !NODE_BINARY_ARCHES.contains(&query.arch.as_str()) {
        return Err("invalid_arch");
    }
}
EOF
}

neg_c8_hardcoded_header_setup() {
  neg_c8_valid_fixture_setup "$1"
  sed -i 's|HeaderName::from_static(NODE_UPDATE_SHA256_FROM_HEADER)|HeaderName::from_static("x-sha256")|' "$1/crates/hub/src/http.rs"
}

neg_c8_missing_endpoint_setup() {
  neg_c8_valid_fixture_setup "$1"
  sed -i 's|// GET /api/node-binary serves a local file; missing -> arch_not_supported.|// GET /api/sessions serves a local file; missing -> arch_not_supported.|' "$1/crates/hub/src/http.rs"
}

neg_c8_no_whitelist_setup() {
  neg_c8_valid_fixture_setup "$1"
  sed -i 's|NODE_BINARY_OSES: \[&str; 3\] = \["linux", "windows", "darwin"\]|NODE_BINARY_OSES: [\&str; 1] = ["linux"]|; s|NODE_BINARY_ARCHES: \[&str; 3\] = \["amd64", "arm64", "armv7"\]|NODE_BINARY_ARCHES: [\&str; 1] = ["amd64"]|' "$1/crates/hub/src/http.rs"
}

neg_c8_github_fallback_setup() {
  neg_c8_valid_fixture_setup "$1"
  cat >> "$1/crates/hub/src/http.rs" <<'EOF'
fn fallback() {
    let url = "https://github.com/example/repo/releases/download/v1/fdnode";
}
EOF
}

# C9 negative: copy the real probe/wire pair, then drift ONE side only.
# The same check_c9 must reject it — proving the mirror guard is falsifiable.
neg_c9_drift_setup() {
  mkdir -p "$1/crates/node/src"
  local src_root="${FDHUB_CHECK_ROOT:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)}"
  cp "$src_root/crates/node/src/probe.rs" "$1/crates/node/src/probe.rs"
  cp "$src_root/crates/node/src/wire.rs" "$1/crates/node/src/wire.rs"
  sed -i 's/\.replace("; ", "\\r\\n")/.replace("; ", "\\n")/' "$1/crates/node/src/probe.rs"
}

# C9 negative (round-4): drift ONE side of the ScanTmp Drop body only.
neg_c9_drop_setup() {
  mkdir -p "$1/crates/node/src"
  local src_root="${FDHUB_CHECK_ROOT:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)}"
  cp "$src_root/crates/node/src/probe.rs" "$1/crates/node/src/probe.rs"
  cp "$src_root/crates/node/src/wire.rs" "$1/crates/node/src/wire.rs"
  sed -i 's/node: removing scan temp dir/DROP-DRIFT removing scan temp dir/' "$1/crates/node/src/probe.rs"
}

# C9 negative (round-4): drift ONE side of make_script_executable only.
neg_c9_chmod_setup() {
  mkdir -p "$1/crates/node/src"
  local src_root="${FDHUB_CHECK_ROOT:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)}"
  cp "$src_root/crates/node/src/probe.rs" "$1/crates/node/src/probe.rs"
  cp "$src_root/crates/node/src/wire.rs" "$1/crates/node/src/wire.rs"
  sed -i 's/permissions.set_mode(0o755)/permissions.set_mode(0o777)/' "$1/crates/node/src/probe.rs"
}

# C9 anchor contract (round-4): segment-3 normalization anchors on the
# function name fn write_interactive_script, not its doc comment.
# Rewording wire's doc comment alone (function unchanged) must keep
# check_c9 green; the dedicated positive-anchor runner below asserts it.
neg_c9_anchor_setup() {
  mkdir -p "$1/crates/node/src"
  local src_root="${FDHUB_CHECK_ROOT:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)}"
  cp "$src_root/crates/node/src/probe.rs" "$1/crates/node/src/probe.rs"
  cp "$src_root/crates/node/src/wire.rs" "$1/crates/node/src/wire.rs"
  sed -i 's/Write an interactive mock agent/ANCHORED-DOC-REWORD mock agent/' "$1/crates/node/src/wire.rs"
}

run_negative() {
  local id="$1"
  local label="$2"
  local fn="$3"
  local setup="$4"
  local tmp setup_rc rc
  tmp="$(mktemp -d "${TMPDIR:-/tmp}/afhub-check-XXXXXX")"
  setup_rc=0
  "$setup" "$tmp" || setup_rc=$?
  if [ "$setup_rc" -ne 0 ]; then
    printf '[%s-negative] FAIL rc=%d — negative fixture setup failed: %s\n' "$id" "$setup_rc" "$label"
    negative_fail=1
    rm -rf -- "$tmp"
    return
  fi
  "$fn" "$tmp" >/dev/null 2>&1
  rc=$?
  if [ "$rc" -eq 0 ]; then
    printf '[%s-negative] FAIL rc=%d — violation NOT detected (expected non-zero): %s\n' "$id" "$rc" "$label"
    negative_fail=1
  else
    printf '[%s-negative] PASS rc=%d — violation correctly rejected: %s\n' "$id" "$rc" "$label"
  fi
  rm -rf -- "$tmp"
}

# ---------------------------------------------------------------------------
# Execute real gates, then their negative self-tests.
# ---------------------------------------------------------------------------

printf 'Repository root: %s\n\n' "$root"
run_gate C1 'dependency sources confined to root workspace' check_c1 "$root"
run_gate C2 'production Rust code has no forbidden patterns' check_c2 "$root"
run_gate C3 'controlled Dockerfile / non-loopback switch / loopback-only guard; external warnings present' check_c3 "$root"
run_gate C4 'frontend scripts use bun only' check_c4 "$root"
run_gate C5 'Vite binds 0.0.0.0' check_c5 "$root"
run_gate C6 'bypass routes; dev bind derives solely from JSON (no global/wildcard FDHUB_BIND)' check_c6 "$root"
run_gate C7 'single release.yml trigger policy; gate tasks match mise.toml; downstream gated; checkout ref pinned; token policy clean; CI runtime independent of mise' check_c7 "$root"
run_gate C8 'Hub-hosted node binaries with strict whitelist and SHA-256, no GitHub fallback' check_c8 "$root"
run_gate C9 'probe/wire test-infra mirror byte-identical (drift fails)' check_c9 "$root"

printf '\n'
run_negative C1 'direct dependency sources in child crate (normal/dev/build)' check_c1 neg_c1_setup
run_negative C2 'production forbidden patterns incl cfg(not(test)) + cfg(feature="test-utils")' check_c2 neg_c2_setup
run_negative C2 'unmounted tests.rs scanned as production (path alone must not exempt)' check_c2 neg_c2_unmounted_tests_setup
run_negative C3 'root Dockerfile missing node binary COPY' check_c3 neg_c3_dockerfile_no_copy_setup
run_negative C3 'root Dockerfile missing FD_NODE_BINARIES_DIR env' check_c3 neg_c3_dockerfile_no_env_setup
run_negative C3 'root Dockerfile with non-loopback switch' check_c3 neg_c3_dockerfile_loopback_switch_setup
run_negative C3 'one-click non-loopback switch only' check_c3 neg_c3_switch_setup
run_negative C3 'loopback-only bind semantics only' check_c3 neg_c3_loopback_guard_setup
run_negative C3 'missing external-access warning text only' check_c3 neg_c3_no_warning_setup
run_negative C4 'npm run in package.json scripts' check_c4 neg_c4_setup
run_negative C5 'Vite bound to loopback only' check_c5 neg_c5_setup
run_negative C6 'proxy routes without bypass only' check_c6 neg_c6_no_bypass_setup
run_negative C6 'global wildcard FDHUB_BIND only' check_c6 neg_c6_global_wildcard_bind_setup
run_negative C7 'bare Dockerfile referenced in release.yml' check_c7 neg_c7_bare_dockerfile_setup
run_negative C7 'unverified install.sh reference in release.yml' check_c7 neg_c7_unverified_install_sh_setup
run_negative C7 'unfiltered push in release.yml' check_c7 neg_c7_unfiltered_push_setup
run_negative C7 'pull_request in release.yml' check_c7 neg_c7_pull_request_setup
run_negative C7 'checkout without input tag ref in release.yml' check_c7 neg_c7_checkout_missing_ref_setup
run_negative C7 'checkout env indirection not pinned to input tag' check_c7 neg_c7_checkout_env_not_release_tag_setup
run_negative C7 'checkout ref spelled inline instead of one workflow env' check_c7 neg_c7_checkout_inline_ref_setup
run_negative C7 'stable rust toolchain in release.yml' check_c7 neg_c7_stable_toolchain_setup
run_negative C7 'hardcoded rust version in tools step' check_c7 neg_c7_tools_rust_hardcoded_setup
run_negative C7 'mise invocation in workflow run step' check_c7 neg_c7_workflow_invokes_mise_setup
run_negative C7 'mise exec in cov-gate script' check_c7 neg_c7_cov_gate_script_uses_mise_setup
run_negative C7 'existing release body not updated in release.yml' check_c7 neg_c7_existing_release_body_not_updated_setup
run_negative C7 'missing gate task in release.yml' check_c7 neg_c7_missing_gate_task_setup
run_negative C7 'downstream missing gate dependency in release.yml' check_c7 neg_c7_downstream_missing_gate_setup
run_negative C8 'node-binary endpoint removed' check_c8 neg_c8_missing_endpoint_setup
run_negative C8 'hardcoded x-sha256 header instead of protocol constant' check_c8 neg_c8_hardcoded_header_setup
run_negative C8 'node-binary whitelist removed' check_c8 neg_c8_no_whitelist_setup
run_negative C8 'production GitHub release fallback' check_c8 neg_c8_github_fallback_setup
run_negative C9 'probe/wire mirror drift (single-side edit)' check_c9 neg_c9_drift_setup
run_negative C9 'probe/wire mirror drift in ScanTmp Drop body (single-side edit)' check_c9 neg_c9_drop_setup
run_negative C9 'probe/wire mirror drift in make_script_executable (single-side edit)' check_c9 neg_c9_chmod_setup

# C9 anchor positive (round-4): doc-comment rewording alone must stay
# green because segment-3 normalization anchors on the function name.
c9_tmp="$(mktemp -d)"
if neg_c9_anchor_setup "$c9_tmp" && check_c9 "$c9_tmp" >/dev/null 2>&1; then
  printf '[C9-anchor] PASS rc=0 — doc reword alone stays green (function-name anchor)\n'
else
  printf '[C9-anchor] FAIL rc=1 — doc reword broke C9 (anchor regressed to doc text)\n'
  negative_fail=1
fi
rm -rf -- "$c9_tmp"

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
