#!/usr/bin/env bash
# Screenshot the re-positioned prototype scenes with headless Chromium.
set -u
CHROME="${CHROME:-/root/.cache/ms-playwright/chromium_headless_shell-1194/chrome-linux/headless_shell}"
HERE="$(cd "$(dirname "$0")" && pwd)"
URL="file://$HERE/index.html"
mkdir -p "$HERE/shots"
shot() {
  local scene="$1" out="$2"
  "$CHROME" --no-sandbox --disable-gpu --disable-dev-shm-usage --no-proxy-server --hide-scrollbars \
    --window-size=1440,900 --screenshot="$HERE/shots/$out" "$URL#/$scene" >/dev/null 2>&1
  test -s "$HERE/shots/$out"
  echo "shot $scene -> shots/$out"
}
shot chat 01-chat.png
shot conversation 02-conversation.png
shot switch-model 16-switch-model.png
shot switch-agent 17-switch-agent.png
shot inbox 03-inbox.png
shot projects 04-projects.png
shot environments 05-environments.png
shot resources 06-resources.png
shot nodes 07-nodes.png
shot providers 08-providers.png
shot skills 09-skills.png
shot settings 10-settings.png
shot login 11-login.png
shot setup 12-setup.png
shot workbench 13-workbench.png
shot project 14-project.png
shot git-platforms 15-git-platforms.png
