#!/usr/bin/env bash
# Screenshot the final-form prototype scenes with headless Chromium.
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
rm -f "$HERE/shots/01-recent-sessions.png" "$HERE/shots/03-resources.png" "$HERE/shots/04-nodes.png" "$HERE/shots/05-resources.png" "$HERE/shots/test-rel.png" "$HERE/shots/crop-"*.png
shot workspace 01-workspace.png
shot projects 02-projects.png
shot environments 03-environments.png
shot task 04-task-drawer.png
shot form-project 05-new-project.png
shot form-environment 06-new-environment.png
shot form-resource 07-new-resource.png
shot context-menu 08-context-menu.png
shot new-task 09-new-task.png
shot archive-confirm 10-archive-confirm.png
shot token-expired 11-token-expired.png
shot notifications 12-notifications.png
shot audit 13-audit.png
shot settings 14-settings.png
shot shortcuts 15-shortcuts.png
shot command-tasks 16-command-task-search.png
shot new-agent-session 17-new-agent-session.png
shot foot-more 18-rail-more-menu.png
shot sessions 22-sessions.png
shot login 19-login.png
shot setup-password 20-setup-password.png
shot setup-done 21-setup-done.png
