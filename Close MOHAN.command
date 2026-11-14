#!/bin/zsh
# Double-click in Finder to stop MOHAN: closes the desktop app and shuts the API down cleanly
# (the API stops its embedded PostgreSQL on the way out).
set -u
cd "${0:A:h}" || exit 1
ROOT="$PWD"
RUN="$ROOT/.run"

# Ask a process to stop (SIGTERM lets the API close its database cleanly); force it after 15 s.
stop_pid() {
  local pid=$1 name=$2
  kill -0 "$pid" 2>/dev/null || return 0
  echo "• Stopping $name (pid $pid)…"
  kill -TERM "$pid" 2>/dev/null
  for i in {1..30}; do kill -0 "$pid" 2>/dev/null || { echo "  stopped"; return 0; }; sleep 0.5; done
  echo "  did not stop in time — forcing"
  kill -KILL "$pid" 2>/dev/null
}

echo "MOHAN — closing…"

# Desktop app: from the pid file, plus any copy started from this project's build folder.
[[ -f "$RUN/desktop.pid" ]] && stop_pid "$(cat "$RUN/desktop.pid")" "desktop app"
for pid in $(pgrep -f "$ROOT/target/(release|debug)/mohan-desktop" 2>/dev/null); do stop_pid "$pid" "desktop app"; done

# API: from the pid file, plus any copy started from this project's build folder.
[[ -f "$RUN/api.pid" ]] && stop_pid "$(cat "$RUN/api.pid")" "API server"
for pid in $(pgrep -f "$ROOT/target/(release|debug)/mohan-api" 2>/dev/null); do stop_pid "$pid" "API server"; done
for pid in $(lsof -ti tcp:4310 -sTCP:LISTEN 2>/dev/null); do
  echo "• Port 4310 is still used by another program (pid $pid) — left alone"
done

rm -f "$RUN/desktop.pid" "$RUN/api.pid"
echo
echo "✓ MOHAN is closed. You can close this window."
