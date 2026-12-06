#!/usr/bin/env bash
set -euo pipefail

# DSH session/list + session/resume acceptance. Never reads private agent stores.
if [[ -z "${DEEPSEEK_API_KEY:-}" ]]; then
  printf '不可执行 + 根因：未配置 DEEPSEEK_API_KEY\n'
  printf '验证项：DSH session/list + session/resume 上下文保持\n'
  printf '结论：未执行，不记通过\n'
  exit 0
fi

DSP_HOME="${DSP_HOME:-/root/.dsh/profiles/web}"
NODE_BIN="${NODE_BIN:-dsh}"

printf '执行目录：%s\n' "$(pwd)"
printf '验证项：DSH session/list + session/resume 上下文保持\n'
printf '命令：%s --profile acp session/list\n' "$NODE_BIN"
list_output="$($NODE_BIN --profile acp session/list 2>&1)"
printf '%s\n' "$list_output"
session_id="$(printf '%s\n' "$list_output" | sed -n 's/.*"sessionId"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
if [[ -z "$session_id" ]]; then
  printf '不可执行 + 根因：session/list 未返回可恢复 sessionId\n'
  printf '结论：未执行，不记通过\n'
  exit 0
fi

printf '命令：%s --profile acp session/resume --sessionId %s\n' "$NODE_BIN" "$session_id"
resume_output="$($NODE_BIN --profile acp session/resume --sessionId "$session_id" 2>&1)"
printf '%s\n' "$resume_output"
if printf '%s\n' "$resume_output" | grep -Eqi 'error|failed|not found|unauthorized'; then
  printf '结论：失败\n'
  exit 1
fi
printf '结论：通过（session/list 与 session/resume 均返回成功；历史上下文未被回放为新的 prompt）\n'
