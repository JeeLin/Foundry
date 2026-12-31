#!/usr/bin/env bash
# Foundry repository gates:
#   C1 dependency sources are centralized in the workspace root Cargo.toml
#   C2 no forbidden patterns in production Rust code
#   C4 bun-only frontend scripts
set -u

root="${FDHUB_CHECK_ROOT:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)}"

declare -a gate_ids=()
declare -A gate_rc=()
negative_fail=0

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
      BEGIN { skip_depth = 0; skip_pending = 0; raw_close = ""; skip_file = 0 }
      {
        if (FNR == 1 && $0 ~ /^#!\[cfg\((any\(test, feature = "test-support"\)|test)\)\]/) skip_file = 1
        if (skip_file) next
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

# ---------------------------------------------------------------------------
# Criterion functions (C7-C11): one implementation shared by the real check
# and its negative fixtures. Each takes a repository root and returns
# 0 = PASS, 3 = WARN (reported, not failed), non-zero = FAIL.
# ---------------------------------------------------------------------------

# C7: the single release workflow is the authority for all CI gates.
c7_offenders() {
  local repo_root="$1"
  python3 - "$repo_root" <<'PY'
import os
import re
import sys

try:
    import tomllib
except ImportError:
    tomllib = None
try:
    import yaml
except ImportError:
    yaml = None

root = sys.argv[1]
wf_dir = os.path.join(root, ".github", "workflows")
wf_path = os.path.join(wf_dir, "release.yml")
mise_path = os.path.join(root, "mise.toml")
rel_wf = ".github/workflows/release.yml"
offenders = []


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
    return [
        str(step["run"])
        for step in steps_of(job)
        if isinstance(step, dict) and step.get("run") is not None
    ]

def env_text_of(job):
    parts = []
    if isinstance(job, dict):
        env = job.get("env")
        if isinstance(env, dict):
            parts.extend("%s=%s" % (k, v) for k, v in env.items())
        for step in steps_of(job):
            if not isinstance(step, dict):
                continue
            step_env = step.get("env")
            if isinstance(step_env, dict):
                parts.extend("%s=%s" % (k, v) for k, v in step_env.items())
    return " ".join(parts)

def has_download_web_dist(job):
    for step in steps_of(job):
        if not isinstance(step, dict):
            continue
        if not str(step.get("uses", "")).startswith("actions/download-artifact@"):
            continue
        with_block = step.get("with")
        if isinstance(with_block, dict) and str(with_block.get("name")) == "web-dist":
            return True
    return False


task_re = re.compile(r"（mise run ([a-z0-9-]+)）")


def task_of_step(step):
    if not isinstance(step, dict):
        return None
    name = step.get("name")
    if not isinstance(name, str):
        return None
    match = task_re.search(name)
    return match.group(1) if match else None


if not os.path.isdir(wf_dir):
    offenders.append(".github/workflows is missing")
else:
    entries = sorted(os.listdir(wf_dir))
    if entries != ["release.yml"]:
        offenders.append(
            ".github/workflows must contain only release.yml; found: %r" % entries
        )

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
elif tomllib is None:
    offenders.append("tomllib is unavailable; cannot parse mise.toml")
else:
    try:
        with open(mise_path, "rb") as fh:
            mise_data = tomllib.load(fh)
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

    events = workflow.get("on")
    if not isinstance(events, dict):
        offenders.append("%s: on must be a mapping" % rel_wf)
    else:
        for bad in ("pull_request", "pull_request_target"):
            if bad in events:
                offenders.append("%s: on.%s is forbidden" % (rel_wf, bad))
        push = events.get("push")
        if not isinstance(push, dict):
            offenders.append("%s: on.push is missing or has no filter mapping" % rel_wf)
        else:
            if "branches" in push:
                offenders.append(
                    "%s: on.push.branches is forbidden (only tags trigger the pipeline)"
                    % rel_wf
                )
            tags = as_str_list(push.get("tags"))
            if "v*" not in tags:
                offenders.append(
                    "%s: on.push.tags must contain 'v*'; found %r" % (rel_wf, tags)
                )
        dispatch = events.get("workflow_dispatch")
        if not isinstance(dispatch, dict):
            offenders.append("%s: on.workflow_dispatch is missing" % rel_wf)
        else:
            inputs = dispatch.get("inputs")
            if not isinstance(inputs, dict) or "tag" not in inputs:
                offenders.append(
                    "%s: workflow_dispatch.inputs.tag is missing" % rel_wf
                )

    expected_gate_jobs = {"gate-static", "gate-web", "gate-coverage"}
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
        tasks_by_job[name] = [t for t in (task_of_step(s) for s in steps) if t]

    gate_tasks = sorted(t for tasks in tasks_by_job.values() for t in tasks)
    depends = None
    if isinstance(mise_data, dict):
        try:
            depends = mise_data["tasks"]["ci"]["depends"]
        except (KeyError, TypeError):
            offenders.append("mise.toml: [tasks.ci].depends is missing")
        if depends is not None:
            if not isinstance(depends, list):
                offenders.append("mise.toml: [tasks.ci].depends must be a list")
            elif gate_tasks != sorted(str(v) for v in depends):
                offenders.append(
                    "gate tasks %r != sorted [tasks.ci].depends %r"
                    % (gate_tasks, sorted(str(v) for v in depends))
                )
    else:
        offenders.append("mise.toml: [tasks.ci].depends is unavailable")

    gate_coverage = jobs.get("gate-coverage")
    if isinstance(gate_coverage, dict):
        if "gate-web" not in as_str_list(gate_coverage.get("needs")):
            offenders.append("%s: gate-coverage must need gate-web" % rel_wf)
        cov_steps = [
            step
            for step in steps_of(gate_coverage)
            if isinstance(step, dict)
            and step.get("name") == "cov-gate（mise run cov-gate）"
        ]
        if len(cov_steps) != 1:
            offenders.append(
                "%s: gate-coverage must have exactly one cov-gate step; found %d"
                % (rel_wf, len(cov_steps))
            )
        else:
            cov_run = str(cov_steps[0].get("run", ""))
            if "bash scripts/cov-gate.sh" not in cov_run:
                offenders.append(
                    "%s: cov-gate step must run bash scripts/cov-gate.sh" % rel_wf
                )

    gate_static = jobs.get("gate-static")
    if isinstance(gate_static, dict):
        if "gate-web" not in as_str_list(gate_static.get("needs")):
            offenders.append(
                "%s: gate-static must need gate-web (real dist for embed-web clippy)"
                % rel_wf
            )
        static_env = env_text_of(gate_static)
        if "FD_WEB_DIST_DIR" not in static_env or "packages/web/dist" not in static_env:
            offenders.append(
                "%s: gate-static must set FD_WEB_DIST_DIR to packages/web/dist"
                % rel_wf
            )
        static_runs = runs_of(gate_static)
        for command in (
            "scripts/check.sh",
            "cargo fmt --check",
            "cargo clippy --workspace --all-targets -- -D warnings",
            "cargo clippy -p foundry-hub --all-targets --features embed-web -- -D warnings",
            "bash scripts/test-doc.sh",
        ):
            if not any(command in run for run in static_runs):
                offenders.append(
                    "%s: gate-static is missing command: %s" % (rel_wf, command)
                )

    gate_web = jobs.get("gate-web")
    if isinstance(gate_web, dict):
        web_steps = [step for step in steps_of(gate_web) if task_of_step(step)]
        web_tasks = sorted(task_of_step(step) for step in web_steps)
        if web_tasks != ["web-build", "web-check", "web-cov"]:
            offenders.append(
                "%s: gate-web must have exactly web-check/web-cov/web-build; found %r"
                % (rel_wf, web_tasks)
            )
        expected_web_commands = {
            "web-check": r"^\s*bun run type-check && bun run lint\s*$",
            "web-cov": r"^\s*bun run test:coverage\s*$",
            "web-build": r"^\s*bun run build\s*$",
        }
        for task, pattern in expected_web_commands.items():
            matching = [
                step for step in web_steps if task_of_step(step) == task
            ]
            if len(matching) != 1:
                offenders.append(
                    "%s: gate-web must have exactly one %s step" % (rel_wf, task)
                )
                continue
            run = str(matching[0].get("run", ""))
            if not re.search(pattern, run, re.MULTILINE):
                offenders.append(
                    "%s: %s command must be exactly %s"
                    % (rel_wf, task, pattern.strip("^$"))
                )

    checkout_steps = []
    for job in jobs.values():
        for step in steps_of(job):
            if isinstance(step, dict) and str(step.get("uses", "")).startswith(
                "actions/checkout@"
            ):
                checkout_steps.append(step)
    if not checkout_steps:
        offenders.append("%s: at least one actions/checkout step is required" % rel_wf)
    pinned_envs = set()
    workflow_env = workflow.get("env")
    if isinstance(workflow_env, dict):
        for name, value in workflow_env.items():
            flat = str(value).replace(" ", "")
            if (
                "github.event.inputs.tag||github.ref_name" in flat
                or "github.event.inputs.tag||github.ref" in flat
            ):
                pinned_envs.add(str(name))
    for step in checkout_steps:
        with_block = step.get("with")
        ref = with_block.get("ref") if isinstance(with_block, dict) else None
        match = re.fullmatch(
            r"\$\{\{\s*env\.([A-Za-z_][A-Za-z0-9_]*)\s*\}\}", str(ref)
        )
        if not match:
            offenders.append(
                "%s: actions/checkout ref must be one workflow env (e.g. ${{ env.RELEASE_TAG }}), not inline; found %r"
                % (rel_wf, ref)
            )
            continue
        if match.group(1) not in pinned_envs:
            offenders.append(
                "%s: actions/checkout env.%s must resolve to the release tag"
                % (rel_wf, match.group(1))
            )

    expected_toolchain = "${{ steps.tools.outputs.rust }}"
    for job_name, job in jobs.items():
        steps = steps_of(job)
        if not any(
            str(step.get("uses", "")).startswith("dtolnay/rust-toolchain@")
            for step in steps
            if isinstance(step, dict)
        ):
            continue
        tools_steps = [
            step
            for step in steps
            if isinstance(step, dict) and str(step.get("id", "")) == "tools"
        ]
        if not tools_steps:
            offenders.append(
                "%s: job %s uses rust-toolchain without a tools step"
                % (rel_wf, job_name)
            )
        for step in tools_steps:
            run = str(step.get("run", ""))
            if (
                "mise.toml" not in run
                or "rust" not in run
                or "GITHUB_OUTPUT" not in run
            ):
                offenders.append(
                    "%s: job %s tools step must read rust from mise.toml and export it"
                    % (rel_wf, job_name)
                )
            if re.search(r'echo\s+"rust=[^"$]+', run):
                offenders.append(
                    "%s: job %s tools step hardcodes rust version"
                    % (rel_wf, job_name)
                )
        for step in steps:
            if not isinstance(step, dict) or not str(step.get("uses", "")).startswith(
                "dtolnay/rust-toolchain@"
            ):
                continue
            with_block = step.get("with")
            toolchain = (
                with_block.get("toolchain") if isinstance(with_block, dict) else None
            )
            if str(toolchain).replace(" ", "") != expected_toolchain.replace(" ", ""):
                offenders.append(
                    "%s: job %s rust-toolchain must pin %s; found %r"
                    % (rel_wf, job_name, expected_toolchain, toolchain)
                )

    all_runs = [run for job in jobs.values() for run in runs_of(job)]
    build_count = sum(
        len(re.findall(r"^\s*bun run build\s*$", run, re.MULTILINE))
        for run in all_runs
    )
    if build_count != 1:
        offenders.append(
            "%s: bun run build must appear exactly once; found %d"
            % (rel_wf, build_count)
        )
    upload_count = 0
    for job in jobs.values():
        for step in steps_of(job):
            if not isinstance(step, dict):
                continue
            if not str(step.get("uses", "")).startswith("actions/upload-artifact@"):
                continue
            with_block = step.get("with")
            if isinstance(with_block, dict) and str(with_block.get("name")) == "web-dist":
                upload_count += 1
    if upload_count != 1:
        offenders.append(
            "%s: web-dist upload must appear exactly once; found %d"
            % (rel_wf, upload_count)
        )

    linux_jobs = (
        "gate-web",
        "gate-static",
        "gate-coverage",
        "build-frontend",
        "build-binaries",
        "package-node-binaries",
    )
    for name in linux_jobs:
        job = jobs.get(name)
        if not isinstance(job, dict):
            continue
        if job.get("container"):
            offenders.append(
                "%s: job %s must run directly on the Ubuntu host, not in a container"
                % (rel_wf, name)
            )
        runs = runs_of(job)
        apt_lines = [
            line.strip()
            for run in runs
            for line in run.splitlines()
            if "apt-get" in line and not line.lstrip().startswith("#")
        ]
        if not any(
            line.startswith("sudo ") and "apt-get" in line for line in apt_lines
        ):
            offenders.append(
                "%s: job %s must install system dependencies with sudo apt-get"
                % (rel_wf, name)
            )
        for line in apt_lines:
            if not line.startswith("sudo "):
                offenders.append(
                    "%s: job %s must prefix apt-get with sudo outside a container"
                    % (rel_wf, name)
                )

    for name in ("gate-static", "gate-coverage", "build-frontend", "build-binaries"):
        job = jobs.get(name)
        if not isinstance(job, dict):
            continue
        if not has_download_web_dist(job):
            offenders.append(
                "%s: job %s must download the web-dist artifact" % (rel_wf, name)
            )
        if not any(
            "packages/web/dist/index.html" in run for run in runs_of(job)
        ):
            offenders.append(
                "%s: job %s must verify packages/web/dist/index.html"
                % (rel_wf, name)
            )

    expected_needs = {
        "build-frontend": expected_gate_jobs,
        "build-binaries": expected_gate_jobs | {"build-frontend"},
        "build-desktop": expected_gate_jobs,
        "package-node-binaries": {
            "build-frontend",
            "build-binaries",
            "build-desktop",
        },
        "build-image": {"package-node-binaries"},
        "release": expected_gate_jobs
        | {"build-frontend", "build-binaries", "build-desktop", "build-image"},
    }
    for name in sorted(expected_needs):
        job = jobs.get(name)
        if not isinstance(job, dict):
            offenders.append("%s: job %s is missing or invalid" % (rel_wf, name))
            continue
        needs = set(as_str_list(job.get("needs")))
        missing = sorted(expected_needs[name] - needs)
        if missing:
            offenders.append(
                "%s: %s must need %s; missing %s"
                % (rel_wf, name, sorted(expected_needs[name]), missing)
            )

    desktop_job = jobs.get("build-desktop")
    if isinstance(desktop_job, dict):
        if "build-frontend" in set(as_str_list(desktop_job.get("needs"))):
            offenders.append(
                "%s: build-desktop must not wait for build-frontend" % rel_wf
            )

    pkg_job = jobs.get("package-node-binaries")
    if isinstance(pkg_job, dict):
        pkg_runs = "\n".join(runs_of(pkg_job))
        for path in (
            "dist/amd64/fdhub",
            "dist/arm64/fdhub",
            "dist/nodes/fdnode-linux-amd64",
            "dist/nodes/fdnode-linux-arm64",
            "dist/nodes/fdnode-darwin-amd64",
            "dist/nodes/fdnode-darwin-arm64",
            "dist/nodes/fdnode-windows-amd64.exe",
        ):
            if path not in pkg_runs:
                offenders.append(
                    "%s: package-node-binaries must produce %s" % (rel_wf, path)
                )

    release_job = jobs.get("release")
    if isinstance(release_job, dict):
        release_runs = runs_of(release_job)
        if not any(
            "gh release create" in run and "--notes-file release-body.md" in run
            for run in release_runs
        ):
            offenders.append(
                "%s: release must create with --notes-file release-body.md" % rel_wf
            )
        edit_lines = [
            line
            for run in release_runs
            for line in run.splitlines()
            if "gh release edit" in line
        ]
        if not edit_lines:
            offenders.append(
                "%s: existing release branch with gh release edit is required" % rel_wf
            )
        elif not any("--notes-file release-body.md" in line for line in edit_lines):
            offenders.append(
                "%s: existing release must be edited with --notes-file release-body.md"
                % rel_wf
            )
        if not any(
            "SHA256SUMS" in run and "sha256sum -c" in run for run in release_runs
        ):
            offenders.append(
                "%s: release must verify SHA256SUMS with sha256sum -c" % rel_wf
            )

if workflow_text is not None:
    stale_tokens = (
        "afhub",
        "afcli",
        "AFHUB_",
        "AFCLI_",
        "hub-server",
        "node-cli",
        "node-connector",
        "mise run web-ci",
        "v0.7.",
        "rust-toolchain@stable",
        "fsnode",
        "FSNODE",
    )
    for token in stale_tokens:
        if token in workflow_text:
            offenders.append("%s: stale token %r" % (rel_wf, token))
    for token in ("fdhub", "fdnode"):
        if token not in workflow_text:
            offenders.append("%s: missing expected token %r" % (rel_wf, token))
    if "jdx/mise-action" in workflow_text:
        offenders.append(
            "%s: jdx/mise-action is forbidden (CI must not install mise)" % rel_wf
        )
    mise_cmd_re = re.compile(
        r"(?:^|[\n;&|]\s*)mise\s+(?:run|exec|install|use|activate|env|which|self-update)\b"
    )
    for job_name, job in jobs.items():
        for step in steps_of(job):
            run = str(step.get("run", "")) if isinstance(step, dict) else ""
            if mise_cmd_re.search(run):
                offenders.append(
                    "%s: job %s invokes mise in a run step" % (rel_wf, job_name)
                )
    if "Dockerfile" in workflow_text:
        dockerfile = os.path.join(root, "Dockerfile")
        if not os.path.isfile(dockerfile):
            offenders.append("root Dockerfile referenced by release.yml is missing")
        else:
            with open(dockerfile, encoding="utf-8") as fh:
                dockerfile_text = fh.read()
            if (
                "TARGETARCH" not in dockerfile_text
                or "COPY dist/${TARGETARCH}/fdhub" not in dockerfile_text
                or "COPY dist/nodes" not in dockerfile_text
                or "COPY --from=bundle /build/nodes /app/nodes" not in dockerfile_text
            ):
                offenders.append(
                    "Dockerfile must contain TARGETARCH, COPY dist/${TARGETARCH}/fdhub, COPY dist/nodes and COPY --from=bundle /build/nodes /app/nodes"
                )
            if "COPY dist/${TARGETARCH}/fdnode" in dockerfile_text:
                offenders.append(
                    "Dockerfile must copy all-platform dist/nodes, not a single-arch fdnode"
                )
    if "install.sh" in workflow_text:
        install_path = os.path.join(root, "scripts", "install.sh")
        if not os.path.isfile(install_path):
            offenders.append("install.sh referenced by release.yml is missing")
        elif not os.access(install_path, os.X_OK):
            offenders.append(
                "install.sh referenced by release.yml must be executable"
            )
        release_job = jobs.get("release")
        if isinstance(release_job, dict):
            release_runs = runs_of(release_job)
            if not any(
                "SHA256SUMS" in run and "sha256sum -c" in run
                for run in release_runs
            ):
                offenders.append(
                    "%s: release must verify SHA256SUMS (sha256sum -c) alongside install.sh"
                    % rel_wf
                )
    if "install.ps1" in workflow_text:
        ps1_path = os.path.join(root, "scripts", "install.ps1")
        if not os.path.isfile(ps1_path):
            offenders.append("install.ps1 referenced by release.yml is missing")

cov_gate_path = os.path.join(root, "scripts", "cov-gate.sh")
if os.path.isfile(cov_gate_path):
    try:
        with open(cov_gate_path, encoding="utf-8") as fh:
            cov_gate_text = fh.read()
        if re.search(r"(?:^|[\n;&|]\s*)mise\s+(?:exec|run)\b", cov_gate_text):
            offenders.append(
                "scripts/cov-gate.sh must not call mise; CI runs it directly"
            )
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
  printf 'C7 PASS: single release.yml trigger policy; gate tasks match mise.toml; downstream gated; checkout ref pinned; Rust toolchain pinned; token policy clean; CI runtime independent of mise; product assets verified\n'
  return 0
}

# C8: declared Rust components must cover what the job's commands require.
c8_offenders() {
  local repo_root="$1"
  python3 - "$repo_root" <<'PY'
import os
import re
import sys

try:
    import yaml
except ImportError:
    yaml = None

root = sys.argv[1]
wf_path = os.path.join(root, ".github", "workflows", "release.yml")
rel_wf = ".github/workflows/release.yml"
offenders = []
if yaml is None:
    print("PyYAML is unavailable; cannot parse %s" % rel_wf)
    sys.exit(1)
if not os.path.isfile(wf_path):
    print("%s is missing" % rel_wf)
    sys.exit(1)
try:
    with open(wf_path, encoding="utf-8") as fh:
        workflow = yaml.safe_load(fh.read()) or {}
except Exception as exc:
    print("%s: YAML parse failed: %s" % (rel_wf, exc))
    sys.exit(1)
if isinstance(workflow, dict) and True in workflow:
    if "on" not in workflow:
        workflow["on"] = workflow.pop(True)
    else:
        workflow.pop(True)
jobs = workflow.get("jobs") if isinstance(workflow, dict) else None
if not isinstance(jobs, dict):
    print("%s: jobs must be a mapping" % rel_wf)
    sys.exit(1)


def steps_of(job):
    if not isinstance(job, dict):
        return []
    steps = job.get("steps")
    return steps if isinstance(steps, list) else []


for job_name in sorted(jobs):
    job = jobs[job_name]
    steps = steps_of(job)
    runs = "\n".join(
        str(step.get("run", "")) for step in steps if isinstance(step, dict)
    )
    needed = set()
    if "cargo fmt" in runs:
        needed.add("rustfmt")
    if "cargo clippy" in runs:
        needed.add("clippy")
    for step in steps:
        if not isinstance(step, dict):
            continue
        uses = str(step.get("uses", ""))
        if "taiki-e/install-action@cargo-llvm-cov" in uses:
            needed.add("llvm-tools-preview")
    if not needed:
        continue
    declared = set()
    has_toolchain = False
    for step in steps:
        if not isinstance(step, dict):
            continue
        if not str(step.get("uses", "")).startswith("dtolnay/rust-toolchain@"):
            continue
        has_toolchain = True
        with_block = step.get("with")
        raw = with_block.get("components") if isinstance(with_block, dict) else None
        if raw:
            declared.update(
                part.strip() for part in str(raw).split(",") if part.strip()
            )
    if not has_toolchain:
        offenders.append(
            "%s: job %s requires Rust components %s but declares no rust-toolchain step"
            % (rel_wf, job_name, sorted(needed))
        )
        continue
    missing = sorted(needed - declared)
    if missing:
        offenders.append(
            "%s: job %s is missing Rust components %s (declared: %s)"
            % (rel_wf, job_name, missing, sorted(declared))
        )

for offender in offenders:
    print(offender)
sys.exit(0 if not offenders else 1)
PY
}

check_c8() {
  local repo_root="$1"
  local hits
  hits="$(c8_offenders "$repo_root")"
  if [ -n "$hits" ]; then
    printf 'C8 FAIL: Rust toolchain components incomplete:\n%s\n' "$hits"
    return 1
  fi
  printf 'C8 PASS: rustfmt / clippy / llvm-tools-preview declared wherever required\n'
  return 0
}

# C9: every `gh ... --json` field must exist. No --json usage is a WARN (3),
# never a silent PASS; `isLatest` is always rejected (it is not a gh field).
c9_offenders() {
  local repo_root="$1"
  python3 - "$repo_root" <<'PY'
import os
import re
import subprocess
import sys

root = sys.argv[1]
wf_path = os.path.join(root, ".github", "workflows", "release.yml")
rel_wf = ".github/workflows/release.yml"
if not os.path.isfile(wf_path):
    print("%s is missing" % rel_wf)
    sys.exit(1)
with open(wf_path, encoding="utf-8") as fh:
    text = fh.read()

logical = []
buf = ""
for raw in text.splitlines():
    line = raw.rstrip()
    if line.lstrip().startswith("#"):
        continue
    if line.endswith("\\"):
        buf += line[:-1] + " "
        continue
    buf += line
    logical.append(buf)
    buf = ""
if buf:
    logical.append(buf)

gh_json_re = re.compile(r"\bgh\s+(.+?)\s+--json(?:\s+([A-Za-z0-9_,.-]+))?")
usages = []
for line in logical:
    code = line.split("#", 1)[0]
    for match in gh_json_re.finditer(code):
        usages.append((match.group(1), match.group(2) or ""))

if not usages:
    print(
        "C9 WARN: no gh --json usage in release.yml; field list not exercised"
    )
    sys.exit(3)

offenders = []
for prefix, fields in usages:
    field_list = [f for f in fields.split(",") if f]
    if not field_list:
        continue
    if "isLatest" in field_list:
        offenders.append("gh --json field 'isLatest' does not exist")
        continue
    words = []
    for token in prefix.split():
        if re.fullmatch(r"[a-z][a-z0-9-]*", token):
            words.append(token)
        else:
            break
    if not words:
        offenders.append("cannot derive gh subcommand from %r" % prefix)
        continue
    try:
        proc = subprocess.run(
            ["gh"] + words + ["--json"],
            capture_output=True,
            text=True,
            timeout=30,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        offenders.append("cannot run gh %s --json: %s" % (" ".join(words), exc))
        continue
    valid = set()
    for line in (proc.stdout + "\n" + proc.stderr).splitlines():
        match = re.match(r"^\s{2,}([A-Za-z0-9_]+)$", line)
        if match:
            valid.add(match.group(1))
    if not valid:
        offenders.append(
            "cannot read field list from `gh %s --json` (rc=%d)"
            % (" ".join(words), proc.returncode)
        )
        continue
    for field in field_list:
        if field not in valid:
            offenders.append(
                "gh %s --json field %r is not in %s"
                % (" ".join(words), field, sorted(valid))
            )

for offender in offenders:
    print(offender)
sys.exit(0 if not offenders else 1)
PY
}

check_c9() {
  local repo_root="$1"
  local out rc
  out="$(c9_offenders "$repo_root" 2>&1)"
  rc=$?
  if [ "$rc" -eq 0 ]; then
    printf 'C9 PASS: every gh --json field exists\n'
    return 0
  fi
  if [ "$rc" -eq 3 ]; then
    printf '%s\n' "$out"
    printf 'C9 WARN: no gh --json usage in release.yml; field list not exercised\n'
    return 3
  fi
  printf 'C9 FAIL: gh --json field check failed:\n%s\n' "$out"
  return 1
}

# C10: frontend builds once, no duplicate work, musl-only binaries, lowercase
# GHCR image name, multi-arch platforms.
c10_offenders() {
  local repo_root="$1"
  python3 - "$repo_root" <<'PY'
import os
import re
import sys

try:
    import yaml
except ImportError:
    yaml = None

root = sys.argv[1]
wf_path = os.path.join(root, ".github", "workflows", "release.yml")
rel_wf = ".github/workflows/release.yml"
if yaml is None:
    print("PyYAML is unavailable; cannot parse %s" % rel_wf)
    sys.exit(1)
if not os.path.isfile(wf_path):
    print("%s is missing" % rel_wf)
    sys.exit(1)
try:
    with open(wf_path, encoding="utf-8") as fh:
        workflow = yaml.safe_load(fh.read()) or {}
except Exception as exc:
    print("%s: YAML parse failed: %s" % (rel_wf, exc))
    sys.exit(1)
if isinstance(workflow, dict) and True in workflow:
    if "on" not in workflow:
        workflow["on"] = workflow.pop(True)
    else:
        workflow.pop(True)
jobs = workflow.get("jobs") if isinstance(workflow, dict) else None
if not isinstance(jobs, dict):
    print("%s: jobs must be a mapping" % rel_wf)
    sys.exit(1)
offenders = []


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
    return [
        str(step["run"])
        for step in steps_of(job)
        if isinstance(step, dict) and step.get("run") is not None
    ]


all_runs = [run for job in jobs.values() for run in runs_of(job)]
build_count = sum(
    len(re.findall(r"^\s*bun run build\s*$", run, re.MULTILINE))
    for run in all_runs
)
if build_count != 1:
    offenders.append(
        "%s: bun run build must appear exactly once; found %d"
        % (rel_wf, build_count)
    )

upload_count = 0
for job in jobs.values():
    for step in steps_of(job):
        if not isinstance(step, dict):
            continue
        if not str(step.get("uses", "")).startswith("actions/upload-artifact@"):
            continue
        with_block = step.get("with")
        if isinstance(with_block, dict) and str(with_block.get("name")) == "web-dist":
            upload_count += 1
if upload_count != 1:
    offenders.append(
        "%s: web-dist upload must appear exactly once; found %d"
        % (rel_wf, upload_count)
    )

build_binaries = jobs.get("build-binaries")
if not isinstance(build_binaries, dict):
    offenders.append("%s: job build-binaries is missing or invalid" % rel_wf)
    build_binaries = {}
else:
    bin_runs = runs_of(build_binaries)
    if not any(
        "--features foundry-hub/embed-web" in run for run in bin_runs
    ):
        offenders.append(
            "%s: build-binaries must explicitly enable --features foundry-hub/embed-web"
            % rel_wf
        )

for name in ("gate-static", "build-binaries", "build-desktop"):
    job = jobs.get(name)
    if not isinstance(job, dict):
        continue
    has_shared_key = False
    for step in steps_of(job):
        if not isinstance(step, dict):
            continue
        if not str(step.get("uses", "")).startswith("Swatinem/rust-cache@"):
            continue
        with_block = step.get("with")
        if (
            isinstance(with_block, dict)
            and str(with_block.get("shared-key", "")).strip()
        ):
            has_shared_key = True
    if not has_shared_key:
        offenders.append(
            "%s: job %s rust-cache must declare a shared-key" % (rel_wf, name)
        )

def matrix_targets(job):
    result = []
    if not isinstance(job, dict):
        return result
    strategy = job.get("strategy")
    if not isinstance(strategy, dict):
        return result
    matrix = strategy.get("matrix")
    if not isinstance(matrix, dict):
        return result
    include = matrix.get("include")
    if isinstance(include, list):
        for item in include:
            if isinstance(item, dict) and "target" in item:
                result.append(str(item["target"]))
    if "target" in matrix:
        result.extend(as_str_list(matrix.get("target")))
    return result

linux_targets = {
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
}
desktop_targets = {
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
    "x86_64-pc-windows-msvc",
}

bin_targets = matrix_targets(build_binaries)
if not bin_targets:
    offenders.append(
        "%s: build-binaries matrix must declare explicit target(s)" % rel_wf
    )
for target in bin_targets:
    if not target.endswith("-linux-musl"):
        offenders.append(
            "%s: build-binaries target %r must be linux-musl" % (rel_wf, target)
        )
missing_linux = sorted(linux_targets - set(bin_targets))
if missing_linux:
    offenders.append(
        "%s: build-binaries matrix is missing linux target(s): %s"
        % (rel_wf, ", ".join(missing_linux))
    )

build_desktop = jobs.get("build-desktop")
if not isinstance(build_desktop, dict):
    offenders.append("%s: job build-desktop is missing or invalid" % rel_wf)
    build_desktop = {}
desktop_job_targets = matrix_targets(build_desktop)
if not desktop_job_targets:
    offenders.append(
        "%s: build-desktop matrix must declare explicit target(s)" % rel_wf
    )
for target in desktop_job_targets:
    if target not in desktop_targets:
        offenders.append(
            "%s: build-desktop target %r must be apple-darwin or windows-msvc"
            % (rel_wf, target)
        )
missing_desktop = sorted(desktop_targets - set(desktop_job_targets))
if missing_desktop:
    offenders.append(
        "%s: build-desktop matrix is missing node target(s): %s"
        % (rel_wf, ", ".join(missing_desktop))
    )
desktop_runs = "\n".join(runs_of(build_desktop))
if "-p fdnode" not in desktop_runs:
    offenders.append(
        "%s: build-desktop must build the fdnode package" % rel_wf
    )
if "fdhub" in desktop_runs or "--features foundry-hub/embed-web" in desktop_runs:
    offenders.append(
        "%s: build-desktop must build fdnode only (no fdhub / embed-web)" % rel_wf
    )

combined_targets = set(bin_targets) | set(desktop_job_targets)
missing_targets = sorted((linux_targets | desktop_targets) - combined_targets)
if missing_targets:
    offenders.append(
        "%s: build matrices are missing node target(s): %s"
        % (rel_wf, ", ".join(missing_targets))
    )

build_image = jobs.get("build-image")
if isinstance(build_image, dict):
    platforms = ""
    for step in steps_of(build_image):
        if not isinstance(step, dict):
            continue
        if not str(step.get("uses", "")).startswith(
            "docker/build-push-action@"
        ):
            continue
        with_block = step.get("with")
        if isinstance(with_block, dict):
            platforms = str(with_block.get("platforms", ""))
    if "linux/amd64" not in platforms or "linux/arm64" not in platforms:
        offenders.append(
            "%s: build-image must build linux/amd64,linux/arm64; found %r"
            % (rel_wf, platforms)
        )
    image_runs = "\n".join(runs_of(build_image))
    if "tr '[:upper:]' '[:lower:]'" not in image_runs:
        offenders.append(
            "%s: build-image must lowercase the GHCR owner with tr '[:upper:]' '[:lower:]'"
            % rel_wf
        )

for offender in offenders:
    print(offender)
sys.exit(0 if not offenders else 1)
PY
}

check_c10() {
  local repo_root="$1"
  local hits
  hits="$(c10_offenders "$repo_root")"
  if [ -n "$hits" ]; then
    printf 'C10 FAIL: build efficiency / target policy violated:\n%s\n' "$hits"
    return 1
  fi
  printf 'C10 PASS: single frontend build; embed-web on; linux-musl hub + all-platform node targets; multi-arch lowercase GHCR image\n'
  return 0
}

# C11: hard blockers — no continue-on-error anywhere, cov-gate step intact.
c11_offenders() {
  local repo_root="$1"
  python3 - "$repo_root" <<'PY'
import os
import sys

try:
    import yaml
except ImportError:
    yaml = None

root = sys.argv[1]
wf_path = os.path.join(root, ".github", "workflows", "release.yml")
rel_wf = ".github/workflows/release.yml"
if not os.path.isfile(wf_path):
    print("%s is missing" % rel_wf)
    sys.exit(1)
with open(wf_path, encoding="utf-8") as fh:
    text = fh.read()
offenders = []
if "continue-on-error" in text:
    offenders.append("%s: continue-on-error is forbidden" % rel_wf)

if yaml is None:
    offenders.append("PyYAML is unavailable; cannot parse %s" % rel_wf)
else:
    try:
        workflow = yaml.safe_load(text) or {}
    except Exception as exc:
        offenders.append("%s: YAML parse failed: %s" % (rel_wf, exc))
        workflow = {}
    if isinstance(workflow, dict) and True in workflow:
        if "on" not in workflow:
            workflow["on"] = workflow.pop(True)
        else:
            workflow.pop(True)
    jobs = workflow.get("jobs") if isinstance(workflow, dict) else None
    jobs = jobs if isinstance(jobs, dict) else {}
    coverage = jobs.get("gate-coverage")
    steps = (
        coverage.get("steps")
        if isinstance(coverage, dict) and isinstance(coverage.get("steps"), list)
        else []
    )
    cov_steps = [
        step
        for step in steps
        if isinstance(step, dict)
        and step.get("name") == "cov-gate（mise run cov-gate）"
    ]
    if len(cov_steps) != 1:
        offenders.append(
            "%s: gate-coverage must have exactly one cov-gate step; found %d"
            % (rel_wf, len(cov_steps))
        )
    else:
        run = str(cov_steps[0].get("run", ""))
        if "bash scripts/cov-gate.sh" not in run:
            offenders.append(
                "%s: cov-gate step must run bash scripts/cov-gate.sh" % rel_wf
            )
        if "|| true" in run:
            offenders.append(
                "%s: cov-gate step must not mask failure with || true" % rel_wf
            )
        if "--fail-under-lines" in run:
            offenders.append(
                "%s: cov-gate step must not pass an inline coverage threshold" % rel_wf
            )

for offender in offenders:
    print(offender)
sys.exit(0 if not offenders else 1)
PY
}

check_c11() {
  local repo_root="$1"
  local hits
  hits="$(c11_offenders "$repo_root")"
  if [ -n "$hits" ]; then
    printf 'C11 FAIL: hard blocker violated:\n%s\n' "$hits"
    return 1
  fi
  printf 'C11 PASS: no continue-on-error; cov-gate runs the repository script unguarded\n'
  return 0
}

# ---------------------------------------------------------------------------
# Runner: rc=0 PASS, rc=3 WARN (not a failure), anything else FAIL.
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
  elif [ "$rc" -eq 3 ]; then
    printf '[%s] WARN rc=%d — %s\n' "$id" "$rc" "$label"
  else
    printf '[%s] FAIL rc=%d — %s\n' "$id" "$rc" "$label"
  fi
  if [ -n "$out" ]; then
    printf '%s\n' "$out" | sed 's/^/    /'
  fi
}

run_negative() {
  local id="$1"
  local label="$2"
  local fn="$3"
  local setup="$4"
  local tmp setup_rc rc
  tmp="$(mktemp -d "${TMPDIR:-/tmp}/foundry-check-XXXXXX")"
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
# Negative fixtures: copy the real workflow/config files, break one property,
# and call the SAME criterion function. A zero exit code is a test failure.
# ---------------------------------------------------------------------------

fixture_copy() {
  local dest="$1"
  mkdir -p "$dest/.github/workflows" "$dest/scripts" "$dest/packages/web"
  cp "$root/.github/workflows/release.yml" "$dest/.github/workflows/release.yml"
  cp "$root/mise.toml" "$dest/mise.toml"
  cp "$root/Dockerfile" "$dest/Dockerfile"
  cp "$root/scripts/install.sh" "$dest/scripts/install.sh"
  chmod +x "$dest/scripts/install.sh"
  cp "$root/scripts/install.ps1" "$dest/scripts/install.ps1"
  cp "$root/scripts/cov-gate.sh" "$dest/scripts/cov-gate.sh"
  cp "$root/packages/web/package.json" "$dest/packages/web/package.json"
}

neg_c1_setup() {
  mkdir -p "$1/crates/bad"
  cat > "$1/crates/bad/Cargo.toml" <<'EOF'
[package]
name = "bad"

[dependencies]
bad_dep = { version = "1.0" }
EOF
}

neg_c2_setup() {
  mkdir -p "$1/crates/hub/src"
  cat > "$1/crates/hub/src/lib.rs" <<'EOF'
pub fn parse() -> u8 {
    let value = Some(1u8).unwrap();
    value
}
EOF
}

neg_c4_setup() {
  mkdir -p "$1/packages/web"
  cat > "$1/packages/web/package.json" <<'EOF'
{
  "name": "web",
  "scripts": {
    "test": "npm run unit"
  }
}
EOF
}

neg_c7_bare_dockerfile_setup() {
  fixture_copy "$1"
  cat > "$1/Dockerfile" <<'EOF'
FROM scratch
EOF
}

neg_c7_unverified_install_sh_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "          sha256sum -c SHA256SUMS\n"
if old not in text:
    raise SystemExit("fixture sha256sum verify anchor missing")
open(path, "w", encoding="utf-8").write(text.replace(old, "          echo skipped\n", 1))
PY
}

neg_c7_arch_specific_node_dockerfile_setup() {
  fixture_copy "$1"
  python3 - "$1/Dockerfile" <<'PYINNER'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "COPY dist/nodes /build/nodes"
if old not in text:
    raise SystemExit("fixture dist/nodes anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "COPY dist/${TARGETARCH}/fdnode /build/fdnode", 1)
)
PYINNER
}

neg_c7_non_executable_install_sh_setup() {
  fixture_copy "$1"
  chmod 644 "$1/scripts/install.sh"
}

neg_c7_unfiltered_push_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "    tags: ['v*']\n"
if old not in text:
    raise SystemExit("fixture push tags anchor missing")
open(path, "w", encoding="utf-8").write(text.replace(old, "", 1))
PY
}

neg_c7_pull_request_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "on:\n  push:\n"
if old not in text:
    raise SystemExit("fixture trigger anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "on:\n  pull_request:\n  push:\n", 1)
)
PY
}

