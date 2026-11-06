#!/bin/zsh
# Double-click in Finder to stop MOHAN: closes the desktop app and shuts the API down cleanly.
set -u
cd "${0:A:h}" || exit 1
ROOT="$PWD"
RUN="$ROOT/.run"

# Ask a process to stop (SIGTERM lets the API close its database cleanly); force it after 10 s.
stop_pid() {
  local pid=$1 name=$2
  kill -0 "$pid" 2>/dev/null || return 0
  echo "• Stopping $name (pid $pid)…"
  kill -TERM "$pid" 2>/dev/null
  for i in {1..20}; do kill -0 "$pid" 2>/dev/null || { echo "  stopped"; return 0; }; sleep 0.5; done
  echo "  did not stop in time — forcing"
  kill -KILL "$pid" 2>/dev/null
}

# Only touch processes that belong to this project folder.
in_project() { [[ "$(lsof -a -p "$1" -d cwd -Fn 2>/dev/null | sed -n 's/^n//p')" == "$ROOT"* ]]; }

echo "MOHAN — closing…"

# Desktop app: from the pid file, plus any Electron launched from this project's node_modules.
[[ -f "$RUN/desktop.pid" ]] && stop_pid "$(cat "$RUN/desktop.pid")" "desktop app"
for pid in $(pgrep -f "$ROOT/node_modules/electron/dist/Electron.app/Contents/MacOS/Electron apps/desktop" 2>/dev/null); do
  stop_pid "$pid" "desktop app"
done

# API: from the pid file, plus whatever from this project is listening on port 4310 (e.g. `npm run api:dev`).
[[ -f "$RUN/api.pid" ]] && stop_pid "$(cat "$RUN/api.pid")" "API server"
for pid in $(lsof -ti tcp:4310 -sTCP:LISTEN 2>/dev/null); do
  if in_project "$pid"; then stop_pid "$pid" "API server"; else echo "• Port 4310 is used by another program (pid $pid) — left alone"; fi
done

rm -f "$RUN/desktop.pid" "$RUN/api.pid"
echo
echo "✓ MOHAN is closed. You can close this window."
