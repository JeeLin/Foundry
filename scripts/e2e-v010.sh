#!/usr/bin/env bash
set -euo pipefail

# v0.10.0 browser acceptance runner. Mirrors e2e-stage1-resume.sh fail-loud
# pattern: without the external key it reports "not executed", never "passed".
if [[ -z "${DEEPSEEK_API_KEY:-}" ]]; then
  printf '不可执行 + 根因：未配置 DEEPSEEK_API_KEY\n'
  printf '验证项：浏览器走查首页/项目/agent 分区/资源库分区/环境档面板及三主题截图\n'
  printf '结论：未执行，不记通过\n'
  exit 0
fi

printf '执行目录：%s\n' "$(pwd)"
printf '验证项：浏览器走查首页/项目/agent 分区/资源库分区/环境档面板及三主题截图\n'
printf '说明：真实浏览器走查需起临时 Hub + Vite dev 并登录后逐页截图；本脚本只作入口与证据清单，截图归档到 .mdflow/milestones/v0.10.0-reports/browser/（gitignored）\n'
printf '待补截图：dark-home、dark-agent、dark-library、dark-profile、eye-home、light-home（及三主题各至少三页）\n'
printf '现有截图：.mdflow/milestones/v0.10.0-reports/browser/（登录/项目/列表/设置/抽屉共 11 张，2026-12-10）\n'
printf '结论：未执行逐页走查，不记通过（需人工/浏览器实拍后回填）\n'