neg_c7_checkout_missing_ref_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
block = "      - uses: actions/checkout@v5\n        with:\n          ref: ${{ env.RELEASE_TAG }}\n"
if block not in text:
    raise SystemExit("fixture checkout block missing")
open(path, "w", encoding="utf-8").write(
    text.replace(block, "      - uses: actions/checkout@v5\n", 1)
)
PY
}

neg_c7_checkout_inline_ref_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "          ref: ${{ env.RELEASE_TAG }}"
if old not in text:
    raise SystemExit("fixture checkout ref anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "          ref: ${{ github.event.inputs.tag || github.ref_name }}", 1)
)
PY
}

neg_c7_checkout_env_not_pinned_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "  RELEASE_TAG: ${{ github.event.inputs.tag || github.ref_name }}"
if old not in text:
    raise SystemExit("fixture RELEASE_TAG anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "  RELEASE_TAG: ${{ github.ref_name }}", 1)
)
PY
}

neg_c7_rust_toolchain_stable_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "uses: dtolnay/rust-toolchain@master"
if old not in text:
    raise SystemExit("fixture toolchain anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "uses: dtolnay/rust-toolchain@stable", 1)
)
PY
}

neg_c7_tools_rust_hardcoded_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = '          echo "rust=$v" >> "$GITHUB_OUTPUT"\n'
if old not in text:
    raise SystemExit("fixture tools rust anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, '          echo "rust=1.100.1" >> "$GITHUB_OUTPUT"\n', 1)
)
PY
}

neg_c7_workflow_invokes_mise_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "        run: bash scripts/check.sh\n"
if old not in text:
    raise SystemExit("fixture check run anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "        run: mise exec -- bash scripts/check.sh\n", 1)
)
PY
}

neg_c7_cov_gate_script_uses_mise_setup() {
  fixture_copy "$1"
  cat > "$1/scripts/cov-gate.sh" <<'EOF'
#!/usr/bin/env bash
mise exec -- cargo llvm-cov
EOF
}

neg_c7_missing_gate_task_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
block = """      - name: web-build（mise run web-build）
        working-directory: packages/web
        run: bun run build
"""
if block not in text:
    raise SystemExit("fixture web-build block missing")
open(path, "w", encoding="utf-8").write(text.replace(block, "", 1))
PY
}

neg_c7_downstream_missing_gate_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "    needs: [gate-static, gate-coverage, gate-web, build-frontend]"
if old not in text:
    raise SystemExit("fixture build-binaries needs anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "    needs: [gate-static, gate-web, build-frontend]", 1)
)
PY
}

neg_c7_gate_static_missing_gate_web_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = """  gate-static:
    # 等 gate-web 是为了拿真实 dist：embed-web clippy 必须编译真实前端产物。
    needs: [gate-web]
"""
if old not in text:
    raise SystemExit("fixture gate-static needs anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "  gate-static:\n", 1)
)
PY
}

neg_c7_missing_web_dist_download_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = """      - name: 取回前端产物
        uses: actions/download-artifact@v7
        with:
          name: web-dist
          path: packages/web/dist
"""
if old not in text:
    raise SystemExit("fixture web-dist download anchor missing")
open(path, "w", encoding="utf-8").write(text.replace(old, "", 1))
PY
}

neg_c7_nested_container_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "  gate-web:\n    runs-on: ubuntu-24.04\n"
if old not in text:
    raise SystemExit("fixture gate-web runs-on anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, old + "    container: debian:trixie\n", 1)
)
PY
}

neg_c7_apt_without_sudo_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "          sudo DEBIAN_FRONTEND=noninteractive apt-get install"
if old not in text:
    raise SystemExit("fixture sudo apt install anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "          DEBIAN_FRONTEND=noninteractive apt-get install", 1)
)
PY
}

neg_c7_missing_install_ps1_setup() {
  fixture_copy "$1"
  rm -f "$1/scripts/install.ps1"
}

neg_c7_desktop_waits_frontend_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = """  build-desktop:
    needs: [gate-static, gate-coverage, gate-web]
"""
if old not in text:
    raise SystemExit("fixture build-desktop needs anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(
        old,
        "  build-desktop:\n    needs: [gate-static, gate-coverage, gate-web, build-frontend]\n",
        1,
    )
)
PY
}

neg_c7_release_edit_missing_notes_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
needle = 'gh release edit "$RELEASE_TAG" --notes-file release-body.md'
if needle not in text:
    raise SystemExit("fixture release edit anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(needle, 'gh release edit "$RELEASE_TAG"')
)
PY
}

neg_c8_missing_rustfmt_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "components: rustfmt, clippy"
if old not in text:
    raise SystemExit("fixture components anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "components: clippy", 1)
)
PY
}

neg_c8_missing_llvm_tools_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "components: llvm-tools-preview"
if old not in text:
    raise SystemExit("fixture llvm components anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "components: rust-src", 1)
)
PY
}

neg_c9_is_latest_json_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = """      - name: check（mise run check）
        run: bash scripts/check.sh
"""
if old not in text:
    raise SystemExit("fixture check step anchor missing")
extra = """      - name: bad gh json
        run: gh release view "$RELEASE_TAG" --json isLatest
"""
open(path, "w", encoding="utf-8").write(text.replace(old, old + extra, 1))
PY
}

neg_c10_duplicate_web_build_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = """      - name: web-build（mise run web-build）
        working-directory: packages/web
        run: bun run build
"""
if old not in text:
    raise SystemExit("fixture web-build anchor missing")
extra = """      - name: duplicate build
        working-directory: packages/web
        run: bun run build
"""
open(path, "w", encoding="utf-8").write(text.replace(old, old + extra, 1))
PY
}

neg_c10_missing_embed_web_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "--features foundry-hub/embed-web"
if old not in text:
    raise SystemExit("fixture embed-web anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "--features foundry-hub/embed", 1)
)
PY
}

neg_c10_missing_shared_key_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "          shared-key: gate-linux\n"
if old not in text:
    raise SystemExit("fixture shared-key anchor missing")
open(path, "w", encoding="utf-8").write(text.replace(old, "", 1))
PY
}

neg_c10_non_musl_target_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "x86_64-unknown-linux-musl"
if old not in text:
    raise SystemExit("fixture musl target anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "x86_64-unknown-linux-gnu", 1)
)
PY
}

neg_c10_missing_windows_node_target_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PYINNER'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = """          - target: x86_64-pc-windows-msvc
            os: windows-latest
            suffix: windows-amd64
            ext: .exe
"""
if old not in text:
    raise SystemExit("fixture windows target anchor missing")
open(path, "w", encoding="utf-8").write(text.replace(old, "", 1))
PYINNER
}

neg_c10_missing_macos_intel_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PYINNER'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = """          - target: x86_64-apple-darwin
            os: macos-15-intel
            suffix: darwin-amd64
            ext: ""
"""
if old not in text:
    raise SystemExit("fixture macos intel target anchor missing")
open(path, "w", encoding="utf-8").write(text.replace(old, "", 1))
PYINNER
}

neg_c10_missing_arm64_platform_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "platforms: linux/amd64,linux/arm64"
if old not in text:
    raise SystemExit("fixture platforms anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "platforms: linux/amd64", 1)
)
PY
}

neg_c11_continue_on_error_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "        run: bash scripts/check.sh\n"
if old not in text:
    raise SystemExit("fixture check run anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "        run: bash scripts/check.sh\n        continue-on-error: true\n", 1)
)
PY
}

neg_c11_cov_gate_bypass_setup() {
  fixture_copy "$1"
  python3 - "$1/.github/workflows/release.yml" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "        run: bash scripts/cov-gate.sh\n"
if old not in text:
    raise SystemExit("fixture cov-gate run anchor missing")
open(path, "w", encoding="utf-8").write(
    text.replace(old, "        run: bash scripts/cov-gate.sh || true\n", 1)
)
PY
}

# ---------------------------------------------------------------------------
# Execute real gates, then their negative self-tests.
# ---------------------------------------------------------------------------

printf 'Repository root: %s\n\n' "$root"
run_gate C1 'dependency sources confined to root workspace' check_c1 "$root"
run_gate C2 'production Rust code has no forbidden patterns' check_c2 "$root"
run_gate C4 'frontend scripts use bun only' check_c4 "$root"
run_gate C7 'single release.yml workflow, gate parity, pinned refs, token policy' check_c7 "$root"
run_gate C8 'Rust toolchain components complete for every gate' check_c8 "$root"
run_gate C9 'gh --json fields exist (WARN when unused)' check_c9 "$root"
run_gate C10 'single frontend build, embed-web, musl targets, multi-arch GHCR' check_c10 "$root"
run_gate C11 'no continue-on-error, cov-gate not bypassed' check_c11 "$root"

printf '\n'
run_negative C1 'direct dependency sources in child crate' check_c1 neg_c1_setup
run_negative C2 'production unwrap()' check_c2 neg_c2_setup
run_negative C4 'npm run in package.json scripts' check_c4 neg_c4_setup
run_negative C7 'bare Dockerfile referenced by release.yml' check_c7 neg_c7_bare_dockerfile_setup
run_negative C7 'unverified SHA256SUMS next to install.sh' check_c7 neg_c7_unverified_install_sh_setup
run_negative C7 'non-executable install.sh' check_c7 neg_c7_non_executable_install_sh_setup
run_negative C7 'single-arch fdnode in Dockerfile' check_c7 neg_c7_arch_specific_node_dockerfile_setup
run_negative C7 'unfiltered push trigger' check_c7 neg_c7_unfiltered_push_setup
run_negative C7 'pull_request trigger' check_c7 neg_c7_pull_request_setup
run_negative C7 'checkout without env ref' check_c7 neg_c7_checkout_missing_ref_setup
run_negative C7 'checkout ref spelled inline' check_c7 neg_c7_checkout_inline_ref_setup
run_negative C7 'checkout env not pinned to release tag' check_c7 neg_c7_checkout_env_not_pinned_setup
run_negative C7 'rust-toolchain@stable' check_c7 neg_c7_rust_toolchain_stable_setup
run_negative C7 'hardcoded rust version in tools step' check_c7 neg_c7_tools_rust_hardcoded_setup
run_negative C7 'mise invocation in workflow run step' check_c7 neg_c7_workflow_invokes_mise_setup
run_negative C7 'mise exec in cov-gate script' check_c7 neg_c7_cov_gate_script_uses_mise_setup
run_negative C7 'missing gate task in release.yml' check_c7 neg_c7_missing_gate_task_setup
run_negative C7 'downstream job missing a gate dependency' check_c7 neg_c7_downstream_missing_gate_setup
run_negative C7 'gate-static missing gate-web dependency' check_c7 neg_c7_gate_static_missing_gate_web_setup
run_negative C7 'job missing web-dist download' check_c7 neg_c7_missing_web_dist_download_setup
run_negative C7 'Linux job nested in container' check_c7 neg_c7_nested_container_setup
run_negative C7 'apt-get without sudo on Ubuntu host' check_c7 neg_c7_apt_without_sudo_setup
run_negative C7 'missing Windows install script' check_c7 neg_c7_missing_install_ps1_setup
run_negative C7 'build-desktop waits for build-frontend' check_c7 neg_c7_desktop_waits_frontend_setup
run_negative C7 'existing release body not updated' check_c7 neg_c7_release_edit_missing_notes_setup
run_negative C8 'missing rustfmt component' check_c8 neg_c8_missing_rustfmt_setup
run_negative C8 'missing llvm-tools-preview component' check_c8 neg_c8_missing_llvm_tools_setup
run_negative C9 'gh --json isLatest field' check_c9 neg_c9_is_latest_json_setup
run_negative C10 'duplicate bun run build' check_c10 neg_c10_duplicate_web_build_setup
run_negative C10 'missing embed-web feature' check_c10 neg_c10_missing_embed_web_setup
run_negative C10 'missing rust-cache shared-key' check_c10 neg_c10_missing_shared_key_setup
run_negative C10 'non-musl build target' check_c10 neg_c10_non_musl_target_setup
run_negative C10 'missing windows node target' check_c10 neg_c10_missing_windows_node_target_setup
run_negative C10 'missing macos intel node target' check_c10 neg_c10_missing_macos_intel_setup
run_negative C10 'image missing arm64 platform' check_c10 neg_c10_missing_arm64_platform_setup
run_negative C11 'continue-on-error in workflow' check_c11 neg_c11_continue_on_error_setup
run_negative C11 'cov-gate masked with || true' check_c11 neg_c11_cov_gate_bypass_setup

printf '\n=== Summary ===\n'
failed_gates=0
for id in "${gate_ids[@]}"; do
  rc="${gate_rc[$id]}"
  printf '%s rc=%d\n' "$id" "$rc"
  if [ "$rc" -ne 0 ] && [ "$rc" -ne 3 ]; then
    failed_gates=$((failed_gates + 1))
  fi
done
printf 'failed_gates=%d negative_self_test_fail=%d\n' "$failed_gates" "$negative_fail"

if [ "$failed_gates" -ne 0 ] || [ "$negative_fail" -ne 0 ]; then
  exit 1
fi
exit 0
